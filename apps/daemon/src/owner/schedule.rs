//! The journal writer alone can turn a claim into a supervised process.
//! Committing the queue, assignment and plan together closes the crash gap.
use super::*;
use crate::projection::{Dispatch, Step};
use std::time::Duration;
use superquinch_core::Text;
use superquinch_harness::{Basis, Usage};

pub(super) fn usage(previous: Option<Usage>, current: Option<Usage>) -> Meter {
    let Some(now) = current else {
        return Meter::default();
    };
    match now.basis {
        Basis::Turn => Meter::from_counters(now.input, now.output, None),
        Basis::Cumulative => {
            let before = previous.filter(|u| u.basis == Basis::Cumulative);
            Meter::cumulative_delta(
                now.input,
                now.output,
                before.and_then(|u| u.input),
                before.and_then(|u| u.output),
                None,
            )
        }
    }
}

impl Owner {
    pub(crate) fn wake(&self) -> Option<Duration> {
        // Persist absolute deadlines across restarts. Periodically re-evaluate
        // a long wait in case the system clock moved while the daemon slept.
        self.state
            .next_wake()
            .map(|at| Duration::from_millis(at.saturating_sub(now_ms()).min(30_000)))
    }

    pub(crate) fn cancellations(&self) -> Vec<TaskRef> {
        self.state.cancellations()
    }

    async fn inputs(&self, step: &Dispatch) -> Result<Result<Vec<Text>, Fault>> {
        let mut texts = Vec::new();
        for input in &step.inputs {
            let output = match self.read(Call::Result { task: input.task }).await? {
                Outcome::Result(Reply::Completed { output, .. }) => output,
                Outcome::Result(Reply::ProviderCompleted { output, .. }) => {
                    let Ok(text) = Text::new(output) else {
                        return Ok(Err(Fault::new(
                            -32006,
                            "Dependency output exceeds message limits",
                        )));
                    };
                    text
                }
                _ => anyhow::bail!("missing successful join input"),
            };
            texts.push(output);
        }
        Ok(Ok(texts))
    }

    // Internal maintenance keys deliberately cannot be parsed as client UUIDs.
    // Receipt, projection and any expiry events are still one transaction.
    async fn checkpoint(&mut self, next: Projection) -> Result<()> {
        let key = format!("maintenance-{}", self.revision + 1);
        let digest = Sha256::digest(key.as_bytes());
        self.commit(next, &key, &digest, Record::Complete(b"{}"))
            .await
    }

    pub(crate) async fn schedule(&mut self) -> Result<Option<Box<Work>>> {
        // Run deadlines and ordinary plan claims before dispatching chat.
        if let Some(work) = self.schedule_plan().await? {
            return Ok(Some(work));
        }
        self.collect_reports().await?;
        while let Some(pending) = self.state.next_chat() {
            let key = RequestKey::generate();
            let mut next = self.state.clone();
            match next.dispatch_chat(pending, key, now_ms()) {
                Ok(turn) => {
                    let (_, session, task) = next.references(turn.task.id)?;
                    let digest = fingerprint(&Call::Execute { key, session, task })?;
                    return self
                        .start(next, turn, key, digest, None, None)
                        .await
                        .map(Some);
                }
                Err(_) => {
                    // A domain limit can change after queuing. Leave the
                    // user's text visible as unsent, never retry it blindly.
                    self.state.reject_chat(pending)?;
                }
            }
        }
        Ok(None)
    }

    async fn schedule_plan(&mut self) -> Result<Option<Box<Work>>> {
        let now = now_ms();
        if !self.state.active_plans() && self.state.next_wake().is_none_or(|at| at > now) {
            return Ok(None);
        }
        loop {
            let mut next = self.state.clone();
            match next.advance(now_ms())? {
                Step::Idle => return Ok(None),
                Step::Updated => {
                    self.checkpoint(next).await?;
                    return Ok(None);
                }
                Step::Run(step) => {
                    let key = RequestKey::generate();
                    let mut candidate = next.clone();
                    let inputs = self.inputs(&step).await?;
                    let now = now_ms();
                    match inputs.and_then(|texts| {
                        let editor = candidate.planned_editor_dispatch(&self.data, &step)?;
                        let turn = candidate.dispatch(&step, texts, key, now)?;
                        Ok((turn, editor))
                    }) {
                        Ok((turn, editor)) => {
                            let (_, session, task) = candidate.references(turn.task.id)?;
                            let digest = fingerprint(&Call::Execute { key, session, task })?;
                            return self
                                .start(candidate, turn, key, digest, None, editor)
                                .await
                                .map(Some);
                        }
                        Err(error) => {
                            // A revoked route, full inbox or lost session cannot
                            // leak partial inputs or leave a ghost reservation.
                            next.reject(step, error.code, now)?;
                            self.checkpoint(next).await?;
                        }
                    }
                }
            }
        }
    }
}
