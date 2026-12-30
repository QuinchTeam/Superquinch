//! A bounded, deterministic task graph. The host resolves owner authority,
//! serializes claims and provides time, external contention and terminal evidence.
//! Persist the updated plan before performing the effect of a claim.
#![forbid(unsafe_code)]

mod graph;
mod meter;
mod plan;

pub use meter::Meter;
pub use plan::Plan;

use serde::{Deserialize, Serialize};
use superquinch_core::{ProfileId, Text};

/// Untrusted proposal. No authority, provider paths or permission grants belong here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    pub tasks: Vec<Task>,
    #[serde(default)]
    pub limits: Limits,
}

/// A node is ready only after *every* direct dependency completes successfully.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Task {
    pub label: String,
    pub session: String,
    pub instruction: Text,
    #[serde(default)]
    pub depends_on: Vec<String>,
    /// Ask the host to deliver direct predecessor outputs subject to separate ACLs.
    #[serde(default)]
    pub include_results: bool,
    #[serde(default)]
    pub priority: u8,
    #[serde(default = "attempts")]
    pub max_attempts: u8,
    #[serde(default = "timeout")]
    pub timeout_ms: u64,
    #[serde(default = "backoff")]
    pub backoff_ms: u64,
}

fn attempts() -> u8 {
    1
}
fn timeout() -> u64 {
    300_000
}
fn backoff() -> u64 {
    1_000
}

/// A plan's ceilings. Currency amounts are millionths of one host-selected unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Limits {
    pub parallel: u8,
    pub per_profile: u8,
    pub per_workspace: u8,
    pub elapsed_ms: u64,
    pub tokens: Option<u64>,
    pub cost_micros: Option<u64>,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            parallel: 4,
            per_profile: 2,
            per_workspace: 1,
            elapsed_ms: 900_000,
            tokens: None,
            cost_micros: None,
        }
    }
}

/// Resolved by the trusted owner. The workspace is an opaque scheduling key.
/// Ancestors are ordered from the root to the immediate parent.
/// A maximum must hold for any single attempt, including a failed attempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Owner {
    pub session: String,
    pub profile: ProfileId,
    pub workspace: String,
    pub ancestors: Vec<String>,
    pub max_tokens: Option<u64>,
    pub max_cost_micros: Option<u64>,
    pub safe_retry: bool,
}

/// Ephemeral work order. Never use this as a public status response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claim {
    pub label: String,
    pub session: String,
    pub instruction: Text,
    pub attempt: u8,
    pub deadline_ms: u64,
    /// Predecessor labels in proposal order, only when explicitly requested.
    pub forward: Vec<String>,
}

/// Evidence for exactly one claim. Only a retryable outcome can request replay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Outcome {
    Completed,
    Cancelled,
    Failed,
    Uncertain,
    Retryable { retry_after_ms: u64 },
}

/// Redacted public state. A cancelling attempt still owns its permits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Waiting,
    Ready,
    Running,
    Cancelling,
    Retrying,
    Completed,
    Blocked,
    Failed,
    Cancelled,
    Uncertain,
}

impl State {
    pub fn terminal(self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Blocked | Self::Failed | Self::Cancelled | Self::Uncertain
        )
    }
}

/// Stable categories only. Diagnostics cannot carry arbitrary provider or planner text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Dependency,
    Requested,
    Provider,
    UnknownOutcome,
    Deadline,
    AttemptLimit,
    UnsafeRetry,
    Budget,
    MeterExceeded,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskView {
    pub label: String,
    pub session: String,
    pub depends_on: Vec<String>,
    pub include_results: bool,
    pub priority: u8,
    pub state: State,
    pub attempts: u8,
    pub max_attempts: u8,
    pub deadline_ms: Option<u64>,
    pub retry_at_ms: Option<u64>,
    pub requires_cancel: bool,
    pub reason: Option<Reason>,
}

/// A hold blocks new claims. The revision includes every scheduling decision,
/// including claims and settlements that occurred since the last control.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Control {
    pub paused: bool,
    pub revision: u16,
    pub can_change: bool,
}

/// Read-only snapshot. No instruction, result, provider credentials or private paths.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct View {
    pub tasks: Vec<TaskView>,
    pub limits: Limits,
    pub started_ms: u64,
    pub deadline_ms: u64,
    pub done: bool,
    /// Older hosts omitted controls. Absence confers no permission to act.
    #[serde(default)]
    pub control: Option<Control>,
    /// Confirmed measurements, unknown if any contribution is missing.
    pub spent: Meter,
    /// Worst-case amounts still held by running and cancelling attempts.
    pub reserved: Meter,
    /// Settled measurements with conservative maxima for missing reports.
    pub charged: Meter,
}

/// Admission, correlation and replay failures never echo untrusted values.
#[derive(thiserror::Error, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    #[error("task count, timing, attempt or permit limit is out of bounds")]
    Limits,
    #[error("invalid or duplicate task label, session reference or sensitive input")]
    InvalidTask,
    #[error("owner is missing, duplicated, unused or inconsistent with its session hierarchy")]
    Owner,
    #[error("invalid join, fan-out, depth or missing dependency")]
    Dependency,
    #[error("task dependency cycle")]
    Cycle,
    #[error("hard budget requires a trusted per-attempt maximum within the requested cap")]
    Unbounded,
    #[error("no matching task or live attempt")]
    Stale,
    #[error("invalid scheduling checkpoint")]
    Checkpoint,
}
