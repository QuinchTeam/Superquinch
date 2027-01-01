//! Untrusted provider data. Only sanitized metadata is durable on the event timeline.
use serde::{Deserialize, Serialize};
use superquinch_core::ProfileId;
pub use superquinch_harness::{Capabilities, RuntimeSettings, Usage};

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
    #[serde(default, skip_serializing_if = "RuntimeSettings::is_empty")]
    pub settings: RuntimeSettings,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub native_agents: Vec<NativeAgent>,
    pub activity: Vec<Activity>,
    pub omitted: u32,
}

/// Last evidence per native agent in this attempt. These IDs grant no controls.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct NativeAgent {
    pub id: String,
    /// The root's native ID or another reported agent. Unknown links stay absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    pub status: String,
    #[serde(default, skip_serializing_if = "RuntimeSettings::is_empty")]
    pub settings: RuntimeSettings,
}

/// Per-attempt totals, independent of the worker's answer and later turns.
/// No native identifiers or subagent prompts travel in a worker receipt.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SubagentReport {
    pub started: u8,
    pub completed: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required: Option<u8>,
}

impl SubagentReport {
    pub const MAX_TRACKED: usize = 32;

    pub fn valid(self) -> bool {
        usize::from(self.started) <= Self::MAX_TRACKED
            && self.completed <= self.started
            && self
                .required
                .is_none_or(|n| superquinch_harness::Subagents::Require(n).valid())
    }

    pub fn incomplete(self) -> bool {
        self.required.is_some_and(|n| self.completed < n)
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn subagent_reports_require_plausible_bounded_counts() {
        let partial = SubagentReport {
            started: 4,
            completed: 2,
            required: Some(4),
        };
        assert!(partial.valid() && partial.incomplete());
        for invalid in [
            SubagentReport {
                started: 1,
                ..partial
            },
            SubagentReport {
                started: 33,
                ..partial
            },
            SubagentReport {
                required: Some(0),
                ..partial
            },
            SubagentReport {
                required: Some(7),
                ..partial
            },
        ] {
            assert!(!invalid.valid());
        }
        assert!(
            !SubagentReport {
                required: None,
                ..partial
            }
            .incomplete()
        );
        assert!(
            !SubagentReport {
                completed: 4,
                ..partial
            }
            .incomplete()
        );
        assert!(
            serde_json::from_value::<SubagentReport>(
                json!({"started":1,"completed":1,"id":"private"})
            )
            .is_err()
        );
    }

    #[test]
    fn legacy_observations_round_trip_without_new_empty_properties() {
        let legacy = json!({"native_id":"thread","capabilities":null,"usage":null,
            "context":null,"activity":[{"kind":"child","id":"worker","status":"started"}],"omitted":0});
        let mut observed: Observation = serde_json::from_value(legacy.clone()).unwrap();
        assert!(observed.settings.is_empty());
        assert!(observed.native_agents.is_empty());
        assert_eq!(serde_json::to_value(&observed).unwrap(), legacy);

        observed.settings.service_tier = Some("priority".into());
        observed.native_agents.push(NativeAgent {
            id: "worker".into(),
            parent_id: None,
            status: "started".into(),
            settings: RuntimeSettings {
                model: Some("agent-model".into()),
                ..Default::default()
            },
        });
        let mut encoded = serde_json::to_value(&observed).unwrap();
        assert_eq!(encoded["settings"], json!({"service_tier":"priority"}));
        assert_eq!(
            encoded["native_agents"][0],
            json!({"id":"worker","status":"started","settings":{"model":"agent-model"}})
        );
        assert_eq!(
            serde_json::from_value::<Observation>(encoded.clone()).unwrap(),
            observed
        );
        encoded["native_agents"][0]["settings"]["prompt"] = json!("private");
        assert!(serde_json::from_value::<Observation>(encoded).is_err());
    }
}
