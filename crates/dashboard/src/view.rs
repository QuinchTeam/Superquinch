//! Bounded, presentation-only data shared by the terminal and local desktop.
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
pub struct Snapshot {
    pub brand: String,
    pub pid: u32,
    pub cursor: u64,
    pub profiles: Vec<Profile>,
    /// Parent before descendants, with nesting depth supplied.
    pub sessions: Vec<Session>,
    pub selected: Option<Detail>,
    /// Most recent events in ascending cursor order, filtered by selected session.
    pub events: Vec<Event>,
    pub earlier: bool,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
pub struct Profile {
    pub name: String,
    pub provider: String,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
pub struct Session {
    pub id: String,
    pub profile: String,
    pub provider: String,
    pub parent: Option<String>,
    pub depth: u8,
    /// snake_case session state. Running is an independent live observation.
    pub state: String,
    pub task: Option<String>,
    pub running: bool,
    pub pending: bool,
    pub queued: u32,
    pub editor: bool,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
pub struct Detail {
    pub id: String,
    /// Named control permissions. Always revalidated on dispatch.
    pub can_interrupt: bool,
    pub can_steer: bool,
    pub can_cancel: bool,
    pub can_arm: bool,
    /// True while this dashboard is registered for a one-shot decision.
    pub armed: bool,
    pub approval: Option<Approval>,
    /// Scheduling controls for the active plan containing this session.
    pub plan: Option<PlanControl>,
    /// Key/value rows include unknown usage, context and plan budgets explicitly.
    pub metrics: Vec<Metric>,
    /// Activity, assignment and check labels are sanitized display text.
    pub activity: Vec<String>,
    pub assignments: Vec<String>,
    pub checks: Vec<String>,
    pub workspaces: Vec<Workspace>,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct PlanControl {
    pub id: String,
    pub paused: bool,
    pub revision: u16,
    pub can_change: bool,
    /// All distinct session IDs in this plan, including other session trees.
    pub affected: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
pub struct Workspace {
    pub task: String,
    pub repository: String,
    pub branch: String,
    pub state: String,
    pub can_diff: bool,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
pub struct Approval {
    pub id: String,
    pub task: String,
    pub tool: String,
    pub workspace: String,
    pub arguments: String,
    pub remaining_ms: u32,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
pub struct Metric {
    pub label: String,
    pub value: String,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
pub struct Event {
    pub cursor: u64,
    /// One of session, task, message, approval, tool, check, memory, plan, error, workspace, profile.
    pub kind: String,
    pub title: String,
    pub detail: String,
}

#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
pub struct Patch {
    pub session: String,
    pub task: String,
    pub staged: String,
    pub unstaged: String,
    pub committed: String,
    pub truncated: bool,
}

#[derive(Clone, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    /// Change dispatch for the reviewed plan. Running turns keep their permits.
    ControlPlan {
        session: String,
        plan: String,
        cursor: u64,
        revision: u16,
        paused: bool,
    },
    /// Cancel an idle or queued session and its descendants with the reviewed cursor.
    Cancel {
        session: String,
        cursor: u64,
    },
    Interrupt {
        session: String,
        task: String,
    },
    Steer {
        session: String,
        task: String,
        text: String,
    },
    /// Arm one approval listener for the selected session.
    Arm {
        session: String,
    },
    Decide {
        session: String,
        task: String,
        id: String,
        allow: bool,
    },
}
