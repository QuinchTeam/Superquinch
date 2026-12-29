use alloc::boxed::Box;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::{MessageId, SessionId, TaskId, Text};

/// How a provider accepts input from another session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageDelivery {
    /// The runtime must reject routing to this provider.
    Unsupported,
    /// Offer a FIFO batch when the next assigned task starts.
    NextTurn,
}

/// The optional behavior implemented by a registered provider.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Capabilities {
    /// Stable adapter identifier for observations.
    pub provider: &'static str,
    /// Negotiated delivery point. No live steering in this port.
    pub messages: MessageDelivery,
}

/// An immutable assignment owned by exactly one session.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Task {
    /// Assigned once by the runtime.
    pub id: TaskId,
    /// Session authorized to run this task.
    pub owner: SessionId,
    /// Untrusted provider input.
    pub instruction: Text,
}

/// An envelope offered to its authorized recipient.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Message {
    /// Assigned at enqueue time.
    pub id: MessageId,
    /// Originating session.
    pub from: SessionId,
    /// Receiving session.
    pub to: SessionId,
    /// Untrusted text. Never part of the event timeline.
    pub body: Text,
}

/// Successful provider response. A result alone does not acknowledge any messages.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TurnResult {
    /// The adapter's bounded output.
    pub output: Text,
    /// Explicit, inclusive FIFO receipt. Must name an ID offered in this turn.
    pub acknowledged_through: Option<MessageId>,
}

/// Sanitized failure categories. Raw provider diagnostics can contain credentials.
#[derive(Debug, Clone, Copy, Error, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderError {
    /// Provider could not start or disconnected unexpectedly.
    #[error("provider unavailable")]
    Unavailable,
    /// The provider rejected the requested operation.
    #[error("unsupported task")]
    UnsupportedTask,
    /// The request does not satisfy the adapter's input contract.
    #[error("invalid provider input")]
    InvalidInput,
    /// An adapter response violated the negotiated contract.
    #[error("invalid provider response")]
    InvalidResponse,
    /// The provider refused work because of a usage limit.
    #[error("provider rate limited")]
    RateLimited,
}

/// A single profile's adapter. Operations must be bounded and nonblocking.
/// The first port is for trusted in-process providers only.
pub trait Provider: Send {
    /// Describe supported behavior without starting a session.
    fn capabilities(&self) -> Capabilities;

    /// Create independent session state for a newly allocated ID.
    fn open(&self, id: SessionId) -> Result<Box<dyn ProviderSession>, ProviderError>;
}

/// A session handle owned exclusively by the orchestration runtime.
pub trait ProviderSession: Send {
    /// Process one assignment and explicitly acknowledge any accepted messages.
    fn turn(&mut self, task: &Task, inbox: &[Message]) -> Result<TurnResult, ProviderError>;

    /// Release the handle. Ownership prevents a second close.
    fn close(self: Box<Self>) -> Result<(), ProviderError>;
}
