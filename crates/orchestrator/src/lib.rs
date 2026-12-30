//! A bounded, single-owner orchestration runtime for local, nonblocking adapters.
#![deny(missing_docs)]
#![forbid(unsafe_code)]

mod coordinator;
mod engine;
mod observation;
mod runtime;

pub use coordinator::{
    Coordinator, Eviction, EvictionReason, Grant, MAX_BROADCAST, MAX_GRANTS, Turn,
};
pub use observation::{Event, EventKind, Operation, SessionView, Snapshot};
pub use runtime::{Client, Runtime};
pub use superquinch_core::TaskOutcome;

use superquinch_core::{InvalidTransition, ProviderError, SessionId};
use thiserror::Error;

/// Maximum number of queued messages per session.
pub const INBOX_LIMIT: usize = 8;
/// The root is at depth zero.
pub const MAX_DEPTH: u8 = 4;
/// Includes terminal sessions retained in this runtime.
pub const MAX_SESSIONS: u32 = 64;

/// A command rejection or a failure observed by the runtime.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum Error {
    /// Duplicate profile registration is never an overwrite.
    #[error("profile already registered")]
    DuplicateProfile,
    /// No adapter is registered for this profile.
    #[error("unknown provider profile")]
    UnknownProfile,
    /// This ID is absent from the current runtime. IDs may repeat in other runtimes.
    #[error("unknown session {0}")]
    UnknownSession(SessionId),
    /// The session has closed.
    #[error("session {0} is terminal")]
    Closed(SessionId),
    /// Invalid parent or routing relationship.
    #[error("route, permission or expiry does not authorize this operation")]
    AccessDenied,
    /// The adapter cannot receive queued input.
    #[error("recipient does not accept messages")]
    UnsupportedMessages,
    /// A caller must retry after the receiver makes space.
    #[error("recipient inbox is full")]
    InboxFull,
    /// Resolve the current turn before mutating an offered inbox or stopping.
    #[error("a provider turn is still in flight")]
    InFlight,
    /// An assignment was absent, stale, already executed, or owned elsewhere.
    #[error("task is not assigned to session {0}")]
    NotAssigned(SessionId),
    /// Session transition rejected by the domain model.
    #[error(transparent)]
    Transition(#[from] InvalidTransition),
    /// A fixed runtime budget has been reached.
    #[error("runtime limit reached for {0}")]
    Limit(&'static str),
    /// An adapter returned an error or an invalid receipt.
    #[error("session {session}: {source}")]
    Provider {
        /// Session that encountered the failure.
        session: SessionId,
        /// Sanitized cause.
        source: ProviderError,
    },
    /// No more commands can be accepted.
    #[error("orchestration runtime stopped")]
    Stopped,
}

/// Shutdown can fail after closing every handle, or before the owner can report.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum ShutdownError {
    /// Cleanup finished with at least one failure.
    #[error("session cleanup failed: {cause}")]
    Cleanup {
        /// First error. The timeline contains all observed close failures.
        #[source]
        cause: Error,
        /// Final observations, including the stop event.
        snapshot: Box<Snapshot>,
    },
    /// The owner task failed before completing shutdown.
    #[error("orchestration runtime task failed")]
    RuntimeFailed,
}
