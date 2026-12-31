//! Model discovery has no authority to submit prompts or grant permissions.
//! The host validates the account, supervises the connection and screens
//! each complete result before exposing it to a desktop picker.

use serde::Serialize;
use serde_json::Value;

/// Keep only option identifiers, never prose, account data or cursors.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Model {
    pub id: String,
    pub efforts: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<String>,
    pub tiers: Vec<String>,
    pub is_default: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Step {
    Send(Vec<Value>),
    Complete(Vec<Model>),
}
