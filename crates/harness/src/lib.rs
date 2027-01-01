//! Incremental protocols for one provider attempt. Adapters never perform I/O.
//! The host bounds lines, time and resources, owns the process, and decides approvals.
#![forbid(unsafe_code)]

pub mod models;
mod team;
pub use team::{
    Assignment, Preferences, Recipient, Role, Speed, Subagents, TeamDecision, TeamTurn,
};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

/// Exactly one approved workspace per invocation.
#[derive(Clone)]
pub struct Start {
    pub cwd: String,
    pub operation: Operation,
}

#[derive(Clone)]
pub enum Operation {
    List,
    Prompt {
        text: String,
        resume: Option<String>,
    },
}

/// Per-connection contract. False includes unsupported or unverified.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    pub list: bool,
    pub resume: bool,
    pub steer: bool,
    pub interrupt: bool,
    pub approvals: bool,
    pub usage: bool,
    pub children: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Basis {
    Turn,
    Cumulative,
}

/// No estimates. A missing counter must remain unknown.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub basis: Basis,
    pub input: Option<u64>,
    pub output: Option<u64>,
}

/// Last reported selection, independent of requested settings and token accounting.
/// A snapshot replaces the previous one. Absence never means "off" or "default".
#[derive(Default, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct RuntimeSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service_tier: Option<String>,
    /// Native speed selection or fast-mode state, including cooldown.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fast_mode: Option<String>,
}

impl RuntimeSettings {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }
}

/// Limit display values to concise identifiers. Never copy descriptions, paths or prompts.
pub fn setting(value: &Value) -> Option<String> {
    value
        .as_str()
        .filter(|s| valid_setting(s))
        .map(str::to_owned)
}

pub fn valid_setting(value: &str) -> bool {
    (1..=96).contains(&value.len())
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

pub enum Input {
    Launch,
    Frame(Value),
    Eof,
    /// Reply to exactly one outstanding, correlated approval.
    Permit(bool),
    Steer(String),
    Cancel,
}

/// Write and Prompt are sent on stdin. Nothing derived from a prompt enters argv.
/// End with exactly one Complete, Delegate, Listed or Interrupted, or return an error.
#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Write(Value),
    /// Write plain UTF-8 and close stdin (print-mode CLIs).
    Prompt(String),
    Negotiated(Capabilities),
    Bound(String),
    Settings(RuntimeSettings),
    Delta(String),
    Tool {
        name: String,
        status: String,
    },
    Child {
        id: String,
        /// The provider confirmed creation on this turn, not just a reference
        /// to a thread that might already exist.
        spawned: bool,
        /// Present only where the wire establishes the parent association.
        parent_id: Option<String>,
        /// A configuration change alone supplies no lifecycle evidence.
        status: Option<String>,
        /// None leaves earlier metadata intact. Some(empty) clears it.
        settings: Option<RuntimeSettings>,
    },
    /// One outstanding request at a time. Never log arguments or store them in events.
    Approval {
        tool: String,
        arguments: Value,
    },
    Usage(Usage),
    ContextUsage {
        used: u64,
        size: u64,
    },
    Steered,
    Complete(String),
    /// One fully staged batch, never a claim that any worker has run.
    Delegate(Vec<Assignment>),
    /// First bounded page of native IDs for the exact workspace.
    Listed(Vec<String>),
    Interrupted,
}

#[derive(Error, Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    #[error("unsupported operation")]
    Unsupported,
    #[error("malformed or out-of-sequence provider event")]
    Protocol,
    #[error("provider denied the request")]
    Denied,
    /// Local continuation checks failed before sending any prompt for this attempt.
    #[error("saved session could not be verified for resume")]
    ResumeDenied,
    #[error("provider authentication required")]
    Authentication,
    #[error("provider rate limited")]
    RateLimited,
    #[error("provider failed")]
    Failed,
    #[error("provider output exceeded a bound")]
    Limit,
}

pub trait Adapter: Send {
    /// Fixed arguments and validated native IDs only.
    fn args(&self) -> Result<Vec<String>, Error>;
    /// Handle one input. Unsupported control requests must leave the turn intact.
    fn step(&mut self, input: Input) -> Result<Vec<Action>, Error>;
}

/// Never treat arbitrary server output as a native ID or command-line flag.
pub fn valid_id(value: &str) -> bool {
    (1..=128).contains(&value.len())
        && !value.starts_with('-')
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

/// A single turn may emit at most this many bytes of assistant text.
pub const MAX_TEXT: usize = 32 * 1024;
