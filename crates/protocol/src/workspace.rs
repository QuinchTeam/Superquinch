//! Body-free workspace handles and bounded, on-demand review reports.
use super::{SessionRef, TaskRef};
use serde::{Deserialize, Serialize};
use superquinch_core::ProfileId;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Worktree {
    pub repository: ProfileId,
    pub session: SessionRef,
    pub task: TaskRef,
    pub state: WorktreeState,
    pub branch: String,
    pub base: String,
    pub path: Option<String>,
    pub claims: Vec<String>,
    pub busy: bool,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorktreeState {
    Reserved,
    Ready,
    Uncertain,
    Retired,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TreeReport {
    pub head: String,
    pub fingerprint: String,
    pub changes: Vec<FileChange>,
    pub outside_claims: Vec<String>,
    pub locked: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FileChange {
    pub path: String,
    pub index: char,
    pub worktree: char,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewSource {
    Human,
    Runtime,
    Log,
    Browser,
    Review,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewInput {
    pub source: ReviewSource,
    pub location: Option<String>,
    pub constraint: String,
    pub remediation: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Finding {
    pub reason: String,
    pub location: Option<String>,
    pub constraint: String,
    pub remediation: String,
    pub fingerprint: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckResult {
    pub check: String,
    pub policy: String,
    pub revision: String,
    pub passed: bool,
    pub decision: String,
    pub remaining: u8,
    pub exit: Option<i32>,
    pub finding: Option<Finding>,
}
