use std::collections::BTreeMap;

use superquinch_core::{
    Capabilities, ProfileId, Provider, ProviderError, ProviderSession, SessionId, SessionState,
    TaskId, TurnResult,
};

use crate::{Coordinator, Error, Event, EventKind, Operation, ShutdownError, Snapshot};

// Only this ephemeral owner ever holds in-process adapter handles. The daemon uses
// the same Coordinator with a durable reservation before starting its worker.
#[derive(Default)]
pub(super) struct Engine {
    pub(super) coordinator: Coordinator,
    profiles: BTreeMap<ProfileId, (Capabilities, Box<dyn Provider>)>,
    handles: Handles,
}

type Handles = BTreeMap<SessionId, Box<dyn ProviderSession>>;

fn close(handles: &mut Handles) -> impl FnMut(SessionId) -> Result<(), ProviderError> + '_ {
    |id| {
        handles
            .remove(&id)
            .ok_or(ProviderError::Unavailable)?
            .close()
    }
}

impl Engine {
    pub(super) fn register(
        &mut self,
        id: ProfileId,
        provider: Box<dyn Provider>,
    ) -> Result<Capabilities, Error> {
        let capabilities = provider.capabilities();
        self.coordinator
            .register(id.clone(), capabilities.messages)?;
        self.profiles.insert(id, (capabilities, provider));
        Ok(capabilities)
    }

    pub(super) fn create(
        &mut self,
        profile: ProfileId,
        parent: Option<SessionId>,
    ) -> Result<SessionId, Error> {
        let (_, provider) = self.profiles.get(&profile).ok_or(Error::UnknownProfile)?;
        let id = self.coordinator.reserve(profile, parent)?;
        match provider.open(id) {
            Ok(handle) => {
                self.handles.insert(id, handle);
                self.coordinator.transition(id, SessionState::Idle)?;
                Ok(id)
            }
            Err(error) => {
                self.coordinator.transition(id, SessionState::Failed)?;
                Err(self.coordinator.failure(id, Operation::Open, error))
            }
        }
    }

    pub(super) fn execute(&mut self, id: SessionId, task: TaskId) -> Result<TurnResult, Error> {
        let work = self.coordinator.begin(id, task)?;
        let result = self
            .handles
            .get_mut(&id)
            .ok_or(ProviderError::Unavailable)
            .and_then(|handle| handle.turn(&work.task, &work.inbox));
        self.coordinator
            .resolve_with(id, task, result, &mut close(&mut self.handles))
    }

    pub(super) fn cancel(&mut self, id: SessionId) -> Result<(), Error> {
        self.coordinator
            .cancel_with(id, &mut close(&mut self.handles))
    }

    pub(super) fn shutdown(mut self) -> Result<Snapshot, ShutdownError> {
        // Parents are always created first, so reverse allocation order closes children first.
        let mut result = Ok(());
        for session in self
            .coordinator
            .sessions()
            .into_iter()
            .rev()
            .filter(|s| !s.state.is_terminal())
        {
            let state = if session.task.is_some() {
                SessionState::Cancelled
            } else {
                SessionState::Completed
            };
            result = result.and(self.coordinator.close(
                session.id,
                state,
                &mut close(&mut self.handles),
            ));
        }
        self.coordinator.record(EventKind::Stopped);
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
                .map(|(id, (caps, _))| (id.clone(), *caps))
                .collect(),
            sessions: self.coordinator.sessions(),
            events: self
                .coordinator
                .events()
                .iter()
                .cloned()
                .enumerate()
                .map(|(index, kind)| Event {
                    sequence: index + 1,
                    kind,
                })
                .collect(),
        }
    }
}
