//! Incremental protocols for one provider attempt. Adapters never perform I/O.
//! The host bounds lines, time and resources, owns the process, and decides approvals.
#![forbid(unsafe_code)]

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
/// End with exactly one Complete, Listed or Interrupted, or return an error.
#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Write(Value),
    /// Write plain UTF-8 and close stdin (print-mode CLIs).
    Prompt(String),
    Negotiated(Capabilities),
    Bound(String),
    Delta(String),
    Tool {
        name: String,
        status: String,
    },
    Child {
        id: String,
        status: String,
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
