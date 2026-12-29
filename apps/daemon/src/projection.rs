use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use superquinch_core::{MessageId, Provider, ProviderError, SessionId, TaskId, TurnResult};
use superquinch_fake::FakeProvider;
use superquinch_orchestrator::{Coordinator, Error, EventKind, Turn};
use superquinch_protocol::{
    Call, Change, Fault, MessageRef, Outcome, Reply, RequestKey, Session, SessionRef, TaskRef,
};

#[derive(Default, Clone, Serialize, Deserialize)]
enum Schema {
    #[default]
    V1,
}

/// Public references survive restarts. Internal sequential IDs never address an RPC operation.
/// Only unconsumed inputs and pending instructions need to remain in the current projection.
#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Projection {
    schema: Schema,
    model: Coordinator,
    sessions: BTreeMap<SessionId, SessionRef>,
    tasks: BTreeMap<TaskId, Assignment>,
    messages: BTreeMap<MessageId, Envelope>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Assignment {
    public: TaskRef,
    owner: SessionId,
    execution: Option<RequestKey>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    public: MessageRef,
    from: SessionRef,
    to: SessionRef,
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
            "Only a direct parent and child in one profile can communicate",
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
                            == (self.model.running() == Some((session.id, task))),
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
        Ok(())
    }

    pub(super) fn status(&self, cursor: u64) -> Reply {
        Reply::Status {
            pid: std::process::id(),
            cursor,
            sessions: self.sessions.len(),
            profiles: self.model.profiles().len(),
        }
    }

    pub(super) fn profiles(&self) -> Reply {
        Reply::Profiles {
            provider: FakeProvider.capabilities().provider.into(),
            profiles: self.model.profiles().keys().cloned().collect(),
        }
    }

    pub(super) fn sessions(&self) -> Reply {
        let sessions = self
            .model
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
            .collect();
        Reply::Sessions { sessions }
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

    pub(super) fn execution(&self, reference: TaskRef) -> Result<(RequestKey, SessionRef), Fault> {
        let task = &self.tasks[&self.task(reference)?];
        let key = task
            .execution
            .ok_or_else(|| Fault::new(-32004, "Task has no execution receipt"))?;
        Ok((key, self.sessions[&task.owner]))
    }

    pub(super) fn apply(&mut self, call: Call) -> Result<Action, Fault> {
        let reply = match call {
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
                let parent = parent.map(|p| self.session(p)).transpose()?;
                let id = self.model.create(profile, parent).map_err(domain)?;
                let session = SessionRef::generate();
                self.sessions.insert(id, session);
                Reply::Created { session }
            }
            Call::Cancel { session, .. } => {
                self.model.cancel(self.session(session)?).map_err(domain)?;
                Reply::Cancelled { session }
            }
            Call::Assign {
                session,
                instruction,
                ..
            } => {
                let owner = self.session(session)?;
                let id = self.model.assign(owner, instruction).map_err(domain)?;
                let task = TaskRef::generate();
                self.tasks.insert(
                    id,
                    Assignment {
                        public: task,
                        owner,
                        execution: None,
                    },
                );
                Reply::Assigned { task }
            }
            Call::Send { from, to, body, .. } => {
                let id = self
                    .model
                    .send(self.session(from)?, self.session(to)?, body)
                    .map_err(domain)?;
                let message = MessageRef::generate();
                self.messages.insert(
                    id,
                    Envelope {
                        public: message,
                        from,
                        to,
                    },
                );
                Reply::Sent { message }
            }
            Call::Execute { key, session, task } => {
                let task = self.task(task)?;
                let turn = self
                    .model
                    .begin(self.session(session)?, task)
                    .map_err(domain)?;
                let entry = self.tasks.get_mut(&task).ok_or_else(Fault::internal)?;
                entry.execution = Some(key);
                return Ok(Action::Start(turn));
            }
            _ => return Err(Fault::invalid_params()),
        };
        Ok(Action::Complete(reply))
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

    pub(super) fn pending(&self) -> Option<Call> {
        let (session, task) = self.model.running()?;
        let assignment = &self.tasks[&task];
        Some(Call::Execute {
            key: assignment.execution?,
            session: self.sessions[&session],
            task: assignment.public,
        })
    }

    pub(super) fn disconnect(&mut self) -> Result<()> {
        let (session, task) = self
            .model
            .running()
            .ok_or_else(|| anyhow::anyhow!("no attempt to reconcile"))?;
        self.model.disconnect(session, task)?;
        Ok(())
    }

    pub(super) fn take_changes(&mut self) -> Result<Vec<Change>> {
        use EventKind as E;
        self.model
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
                        let m = &self.messages[&message];
                        Change::MessageAcknowledged {
                            message: m.public,
                            task: self.tasks[&task].public,
                            from: m.from,
                            to: m.to,
                        }
                    }
                    E::MessageUnconfirmed { message } => {
                        let m = &self.messages[&message];
                        Change::MessageUnconfirmed {
                            message: m.public,
                            from: m.from,
                            to: m.to,
                        }
                    }
                    E::ProviderFailed { session, error, .. } => Change::ProviderFailed {
                        session: self.sessions[&session],
                        error,
                    },
                    E::Stopped => anyhow::bail!("ephemeral stop in durable timeline"),
                })
            })
            .collect()
    }
}
