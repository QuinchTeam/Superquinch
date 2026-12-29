use std::collections::{BTreeMap, btree_map::Entry};
use std::num::NonZeroU32;

use superquinch_core::{
    Capabilities, Message, MessageDelivery, MessageId, ProfileId, Provider, ProviderError,
    ProviderSession, SessionId, SessionState, Task, TaskId, Text, TurnResult,
};

use crate::{
    Error, Event, EventKind, INBOX_LIMIT, MAX_DEPTH, MAX_SESSIONS, Operation, SessionView,
    ShutdownError, Snapshot, TaskOutcome,
};

const MAX_PROFILES: usize = 16;
const MAX_TASKS: u32 = 1024;
const MAX_MESSAGES: u32 = 1024;

struct Profile {
    provider: Box<dyn Provider>,
    capabilities: Capabilities,
}

struct Session {
    profile: ProfileId,
    parent: Option<SessionId>,
    depth: u8,
    state: SessionState,
    handle: Option<Box<dyn ProviderSession>>,
    task: Option<Task>,
    inbox: Vec<Message>,
}

#[derive(Default)]
pub(super) struct Engine {
    profiles: BTreeMap<ProfileId, Profile>,
    sessions: BTreeMap<SessionId, Session>,
    tasks_issued: u32,
    messages_issued: u32,
    events: Vec<Event>,
}

impl Engine {
    pub(super) fn register(
        &mut self,
        id: ProfileId,
        provider: Box<dyn Provider>,
    ) -> Result<Capabilities, Error> {
        let full = self.profiles.len() >= MAX_PROFILES;
        let Entry::Vacant(slot) = self.profiles.entry(id) else {
            return Err(Error::DuplicateProfile);
        };
        if full {
            return Err(Error::Limit("profiles"));
        }
        let capabilities = provider.capabilities();
        slot.insert(Profile {
            provider,
            capabilities,
        });
        Ok(capabilities)
    }

    pub(super) fn create(
        &mut self,
        profile: ProfileId,
        parent: Option<SessionId>,
    ) -> Result<SessionId, Error> {
        let provider = self.profiles.get(&profile).ok_or(Error::UnknownProfile)?;
        let depth = if let Some(id) = parent {
            let supervisor = self.active(id)?;
            if supervisor.profile != profile {
                return Err(Error::AccessDenied);
            }
            if supervisor.depth >= MAX_DEPTH {
                return Err(Error::Limit("delegation depth"));
            }
            supervisor.depth + 1
        } else {
            0
        };
        let id = SessionId::from(next_id(
            self.sessions.len() as u32,
            MAX_SESSIONS,
            "sessions",
        )?);
        let opened = provider.provider.open(id);
        self.sessions.insert(
            id,
            Session {
                profile: profile.clone(),
                parent,
                depth,
                state: SessionState::Starting,
                handle: None,
                task: None,
                inbox: Vec::new(),
            },
        );
        self.record(EventKind::SessionCreated {
            session: id,
            profile,
            parent,
        });
        match opened {
            Ok(handle) => {
                self.session_mut(id)?.handle = Some(handle);
                self.transition(id, SessionState::Idle)?;
                Ok(id)
            }
            Err(error) => {
                self.transition(id, SessionState::Failed)?;
                Err(self.failure(id, Operation::Open, error))
            }
        }
    }

    pub(super) fn assign(&mut self, id: SessionId, instruction: Text) -> Result<TaskId, Error> {
        let task = TaskId::from(next_id(self.tasks_issued, MAX_TASKS, "tasks")?);
        self.transition(id, SessionState::Assigned)?;
        self.tasks_issued += 1;
        self.session_mut(id)?.task = Some(Task {
            id: task,
            owner: id,
            instruction,
        });
        self.record(EventKind::TaskAssigned { session: id, task });
        Ok(task)
    }

    pub(super) fn send(
        &mut self,
        from: SessionId,
        to: SessionId,
        body: Text,
    ) -> Result<MessageId, Error> {
        let sender = self.active(from)?;
        let recipient = self.active(to)?;
        if sender.profile != recipient.profile
            || (sender.parent != Some(to) && recipient.parent != Some(from))
        {
            return Err(Error::AccessDenied);
        }
        let profile = self
            .profiles
            .get(&recipient.profile)
            .ok_or(Error::UnknownProfile)?;
        if profile.capabilities.messages != MessageDelivery::NextTurn {
            return Err(Error::UnsupportedMessages);
        }
        if recipient.inbox.len() >= INBOX_LIMIT {
            return Err(Error::InboxFull);
        }
        let id = MessageId::from(next_id(self.messages_issued, MAX_MESSAGES, "messages")?);
        self.session_mut(to)?
            .inbox
            .push(Message { id, from, to, body });
        self.messages_issued += 1;
        self.record(EventKind::MessageQueued {
            message: id,
            from,
            to,
        });
        Ok(id)
    }

    pub(super) fn execute(&mut self, id: SessionId, task: TaskId) -> Result<TurnResult, Error> {
        if self.session_mut(id)?.task.as_ref().map(|t| t.id) != Some(task) {
            return Err(Error::NotAssigned(id));
        }
        self.transition(id, SessionState::Running)?;
        let session = self.session_mut(id)?;
        let assignment = session.task.take().ok_or(Error::NotAssigned(id))?;
        let handle = session.handle.as_mut().ok_or(Error::Closed(id))?;
        let result = handle.turn(&assignment, &session.inbox).and_then(|turn| {
            let accepted = match turn.acknowledged_through {
                None => 0,
                Some(receipt) => {
                    session
                        .inbox
                        .iter()
                        .position(|m| m.id == receipt)
                        .ok_or(ProviderError::InvalidResponse)?
                        + 1
                }
            };
            Ok((turn, accepted))
        });
        match result {
            Ok((turn, accepted)) => {
                let receipts: Vec<_> = session.inbox.drain(..accepted).map(|m| m.id).collect();
                for message in receipts {
                    self.record(EventKind::MessageAcknowledged { message, task });
                }
                self.record(EventKind::TaskFinished {
                    session: id,
                    task,
                    outcome: TaskOutcome::Completed,
                });
                self.transition(id, SessionState::Idle)?;
                Ok(turn)
            }
            Err(error) => {
                self.record(EventKind::TaskFinished {
                    session: id,
                    task,
                    outcome: TaskOutcome::Failed,
                });
                let cause = self.failure(id, Operation::Turn, error);
                // Preserve the primary error. Every secondary close failure is independently recorded.
                let _ = self.finish_tree(id, SessionState::Failed);
                Err(cause)
            }
        }
    }

    pub(super) fn cancel(&mut self, id: SessionId) -> Result<(), Error> {
        self.finish_tree(id, SessionState::Cancelled)
    }

    fn finish_tree(&mut self, id: SessionId, final_state: SessionState) -> Result<(), Error> {
        if self.session_mut(id)?.state.is_terminal() {
            return Ok(());
        }
        let children: Vec<_> = self
            .sessions
            .iter()
            .filter_map(|(&key, session)| (session.parent == Some(id)).then_some(key))
            .collect();
        let mut result = Ok(());
        for child in children {
            // Always attempt the rest of the subtree, even after an earlier failure.
            result = result.and(self.finish_tree(child, SessionState::Cancelled));
        }
        result.and(self.close(id, final_state))
    }

    fn close(&mut self, id: SessionId, final_state: SessionState) -> Result<(), Error> {
        let session = self.session_mut(id)?;
        let pending = session.task.take();
        let inbox = std::mem::take(&mut session.inbox);
        let handle = session.handle.take().ok_or(Error::Closed(id))?;
        if let Some(task) = pending {
            self.record(EventKind::TaskFinished {
                session: id,
                task: task.id,
                outcome: TaskOutcome::Cancelled,
            });
        }
        for message in inbox {
            self.record(EventKind::MessageUnconfirmed {
                message: message.id,
            });
        }
        match handle.close() {
            Ok(()) => self.transition(id, final_state),
            Err(error) => {
                self.transition(id, SessionState::Failed)?;
                Err(self.failure(id, Operation::Close, error))
            }
        }
    }

    pub(super) fn shutdown(mut self) -> Result<Snapshot, ShutdownError> {
        // Parents are always created first, so reverse allocation order closes children first.
        let open: Vec<_> = self
            .sessions
            .iter()
            .rev()
            .filter(|(_, session)| !session.state.is_terminal())
            .map(|(&id, session)| (id, session.task.is_some()))
            .collect();
        let mut result = Ok(());
        for (id, pending) in open {
            let state = if pending {
                SessionState::Cancelled
            } else {
                SessionState::Completed
            };
            result = result.and(self.close(id, state));
        }
        self.record(EventKind::Stopped);
        let snapshot = self.snapshot();
        match result {
            Ok(()) => Ok(snapshot),
            Err(cause) => Err(ShutdownError::Cleanup {
                cause,
                snapshot: Box::new(snapshot),
            }),
        }
    }

    pub(super) fn snapshot(&self) -> Snapshot {
        Snapshot {
            profiles: self
                .profiles
                .iter()
                .map(|(id, p)| (id.clone(), p.capabilities))
                .collect(),
            sessions: self
                .sessions
                .iter()
                .map(|(&id, session)| SessionView {
                    id,
                    profile: session.profile.clone(),
                    parent: session.parent,
                    state: session.state,
                    task: session.task.as_ref().map(|t| t.id),
                    queued: session.inbox.len(),
                })
                .collect(),
            events: self.events.clone(),
        }
    }

    fn active(&self, id: SessionId) -> Result<&Session, Error> {
        let session = self.sessions.get(&id).ok_or(Error::UnknownSession(id))?;
        if session.state.is_terminal() {
            return Err(Error::Closed(id));
        }
        Ok(session)
    }

    fn session_mut(&mut self, id: SessionId) -> Result<&mut Session, Error> {
        self.sessions.get_mut(&id).ok_or(Error::UnknownSession(id))
    }

    fn transition(&mut self, session: SessionId, to: SessionState) -> Result<(), Error> {
        let state = &mut self.session_mut(session)?.state;
        let from = *state;
        state.transition(to)?;
        self.record(EventKind::Transition { session, from, to });
        Ok(())
    }

    fn failure(&mut self, session: SessionId, operation: Operation, error: ProviderError) -> Error {
        self.record(EventKind::ProviderFailed {
            session,
            operation,
            error,
        });
        Error::Provider {
            session,
            source: error,
        }
    }

    fn record(&mut self, kind: EventKind) {
        self.events.push(Event {
            sequence: self.events.len() + 1,
            kind,
        });
    }
}

fn next_id(issued: u32, limit: u32, resource: &'static str) -> Result<NonZeroU32, Error> {
    issued
        .checked_add(1)
        .filter(|n| *n <= limit)
        .and_then(NonZeroU32::new)
        .ok_or(Error::Limit(resource))
}
