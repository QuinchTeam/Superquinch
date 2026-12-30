//! Durable orchestration views. Omit raw assignments and message bodies.
use serde::{Deserialize, Serialize};

use super::{MessageRef, PlanRef, RequestKey, SessionRef, TaskRef};
pub use superquinch_scheduler::{
    Control as PlanControl, Spec as PlanSpec, State as TaskState, View as PlanView,
};

/// Serde also accepts positional arrays for named structs. Require named
/// fields at both public entry points in addition to strict typed decoding.
pub fn named_plan(value: &serde_json::Value) -> bool {
    value["tasks"]
        .as_array()
        .is_some_and(|items| items.iter().all(serde_json::Value::is_object))
        && value.get("limits").is_none_or(serde_json::Value::is_object)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PlanSummary {
    pub plan: PlanRef,
    pub started_ms: u64,
    pub done: bool,
    pub tasks: usize,
    #[serde(default)]
    pub paused: bool,
}

/// Dashboard controls must still target the reviewed session and event cursor.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct PlanGuard {
    pub session: SessionRef,
    pub cursor: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Attempt {
    pub label: String,
    pub attempt: u8,
    pub session: SessionRef,
    pub task: TaskRef,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Grant {
    pub from: SessionRef,
    pub to: SessionRef,
    pub cross_profile: bool,
    pub expires_at: u64,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryState {
    /// The metadata did not exist in an earlier checkpoint.
    #[default]
    Unknown,
    Queued,
    Leased,
    Acknowledged,
    Unconfirmed,
    Expired,
    Revoked,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Delivery {
    pub message: MessageRef,
    pub from: SessionRef,
    pub to: SessionRef,
    pub correlation: Option<RequestKey>,
    pub sequence: u32,
    pub expires_at: Option<u64>,
    pub state: DeliveryState,
    pub task: Option<TaskRef>,
    pub attempts: u16,
}
