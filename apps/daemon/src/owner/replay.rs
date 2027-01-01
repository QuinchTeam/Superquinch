//! Audit all receipts before reconciling any one pending reservation.
use super::*;
use crate::projection::replay::{Execution, Issued};
use superquinch_core::TaskOutcome;
use superquinch_storage::Receipt;

impl Owner {
    pub(super) async fn audit(&self, pending: &BTreeMap<String, Call>) -> Result<()> {
        let mut records = self.state.replay(&self.store, self.cursor).await?;
        let mut after = String::new();
        let mut count = 0u64;
        loop {
            let page = self.store.receipts(&after, 32).await?;
            if page.is_empty() {
                break;
            }
            for (id, receipt) in page {
                count += 1;
                ensure!(
                    count <= self.revision && receipt.fingerprint.len() == 32,
                    "invalid receipt count or digest"
                );
                if let Some(sequence) = id.strip_prefix("maintenance-") {
                    ensure!(
                        sequence.parse::<u64>().is_ok_and(|n| n > 0
                            && n <= self.revision
                            && n.to_string() == sequence)
                            && receipt.fingerprint == Sha256::digest(id.as_bytes()).as_slice()
                            && receipt.response.as_deref() == Some(b"{}"),
                        "invalid maintenance receipt"
                    );
                } else {
                    let key: RequestKey = id.parse().map_err(|_| anyhow!("invalid receipt key"))?;
                    ensure!(key.to_string() == id, "non-canonical receipt key");
                    let execution = records.executions.remove(&key);
                    if let Some(call) = pending.get(&id) {
                        ensure!(
                            receipt.response.is_none()
                                && receipt.fingerprint == fingerprint(call)?
                                && execution.as_ref().is_none_or(|run| run.outcome.is_none()),
                            "inconsistent attempt receipt"
                        );
                    } else if let Some(run) = execution {
                        self.check_result(key, run, receipt)?;
                    } else {
                        check_mutation(key, records.issued.remove(&key), receipt)?;
                    }
                }
                after = id;
            }
        }
        ensure!(
            records.executions.is_empty() && records.issued.is_empty(),
            "missing receipt"
        );
        Ok(())
    }

    fn check_result(&self, key: RequestKey, run: Execution, receipt: Receipt) -> Result<()> {
        let call = self.state.execution_request(key, run.session, run.task);
        ensure!(
            receipt.fingerprint == fingerprint(&call)?,
            "inconsistent execution digest"
        );
        let response = recorded_outcome(&call, receipt.response)?;
        ensure!(
            match (run.outcome, response) {
                (
                    Some(TaskOutcome::Completed),
                    Outcome::Result(Reply::Completed {
                        acknowledged_through,
                        ..
                    }),
                ) => run.acknowledged == acknowledged_through,
                (
                    Some(TaskOutcome::Completed),
                    Outcome::Result(Reply::ProviderCompleted { subagents, .. }),
                ) =>
                    run.acknowledged.is_none()
                        && match (run.worker_subagents, subagents) {
                            // Older Codex receipts have no totals. Required counts
                            // were introduced with totals and must always match.
                            (policy, None) => policy.is_none_or(|p| p.required().is_none()),
                            (Some(policy), Some(report)) => policy.required() == report.required,
                            (None, Some(_)) => false,
                        },
                (Some(TaskOutcome::Disconnected), Outcome::Error(f)) => f.code == -32011,
                (Some(TaskOutcome::Cancelled), Outcome::Error(f)) =>
                    matches!(f.code, -32014 | -32005),
                (Some(TaskOutcome::Failed), Outcome::Error(f)) => f.code != -32011,
                _ => false,
            },
            "execution outcome disagrees with journal"
        );
        Ok(())
    }
}

// RPCs that consume erased or transient inputs cannot have their original
// digest reconstructed. Check the durable vocabulary here. Every later
// client retry must still supply its original arguments for full matching.
fn check_mutation(key: RequestKey, issued: Option<Issued>, receipt: Receipt) -> Result<()> {
    let bytes = receipt
        .response
        .ok_or_else(|| anyhow!("missing command outcome"))?;
    let outcome: Outcome = decode(&bytes)?;
    if let Some(issued) = issued {
        ensure!(
            issued.matches(key, outcome, &receipt.fingerprint),
            "command outcome differs from issued references"
        );
        return Ok(());
    }
    ensure!(
        matches!(
            outcome,
            Outcome::Result(
                Reply::Cancelled { .. }
                    | Reply::Granted { .. }
                    | Reply::Revoked { .. }
                    | Reply::PlanCancelled { .. }
                    | Reply::MemoryBound { .. }
                    | Reply::MemoryGranted { .. }
                    | Reply::MemoryRevoked { .. }
                    | Reply::Attached { .. }
                    | Reply::Forgotten { .. }
                    | Reply::Reindexed { .. }
            )
        ),
        "invalid durable command outcome"
    );
    Ok(())
}
