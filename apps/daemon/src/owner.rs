use std::path::Path;

use anyhow::{Result, anyhow, ensure};
use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use superquinch_protocol::{
    Call, Change, Event, Fault, Outcome, PAGE_LIMIT, Reply, RequestKey, SessionRef,
};
use superquinch_storage::{Change as Commit, Outcome as Record, Store};

use crate::projection::{Action, Projection};
use crate::worker;

#[cfg(test)]
mod tests;

// This exceeds the number of useful changes allowed by the session, message and task
// limits, but also bounds the space consumed by new keys for redundant cancellations.
const REVISION_LIMIT: u64 = 8192;

pub(super) struct Owner {
    store: Store,
    state: Projection,
    revision: u64,
    cursor: u64,
}

fn encode(value: &impl Serialize) -> Result<Vec<u8>> {
    serde_json::to_vec(value).map_err(|_| anyhow!("record encoding failed"))
}

fn decode<T: DeserializeOwned>(bytes: &[u8]) -> Result<T> {
    serde_json::from_slice(bytes).map_err(|_| anyhow!("invalid durable record"))
}

fn fingerprint(call: &Call) -> Result<[u8; 32]> {
    // Typed fields and canonical IDs are stable across JSON whitespace and map ordering.
    Ok(Sha256::digest(encode(call)?).into())
}

fn recorded_outcome(call: &Call, response: Option<Vec<u8>>) -> Result<Outcome> {
    let bytes = response.ok_or_else(|| anyhow!("unreconciled attempt"))?;
    let outcome = decode(&bytes)?;
    ensure!(
        match &outcome {
            Outcome::Result(reply) => reply.matches_call(call),
            // Only a dispatched turn can finish with a durable failure or disconnection.
            Outcome::Error(fault) =>
                matches!(call, Call::Execute { .. }) && matches!(fault.code, -32008 | -32011),
        },
        "inconsistent command receipt"
    );
    Ok(outcome)
}

impl Owner {
    pub(super) async fn open(file: &Path) -> Result<Self> {
        let store = Store::open(file).await?;
        let Some(checkpoint) = store.load().await? else {
            return Ok(Self {
                store,
                state: Projection::default(),
                revision: 0,
                cursor: 0,
            });
        };
        let state: Projection = decode(&checkpoint.projection)?;
        state.validate()?;
        let pending = state.pending();
        ensure!(
            pending
                .as_ref()
                .and_then(Call::key)
                .map(|key| key.to_string())
                == checkpoint.pending,
            "inconsistent execution reservation"
        );
        let mut owner = Self {
            store,
            state,
            revision: checkpoint.revision,
            cursor: checkpoint.cursor,
        };
        if let (Some(key), Some(call)) = (checkpoint.pending, pending) {
            // Never infer liveness or signal a process from a checkpoint. We cannot know
            // whether a side effect happened, even if the worker had already exited.
            let receipt = owner
                .store
                .lookup(&key)
                .await?
                .ok_or_else(|| anyhow!("missing reservation"))?;
            ensure!(
                receipt.response.is_none() && receipt.fingerprint == fingerprint(&call)?,
                "inconsistent attempt receipt"
            );
            let mut next = owner.state.clone();
            next.disconnect()?;
            let response = encode(&Outcome::Error(Fault::new(
                -32011,
                "Execution disconnected. Outcome unknown",
            )))?;
            owner
                .commit(next, &key, &receipt.fingerprint, Record::Resolve(&response))
                .await?;
            tracing::warn!("reconciled one disconnected execution without retry");
        }
        Ok(owner)
    }

    pub(super) async fn close(self) {
        self.store.close().await;
    }

    // Faults describe rejected calls or a recorded adapter failure. An outer error
    // halts the owner: a failed commit may already be durable, so never serve stale state.
    pub(super) async fn handle(&mut self, call: Call) -> Result<Outcome> {
        if let Some(key) = call.key() {
            return self.mutate(key, call).await;
        }
        Ok(match call {
            Call::Status {} => Outcome::Result(self.state.status(self.cursor)),
            Call::Profiles {} => Outcome::Result(self.state.profiles()),
            Call::Sessions {} => Outcome::Result(self.state.sessions()),
            Call::History {
                session,
                after,
                limit,
            } => self.history(session, after, limit).await?,
            Call::Result { task } => {
                let (key, session) = match self.state.execution(task) {
                    Ok(execution) => execution,
                    Err(error) => return Ok(Outcome::Error(error)),
                };
                let execution = Call::Execute { key, session, task };
                let receipt = self
                    .store
                    .lookup(&key.to_string())
                    .await?
                    .ok_or_else(|| anyhow!("missing execution receipt"))?;
                ensure!(
                    receipt.fingerprint == fingerprint(&execution)?,
                    "inconsistent execution receipt"
                );
                recorded_outcome(&execution, receipt.response)?
            }
            // The server owns lifecycle control and sends the stop reply after shutdown.
            _ => Outcome::Error(Fault::invalid_params()),
        })
    }

    async fn history(
        &self,
        session: Option<SessionRef>,
        after: u64,
        limit: u32,
    ) -> Result<Outcome> {
        if !(1..=PAGE_LIMIT).contains(&limit) || after > self.cursor {
            return Ok(Outcome::Error(Fault::invalid_params()));
        }
        if let Some(id) = session
            && let Err(error) = self.state.session(id)
        {
            return Ok(Outcome::Error(error));
        }
        let mut events = Vec::new();
        let mut next = after;
        // Filter after an indexed cursor read. Even sparse histories make bounded
        // progress, with next denoting the last examined row, including skipped rows.
        let scan_limit = if session.is_some() { 1024 } else { limit };
        for (cursor, body) in self.store.events(after, scan_limit).await? {
            next = cursor;
            let change: Change = decode(&body)?;
            if session.is_none_or(|id| change.involves(id)) {
                events.push(Event { cursor, change });
                if events.len() == limit as usize {
                    break;
                }
            }
        }
        Ok(Outcome::Result(Reply::History {
            events,
            next,
            head: self.cursor,
        }))
    }

    async fn mutate(&mut self, key: RequestKey, call: Call) -> Result<Outcome> {
        let key = key.to_string();
        let digest = fingerprint(&call)?;
        if let Some(receipt) = self.store.lookup(&key).await? {
            if receipt.fingerprint != digest {
                return Ok(Outcome::Error(Fault::new(
                    -32010,
                    "Request key already used with different parameters",
                )));
            }
            return recorded_outcome(&call, receipt.response);
        }
        if self.revision >= REVISION_LIMIT {
            return Ok(Outcome::Error(Fault::new(
                -32006,
                "Store revision limit reached",
            )));
        }

        let mut next = self.state.clone();
        match next.apply(call) {
            Err(error) => Ok(Outcome::Error(error)),
            Ok(Action::Complete(reply)) => {
                let result = Outcome::Result(reply);
                self.commit(next, &key, &digest, Record::Complete(&encode(&result)?))
                    .await?;
                Ok(result)
            }
            Ok(Action::Start(turn)) => {
                self.commit(next, &key, &digest, Record::Begin).await?;
                let result = worker::dispatch(&turn).await;
                let mut next = self.state.clone();
                let response = next.resolve(&turn, result);
                self.commit(next, &key, &digest, Record::Resolve(&encode(&response)?))
                    .await?;
                Ok(response)
            }
        }
    }

    async fn commit(
        &mut self,
        mut next: Projection,
        key: &str,
        fingerprint: &[u8],
        outcome: Record<'_>,
    ) -> Result<()> {
        let events = next
            .take_changes()?
            .iter()
            .map(encode)
            .collect::<Result<Vec<_>>>()?;
        let projection = encode(&next)?;
        self.store
            .commit(Commit {
                expected_revision: self.revision,
                key,
                fingerprint,
                projection: &projection,
                events: &events,
                outcome,
            })
            .await?;
        self.state = next;
        self.revision += 1;
        self.cursor += events.len() as u64;
        tracing::debug!(
            revision = self.revision,
            cursor = self.cursor,
            "committed local change"
        );
        Ok(())
    }
}
