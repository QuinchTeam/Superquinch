use std::collections::{BTreeMap, btree_map::Entry};
use std::num::NonZeroU32;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Deserializer, Serialize};
use superquinch_core::{
    Message, MessageDelivery, MessageId, ProfileId, ProviderError, SessionId, SessionState, Task,
    TaskId, Text, TurnResult,
};

use crate::{
    Error, EventKind, INBOX_LIMIT, MAX_DEPTH, MAX_SESSIONS, Operation, SessionView, TaskOutcome,
};

const MAX_PROFILES: usize = 16;
const MAX_TASKS: u32 = 1024;
const MAX_MESSAGES: u32 = 1024;

mod routing;
use routing::Routing;
pub use routing::{Eviction, EvictionReason, Grant, MAX_BROADCAST, MAX_GRANTS};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Session {
    profile: ProfileId,
    parent: Option<SessionId>,
    depth: u8,
    state: SessionState,
    task: Option<Task>,
    inbox: Vec<Message>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct State {
    profiles: BTreeMap<ProfileId, MessageDelivery>,
    sessions: BTreeMap<SessionId, Session>,
    tasks_issued: u32,
    messages_issued: u32,
    #[serde(default = "Routing::legacy")]
    routing: Routing,
}

/// Provider-independent session rules. Persist only structured state. The owner
/// commits drained events separately and never serializes process or adapter handles.
#[derive(Default, Clone, Serialize)]
#[serde(transparent)]
pub struct Coordinator {
    state: State,
    #[serde(skip)]
    events: Vec<EventKind>,
}

/// The exact work and messages reserved for one turn.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Turn {
    /// Task and owning session.
    pub task: Task,
    /// Bounded FIFO input offered to this attempt.
    pub inbox: Vec<Message>,
}

impl Coordinator {
    /// Bind one profile without storing credentials or a live provider.
    pub fn register(&mut self, id: ProfileId, delivery: MessageDelivery) -> Result<(), Error> {
        // Keep legacy checkpoints readable, but do not persist new secrets
        // as identifiers or re-use them for new sessions.
        if superquinch_core::sensitive(&id.to_string()) {
            return Err(Error::AccessDenied);
        }
        let full = self.state.profiles.len() >= MAX_PROFILES;
        let Entry::Vacant(slot) = self.state.profiles.entry(id) else {
            return Err(Error::DuplicateProfile);
        };
        if full {
            return Err(Error::Limit("profiles"));
        }
        let profile = slot.key().clone();
        slot.insert(delivery);
        self.record(EventKind::ProfileRegistered { profile });
        Ok(())
    }

    /// Allocate a logical session for an adapter which starts on demand.
    pub fn create(
        &mut self,
        profile: ProfileId,
        parent: Option<SessionId>,
    ) -> Result<SessionId, Error> {
        let id = self.reserve(profile, parent)?;
        self.transition(id, SessionState::Idle)?;
        Ok(id)
    }

    pub(super) fn reserve(
        &mut self,
        profile: ProfileId,
        parent: Option<SessionId>,
    ) -> Result<SessionId, Error> {
        if superquinch_core::sensitive(&profile.to_string()) {
            return Err(Error::AccessDenied);
        }
        self.state
            .profiles
            .get(&profile)
            .ok_or(Error::UnknownProfile)?;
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
            self.state.sessions.len() as u32,
            MAX_SESSIONS,
            "sessions",
        )?);
        self.state.sessions.insert(
            id,
            Session {
                profile: profile.clone(),
                parent,
                depth,
                state: SessionState::Starting,
                task: None,
                inbox: Vec::new(),
            },
        );
        self.record(EventKind::SessionCreated {
            session: id,
            profile,
            parent,
        });
        Ok(id)
    }

    /// Reserve one assignment for an idle session.
    pub fn assign(&mut self, id: SessionId, instruction: Text) -> Result<TaskId, Error> {
        let task = TaskId::from(next_id(self.state.tasks_issued, MAX_TASKS, "tasks")?);
        self.transition(id, SessionState::Assigned)?;
        self.state.tasks_issued += 1;
        self.session_mut(id)?.task = Some(Task {
            id: task,
            owner: id,
            instruction,
        });
        self.record(EventKind::TaskAssigned { session: id, task });
        Ok(task)
    }

    /// Reserve work using wall time. Durable owners should inject their clock with
    /// [`Self::begin_at`] and persist the reservation before invoking the provider.
    pub fn begin(&mut self, id: SessionId, task: TaskId) -> Result<Turn, Error> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| Error::AccessDenied)?;
        self.begin_at(id, task, now.as_secs())
    }

    /// Reap expired deliveries and lease the exact FIFO prefix to this task.
    /// Ancestors and descendants cannot run together because failure cascades.
    pub fn begin_at(&mut self, id: SessionId, task: TaskId, now_secs: u64) -> Result<Turn, Error> {
        if self.attempts().count() >= 8
            || self
                .attempts()
                .any(|(other, _)| self.covers(id, other) || self.covers(other, id))
        {
            return Err(Error::InFlight);
        }
        let assignment = self
            .session_mut(id)?
            .task
            .as_ref()
            .filter(|t| t.id == task)
            .ok_or(Error::NotAssigned(id))?
            .clone();
        self.expire(now_secs);
        let turn = Turn {
            task: assignment,
            inbox: self.session_mut(id)?.inbox.clone(),
        };
        self.transition(id, SessionState::Running)?;
        self.state.routing.reserve(&turn);
        Ok(turn)
    }

    /// Resolve the reserved task once. Only a receipt for this turn can drain the inbox.
    pub fn resolve(
        &mut self,
        id: SessionId,
        task: TaskId,
        result: Result<TurnResult, ProviderError>,
    ) -> Result<TurnResult, Error> {
        self.resolve_with(id, task, result, &mut |_| Ok(()))
    }

    pub(super) fn resolve_with(
        &mut self,
        id: SessionId,
        task: TaskId,
        result: Result<TurnResult, ProviderError>,
        close: &mut impl FnMut(SessionId) -> Result<(), ProviderError>,
    ) -> Result<TurnResult, Error> {
        if !self.attempts().any(|active| active == (id, task)) {
            return Err(Error::NotAssigned(id));
        }
        let offered = self.state.routing.offered(id, task)?;
        let result = result.and_then(|turn| {
            let accepted = match turn.acknowledged_through {
                None => 0,
                Some(receipt) => {
                    offered
                        .iter()
                        .position(|m| *m == receipt)
                        .ok_or(ProviderError::InvalidResponse)?
                        + 1
                }
            };
            Ok((turn, accepted))
        });
        self.session_mut(id)?.task = None;
        match result {
            Ok((turn, accepted)) => {
                let receipts = self.drain_prefix(id, accepted)?;
                for message in receipts {
                    self.record(EventKind::MessageAcknowledged { message, task });
                }
                self.release_lease(id);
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
                let _ = self.finish_tree(id, SessionState::Failed, close);
                Err(cause)
            }
        }
    }

    /// Cancel a session and its descendants between turns.
    pub fn cancel(&mut self, id: SessionId) -> Result<(), Error> {
        self.cancel_with(id, &mut |_| Ok(()))
    }

    pub(super) fn cancel_with(
        &mut self,
        id: SessionId,
        close: &mut impl FnMut(SessionId) -> Result<(), ProviderError>,
    ) -> Result<(), Error> {
        if self.attempts().any(|(other, _)| self.covers(id, other)) {
            return Err(Error::InFlight);
        }
        let observed = self.session_mut(id)?.state;
        if observed.is_terminal() && observed != SessionState::Cancelled {
            return Err(Error::Closed(id));
        }
        self.finish_tree(id, SessionState::Cancelled, close)
    }

    /// Mark an unresolved effect as uncertain. No implicit retry, no fabricated receipt.
    pub fn disconnect(&mut self, id: SessionId, task: TaskId) -> Result<(), Error> {
        if !self.attempts().any(|active| active == (id, task)) {
            return Err(Error::NotAssigned(id));
        }
        self.session_mut(id)?.task = None;
        self.record(EventKind::TaskFinished {
            session: id,
            task,
            outcome: TaskOutcome::Disconnected,
        });
        self.finish_tree(id, SessionState::Disconnected, &mut |_| Ok(()))
    }

    fn finish_tree(
        &mut self,
        id: SessionId,
        final_state: SessionState,
        close: &mut impl FnMut(SessionId) -> Result<(), ProviderError>,
    ) -> Result<(), Error> {
        if self.session_mut(id)?.state.is_terminal() {
            return Ok(());
        }
        let children: Vec<_> = self
            .state
            .sessions
            .iter()
            .filter_map(|(&key, session)| (session.parent == Some(id)).then_some(key))
            .collect();
        let mut result = Ok(());
        for child in children {
            // Always attempt the rest of the subtree, even after an earlier failure.
            result = result.and(self.finish_tree(child, SessionState::Cancelled, close));
        }
        result.and(self.close(id, final_state, close))
    }

    pub(super) fn close(
        &mut self,
        id: SessionId,
        final_state: SessionState,
        close: &mut impl FnMut(SessionId) -> Result<(), ProviderError>,
    ) -> Result<(), Error> {
        let pending = self.session_mut(id)?.task.take();
        let count = self.session_mut(id)?.inbox.len();
        let inbox = self.drain_prefix(id, count)?;
        if let Some(task) = pending {
            self.record(EventKind::TaskFinished {
                session: id,
                task: task.id,
                outcome: TaskOutcome::Cancelled,
            });
        }
        for message in inbox {
            self.record(EventKind::MessageUnconfirmed { message });
        }
        self.close_routes(id);
        match close(id) {
            Ok(()) => self.transition(id, final_state),
            Err(error) => {
                self.transition(id, SessionState::Failed)?;
                Err(self.failure(id, Operation::Close, error))
            }
        }
    }

    /// Ordered, sanitized observations. No message or instruction text.
    pub fn sessions(&self) -> Vec<SessionView> {
        self.state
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
            .collect()
    }

    /// Registered profiles and negotiated messaging support.
    pub fn profiles(&self) -> &BTreeMap<ProfileId, MessageDelivery> {
        &self.state.profiles
    }

    /// Number of task and message references issued, including closed work.
    pub fn issued(&self) -> (u32, u32) {
        (self.state.tasks_issued, self.state.messages_issued)
    }

    /// Metadata for reconciling durable references with pending envelopes, without their bodies.
    pub fn queued_routes(&self) -> impl Iterator<Item = (MessageId, SessionId, SessionId)> {
        self.state
            .sessions
            .values()
            .flat_map(|session| session.inbox.iter().map(|m| (m.id, m.from, m.to)))
    }

    /// All reservations. Durable state never establishes process liveness.
    pub fn attempts(&self) -> impl Iterator<Item = (SessionId, TaskId)> + '_ {
        self.state.sessions.iter().filter_map(|(&id, s)| {
            (s.state == SessionState::Running).then_some((id, s.task.as_ref()?.id))
        })
    }

    /// Membership in an ownership subtree, including the root.
    pub fn covers(&self, root: SessionId, mut id: SessionId) -> bool {
        while let Some(node) = self.state.sessions.get(&id) {
            if id == root {
                return true;
            }
            let Some(parent) = node.parent else { break };
            id = parent;
        }
        false
    }

    /// Finish an external turn for which there is no per-envelope receipt.
    /// Never redeliver offered input implicitly after an uncertain effect.
    pub fn finish_external(&mut self, turn: &Turn, interrupted: bool) -> Result<(), Error> {
        self.settle_external(
            turn,
            if interrupted {
                TaskOutcome::Cancelled
            } else {
                TaskOutcome::Completed
            },
        )
    }

    /// A confirmed tool error finishes its task but leaves the session usable.
    pub fn fail_external(&mut self, turn: &Turn) -> Result<(), Error> {
        self.settle_external(turn, TaskOutcome::Failed)
    }

    fn settle_external(&mut self, turn: &Turn, outcome: TaskOutcome) -> Result<(), Error> {
        let id = turn.task.owner;
        let task = turn.task.id;
        if !self.attempts().any(|active| active == (id, task)) {
            return Err(Error::NotAssigned(id));
        }
        let offered = self.state.routing.offered(id, task)?;
        let session = &self.state.sessions[&id];
        if !offered.iter().copied().eq(turn.inbox.iter().map(|m| m.id))
            || session
                .task
                .as_ref()
                .is_none_or(|t| t.instruction != turn.task.instruction)
            || session
                .inbox
                .iter()
                .zip(&turn.inbox)
                .any(|(a, b)| a.from != b.from || a.to != b.to || a.body != b.body)
        {
            return Err(Error::NotAssigned(id));
        }
        self.session_mut(id)?.task = None;
        for message in self.drain_prefix(id, turn.inbox.len())? {
            self.record(EventKind::MessageUnconfirmed { message });
        }
        self.release_lease(id);
        self.record(EventKind::TaskFinished {
            session: id,
            task,
            outcome,
        });
        self.transition(id, SessionState::Idle)
    }

    /// Remove uncommitted changes in occurrence order.
    pub fn take_events(&mut self) -> Vec<EventKind> {
        std::mem::take(&mut self.events)
    }

    pub(super) fn events(&self) -> &[EventKind] {
        &self.events
    }

    fn active(&self, id: SessionId) -> Result<&Session, Error> {
        let session = self
            .state
            .sessions
            .get(&id)
            .ok_or(Error::UnknownSession(id))?;
        if session.state.is_terminal() {
            return Err(Error::Closed(id));
        }
        if session.state == SessionState::Running {
            return Err(Error::InFlight);
        }
        Ok(session)
    }

    fn session_mut(&mut self, id: SessionId) -> Result<&mut Session, Error> {
        self.state
            .sessions
            .get_mut(&id)
            .ok_or(Error::UnknownSession(id))
    }

    pub(super) fn transition(&mut self, session: SessionId, to: SessionState) -> Result<(), Error> {
        let state = &mut self.session_mut(session)?.state;
        let from = *state;
        state.transition(to)?;
        self.record(EventKind::Transition { session, from, to });
        Ok(())
    }

    pub(super) fn failure(
        &mut self,
        session: SessionId,
        operation: Operation,
        error: ProviderError,
    ) -> Error {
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

    pub(super) fn record(&mut self, kind: EventKind) {
        self.events.push(kind);
    }
}

impl<'de> Deserialize<'de> for Coordinator {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut state = State::deserialize(deserializer)?;
        state.restore_leases();
        if !state.valid() {
            return Err(serde::de::Error::custom("inconsistent session checkpoint"));
        }
        Ok(Self {
            state,
            events: vec![],
        })
    }
}

impl State {
    // Never let a decoded checkpoint bypass ownership, bounds or lifecycle rules.
    fn valid(&self) -> bool {
        use std::collections::BTreeSet;
        if self.sessions.len() > MAX_SESSIONS as usize
            || self.profiles.len() > MAX_PROFILES
            || self.tasks_issued > MAX_TASKS
            || self.messages_issued > MAX_MESSAGES
        {
            return false;
        }
        let mut tasks = BTreeSet::new();
        let mut messages = BTreeSet::new();
        let mut running = 0;
        for (index, (&id, s)) in self.sessions.iter().enumerate() {
            if u32::from(id) != index as u32 + 1
                || s.depth > MAX_DEPTH
                || s.state == SessionState::Starting
                || !self.profiles.contains_key(&s.profile)
                || s.inbox.len() > INBOX_LIMIT
                || (!s.inbox.is_empty()
                    && (s.state.is_terminal()
                        || self.profiles.get(&s.profile) != Some(&MessageDelivery::NextTurn)))
                || matches!(s.state, SessionState::Assigned | SessionState::Running)
                    != s.task.is_some()
            {
                return false;
            }
            if s.state == SessionState::Running {
                running += 1;
                let mut ancestor = s.parent;
                while let Some(key) = ancestor {
                    let Some(node) = self.sessions.get(&key) else {
                        return false;
                    };
                    if key >= id || node.state == SessionState::Running {
                        return false;
                    }
                    // Earlier nodes have already passed the strict parent-order check.
                    ancestor = node.parent;
                }
            }
            if let Some(parent) = s.parent {
                let Some(p) = self.sessions.get(&parent) else {
                    return false;
                };
                if parent >= id
                    || p.profile != s.profile
                    || p.depth.checked_add(1) != Some(s.depth)
                    || (p.state.is_terminal() && !s.state.is_terminal())
                {
                    return false;
                }
            } else if s.depth != 0 {
                return false;
            }
            if let Some(t) = &s.task
                && (t.owner != id || u32::from(t.id) > self.tasks_issued || !tasks.insert(t.id))
            {
                return false;
            }
            let mut previous = None;
            for m in &s.inbox {
                if m.to != id
                    || !self.valid_route(m)
                    || u32::from(m.id) > self.messages_issued
                    || !messages.insert(m.id)
                    || previous.is_some_and(|last| m.id <= last)
                {
                    return false;
                }
                previous = Some(m.id);
            }
        }
        running <= 8 && self.valid_routing(&messages, running)
    }
}

fn next_id(issued: u32, limit: u32, resource: &'static str) -> Result<NonZeroU32, Error> {
    issued
        .checked_add(1)
        .filter(|n| *n <= limit)
        .and_then(NonZeroU32::new)
        .ok_or(Error::Limit(resource))
}
