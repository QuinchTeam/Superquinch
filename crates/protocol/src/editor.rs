//! Editor policy selectors and transport-independent prompt identities.
use crate::{SessionRef, TaskRef};
use serde::{Deserialize, Serialize};
use superquinch_core::{ProfileId, Text};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EditorScope {
    pub repository: ProfileId,
    pub profile: ProfileId,
    /// Omitted for single-session threads, including existing v1 receipt digests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team: Option<ProfileId>,
}

/// Proposed stdio server. Never used as executable configuration.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ServerSpec {
    pub name: String,
    pub command: String,
    pub args: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EditorPrompt {
    pub scope: EditorScope,
    pub session: SessionRef,
    pub task: TaskRef,
    pub text: Text,
}
