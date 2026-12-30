//! Directed routing policy and task-scoped offers. The owner authenticates
//! callers, injects Unix seconds and commits coordinator events atomically.
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use superquinch_core::{
    Message, MessageDelivery, MessageId, SessionId, SessionState, TaskId, Text,
};

use super::{
    Coordinator, Error, EventKind, INBOX_LIMIT, MAX_MESSAGES, State, TaskOutcome, Turn, next_id,
};

/// Maximum distinct recipients in one all-or-nothing send.
pub const MAX_BROADCAST: usize = 16;
/// Maximum concurrent directed peer permissions per coordinator.
pub const MAX_GRANTS: usize = 128;

/// A one-way permission between two specific sessions, independent of ancestry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Grant {
    /// Only this session may send.
    pub from: SessionId,
    /// Only this session may receive.
    pub to: SessionId,
    /// The owner explicitly approved a profile boundary crossing.
    pub cross_profile: bool,
    /// Exclusive deadline in Unix seconds.
    pub expires_at: u64,
}

/// Why delivery became ineligible.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvictionReason {
    /// The message or its route passed its deadline.
    Expired,
    /// The route was withdrawn by the owner or an endpoint closed.
    Revoked,
}

/// A queued copy removed without a provider receipt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Eviction {
    /// The original copy, also used for retry correlation.
    pub message: MessageId,
    /// The first invalidation observed for this copy.
    pub reason: EvictionReason,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Window {
    expires_at: u64,
    // A live provider may already have seen the input. Keep the prefix until
    // the attempt ends. A new grant must never resurrect a withdrawn copy.
    invalidated: Option<EvictionReason>,
}

impl Window {
    fn new(expires_at: u64) -> Self {
        Self {
            expires_at,
            invalidated: None,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Lease {
    task: TaskId,
    offered: Vec<MessageId>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Routing {
    grants: Vec<Grant>,
    windows: BTreeMap<MessageId, Window>,
    leases: BTreeMap<SessionId, Lease>,
    #[serde(skip)]
    legacy: bool,
}

impl Routing {
    pub(super) fn legacy() -> Self {
        Self {
            legacy: true,
            ..Self::default()
        }
    }

    pub(super) fn reserve(&mut self, turn: &Turn) {
        self.leases.insert(
            turn.task.owner,
            Lease {
                task: turn.task.id,
                offered: turn.inbox.iter().map(|m| m.id).collect(),
            },
        );
    }

    pub(super) fn offered(&self, id: SessionId, task: TaskId) -> Result<&[MessageId], Error> {
        self.leases
            .get(&id)
            .filter(|lease| lease.task == task)
            .map(|lease| lease.offered.as_slice())
            .ok_or(Error::NotAssigned(id))
    }

    fn leased(&self, message: &Message) -> bool {
        self.leases
            .get(&message.to)
            .is_some_and(|lease| lease.offered.contains(&message.id))
    }

    fn grant(&self, from: SessionId, to: SessionId) -> Option<&Grant> {
        self.grants.iter().find(|g| (g.from, g.to) == (from, to))
    }

    fn invalid(&self, m: &Message, now: u64) -> Option<EvictionReason> {
        let window = self.windows.get(&m.id)?;
        window.invalidated.or_else(|| {
            ((window.expires_at != u64::MAX && now >= window.expires_at)
                || self
                    .grant(m.from, m.to)
                    .is_some_and(|g| now >= g.expires_at))
            .then_some(EvictionReason::Expired)
        })
    }
}

impl Coordinator {
    /// Earliest grant or copy deadline, including active offers. A withdrawn
    /// offer awaits a provider outcome and cannot cause another timer wakeup.
    pub fn next_expiry(&self) -> Option<u64> {
        let routing = &self.state.routing;
        routing
            .grants
            .iter()
            .map(|g| g.expires_at)
            .chain(
                routing
                    .windows
                    .values()
                    .filter(|w| w.invalidated.is_none())
                    .map(|w| w.expires_at),
            )
            .filter(|&deadline| deadline != u64::MAX)
            .min()
    }

    /// The single task to which this message was offered, if still unresolved.
    pub fn lease(&self, message: MessageId) -> Option<TaskId> {
        self.state
            .routing
            .leases
            .values()
            .find(|lease| lease.offered.contains(&message))
            .map(|lease| lease.task)
    }

    /// Original deadline for a live timed copy, including a leased one.
    /// Untimed family input and messages no longer in an inbox return `None`.
    pub fn queued_expiry(&self, id: MessageId) -> Option<u64> {
        self.state
            .routing
            .windows
            .get(&id)
            .map(|w| w.expires_at)
            .filter(|&expires_at| expires_at != u64::MAX)
    }

    /// Withdraw one unleased copy without changing its route or sibling copies.
    /// The owner uses this to retire a cancelled plan's forwarded inputs.
    pub fn withdraw(&mut self, id: MessageId) -> Result<(), Error> {
        if self.lease(id).is_some() {
            return Err(Error::InFlight);
        }
        for session in self.state.sessions.values_mut() {
            if let Some(index) = session.inbox.iter().position(|m| m.id == id) {
                session.inbox.remove(index);
                self.state.routing.windows.remove(&id);
                self.record(EventKind::MessageEvicted {
                    message: id,
                    reason: EvictionReason::Revoked,
                });
                return Ok(());
            }
        }
        Err(Error::AccessDenied)
    }

    /// Return the stored permissions. Tick [`Self::expire`] before taking an
    /// up-to-date snapshot. Every authorization independently checks its deadline.
    pub fn grants(&self) -> &[Grant] {
        &self.state.routing.grants
    }

    /// Authorize one directed peer route or renew its absolute expiry.
    /// Built-in direct family routes cannot be shadowed by explicit permissions.
    pub fn grant(
        &mut self,
        from: SessionId,
        to: SessionId,
        cross_profile: bool,
        now_secs: u64,
        expires_at: u64,
    ) -> Result<Vec<Eviction>, Error> {
        self.state.endpoints(from, to)?;
        if expires_at <= now_secs
            || self.state.direct(from, to)
            || cross_profile
                != (self.state.sessions[&from].profile != self.state.sessions[&to].profile)
        {
            return Err(Error::AccessDenied);
        }
        if self
            .grants()
            .iter()
            .filter(|g| g.expires_at > now_secs && (g.from, g.to) != (from, to))
            .count()
            >= MAX_GRANTS
        {
            return Err(Error::Limit("peer grants"));
        }
        let evicted = self.expire(now_secs);
        let grants = &mut self.state.routing.grants;
        grants.retain(|g| (g.from, g.to) != (from, to));
        grants.push(Grant {
            from,
            to,
            cross_profile,
            expires_at,
        });
        Ok(evicted)
    }

    /// Withdraw one peer permission. Copies already leased cannot be recalled.
    /// Revocation is idempotent while both endpoints remain live.
    pub fn revoke(
        &mut self,
        from: SessionId,
        to: SessionId,
        now_secs: u64,
    ) -> Result<Vec<Eviction>, Error> {
        self.state.endpoints(from, to)?;
        if self.state.direct(from, to) {
            return Err(Error::AccessDenied);
        }
        Ok(self.sweep(now_secs, |a, b| (a, b) == (from, to)))
    }

    /// Check routing authority and receiver capability independently of capacity.
    pub fn authorize(&self, from: SessionId, to: SessionId, now_secs: u64) -> Result<(), Error> {
        self.state.endpoints(from, to)?;
        if self.state.direct(from, to)
            || self
                .state
                .routing
                .grant(from, to)
                .is_some_and(|g| now_secs < g.expires_at)
        {
            Ok(())
        } else {
            Err(Error::AccessDenied)
        }
    }

    /// Queue untimed input over a direct parent-child link in the local runtime.
    /// Durable owners should use [`Self::broadcast`] even for a single recipient.
    pub fn send(&mut self, from: SessionId, to: SessionId, body: Text) -> Result<MessageId, Error> {
        self.state.endpoints(from, to)?;
        if !self.state.direct(from, to) {
            return Err(Error::AccessDenied);
        }
        if self.state.sessions[&to].inbox.len() >= INBOX_LIMIT {
            return Err(Error::InboxFull);
        }
        self.enqueue(from, to, body, u64::MAX)
    }

    /// Queue one copy per distinct recipient, atomically and in request order.
    /// Validate all routes and capacity before reaping, issuing IDs or recording events.
    pub fn broadcast(
        &mut self,
        from: SessionId,
        recipients: &[SessionId],
        body: Text,
        now_secs: u64,
        expires_at: u64,
    ) -> Result<Vec<MessageId>, Error> {
        if recipients.is_empty() || recipients.len() > MAX_BROADCAST {
            return Err(Error::Limit("broadcast recipients"));
        }
        if expires_at <= now_secs {
            return Err(Error::AccessDenied);
        }
        let mut seen = BTreeSet::new();
        for &to in recipients {
            if !seen.insert(to) {
                return Err(Error::AccessDenied);
            }
            self.authorize(from, to, now_secs)?;
            let inbox = &self.state.sessions[&to].inbox;
            let routing = &self.state.routing;
            if inbox.len() >= INBOX_LIMIT
                && !inbox
                    .iter()
                    .any(|m| !routing.leased(m) && routing.invalid(m, now_secs).is_some())
            {
                return Err(Error::InboxFull);
            }
        }
        if recipients.len() as u32 > MAX_MESSAGES - self.state.messages_issued {
            return Err(Error::Limit("messages"));
        }
        self.expire(now_secs);
        recipients
            .iter()
            .map(|&to| self.enqueue(from, to, body.clone(), expires_at))
            .collect()
    }

    fn enqueue(
        &mut self,
        from: SessionId,
        to: SessionId,
        body: Text,
        expires_at: u64,
    ) -> Result<MessageId, Error> {
        let id = MessageId::from(next_id(
            self.state.messages_issued,
            MAX_MESSAGES,
            "messages",
        )?);
        self.session_mut(to)?
            .inbox
            .push(Message { id, from, to, body });
        self.state
            .routing
            .windows
            .insert(id, Window::new(expires_at));
        self.state.messages_issued += 1;
        self.record(EventKind::MessageQueued {
            message: id,
            from,
            to,
        });
        Ok(id)
    }

    /// Remove expired permissions and unleased copies in recipient FIFO order.
    /// Mark expired offers so a later release cannot permit another attempt.
    pub fn expire(&mut self, now_secs: u64) -> Vec<Eviction> {
        self.sweep(now_secs, |_, _| false)
    }

    fn sweep(&mut self, now: u64, revoke: impl Fn(SessionId, SessionId) -> bool) -> Vec<Eviction> {
        let routing = &mut self.state.routing;
        let mut evicted = Vec::new();
        for session in self.state.sessions.values_mut() {
            session.inbox.retain(|m| {
                let reason = routing.invalid(m, now).or_else(|| {
                    (revoke(m.from, m.to) && routing.grant(m.from, m.to).is_some())
                        .then_some(EvictionReason::Revoked)
                });
                let Some(reason) = reason else { return true };
                if routing.leased(m) {
                    if let Some(window) = routing.windows.get_mut(&m.id) {
                        window.invalidated = Some(reason);
                    }
                    return true;
                }
                routing.windows.remove(&m.id);
                evicted.push(Eviction {
                    message: m.id,
                    reason,
                });
                false
            });
        }
        routing
            .grants
            .retain(|g| now < g.expires_at && !revoke(g.from, g.to));
        for &Eviction { message, reason } in &evicted {
            self.record(EventKind::MessageEvicted { message, reason });
        }
        evicted
    }

    pub(super) fn close_routes(&mut self, id: SessionId) {
        self.state.routing.leases.remove(&id);
        self.sweep(0, |from, to| from == id || to == id);
    }

    pub(super) fn drain_prefix(
        &mut self,
        id: SessionId,
        count: usize,
    ) -> Result<Vec<MessageId>, Error> {
        let ids: Vec<_> = self
            .session_mut(id)?
            .inbox
            .drain(..count)
            .map(|m| m.id)
            .collect();
        for message in &ids {
            self.state.routing.windows.remove(message);
        }
        Ok(ids)
    }

    pub(super) fn release_lease(&mut self, id: SessionId) {
        self.state.routing.leases.remove(&id);
        self.expire(0);
    }

    /// End a reservation only when the owner proves no provider input or effect
    /// occurred. The failed task ID cannot be reused. Retry policy belongs to
    /// the scheduler. An uncertain attempt must use [`Self::disconnect`].
    pub fn release_unstarted(
        &mut self,
        id: SessionId,
        task: TaskId,
        now_secs: u64,
    ) -> Result<(), Error> {
        self.state.routing.offered(id, task)?;
        self.session_mut(id)?.task = None;
        self.state.routing.leases.remove(&id);
        self.expire(now_secs);
        self.record(EventKind::TaskFinished {
            session: id,
            task,
            outcome: TaskOutcome::Failed,
        });
        self.transition(id, SessionState::Idle)
    }
}

impl State {
    // Phase 3 disallowed writes to a running inbox. Every copy in an old
    // running checkpoint therefore belonged to the one pending reservation.
    pub(super) fn restore_leases(&mut self) {
        if !self.routing.legacy {
            return;
        }
        self.routing.legacy = false;
        for (&id, session) in &self.sessions {
            for message in &session.inbox {
                self.routing
                    .windows
                    .insert(message.id, Window::new(u64::MAX));
            }
            if session.state == SessionState::Running
                && let Some(task) = &session.task
            {
                self.routing.leases.insert(
                    id,
                    Lease {
                        task: task.id,
                        offered: session.inbox.iter().map(|m| m.id).collect(),
                    },
                );
            }
        }
    }

    fn endpoints(&self, from: SessionId, to: SessionId) -> Result<(), Error> {
        for id in [from, to] {
            let session = self.sessions.get(&id).ok_or(Error::UnknownSession(id))?;
            if session.state.is_terminal() {
                return Err(Error::Closed(id));
            }
        }
        if from == to {
            return Err(Error::AccessDenied);
        }
        if self.profiles.get(&self.sessions[&to].profile) != Some(&MessageDelivery::NextTurn) {
            return Err(Error::UnsupportedMessages);
        }
        Ok(())
    }

    fn direct(&self, from: SessionId, to: SessionId) -> bool {
        let (Some(a), Some(b)) = (self.sessions.get(&from), self.sessions.get(&to)) else {
            return false;
        };
        a.profile == b.profile && (a.parent == Some(to) || b.parent == Some(from))
    }

    pub(super) fn valid_route(&self, m: &Message) -> bool {
        if m.from == m.to || !self.sessions.contains_key(&m.from) {
            return false;
        }
        let direct = self.direct(m.from, m.to);
        let Some(window) = self.routing.windows.get(&m.id) else {
            return false;
        };
        if window.expires_at == 0 {
            return false;
        }
        if let Some(reason) = window.invalidated {
            return self.routing.leased(m) && (!direct || reason == EvictionReason::Expired);
        }
        direct || self.routing.grant(m.from, m.to).is_some()
    }

    pub(super) fn valid_routing(&self, messages: &BTreeSet<MessageId>, running: usize) -> bool {
        let routing = &self.routing;
        let mut seen = BTreeSet::new();
        routing.grants.len() <= MAX_GRANTS
            && routing.grants.iter().all(|g| {
                g.expires_at != 0
                    && seen.insert((g.from, g.to))
                    && self.endpoints(g.from, g.to).is_ok()
                    && !self.direct(g.from, g.to)
                    && g.cross_profile
                        == (self.sessions[&g.from].profile != self.sessions[&g.to].profile)
            })
            && routing.windows.keys().all(|id| messages.contains(id))
            && routing.leases.len() == running
            && routing.leases.iter().all(|(id, lease)| {
                self.sessions.get(id).is_some_and(|s| {
                    s.state == SessionState::Running
                        && s.task.as_ref().is_some_and(|t| t.id == lease.task)
                        && lease.offered.iter().copied().eq(s
                            .inbox
                            .iter()
                            .take(lease.offered.len())
                            .map(|m| m.id))
                })
            })
    }
}
