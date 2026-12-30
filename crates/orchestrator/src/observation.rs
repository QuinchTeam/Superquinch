use std::collections::BTreeMap;

use serde::Serialize;
use superquinch_core::{
    Capabilities, MessageId, ProfileId, ProviderError, SessionId, SessionState, TaskId, TaskOutcome,
};

use crate::EvictionReason;

/// A consistent observation taken between commands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Snapshot {
    /// Registered profiles and their negotiated capabilities.
    pub profiles: BTreeMap<ProfileId, Capabilities>,
    /// Sessions in creation order, including terminal sessions.
    pub sessions: Vec<SessionView>,
    /// Append-only metadata in runtime order, without task or message contents.
    pub events: Vec<Event>,
}

/// Public session metadata. Never includes a process or adapter handle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SessionView {
    /// Runtime-local ID.
    pub id: SessionId,
    /// Registered profile that owns the session.
    pub profile: ProfileId,
    /// Supervisor, if this is a delegated session.
    pub parent: Option<SessionId>,
    /// Last observed state.
    pub state: SessionState,
    /// Pending assignment.
    pub task: Option<TaskId>,
    /// Unacknowledged messages waiting for the next turn.
    pub queued: usize,
}

/// One ordered fact about the current runtime.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Event {
    /// One-based position. No dependency on a wall clock.
    pub sequence: usize,
    /// Metadata for this change.
    #[serde(flatten)]
    pub kind: EventKind,
}

/// Adapter boundary at which a failure occurred.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Operation {
    /// Session startup.
    Open,
    /// Task execution.
    Turn,
    /// Session cleanup.
    Close,
}

/// Public event vocabulary. A queued message has no implied acknowledgement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum EventKind {
    /// A unique profile was bound to an adapter.
    ProfileRegistered {
        /// Local name without authentication material.
        profile: ProfileId,
    },
    /// Session allocated in the starting state.
    SessionCreated {
        /// New ID.
        session: SessionId,
        /// Owning profile.
        profile: ProfileId,
        /// Delegating session.
        parent: Option<SessionId>,
    },
    /// Observed state-machine edge.
    Transition {
        /// Affected session.
        session: SessionId,
        /// Prior state.
        from: SessionState,
        /// New state.
        to: SessionState,
    },
    /// Task reserved.
    TaskAssigned {
        /// Owner.
        session: SessionId,
        /// Assignment.
        task: TaskId,
    },
    /// Task resolved exactly once.
    TaskFinished {
        /// Owner.
        session: SessionId,
        /// Assignment.
        task: TaskId,
        /// Final result category.
        outcome: TaskOutcome,
    },
    /// Accepted into the bounded recipient inbox.
    MessageQueued {
        /// Envelope.
        message: MessageId,
        /// Sender.
        from: SessionId,
        /// Recipient.
        to: SessionId,
    },
    /// Provider acknowledged acceptance in a specific turn.
    MessageAcknowledged {
        /// Envelope.
        message: MessageId,
        /// Assignment receiving this message.
        task: TaskId,
    },
    /// An unleased copy became ineligible for any future offer.
    MessageEvicted {
        /// Envelope.
        message: MessageId,
        /// Reason the delivery window closed.
        reason: EvictionReason,
    },
    /// The provider could have seen this input but supplied no receipt.
    MessageUnconfirmed {
        /// Envelope.
        message: MessageId,
    },
    /// Failure without raw provider output.
    ProviderFailed {
        /// Affected session.
        session: SessionId,
        /// Operation that failed.
        operation: Operation,
        /// Sanitized failure category.
        error: ProviderError,
    },
    /// The owner finished closing all handles.
    Stopped,
}
