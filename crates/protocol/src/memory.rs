//! References and redacted lifecycle events travel separately from fact bodies.
use super::{FactRef, SessionRef, TaskRef};
use serde::{Deserialize, Serialize};
pub use superquinch_context::{Budget, Kind, Packet};

#[derive(Debug, Default, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Space {
    pub organization: Option<String>,
    pub project: Option<String>,
    pub workspace: Option<String>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    Global,
    Organization,
    Project,
    Workspace,
    Profile,
    Session,
    Task,
    Temporary,
}

/// Untrusted operator provenance. A revision string does not establish verification.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FactInfo {
    pub id: FactRef,
    pub scope: Scope,
    pub owner: SessionRef,
    pub task: Option<TaskRef>,
    pub kind: Kind,
    pub source: String,
    pub created_at: u64,
    pub expires_at: u64,
    pub sources: Vec<FactRef>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MemoryAction {
    Bound,
    Added,
    Compacted,
    Granted,
    Revoked,
    Forgotten,
    Expired,
    Invalidated,
    Attached,
    Selected,
}
