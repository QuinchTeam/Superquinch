mod chat;

pub(crate) struct Reports {
    pub(crate) lead: SessionRef,
    pub(crate) source: u16,
    pub(crate) workers: Vec<(usize, Option<TaskRef>)>,
    pub(crate) manual: usize,
}
pub(crate) mod editor;
mod memory;
mod messages;
mod plans;
pub(crate) mod replay;
pub(crate) mod workspace;
use messages::Envelope;
use plans::Scheduled;
pub(super) use plans::{Dispatch, Step};
use std::collections::{BTreeMap, BTreeSet};
use superquinch_protocol::{Activity, DeliveryState, PlanRef};

use crate::policy::{self, Binding};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use superquinch_core::{
    MessageId, ProfileId, Provider, ProviderError, SessionId, TaskId, TurnResult,
};
use superquinch_fake::FakeProvider;
use superquinch_harness::valid_id;
use superquinch_orchestrator::{Coordinator, Error, EventKind, Turn};
use superquinch_protocol::Observation;
use superquinch_protocol::{
    Call, Change, Fault, MessageRef, Outcome, Reply, RequestKey, Session, SessionRef, TaskRef,
};

#[derive(Default, Clone, Serialize, Deserialize)]
enum Schema {
    #[default]
    V1,
}

/// Public references survive restarts. Internal sequential IDs never address an RPC operation.
/// Editor sessions also retain their bounded input transcript for explicit replay.
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Projection {
    schema: Schema,
    model: Coordinator,
    sessions: BTreeMap<SessionId, SessionRef>,
    tasks: BTreeMap<TaskId, Assignment>,
    messages: BTreeMap<MessageId, Envelope>,
    #[serde(default)]
    bindings: BTreeMap<ProfileId, Binding>,
    #[serde(default)]
    observed: BTreeMap<SessionId, Observation>,
    #[serde(default)]
    plans: BTreeMap<PlanRef, Scheduled>,
    #[serde(default)]
    last_plan: Option<PlanRef>,
    #[serde(default)]
    workspaces: workspace::Registry,
    #[serde(default)]
    editors: editor::Catalog,
    #[serde(default)]
    chats: chat::Catalog,
    #[serde(default)]
    pub(crate) memory: memory::Catalog,
    #[serde(skip)]
    pub(crate) memory_changes: Vec<superquinch_storage::MemoryChange>,
    #[serde(skip)]
    metadata: Vec<Change>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Assignment {
    public: TaskRef,
    owner: SessionId,
    execution: Option<RequestKey>,
}

pub(crate) fn fingerprint(call: &Call) -> Result<[u8; 32]> {
    use sha2::{Digest, Sha256};
    // Typed fields and canonical IDs are stable across JSON whitespace and map ordering.
    let bytes = serde_json::to_vec(call).map_err(|_| anyhow::anyhow!("record encoding failed"))?;
    Ok(Sha256::digest(bytes).into())
}

pub(super) fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

pub(super) enum Action {
    Complete(Reply),
    Start(Turn),
}

fn missing() -> Fault {
    Fault::new(-32002, "Unknown session, task or profile")
}

fn domain(error: Error) -> Fault {
    match error {
        Error::UnknownSession(_) | Error::UnknownProfile => missing(),
        Error::DuplicateProfile => Fault::new(-32003, "Profile already registered"),
        Error::Closed(_) | Error::Transition(_) | Error::NotAssigned(_) => {
            Fault::new(-32004, "Invalid session state or stale assignment")
        }
        Error::AccessDenied => Fault::new(
            -32005,
            "Route denied. Check ancestry, grant, profile and expiration",
        ),
        Error::Limit(_) | Error::InboxFull => Fault::new(-32006, "Runtime or inbox limit reached"),
        Error::UnsupportedMessages => Fault::new(-32007, "Message delivery unsupported"),
        Error::Provider { source, .. } => Fault::new(
            -32008,
            match source {
                ProviderError::UnsupportedTask => "Unknown fake instruction. Use count or report",
                ProviderError::InvalidInput => {
                    "Invalid fake input. Queue a message and check output size"
                }
                ProviderError::InvalidResponse => "Invalid worker response",
                ProviderError::Unavailable => "Worker unavailable",
                ProviderError::RateLimited => "Provider rate limited",
            },
        ),
        Error::InFlight | Error::Stopped => Fault::new(-32009, "Owner unavailable"),
    }
}

impl Projection {
    pub(super) fn validate(&self) -> Result<()> {
        let mut providers = BTreeSet::new();
        ensure!(
            self.bindings
                .iter()
                .all(|(name, b)| self.model.profiles().contains_key(name)
                    && providers.insert(b.provider)),
            "invalid profile binding"
        );
        let mut native = BTreeSet::new();
        for (session, observation) in &self.observed {
            let profile = self.profile(*session)?;
            ensure!(
                self.bindings.contains_key(&profile)
                    && crate::providers::valid_report(observation)
                    && observation
                        .native_id
                        .as_ref()
                        .is_none_or(|id| valid_id(id) && native.insert((profile, id))),
                "invalid native session reference"
            );
        }
        let (tasks, messages) = self.model.issued();
        let sessions = self.model.sessions();
        ensure!(
            sessions.len() == self.sessions.len()
                && sessions.iter().all(|s| self.sessions.contains_key(&s.id))
                && self.sessions.values().collect::<BTreeSet<_>>().len() == sessions.len(),
            "invalid session references"
        );
        ensure!(
            self.model
                .profiles()
                .values()
                .all(|delivery| *delivery == FakeProvider.capabilities().messages),
            "profile delivery mode has changed"
        );
        ensure!(
            self.tasks.len() == tasks as usize
                && self
                    .tasks
                    .iter()
                    .all(|(&id, t)| u32::from(id) <= tasks && self.sessions.contains_key(&t.owner))
                && self
                    .tasks
                    .values()
                    .map(|t| t.public)
                    .collect::<BTreeSet<_>>()
                    .len()
                    == self.tasks.len(),
            "invalid assignment references"
        );
        for session in &sessions {
            if let Some(task) = session.task {
                let t = &self.tasks[&task];
                ensure!(
                    t.owner == session.id
                        && t.execution.is_some()
                            == self.model.attempts().any(|pair| pair == (session.id, task)),
                    "inconsistent assignment owner or attempt"
                );
            }
        }
        let known = |reference| self.sessions.values().any(|&id| id == reference);
        ensure!(
            self.messages.len() == messages as usize
                && self
                    .messages
                    .iter()
                    .all(|(&id, m)| u32::from(id) <= messages && known(m.from) && known(m.to))
                && self
                    .messages
                    .values()
                    .map(|m| m.public)
                    .collect::<BTreeSet<_>>()
                    .len()
                    == self.messages.len(),
            "invalid envelope references"
        );
        for (id, from, to) in self.model.queued_routes() {
            let envelope = &self.messages[&id];
            ensure!(
                (envelope.from, envelope.to) == (self.sessions[&from], self.sessions[&to]),
                "inconsistent queued envelope route"
            );
        }
        self.workspaces.validate(self)?;
        self.editors.validate(self)?;
        self.chats.validate(self)?;
        self.memory.validate(self)?;
        self.validate_envelopes()?;
        self.validate_plans()
    }

    pub(super) fn status(&self, cursor: u64) -> Reply {
        Reply::Status {
            pid: std::process::id(),
            cursor,
            sessions: self.sessions.len(),
            profiles: self.model.profiles().len(),
        }
    }

    fn adapters(&self) -> BTreeMap<ProfileId, String> {
        self.model
            .profiles()
            .keys()
            .map(|label| {
                (
                    label.clone(),
                    self.bindings
                        .get(label)
                        .map_or("fake", |b| b.provider.name())
                        .to_owned(),
                )
            })
            .collect()
    }

    pub(super) fn profiles(&self) -> Reply {
        Reply::Profiles {
            provider: if self.bindings.is_empty() {
                "fake"
            } else {
                "mixed"
            }
            .into(),
            adapters: self.adapters(),
            profiles: self.model.profiles().keys().cloned().collect(),
        }
    }

    pub(super) fn bind(&mut self, profile: ProfileId, binding: Binding) -> Result<Reply, Fault> {
        let provider = binding.provider;
        if self
            .bindings
            .values()
            .any(|existing| existing.provider == provider)
        {
            return Err(policy::denied());
        }
        self.model
            .register(profile.clone(), superquinch_core::MessageDelivery::NextTurn)
            .map_err(domain)?;
        self.bindings.insert(profile.clone(), binding);
        Ok(Reply::Registered {
            profile,
            provider: provider.name().into(),
        })
    }

    pub(super) fn profile(&self, id: SessionId) -> Result<ProfileId, Fault> {
        self.model
            .sessions()
            .into_iter()
            .find(|s| s.id == id)
            .map(|s| s.profile)
            .ok_or_else(missing)
    }

    pub(super) fn binding(&self, name: &ProfileId) -> Option<Binding> {
        self.bindings.get(name).cloned()
    }

    pub(super) fn observation(&self, id: SessionId) -> Observation {
        self.observed.get(&id).cloned().unwrap_or_default()
    }

    pub(super) fn inspect(&self, session: SessionRef) -> Result<Reply, Fault> {
        let id = self.session(session)?;
        let task = self
            .model
            .sessions()
            .into_iter()
            .find(|s| s.id == id)
            .and_then(|s| s.task)
            .map(|t| self.tasks[&t].public);
        Ok(Reply::Inspection {
            session,
            task,
            running: false,
            listening: false,
            listener: None,
            pending_approval: false,
            observed: Box::new(self.observation(id)),
            preview: None,
        })
    }

    pub(super) fn sessions(&self) -> Reply {
        Reply::Sessions {
            sessions: self.session_rows(),
        }
    }

    fn session_rows(&self) -> Vec<Session> {
        self.model
            .sessions()
            .into_iter()
            .map(|s| Session {
                id: self.sessions[&s.id],
                profile: s.profile,
                parent: s.parent.map(|p| self.sessions[&p]),
                state: s.state,
                task: s.task.map(|t| self.tasks[&t].public),
                queued: s.queued,
            })
            .collect()
    }

    pub(super) fn monitor(&self, revision: u64, cursor: u64) -> Reply {
        use superquinch_protocol::SessionStatus;
        let profiles = self.adapters();
        let sessions = self
            .session_rows()
            .into_iter()
            .map(|session| {
                let editor = self.is_editor(session.id);
                let open = !session.state.is_terminal();
                let can_cancel = open
                    && self.unreserved(session.id).is_ok()
                    && self.session(session.id).is_ok_and(|id| {
                        !self
                            .model
                            .attempts()
                            .any(|(child, _)| self.model.covers(id, child))
                    });
                let can_arm = open && !editor && self.bindings.contains_key(&session.profile);
                SessionStatus {
                    session,
                    editor,
                    can_arm,
                    can_cancel,
                    running: false,
                    remaining_ms: None,
                    can_interrupt: false,
                    can_steer: false,
                }
            })
            .collect();
        Reply::Monitor {
            pid: std::process::id(),
            revision,
            cursor,
            profiles,
            sessions,
        }
    }

    pub(super) fn session(&self, reference: SessionRef) -> Result<SessionId, Fault> {
        self.sessions
            .iter()
            .find_map(|(&id, &value)| (value == reference).then_some(id))
            .ok_or_else(missing)
    }

    fn task(&self, reference: TaskRef) -> Result<TaskId, Fault> {
        self.tasks
            .iter()
            .find_map(|(&id, t)| (t.public == reference).then_some(id))
            .ok_or_else(missing)
    }

    pub(super) fn references(&self, task: TaskId) -> Result<(RequestKey, SessionRef, TaskRef)> {
        let assignment = &self.tasks[&task];
        Ok((
            assignment
                .execution
                .ok_or_else(|| anyhow::anyhow!("missing execution key"))?,
            self.sessions[&assignment.owner],
            assignment.public,
        ))
    }

    pub(super) fn execution(&self, reference: TaskRef) -> Result<(RequestKey, SessionRef), Fault> {
        let task = &self.tasks[&self.task(reference)?];
        let key = task
            .execution
            .ok_or_else(|| Fault::new(-32004, "Task has no execution receipt"))?;
        Ok((key, self.sessions[&task.owner]))
    }

    /// Called only on a cancellation, revocation or erasure candidate.
    /// PlanUpdated and memory removal events are emitted only on real changes.
    pub(super) fn reduces(&self, previous: &Self) -> bool {
        self.metadata.iter().any(|event| {
            matches!(
                event,
                Change::ChatWithdrawn { .. }
                    | Change::PlanUpdated { .. }
                    | Change::Memory {
                        action: superquinch_protocol::MemoryAction::Revoked
                            | superquinch_protocol::MemoryAction::Forgotten,
                        ..
                    }
            )
        }) || self.model.grants().len() < previous.model.grants().len()
            || self
                .model
                .sessions()
                .iter()
                .zip(previous.model.sessions())
                .any(|(now, before)| now.state.is_terminal() && !before.state.is_terminal())
    }

    pub(super) fn apply(&mut self, call: Call) -> Result<Action, Fault> {
        let now = now_ms();
        let reply = match call {
            post @ Call::ChatPost { .. } => self.chat_post(post, now)?,
            Call::ChatWithdraw {
                lead,
                offset,
                session,
                ..
            } => self.chat_withdraw(lead, offset, session)?,
            Call::Register {
                profile, provider, ..
            } => {
                let capabilities = FakeProvider.capabilities();
                if capabilities.provider != provider {
                    return Err(Fault::new(
                        -32007,
                        "Only the built-in fake provider is available",
                    ));
                }
                self.model
                    .register(profile.clone(), capabilities.messages)
                    .map_err(domain)?;
                Reply::Registered { profile, provider }
            }
            Call::Create {
                profile, parent, ..
            } => {
                if let Some(parent) = parent {
                    self.require_regular(parent)?;
                }
                let parent = parent.map(|p| self.session(p)).transpose()?;
                let id = self.model.create(profile, parent).map_err(domain)?;
                let session = SessionRef::generate();
                self.sessions.insert(id, session);
                Reply::Created { session }
            }
            Call::Submit { spec, .. } => self.submit_plan(*spec, now, false)?,
            Call::PreparePlan { spec, .. } => self.submit_plan(*spec, now, true)?,
            Call::ControlPlan {
                plan,
                revision,
                paused,
                guard,
                ..
            } => self.control_plan(plan, revision, paused, guard, now)?,
            Call::CancelPlan { plan, label, .. } => self.cancel_plan(plan, label.as_deref())?,
            Call::CancelAt { session, .. } | Call::Cancel { session, .. } => {
                self.unreserved(session)?;
                self.model.cancel(self.session(session)?).map_err(domain)?;
                Reply::Cancelled { session }
            }
            Call::Assign {
                session,
                instruction,
                ..
            } => {
                self.require_regular(session)?;
                self.unreserved(session)?;
                Reply::Assigned {
                    task: self.assign(session, instruction)?,
                }
            }
            Call::Grant {
                from,
                to,
                cross_profile,
                ttl_secs,
                ..
            } => self.grant(from, to, cross_profile, now / 1000, ttl_secs)?,
            Call::Revoke { from, to, .. } => self.revoke(from, to, now / 1000)?,
            Call::Broadcast {
                key,
                from,
                recipients,
                body,
                ttl_secs,
            } => {
                let messages =
                    self.broadcast(key, from, &recipients, body, now / 1000, ttl_secs)?;
                Reply::Broadcast {
                    correlation: key,
                    messages,
                }
            }
            Call::Send {
                key,
                from,
                to,
                body,
            } => {
                let messages = self.broadcast(key, from, &[to], body, now / 1000, 3600)?;
                Reply::Sent {
                    message: messages[0],
                }
            }
            Call::Execute { key, session, task } => {
                self.require_regular(session)?;
                self.unreserved(session)?;
                return self
                    .begin(key, session, task, now / 1000)
                    .map(Action::Start);
            }
            _ => return Err(Fault::invalid_params()),
        };
        Ok(Action::Complete(reply))
    }

    fn assign(
        &mut self,
        session: SessionRef,
        instruction: superquinch_core::Text,
    ) -> Result<TaskRef, Fault> {
        let owner = self.session(session)?;
        let id = self.model.assign(owner, instruction).map_err(domain)?;
        let public = TaskRef::generate();
        self.tasks.insert(
            id,
            Assignment {
                public,
                owner,
                execution: None,
            },
        );
        Ok(public)
    }

    fn begin(
        &mut self,
        key: RequestKey,
        session: SessionRef,
        task: TaskRef,
        now: u64,
    ) -> Result<Turn, Fault> {
        if self.pending().count() >= 8 {
            return Err(domain(Error::InFlight));
        }
        self.check_checkout(session)?;
        let id = self.task(task)?;
        let owner = self.session(session)?;
        // next_chat checks existing work before admitting chat turns. Manual
        // and editor turns can arrive later without going through that queue.
        if !self.chats.contains(session)
            && self.workspaces.key(session).is_none()
            && self.bindings.contains_key(&self.profile(owner)?)
            && self.session_rows().iter().any(|row| {
                row.state == superquinch_core::SessionState::Running
                    && self.bindings.contains_key(&row.profile)
                    && self.chats.contains(row.id)
            })
        {
            return Err(Fault::new(-32009, "Workspace busy with a chat turn"));
        }
        let turn = self.model.begin_at(owner, id, now).map_err(domain)?;
        self.tasks
            .get_mut(&id)
            .ok_or_else(Fault::internal)?
            .execution = Some(key);
        self.lease(&turn, task)?;
        Ok(turn)
    }

    pub(super) fn resolve(
        &mut self,
        turn: &Turn,
        result: Result<TurnResult, ProviderError>,
    ) -> Outcome {
        let task = turn.task.id;
        match self.model.resolve(turn.task.owner, task, result) {
            Ok(result) => Outcome::Result(Reply::Completed {
                task: self.tasks[&task].public,
                output: result.output,
                acknowledged_through: result
                    .acknowledged_through
                    .map(|id| self.messages[&id].public),
            }),
            Err(error) => Outcome::Error(domain(error)),
        }
    }

    pub(super) fn idle(&self) -> bool {
        self.pending().next().is_none()
            && !self.chats.has_pending()
            && self.plans_done()
            && self.model.sessions().iter().all(|s| s.task.is_none())
    }

    pub(super) fn pending(&self) -> impl Iterator<Item = Call> + '_ {
        self.model
            .attempts()
            .map(|(session, task)| {
                let assignment = &self.tasks[&task];
                self.execution_request(
                    assignment
                        .execution
                        .unwrap_or_else(|| unreachable!("validated active assignment")),
                    self.sessions[&session],
                    assignment.public,
                )
            })
            .chain(self.workspaces.pending.values().cloned())
    }

    pub(super) fn disconnect(&mut self, reference: TaskRef) -> Result<()> {
        let task = self.task(reference)?;
        let owner = self.tasks[&task].owner;
        self.model.disconnect(owner, task)?;
        Ok(())
    }

    pub(super) fn native(
        &mut self,
        session: SessionRef,
        task: TaskRef,
        native_id: String,
    ) -> Result<(), Fault> {
        let id = self.session(session)?;
        let profile = self.profile(id)?;
        if !valid_id(&native_id)
            || !self.bindings.contains_key(&profile)
            || self.observed.iter().any(|(other, h)| {
                *other != id
                    && h.native_id.as_ref() == Some(&native_id)
                    && self.profile(*other).ok().as_ref() == Some(&profile)
            })
            || self
                .observation(id)
                .native_id
                .is_some_and(|old| old != native_id)
        {
            return Err(policy::denied());
        }
        self.observed.insert(
            id,
            Observation {
                native_id: Some(native_id.clone()),
                ..Observation::default()
            },
        );
        self.metadata.push(Change::NativeBound {
            session,
            task,
            native_id,
        });
        Ok(())
    }

    pub(super) fn permission(&mut self, session: SessionRef, task: TaskRef, allowed: bool) {
        self.metadata.push(Change::PermissionResolved {
            session,
            task,
            allowed,
        });
    }

    pub(super) fn finish_provider(
        &mut self,
        turn: &Turn,
        mut observed: Observation,
        end: Result<crate::providers::End, Fault>,
    ) -> Result<Outcome> {
        use crate::providers::End;
        let owner = turn.task.owner;
        let session = self.sessions[&owner];
        let task = self.tasks[&turn.task.id].public;
        // Only the identity acknowledged by the owner can be retained.
        observed.native_id = self.observation(owner).native_id;
        self.metadata.push(Change::NativeObserved {
            session,
            task,
            usage: observed.usage,
        });
        // A provider can reuse a native child ID across sessions. Within this
        // attempt collapse repeated evidence without inventing a stop event.
        let mut last = BTreeMap::new();
        for activity in &observed.activity {
            if let Activity::Child { id, status } = activity
                && last.insert(id, status) != Some(status)
            {
                self.metadata.push(Change::NativeChild {
                    session,
                    task,
                    id: id.clone(),
                    status: status.clone(),
                });
            }
        }
        self.observed.insert(owner, observed);
        match end {
            Ok(End::Complete(output, subagents)) => {
                self.model.finish_external(turn, false)?;
                Ok(Outcome::Result(Reply::ProviderCompleted {
                    task,
                    output,
                    subagents,
                }))
            }
            Ok(End::Interrupted) => {
                self.model.finish_external(turn, true)?;
                Ok(Outcome::Error(Fault::new(
                    -32014,
                    "Provider confirmed interruption",
                )))
            }
            Err(fault) => {
                let fault = if fault.code == Fault::internal().code {
                    Fault::new(-32011, "Provider I/O task failed. Outcome unknown")
                } else {
                    fault
                };
                // No automated repetition on a lost reply, even if the provider process exited cleanly.
                if fault.code == -32011 {
                    self.model.disconnect(owner, turn.task.id)?;
                } else {
                    let error = if fault.code == -32016 {
                        ProviderError::RateLimited
                    } else {
                        ProviderError::Unavailable
                    };
                    let _ = self.model.resolve(owner, turn.task.id, Err(error));
                }
                Ok(Outcome::Error(fault))
            }
            Ok(End::Delegated(jobs)) => {
                anyhow::bail!("unstaged batch of {} assignments", jobs.len())
            }
            Ok(End::Listed(_)) => anyhow::bail!("list returned for a prompt"),
        }
    }

    pub(super) fn take_changes(&mut self) -> Result<Vec<Change>> {
        use EventKind as E;
        self.prune_chat_queue();
        self.withdraw_finished_inputs()?;
        let mut changes = std::mem::take(&mut self.metadata);
        let events = self
            .model
            .take_events()
            .into_iter()
            .map(|event| {
                Ok(match event {
                    E::ProfileRegistered { profile } => Change::ProfileRegistered { profile },
                    E::SessionCreated {
                        session,
                        profile,
                        parent,
                    } => Change::SessionCreated {
                        session: self.sessions[&session],
                        profile,
                        parent: parent.map(|p| self.sessions[&p]),
                    },
                    E::Transition { session, from, to } => Change::Transition {
                        session: self.sessions[&session],
                        from,
                        to,
                    },
                    E::TaskAssigned { session, task } => Change::TaskAssigned {
                        session: self.sessions[&session],
                        task: self.tasks[&task].public,
                    },
                    E::TaskFinished {
                        session,
                        task,
                        outcome,
                    } => Change::TaskFinished {
                        session: self.sessions[&session],
                        task: self.tasks[&task].public,
                        outcome,
                    },
                    E::MessageQueued { message, from, to } => Change::MessageQueued {
                        message: self.messages[&message].public,
                        from: self.sessions[&from],
                        to: self.sessions[&to],
                    },
                    E::MessageAcknowledged { message, task } => {
                        let m = self.mark(message, DeliveryState::Acknowledged)?;
                        Change::MessageAcknowledged {
                            message: m.public,
                            task: self.tasks[&task].public,
                            from: m.from,
                            to: m.to,
                        }
                    }
                    E::MessageUnconfirmed { message } => {
                        let m = self.mark(message, DeliveryState::Unconfirmed)?;
                        Change::MessageUnconfirmed {
                            message: m.public,
                            from: m.from,
                            to: m.to,
                        }
                    }
                    E::MessageEvicted { message, reason } => {
                        let reason = match reason {
                            superquinch_orchestrator::EvictionReason::Revoked => {
                                DeliveryState::Revoked
                            }
                            superquinch_orchestrator::EvictionReason::Expired => {
                                DeliveryState::Expired
                            }
                        };
                        let m = self.mark(message, reason)?;
                        Change::MessageEvicted {
                            message: m.public,
                            from: m.from,
                            to: m.to,
                            reason,
                        }
                    }
                    E::ProviderFailed { session, error, .. } => Change::ProviderFailed {
                        session: self.sessions[&session],
                        error,
                    },
                    E::Stopped => anyhow::bail!("ephemeral stop in durable timeline"),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        changes.extend(events);
        self.release_unacknowledged();
        Ok(changes)
    }
}
