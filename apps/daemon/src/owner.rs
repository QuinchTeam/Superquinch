use crate::{
    policy::{self, Profile},
    turns::{Admission, Effect, Finished, Target, Work},
};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use superquinch_core::ProfileId;
use superquinch_protocol::{Harness, TaskRef};

use anyhow::{Result, anyhow, ensure};
use serde::{Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use superquinch_protocol::{
    Call, Change, Event, Fault, Outcome, PAGE_LIMIT, Reply, RequestKey, SessionRef,
};
use superquinch_storage::{Change as Commit, Outcome as Record, Store};

use crate::projection::{Action, Projection, now_ms, workspace};
use superquinch_scheduler::{Meter, Outcome as End};
mod replay;
mod schedule;
mod team;

#[cfg(test)]
mod tests;

// This exceeds the number of useful changes allowed by the session, message and task
// limits, but also bounds the space consumed by new keys for redundant cancellations.
const REVISION_LIMIT: u64 = 8192;

#[derive(Debug, PartialEq, Eq)]
enum RevisionBudget {
    Available,
    ReductionOnly,
    Exhausted,
}

fn revision_budget(revision: u64, call: &Call) -> RevisionBudget {
    if revision < REVISION_LIMIT {
        return RevisionBudget::Available;
    }
    match call {
        // An admitted plan already has a finite allowance for effective
        // pause/resume pairs. Preparing it can use the last ordinary revision.
        Call::ControlPlan { .. } => RevisionBudget::Available,
        Call::ChatWithdraw { .. }
        | Call::Forget { .. }
        | Call::MemoryRevoke { .. }
        | Call::Revoke { .. }
        | Call::CancelPlan { .. }
        | Call::Cancel { .. }
        | Call::CancelAt { .. } => RevisionBudget::ReductionOnly,
        _ => RevisionBudget::Exhausted,
    }
}

pub(super) struct Owner {
    store: Store,
    pub(super) data: PathBuf,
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

use crate::projection::fingerprint;

fn in_progress() -> Fault {
    Fault::new(
        -32009,
        "Execution in progress. Inspect session and retrieve task result later",
    )
}

fn recorded_outcome(call: &Call, response: Option<Vec<u8>>) -> Result<Outcome> {
    let bytes = response.ok_or_else(|| anyhow!("unreconciled attempt"))?;
    let outcome = decode(&bytes)?;
    ensure!(
        match &outcome {
            Outcome::Result(reply) => reply.matches_call(call),
            Outcome::Error(fault) if workspace::external(call) =>
                matches!(fault.code, -32036..=-32030),
            // Only a dispatched turn can finish with a durable failure or disconnection.
            Outcome::Error(fault) =>
                matches!(call, Call::Execute { .. } | Call::EditorRun { .. })
                    && matches!(
                        fault.code,
                        -32008 | -32016..=-32011 | -32007 | -32005 | -32006
                    ),
        },
        "inconsistent command receipt"
    );
    Ok(outcome)
}

impl Owner {
    pub(super) async fn open(file: &Path) -> Result<Self> {
        let data = file
            .parent()
            .ok_or_else(|| anyhow!("missing data directory"))?
            .to_owned();
        let store = Store::open(file).await?;
        let memory_ids = store.memory_ids().await?;
        let Some(checkpoint) = store.load().await? else {
            ensure!(memory_ids.is_empty(), "memory without a catalog");
            return Ok(Self {
                store,
                data,
                state: Projection::default(),
                revision: 0,
                cursor: 0,
            });
        };
        let state: Projection = decode(&checkpoint.projection)?;
        state.validate()?;
        ensure!(
            memory_ids == state.memory.ids(),
            "inconsistent fact catalog"
        );
        state.verify_bodies(&store, &memory_ids).await?;
        let pending: BTreeMap<_, _> = state
            .pending()
            .map(|call| (call.key().map(|k| k.to_string()).unwrap_or_default(), call))
            .collect();
        ensure!(
            pending.keys().eq(checkpoint.pending.iter())
                && pending.len() == state.pending().count(),
            "inconsistent execution reservations"
        );
        let mut owner = Self {
            store,
            data,
            state,
            revision: checkpoint.revision,
            cursor: checkpoint.cursor,
        };
        owner.audit(&pending).await?;
        for (key, call) in pending {
            // Never infer liveness or signal a process from a checkpoint. We cannot know
            // whether a side effect happened, even if the worker had already exited.
            let digest = fingerprint(&call)?;
            let mut next = owner.state.clone();
            let execution = match &call {
                Call::Execute { task, .. } => Some(*task),
                Call::EditorRun { prompt, .. } => Some(prompt.task),
                _ => None,
            };
            let outcome = if let Some(task) = execution {
                next.disconnect(task)?;
                next.settle(task, End::Uncertain, Meter::default(), now_ms())?;
                Outcome::Error(Fault::new(
                    -32011,
                    "Execution disconnected. Outcome unknown",
                ))
            } else {
                next.resolve_job(&call, Err(workspace::uncertain()))?
            };
            let response = encode(&outcome)?;
            owner
                .commit(next, &key, &digest, Record::Resolve(&response))
                .await?;
            tracing::warn!("reconciled one disconnected execution without retry");
        }
        Ok(owner)
    }

    pub(super) async fn close(self) {
        self.store.close().await;
    }

    pub(super) fn idle_at(&self, pid: u32, cursor: u64) -> bool {
        pid == std::process::id() && cursor == self.cursor && self.state.idle()
    }

    pub(super) fn monitor(&self) -> Reply {
        self.state.monitor(self.revision, self.cursor)
    }

    pub(super) fn session_exists(&self, session: SessionRef) -> bool {
        self.state.session(session).is_ok()
    }

    pub(super) fn registered(&self, label: &ProfileId) -> Result<policy::Binding, Fault> {
        self.state.binding(label).ok_or_else(policy::unknown)
    }

    #[cfg(test)]
    async fn handle(&mut self, call: Call) -> Result<Outcome> {
        match self.admit(call).await? {
            Admission::Ready(outcome) => Ok(outcome),
            Admission::Workspace(_) | Admission::Verify { .. } | Admission::Run(_) => {
                anyhow::bail!("test must explicitly resolve executions")
            }
        }
    }

    // Faults describe rejected calls or a recorded adapter failure. An outer error
    // halts the owner: a failed commit may already be durable, so never serve stale state.
    pub(super) async fn admit(&mut self, call: Call) -> Result<Admission> {
        if team::internal_post(&call) {
            return Ok(Admission::error(policy::denied()));
        }
        if let Some(key) = call.key() {
            return self.mutate(key, call, None).await;
        }
        if workspace::external(&call) {
            return Ok(self
                .state
                .job(&self.data, call)
                .map_or_else(Admission::error, Admission::Workspace));
        }
        Ok(Admission::Ready(self.read(call).await?))
    }

    async fn read(&self, call: Call) -> Result<Outcome> {
        Ok(match call {
            call @ (Call::EditorActivity { .. }
            | Call::EditorOpen { .. }
            | Call::EditorList { .. }
            | Call::EditorPlan { .. }
            | Call::EditorHistory { .. }) => self
                .state
                .editor_read(&self.data, call)
                .map_or_else(Outcome::Error, Outcome::Result),
            Call::Chats {} => Outcome::Result(self.state.chats(false)),
            Call::DesktopChats {} | Call::DesktopTeams {} => {
                Outcome::Result(self.state.chats(true))
            }
            Call::VerifyProfile { profile } => {
                let data = self.data.clone();
                let expected = self.registered(&profile);
                tokio::task::spawn_blocking(move || {
                    let binding = expected?;
                    if Profile::load(&data, &profile)?.binding()? != binding {
                        return Err(policy::denied());
                    }
                    Ok(Reply::Registered {
                        profile,
                        provider: binding.provider.name().to_owned(),
                    })
                })
                .await?
                .map_or_else(Outcome::Error, Outcome::Result)
            }
            Call::ChatHistory { lead, before } => self
                .state
                .chat_history(lead, before)
                .map_or_else(Outcome::Error, Outcome::Result),
            Call::Workspaces {} => Outcome::Result(self.state.list_workspaces()),
            Call::Evidence { task } => self
                .state
                .evidence(task)
                .map_or_else(Outcome::Error, Outcome::Result),
            call @ (Call::Memories { .. } | Call::Recall { .. }) => self
                .state
                .memory_read(&self.store, call)
                .await
                .map_or_else(Outcome::Error, Outcome::Result),
            Call::Plan { plan } => self
                .state
                .plan(plan)
                .map_or_else(Outcome::Error, Outcome::Result),
            Call::Plans {} => Outcome::Result(self.state.plans()),
            Call::MessageStatus { message } => self
                .state
                .delivery(message)
                .map_or_else(Outcome::Error, Outcome::Result),
            Call::Grants {} => Outcome::Result(self.state.grants()),
            Call::Inspect { session } => self
                .state
                .inspect(session)
                .map_or_else(Outcome::Error, Outcome::Result),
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
                let execution = self.state.execution_request(key, session, task);
                let receipt = self
                    .store
                    .lookup(&key.to_string())
                    .await?
                    .ok_or_else(|| anyhow!("missing execution receipt"))?;
                ensure!(
                    receipt.fingerprint == fingerprint(&execution)?,
                    "inconsistent execution receipt"
                );
                if receipt.response.is_none() {
                    Outcome::Error(in_progress())
                } else {
                    let outcome = recorded_outcome(&execution, receipt.response)?;
                    self.state
                        .authorize_receipt(&self.data, &execution, &outcome)
                        .map_or_else(Outcome::Error, |()| outcome)
                }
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
            // Plan membership is immutable. Project only this member from
            // the checkpoint, keeping all 128 events within one frame.
            let plan_member = session.filter(|&id| {
                change
                    .plan_scope()
                    .is_some_and(|plan| self.state.plan_includes(plan, id))
            });
            let event = Event {
                cursor,
                plan_member,
                change,
            };
            if session.is_none_or(|id| event.involves(id)) {
                events.push(event);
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

    pub(super) async fn register(
        &mut self,
        key: RequestKey,
        profile: ProfileId,
        provider: String,
        binding: policy::Binding,
    ) -> Result<Outcome> {
        // Re-check the key after asynchronous preflight. A competing client may have committed it.
        let Admission::Ready(response) = self
            .mutate(
                key,
                Call::Register {
                    key,
                    profile,
                    provider,
                },
                Some(binding),
            )
            .await?
        else {
            anyhow::bail!("invalid registration outcome")
        };
        Ok(response)
    }

    async fn mutate(
        &mut self,
        key: RequestKey,
        call: Call,
        verified: Option<policy::Binding>,
    ) -> Result<Admission> {
        let digest = fingerprint(&call)?;
        if let Some(receipt) = self.store.lookup(&key.to_string()).await? {
            if receipt.fingerprint != digest {
                return Ok(Admission::error(Fault::new(
                    -32010,
                    "Request key already used with different parameters",
                )));
            }
            if receipt.response.is_none() {
                return Ok(Admission::error(in_progress()));
            }
            let outcome = recorded_outcome(&call, receipt.response)?;
            return Ok(self
                .state
                .authorize_receipt(&self.data, &call, &outcome)
                .map_or_else(Admission::error, |()| Admission::Ready(outcome)));
        }
        // A receipt records a past admission. Only a fresh request
        // grants access to the accounts currently configured.
        if let Err(e) = team::check_handoffs(&self.data, &call).await {
            return Ok(Admission::error(e));
        }
        if let Call::CancelAt { cursor, .. } = &call
            && *cursor != self.cursor
        {
            return Ok(Admission::error(Fault::new(
                -32009,
                "Dashboard changed. Review before cancelling",
            )));
        }
        if let Call::ControlPlan {
            guard: Some(guard), ..
        } = &call
            && guard.cursor != self.cursor
        {
            return Ok(Admission::error(Fault::new(
                -32009,
                "Dashboard changed. Review the plan again",
            )));
        }
        // Replay old receipts before spending any budget. Fresh no-op keys
        // must never grow a full store.
        let budget = revision_budget(self.revision, &call);
        let limit = || Admission::error(Fault::new(-32006, "Store revision limit reached"));
        if budget == RevisionBudget::Exhausted {
            return Ok(limit());
        }

        let mut next = self.state.clone();
        if workspace::external(&call) {
            let job = match next.job(&self.data, call) {
                Ok(job) => job,
                Err(error) => return Ok(Admission::error(error)),
            };
            if let Err(error) = next.reserve_job(&job) {
                return Ok(Admission::error(error));
            }
            self.commit(next, &key.to_string(), &digest, Record::Begin)
                .await?;
            return Ok(Admission::Workspace(job));
        }
        let action = match call {
            Call::EditorNew {
                scope,
                cwd,
                servers,
                ..
            } => next.editor_new(&self.data, key, scope, cwd, servers),
            Call::EditorSubmit {
                scope,
                session,
                text,
                ..
            } => next.editor_submit(&self.data, scope, session, text),
            Call::EditorRun { prompt, .. } => next.editor_turn(&self.data, key, *prompt),
            Call::Register {
                profile, provider, ..
            } if provider != "fake" => {
                if !Harness::ALL.iter().any(|h| h.name() == provider) {
                    return Ok(Admission::error(policy::unknown()));
                }
                let Some(binding) = verified else {
                    return Ok(Admission::Verify {
                        key,
                        profile,
                        provider,
                    });
                };
                if binding.provider.name() != provider
                    || Profile::load(&self.data, &profile)
                        .and_then(|p| p.binding())
                        .as_ref()
                        != Ok(&binding)
                {
                    return Ok(Admission::error(policy::denied()));
                }
                next.bind(profile, binding).map(Action::Complete)
            }
            call @ (Call::Remember { .. }
            | Call::Forget { .. }
            | Call::MemoryBind { .. }
            | Call::MemoryGrant { .. }
            | Call::MemoryRevoke { .. }
            | Call::Compact { .. }
            | Call::Attach { .. }
            | Call::Reindex { .. }) => next.memory_change(&self.store, call).await,
            post @ Call::ChatPost { .. } => {
                let outcome = next.apply(post);
                if let Ok(Action::Complete(Reply::ChatAccepted { lead, sessions, .. })) = &outcome {
                    if let Err(fault) = next.check_chat_scope(&self.data, *lead, sessions).await {
                        return Ok(Admission::error(fault));
                    }
                    next.refresh_chat_access(&self.data).await;
                }
                outcome
            }
            other => next.apply(other),
        };
        match action {
            Err(error) => Ok(Admission::error(error)),
            Ok(Action::Complete(_))
                if budget == RevisionBudget::ReductionOnly && !next.reduces(&self.state) =>
            {
                Ok(limit())
            }
            Ok(Action::Complete(reply)) => {
                let result = Outcome::Result(reply);
                self.commit(
                    next,
                    &key.to_string(),
                    &digest,
                    Record::Complete(&encode(&result)?),
                )
                .await?;
                Ok(Admission::Ready(result))
            }
            Ok(Action::Start(turn)) => {
                let context = match next.prepare_context(&self.store, &turn).await {
                    Ok(ctx) => ctx,
                    Err(e) => return Ok(Admission::error(e)),
                };
                let (_, session, task) = next.references(turn.task.id)?;
                let editor = match next.editor_dispatch(&self.data, session, task) {
                    Ok(permit) => permit,
                    Err(error) => return Ok(Admission::error(error)),
                };
                self.start(next, turn, key, digest, context, editor)
                    .await
                    .map(Admission::Run)
            }
        }
    }

    pub(crate) async fn finish_job(
        &mut self,
        call: Call,
        result: Result<workspace::Update, Fault>,
    ) -> Result<Outcome> {
        let Some(key) = call.key() else {
            return match result {
                Ok(workspace::Update::Read(reply)) if reply.matches_call(&call) => {
                    Ok(Outcome::Result(reply))
                }
                Err(error) => Ok(Outcome::Error(error)),
                _ => anyhow::bail!("invalid workspace query response"),
            };
        };
        let mut next = self.state.clone();
        let response = next.resolve_job(&call, result)?;
        let bytes = encode(&response)?;
        recorded_outcome(&call, Some(bytes.clone()))?;
        self.commit(
            next,
            &key.to_string(),
            &fingerprint(&call)?,
            Record::Resolve(&bytes),
        )
        .await?;
        Ok(response)
    }

    async fn start(
        &mut self,
        mut next: Projection,
        turn: superquinch_orchestrator::Turn,
        key: RequestKey,
        digest: [u8; 32],
        context: Option<superquinch_core::Text>,
        editor: Option<crate::projection::editor::Dispatch>,
    ) -> Result<Box<Work>> {
        let profile = next.profile(turn.task.owner)?;
        let (actual, session, task) = next.references(turn.task.id)?;
        let context = editor.as_ref().and_then(|e| e.context.clone()).or(context);
        let target = next.binding(&profile).map(|binding| Target {
            data: self.data.clone(),
            profile,
            binding,
            resume: next.observation(turn.task.owner).native_id,
            checkout: next.checkout_scope(&self.data, session),
            chat: next.chat_scope(session),
            editor: editor.as_ref().map(|binding| binding.permit.clone()),
        });
        // Binding a resumed conversation resets live observation data. Hold
        // the previous cumulative counters on this attempt until settlement.
        let previous_usage = next.observation(turn.task.owner).usage;
        let team = next.team_turn(session, task)?;
        let context = context.or_else(|| next.correction(session));
        ensure!(key == actual, "attempt key mismatch");
        self.commit(next, &key.to_string(), &digest, Record::Begin)
            .await?;
        Ok(Box::new(Work {
            team,
            key,
            session,
            task,
            turn,
            previous_usage,
            tool: editor.and_then(|e| e.tool.map(|tool| Box::new((e.permit, tool)))),
            context,
            target,
        }))
    }

    pub(super) async fn observe(
        &mut self,
        session: SessionRef,
        task: TaskRef,
        effect: Effect,
    ) -> Result<bool> {
        let Ok((key, owner)) = self.state.execution(task) else {
            return Ok(false);
        };
        if owner != session || !self.state.pending().any(|c| c.key() == Some(key)) {
            return Ok(false);
        }
        let mut next = self.state.clone();
        match effect {
            Effect::Bound(id) => {
                if next.native(session, task, id).is_err() {
                    return Ok(false);
                }
            }
            Effect::Permission(allowed) => next.permission(session, task, allowed),
        }
        let digest = fingerprint(&self.state.execution_request(key, session, task))?;
        self.commit(next, &key.to_string(), &digest, Record::Observe)
            .await?;
        Ok(true)
    }

    pub(super) async fn finish(&mut self, work: Work, result: Finished) -> Result<Outcome> {
        let Work {
            key,
            session,
            task,
            turn,
            previous_usage,
            ..
        } = work;
        let mut next = self.state.clone();
        let now = now_ms();
        let can_retry = next.scheduled(task)
            && matches!(
                &result,
                Finished::Fake(Err(superquinch_core::ProviderError::Unavailable))
            );
        let meter = match &result {
            Finished::Tool(..) | Finished::Fake(_) => Meter::ZERO,
            Finished::Native(observed, _) => schedule::usage(previous_usage, observed.usage),
        };
        let mut batch = None;
        let response = match result {
            Finished::Tool(name, result) => next.finish_tool(&turn, name, result)?,
            Finished::Fake(_) if can_retry => next.retry_fake(&turn, now)?,
            Finished::Fake(result) => next.resolve(&turn, result),
            Finished::Native(observation, result) => {
                next.record_editor_activity(session, task, &observation.activity);
                let result = if let Ok(crate::providers::End::Delegated(jobs)) = result {
                    let receipt = match self.prepare_batch(session, task, &jobs).await {
                        Ok(prepared) => {
                            batch = Some(prepared);
                            let count = jobs.len();
                            let suffix = if count == 1 { "" } else { "s" };
                            format!("Prepared {count} worker assignment{suffix}.")
                        }
                        Err(_) => "No assignments dispatched. Check the team's account access, \
                                   workspace and remaining capacity."
                            .into(),
                    };
                    Ok(crate::providers::End::Complete(receipt, None))
                } else {
                    result
                };
                next.finish_provider(&turn, *observation, result)?
            }
        };
        let end = match &response {
            Outcome::Result(_) => End::Completed,
            Outcome::Error(error) if error.code == -32011 => End::Uncertain,
            Outcome::Error(error) if error.code == -32014 => End::Cancelled,
            Outcome::Error(_) if can_retry => End::Retryable { retry_after_ms: 0 },
            Outcome::Error(_) => End::Failed,
        };
        next.settle(task, end, meter, now)?;
        let digest = fingerprint(&self.state.execution_request(key, session, task))?;
        self.commit(
            next,
            &key.to_string(),
            &digest,
            Record::Resolve(&encode(&response)?),
        )
        .await?;
        if let Some((source, calls)) = batch
            && matches!(response, Outcome::Result(_))
        {
            self.dispatch_batch(session, source, calls).await?;
        }
        Ok(response)
    }

    async fn commit(
        &mut self,
        mut next: Projection,
        key: &str,
        fingerprint: &[u8],
        outcome: Record<'_>,
    ) -> Result<()> {
        next.expire_memory(now_ms() / 1000);
        let events = next
            .take_changes()?
            .iter()
            .map(encode)
            .collect::<Result<Vec<_>>>()?;
        let projection = encode(&next)?;
        self.store
            .commit_with_memory(
                Commit {
                    expected_revision: self.revision,
                    key,
                    fingerprint,
                    projection: &projection,
                    events: &events,
                    outcome,
                },
                &next.memory_changes,
            )
            .await?;
        next.memory_changes.clear();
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
