//! Untrusted provider data. Only sanitized metadata is durable on the event timeline.
use serde::{Deserialize, Serialize};
use superquinch_core::ProfileId;
pub use superquinch_harness::{Capabilities, Usage};

use crate::{RequestKey, SessionRef, TaskRef};

/// The tools a profile can bind are compiled in, never specified as commands over IPC.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Harness {
    Codex,
    Claude,
    Antigravity,
}

impl Harness {
    pub const ALL: [Self; 3] = [Self::Codex, Self::Claude, Self::Antigravity];

    pub fn name(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
            Self::Antigravity => "antigravity",
        }
    }
}

/// Current evidence. None means the operation has not supplied this information.
#[derive(Default, Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    pub native_id: Option<String>,
    pub capabilities: Option<Capabilities>,
    pub usage: Option<Usage>,
    pub context: Option<ContextUsage>,
    pub activity: Vec<Activity>,
    pub omitted: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ContextUsage {
    pub used: u64,
    pub size: u64,
}

/// Recent metadata only. A native child is observable but grants no new authority.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Activity {
    Tool { name: String, status: String },
    Child { id: String, status: String },
    Permission { allowed: bool },
    SteeringAccepted,
}

/// One immutable, attempt-specific approval. This is never a reusable profile grant.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Challenge {
    pub id: RequestKey,
    pub session: SessionRef,
    pub task: TaskRef,
    pub profile: ProfileId,
    pub workspace: String,
    pub tool: String,
    pub arguments: serde_json::Value,
    pub digest: String,
}
