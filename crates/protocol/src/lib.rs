//! Superquinch local protocol v1. One JSON-RPC object per newline-delimited frame.
//! See docs/protocols/local.md for limits, capabilities and retry semantics.
#![forbid(unsafe_code)]

mod chat;
pub use chat::{
    CHAT_MEMBERS, CHAT_PAGE, CHAT_POSTS, CHAT_QUEUE, CHAT_SETTINGS_BYTES, ChatDelivery, ChatPost,
    ChatScope, ChatState, ChatSummary, ChatTarget, ChatTitle, Recruit, TeamConfig, TeamStep,
    TeamView, chat_body_allowed, chat_text_allowed,
};
mod editor;
pub use editor::{EditorPrompt, EditorScope, ServerSpec};
mod workspace;
pub use workspace::{
    CheckResult, FileChange, Finding, ReviewInput, ReviewSource, TreeReport, Worktree,
    WorktreeState,
};
mod memory;
pub use memory::{Budget, FactInfo, Kind, MemoryAction, Packet, Scope, Space};
mod coordination;
pub use coordination::{
    Attempt, Delivery, DeliveryState, Grant, PlanControl, PlanGuard, PlanSpec, PlanSummary,
    PlanView, TaskState, named_plan,
};
mod frame;
mod json;
pub use json::strict_json;
mod provider;
mod rpc;

pub use provider::{
    Activity, Capabilities, Challenge, ContextUsage, Harness, NativeAgent, Observation,
    RuntimeSettings, SubagentReport, Usage,
};

use std::{fmt, str::FromStr};

use serde::{Deserialize, Serialize};
use superquinch_core::{ProfileId, ProviderError, SessionState, Text};
use uuid::Uuid;

pub use frame::{MAX_FRAME, read_frame, write_frame};
pub use rpc::{Fault, Incoming, Outcome, Request, Response, RpcId, decode};
pub use superquinch_core::TaskOutcome;

/// Hard page limit for event retrieval. A full page fits in one response frame.
pub const PAGE_LIMIT: u32 = 128;

macro_rules! opaque_id {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(Uuid);

        impl $name {
            /// Generate a fresh, randomly scoped identifier.
            pub fn generate() -> Self {
                Self(Uuid::new_v4())
            }
        }

        impl FromStr for $name {
            type Err = uuid::Error;

            fn from_str(value: &str) -> Result<Self, Self::Err> {
                value.parse().map(Self)
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                self.0.fmt(f)
            }
        }
    };
}

opaque_id!(
    RequestKey,
    "Idempotency key for one logical mutation, independent of transport ID."
);
opaque_id!(FactRef, "Revocable fact reference.");
opaque_id!(PlanRef, "Durable, opaque plan reference.");
opaque_id!(SessionRef, "Durable, opaque session reference.");
opaque_id!(TaskRef, "Durable, opaque assignment reference.");
opaque_id!(MessageRef, "Durable, opaque envelope reference.");

// One source for serde tags and the distinction between unknown methods and invalid params.
macro_rules! methods {
    ($($variant:ident { $($(#[$attr:meta])* $field:ident: $ty:ty),* } => $method:literal),+ $(,)?) => {
        /// Supported v1 methods. Journaled commands carry a durable key, live controls never replay.
        #[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
        #[serde(tag = "method", content = "params", deny_unknown_fields)]
        pub enum Call {
            $(#[serde(rename = $method)]
            $variant { $($(#[$attr])* $field: $ty),* },)+
        }

        impl Call {
            fn known(name: &str) -> bool {
                matches!(name, $($method)|+)
            }
        }
    }
}

methods! {
    ChatPost {
        key: RequestKey,
        lead: Option<SessionRef>,
        targets: Vec<ChatTarget>,
        text: Option<Text>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        title: Option<ChatTitle>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        scope: Option<ChatScope>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<TeamStep>
    } => "v1/chat.post",
    ChatWithdraw { key: RequestKey, lead:SessionRef, offset:u16, session:SessionRef } => "v1/chat.withdraw",
    Chats {} => "v1/chat.list",
    DesktopChats {} => "v1/chat.desktop",
    DesktopTeams {} => "v1/chat.teams",
    ChatHistory { lead:SessionRef, before:Option<u16> } => "v1/chat.history",
    EditorNew {key:RequestKey,scope:EditorScope,cwd:String,servers:Vec<ServerSpec>} => "v1/editor.new",
    EditorOpen {scope:EditorScope,session:SessionRef,cwd:String,servers:Vec<ServerSpec>} => "v1/editor.open",
    EditorList {scope:EditorScope,cwd:Option<String>,after:Option<SessionRef>} => "v1/editor.list",
    EditorActivity {scope:EditorScope,session:SessionRef,task:TaskRef} => "v1/editor.activity",
    EditorHistory {scope:EditorScope,session:SessionRef,offset:u32} => "v1/editor.history",
    EditorRun {key:RequestKey,prompt:Box<EditorPrompt>} => "v1/editor.run",
    EditorSubmit {key:RequestKey,scope:EditorScope,session:SessionRef,text:Text} => "v1/editor.submit",
    EditorPlan {scope:EditorScope,session:SessionRef,plan:PlanRef} => "v1/editor.plan",
    Monitor {} => "v1/monitor.snapshot",
    CancelAt {key:RequestKey,session:SessionRef,cursor:u64} => "v1/session.cancel_at",
    Status {} => "v1/daemon.status",
    Stop {} => "v1/daemon.stop",
    StopIdle { pid:u32, cursor:u64 } => "v1/daemon.stop_idle",
    Discover { profile: ProfileId } => "v1/profile.discover",
    VerifyProfile { profile: ProfileId } => "v1/profile.verify",
    NativeList { profile: ProfileId } => "v1/profile.sessions",
    Inspect { session: SessionRef } => "v1/session.inspect",
    Steer { session: SessionRef, task: TaskRef, text: Text } => "v1/session.steer",
    Interrupt { session: SessionRef, task: TaskRef } => "v1/session.interrupt",
    Watch { session: SessionRef, listener: Option<RequestKey> } => "v1/approval.watch",
    Decide { session: SessionRef, id: RequestKey, digest: String, allow: bool } => "v1/approval.decide",
    Profiles {} => "v1/profile.list",
    Register { key: RequestKey, profile: ProfileId, provider: String } => "v1/profile.register",
    Sessions {} => "v1/session.list",
    Create { key: RequestKey, profile: ProfileId, parent: Option<SessionRef> } => "v1/session.create",
    Cancel { key: RequestKey, session: SessionRef } => "v1/session.cancel",
    History { session: Option<SessionRef>, after: u64, limit: u32 } => "v1/session.history",
    Repo{repository:ProfileId} => "v1/workspace.repo",
    WorkspaceReserve{key:RequestKey,repository:ProfileId,session:SessionRef,task:TaskRef,base:String,claims:Vec<String>} => "v1/workspace.reserve",
    WorkspaceCreate{key:RequestKey,task:TaskRef} => "v1/workspace.create",
    WorkspaceReconcile{key:RequestKey,task:TaskRef} => "v1/workspace.reconcile",
    Workspaces{} => "v1/workspace.list",
    WorkspaceInspect{task:TaskRef} => "v1/workspace.inspect",
    WorkspaceDiff{task:TaskRef} => "v1/workspace.diff",
    Integration{task:TaskRef} => "v1/workspace.integration",
    WorkspaceRetire{key:RequestKey,task:TaskRef,revision:String} => "v1/workspace.retire",
    Check{key:RequestKey,task:TaskRef,check:String,revision:String} => "v1/workspace.check",
    Feedback{key:RequestKey,task:TaskRef,check:String,revision:String,feedback:ReviewInput} => "v1/workspace.feedback",
    Evidence{task:TaskRef} => "v1/workspace.evidence",
    MemoryBind{key:RequestKey,session:SessionRef,space:Space} => "v1/memory.bind",
    Remember{key:RequestKey,session:SessionRef,task:Option<TaskRef>,scope:Scope,kind:Kind,source:String,body:Text,ttl_secs:u64} => "v1/memory.add",
    Recall{session:SessionRef,task:Option<TaskRef>,query:String,budget:Budget} => "v1/memory.search",
    Compact{key:RequestKey,session:SessionRef,task:Option<TaskRef>,facts:Vec<FactRef>,max_bytes:u32,ttl_secs:u64} => "v1/memory.compact",
    MemoryGrant{key:RequestKey,session:SessionRef,fact:FactRef,to:SessionRef,ttl_secs:u64} => "v1/memory.grant",
    MemoryRevoke{key:RequestKey,session:SessionRef,fact:FactRef,to:SessionRef} => "v1/memory.revoke",
    Forget{key:RequestKey,session:SessionRef,fact:FactRef} => "v1/memory.forget",
    Attach{key:RequestKey,session:SessionRef,task:TaskRef,facts:Vec<FactRef>,budget:Budget} => "v1/memory.attach",
    Reindex{key:RequestKey} => "v1/memory.reindex",
    Memories{session:SessionRef,task:Option<TaskRef>,after:Option<FactRef>,limit:u32} => "v1/memory.list",
    Submit { key:RequestKey, spec: Box<PlanSpec> } => "v1/plan.submit",
    PreparePlan {key:RequestKey,spec:Box<PlanSpec>} => "v1/plan.prepare",
    ControlPlan {key:RequestKey,plan:PlanRef,revision:u16,paused:bool,guard:Option<PlanGuard>} => "v1/plan.control",
    Plans {} => "v1/plan.list",
    Plan { plan:PlanRef } => "v1/plan.show",
    CancelPlan {key:RequestKey,plan:PlanRef,label:Option<String>} => "v1/plan.cancel",
    Grant {key:RequestKey,from:SessionRef,to:SessionRef,cross_profile:bool,ttl_secs:u64} => "v1/message.grant",
    Revoke {key:RequestKey,from:SessionRef,to:SessionRef} => "v1/message.revoke",
    Grants {} => "v1/message.grants",
    Broadcast {key:RequestKey,from:SessionRef,recipients:Vec<SessionRef>,body:Text,ttl_secs:u64} => "v1/message.broadcast",
    MessageStatus {message:MessageRef} => "v1/message.status",
    Send { key: RequestKey, from: SessionRef, to: SessionRef, body: Text } => "v1/message.send",
    Assign { key: RequestKey, session: SessionRef, instruction: Text } => "v1/task.assign",
    Execute { key: RequestKey, session: SessionRef, task: TaskRef } => "v1/task.execute",
    Result { task: TaskRef } => "v1/task.result",
}

impl Call {
    /// Only durable mutations use the receipt journal. Stop is local lifecycle control.
    pub fn key(&self) -> Option<RequestKey> {
        match self {
            Self::ChatPost { key, .. }
            | Self::ChatWithdraw { key, .. }
            | Self::CancelAt { key, .. }
            | Self::EditorNew { key, .. }
            | Self::EditorRun { key, .. }
            | Self::EditorSubmit { key, .. }
            | Self::WorkspaceReserve { key, .. }
            | Self::WorkspaceCreate { key, .. }
            | Self::WorkspaceReconcile { key, .. }
            | Self::WorkspaceRetire { key, .. }
            | Self::Check { key, .. }
            | Self::Feedback { key, .. }
            | Self::MemoryBind { key, .. }
            | Self::Remember { key, .. }
            | Self::Compact { key, .. }
            | Self::MemoryGrant { key, .. }
            | Self::MemoryRevoke { key, .. }
            | Self::Forget { key, .. }
            | Self::Attach { key, .. }
            | Self::Reindex { key }
            | Self::Submit { key, .. }
            | Self::PreparePlan { key, .. }
            | Self::ControlPlan { key, .. }
            | Self::CancelPlan { key, .. }
            | Self::Grant { key, .. }
            | Self::Revoke { key, .. }
            | Self::Broadcast { key, .. }
            | Self::Register { key, .. }
            | Self::Create { key, .. }
            | Self::Cancel { key, .. }
            | Self::Send { key, .. }
            | Self::Assign { key, .. }
            | Self::Execute { key, .. } => Some(*key),
            Self::Chats {}
            | Self::DesktopChats {}
            | Self::DesktopTeams {}
            | Self::ChatHistory { .. }
            | Self::EditorActivity { .. }
            | Self::EditorOpen { .. }
            | Self::EditorList { .. }
            | Self::EditorHistory { .. }
            | Self::EditorPlan { .. }
            | Self::Repo { .. }
            | Self::Workspaces {}
            | Self::WorkspaceInspect { .. }
            | Self::WorkspaceDiff { .. }
            | Self::Integration { .. }
            | Self::Evidence { .. }
            | Self::Recall { .. }
            | Self::Memories { .. }
            | Self::Plans {}
            | Self::Plan { .. }
            | Self::Grants {}
            | Self::MessageStatus { .. }
            | Self::Discover { .. }
            | Self::VerifyProfile { .. }
            | Self::NativeList { .. }
            | Self::Inspect { .. }
            | Self::Steer { .. }
            | Self::Interrupt { .. }
            | Self::Watch { .. }
            | Self::Decide { .. }
            | Self::Monitor {}
            | Self::Status {}
            | Self::Stop {}
            | Self::StopIdle { .. }
            | Self::Profiles {}
            | Self::Sessions {}
            | Self::History { .. }
            | Self::Result { .. } => None,
        }
    }
}

/// Observable session state, with no native process handles or message contents.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Session {
    pub id: SessionRef,
    pub profile: ProfileId,
    pub parent: Option<SessionRef>,
    pub state: SessionState,
    pub task: Option<TaskRef>,
    pub queued: usize,
}

/// Compact snapshot for all sessions at one owner cursor. No approval
/// arguments, message bodies, launch paths, native IDs or model output.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SessionStatus {
    pub session: Session,
    pub editor: bool,
    pub running: bool,
    pub remaining_ms: Option<u32>,
    pub can_arm: bool,
    pub can_cancel: bool,
    pub can_steer: bool,
    pub can_interrupt: bool,
}

/// Metadata only. The cursor identifies a committed position in one store.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Event {
    pub cursor: u64,
    /// Present only for a plan-wide event in a filtered member history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_member: Option<SessionRef>,
    #[serde(flatten)]
    pub change: Change,
}

impl Event {
    /// A plan annotation cannot authorize an unrelated session event.
    pub fn involves(&self, id: SessionRef) -> bool {
        match self.plan_member {
            Some(member) => member == id && self.change.plan_scope().is_some(),
            None => self.change.involves(id),
        }
    }
}

/// Public event vocabulary uses opaque IDs even for relationships and receipts.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Change {
    ChatPosted {
        lead: SessionRef,
        offset: u16,
    },
    ChatDispatched {
        lead: SessionRef,
        offset: u16,
        session: SessionRef,
        task: TaskRef,
    },
    ChatWithdrawn {
        lead: SessionRef,
        offset: u16,
        session: SessionRef,
    },
    ToolFinished {
        session: SessionRef,
        task: TaskRef,
        name: String,
        revision: String,
        failed: bool,
    },
    WorkspaceChanged {
        session: SessionRef,
        task: TaskRef,
        state: WorktreeState,
    },
    CheckFinished {
        session: SessionRef,
        task: TaskRef,
        check: String,
        passed: bool,
        revision: String,
    },
    WorkspaceInterrupted {
        session: SessionRef,
        task: TaskRef,
        code: i32,
    },
    Memory {
        session: SessionRef,
        task: Option<TaskRef>,
        fact: Option<FactRef>,
        action: MemoryAction,
    },
    MemoryIndexRebuilt {
        facts: usize,
    },
    PlanSubmitted {
        plan: PlanRef,
        tasks: usize,
    },
    PlanPrepared {
        plan: PlanRef,
        tasks: usize,
    },
    PlanControlled {
        plan: PlanRef,
        revision: u16,
        paused: bool,
        guard: Option<PlanGuard>,
    },
    PlanUpdated {
        plan: PlanRef,
        done: bool,
    },
    PlanAttempt {
        plan: PlanRef,
        session: SessionRef,
        task: TaskRef,
        label: String,
        attempt: u8,
    },
    PlanRejectedStep {
        plan: PlanRef,
        session: SessionRef,
        label: String,
        code: i32,
    },
    RouteChanged {
        from: SessionRef,
        to: SessionRef,
        expires_at: Option<u64>,
    },
    NativeChild {
        session: SessionRef,
        task: TaskRef,
        id: String,
        status: String,
    },
    MessageEvicted {
        message: MessageRef,
        from: SessionRef,
        to: SessionRef,
        reason: DeliveryState,
    },
    NativeBound {
        session: SessionRef,
        task: TaskRef,
        native_id: String,
    },
    NativeObserved {
        session: SessionRef,
        task: TaskRef,
        usage: Option<Usage>,
    },
    PermissionResolved {
        session: SessionRef,
        task: TaskRef,
        allowed: bool,
    },
    ProfileRegistered {
        profile: ProfileId,
    },
    SessionCreated {
        session: SessionRef,
        profile: ProfileId,
        parent: Option<SessionRef>,
    },
    Transition {
        session: SessionRef,
        from: SessionState,
        to: SessionState,
    },
    TaskAssigned {
        session: SessionRef,
        task: TaskRef,
    },
    TaskFinished {
        session: SessionRef,
        task: TaskRef,
        outcome: TaskOutcome,
    },
    MessageQueued {
        message: MessageRef,
        from: SessionRef,
        to: SessionRef,
    },
    MessageAcknowledged {
        message: MessageRef,
        task: TaskRef,
        from: SessionRef,
        to: SessionRef,
    },
    MessageUnconfirmed {
        message: MessageRef,
        from: SessionRef,
        to: SessionRef,
    },
    ProviderFailed {
        session: SessionRef,
        error: ProviderError,
    },
}

impl Change {
    /// Only plan-wide events also belong to every session reserved by the graph.
    pub fn plan_scope(&self) -> Option<PlanRef> {
        match self {
            Self::PlanSubmitted { plan, .. }
            | Self::PlanPrepared { plan, .. }
            | Self::PlanControlled { plan, .. }
            | Self::PlanUpdated { plan, .. } => Some(*plan),
            _ => None,
        }
    }

    /// Include a direct relation in both participants' histories.
    pub fn involves(&self, id: SessionRef) -> bool {
        match self {
            Self::ChatPosted { lead, .. } => *lead == id,
            Self::ChatDispatched { lead, session, .. }
            | Self::ChatWithdrawn { lead, session, .. } => *lead == id || *session == id,
            Self::ToolFinished { session, .. }
            | Self::WorkspaceChanged { session, .. }
            | Self::CheckFinished { session, .. }
            | Self::WorkspaceInterrupted { session, .. }
            | Self::Memory { session, .. } => *session == id,
            Self::MemoryIndexRebuilt { .. }
            | Self::PlanSubmitted { .. }
            | Self::PlanPrepared { .. }
            | Self::PlanControlled { .. }
            | Self::PlanUpdated { .. }
            | Self::ProfileRegistered { .. } => false,
            Self::NativeChild { session, .. }
            | Self::PlanAttempt { session, .. }
            | Self::PlanRejectedStep { session, .. } => *session == id,
            Self::RouteChanged { from, to, .. } | Self::MessageEvicted { from, to, .. } => {
                *from == id || *to == id
            }
            Self::SessionCreated {
                session, parent, ..
            } => *session == id || *parent == Some(id),
            Self::NativeBound { session, .. }
            | Self::NativeObserved { session, .. }
            | Self::PermissionResolved { session, .. }
            | Self::Transition { session, .. }
            | Self::TaskAssigned { session, .. }
            | Self::TaskFinished { session, .. }
            | Self::ProviderFailed { session, .. } => *session == id,
            Self::MessageQueued { from, to, .. }
            | Self::MessageAcknowledged { from, to, .. }
            | Self::MessageUnconfirmed { from, to, .. } => *from == id || *to == id,
        }
    }
}

/// Stable result types shared by clients and the daemon. Text is always untrusted.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Reply {
    ChatAccepted {
        lead: SessionRef,
        offset: u16,
        sessions: Vec<SessionRef>,
    },
    ChatWithdrawn {
        lead: SessionRef,
        offset: u16,
        session: SessionRef,
    },
    Chats {
        chats: Vec<ChatSummary>,
    },
    ChatPage {
        lead: SessionRef,
        total: u16,
        posts: Vec<ChatPost>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        team: Option<TeamView>,
    },
    Monitor {
        pid: u32,
        revision: u64,
        cursor: u64,
        profiles: std::collections::BTreeMap<ProfileId, String>,
        sessions: Vec<SessionStatus>,
    },
    EditorReady {
        session: SessionRef,
        turns: u32,
    },
    EditorPage {
        cwd: String,
        sessions: Vec<SessionRef>,
        next: Option<SessionRef>,
    },
    EditorActivity {
        session: SessionRef,
        task: TaskRef,
        activity: Vec<Activity>,
    },
    EditorObjective {
        session: SessionRef,
        offset: u32,
        plan: PlanRef,
        text: Text,
    },
    EditorEntry {
        session: SessionRef,
        offset: u32,
        task: TaskRef,
        text: Text,
        activity: Vec<Activity>,
    },
    Repository {
        repository: ProfileId,
        head: String,
        checks: Vec<String>,
        report: TreeReport,
    },
    Workspace {
        workspace: Worktree,
    },
    Workspaces {
        workspaces: Vec<Worktree>,
    },
    WorkspaceReport {
        task: TaskRef,
        report: TreeReport,
    },
    WorkspaceDiff {
        task: TaskRef,
        staged: String,
        unstaged: String,
        committed: String,
        truncated: bool,
    },
    Integration {
        task: TaskRef,
        base: String,
        source: String,
        destination: String,
        conflicts: Vec<String>,
        conflicted: bool,
        ready: bool,
    },
    Checked {
        task: TaskRef,
        evidence: Box<CheckResult>,
    },
    Evidence {
        task: TaskRef,
        checks: Vec<CheckResult>,
    },
    MemoryBound {
        session: SessionRef,
        space: Space,
    },
    Remembered {
        fact: FactRef,
        expires_at: u64,
    },
    Recalled {
        packet: Box<Packet>,
    },
    Compacted {
        fact: FactRef,
        expires_at: u64,
        sources: Vec<FactRef>,
    },
    MemoryGranted {
        fact: FactRef,
        to: SessionRef,
        expires_at: u64,
    },
    MemoryRevoked {
        fact: FactRef,
        to: SessionRef,
    },
    Forgotten {
        fact: FactRef,
    },
    Attached {
        task: TaskRef,
        facts: Vec<FactRef>,
    },
    Reindexed {
        facts: usize,
    },
    Memories {
        facts: Vec<FactInfo>,
        next: Option<FactRef>,
    },
    Submitted {
        plan: PlanRef,
    },
    Plans {
        plans: Vec<PlanSummary>,
    },
    Plan {
        plan: PlanRef,
        view: Box<PlanView>,
        attempts: Vec<Attempt>,
    },
    PlanControlled {
        plan: PlanRef,
        revision: u16,
        paused: bool,
    },
    PlanCancelled {
        plan: PlanRef,
    },
    Granted {
        from: SessionRef,
        to: SessionRef,
        expires_at: u64,
    },
    Revoked {
        from: SessionRef,
        to: SessionRef,
    },
    Grants {
        grants: Vec<Grant>,
    },
    Broadcast {
        correlation: RequestKey,
        messages: Vec<MessageRef>,
    },
    Delivery {
        delivery: Delivery,
    },
    Status {
        pid: u32,
        cursor: u64,
        sessions: usize,
        profiles: usize,
    },
    Stopping {},
    Discovered {
        profile: ProfileId,
        provider: Harness,
        version: String,
        sha256: String,
        pinned: bool,
    },
    NativeSessions {
        profile: ProfileId,
        ids: Vec<String>,
    },
    Inspection {
        session: SessionRef,
        task: Option<TaskRef>,
        running: bool,
        listening: bool,
        /// Correlates a live subscription. Confers no authority to decide.
        #[serde(skip_serializing_if = "Option::is_none")]
        listener: Option<RequestKey>,
        pending_approval: bool,
        observed: Box<Observation>,
        preview: Option<String>,
    },
    Steered {
        session: SessionRef,
        task: TaskRef,
    },
    InterruptRequested {
        session: SessionRef,
        task: TaskRef,
    },
    Approval {
        challenge: Box<Challenge>,
    },
    Decided {
        session: SessionRef,
        id: RequestKey,
        allow: bool,
    },
    ProviderCompleted {
        task: TaskRef,
        output: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subagents: Option<SubagentReport>,
    },
    Profiles {
        provider: String,
        adapters: std::collections::BTreeMap<ProfileId, String>,
        profiles: Vec<ProfileId>,
    },
    Registered {
        profile: ProfileId,
        provider: String,
    },
    Sessions {
        sessions: Vec<Session>,
    },
    Created {
        session: SessionRef,
    },
    Cancelled {
        session: SessionRef,
    },
    History {
        events: Vec<Event>,
        next: u64,
        head: u64,
    },
    Sent {
        message: MessageRef,
    },
    Assigned {
        task: TaskRef,
    },
    Completed {
        task: TaskRef,
        output: Text,
        acknowledged_through: Option<MessageRef>,
    },
}

impl Reply {
    /// Check the response kind and any echoed references before using a live or stored result.
    pub fn matches_call(&self, call: &Call) -> bool {
        match (call, self) {
            (
                Call::Chats {} | Call::DesktopChats {} | Call::DesktopTeams {},
                Self::Chats { chats },
            ) => chat::valid_summaries(chats),
            (
                Call::VerifyProfile { profile },
                Reply::Registered {
                    profile: actual, ..
                },
            ) => profile == actual,
            (
                Call::ChatHistory { lead, before },
                Self::ChatPage {
                    lead: id,
                    total,
                    posts,
                    ..
                },
            ) => {
                let end = before.unwrap_or(*total);
                lead == id
                    && end > 0
                    && end <= *total
                    && usize::from(*total) <= CHAT_POSTS
                    && posts.len() == usize::from(end).min(CHAT_PAGE)
                    && posts
                        .iter()
                        .rev()
                        .zip((0..end).rev())
                        .all(|(post, i)| post.offset == i)
            }
            (
                Call::ChatPost {
                    lead,
                    targets,
                    step,
                    ..
                },
                Self::ChatAccepted {
                    lead: id,
                    offset,
                    sessions,
                },
            ) => {
                lead.map_or_else(
                    || *offset == 0 && sessions.first() == Some(id),
                    |l| l == *id && *offset != 0,
                ) && sessions.len() == targets.len()
                    && if matches!(step, Some(TeamStep::Handoff { .. })) {
                        targets.is_empty()
                    } else {
                        (1..=CHAT_MEMBERS).contains(&targets.len())
                    }
                    && usize::from(*offset) < CHAT_POSTS
                    && sessions
                        .iter()
                        .collect::<std::collections::BTreeSet<_>>()
                        .len()
                        == sessions.len()
                    && targets
                        .iter()
                        .zip(sessions)
                        .all(|(target, s)| match target {
                            ChatTarget::Member { session } => session == s,
                            ChatTarget::Spawn { .. } | ChatTarget::Join { .. } => true,
                        })
            }
            (
                Call::ChatWithdraw {
                    lead,
                    offset,
                    session,
                    ..
                },
                Self::ChatWithdrawn {
                    lead: l,
                    offset: o,
                    session: s,
                },
            ) => (lead, offset, session) == (l, o, s),
            (Call::Monitor {}, Self::Monitor { .. }) => true,
            (Call::EditorNew { .. }, Self::EditorReady { turns: 0, .. }) => true,
            (Call::EditorOpen { session, .. }, Self::EditorReady { session: s, .. }) => {
                session == s
            }
            (Call::EditorList { .. }, Self::EditorPage { .. }) => true,
            (
                Call::EditorActivity { session, task, .. },
                Self::EditorActivity {
                    session: s,
                    task: t,
                    ..
                },
            ) => session == s && task == t,
            (
                Call::EditorHistory {
                    scope,
                    session,
                    offset,
                },
                Self::EditorEntry {
                    session: s,
                    offset: n,
                    ..
                },
            ) => scope.team.is_none() && session == s && offset == n,
            (
                Call::EditorHistory {
                    scope,
                    session,
                    offset,
                },
                Self::EditorObjective {
                    session: s,
                    offset: n,
                    ..
                },
            ) => scope.team.is_some() && session == s && offset == n,
            (Call::EditorSubmit { scope, .. }, Self::Submitted { .. }) => scope.team.is_some(),
            (Call::EditorPlan { scope, plan, .. }, Self::Plan { plan: actual, .. }) => {
                scope.team.is_some() && plan == actual
            }
            (
                Call::EditorRun { prompt, .. },
                Self::Completed { task, .. }
                | Self::ProviderCompleted {
                    task,
                    subagents: None,
                    ..
                },
            ) => prompt.task == *task,
            (Call::Repo { repository }, Self::Repository { repository: r, .. }) => repository == r,
            (Call::Workspaces {}, Self::Workspaces { .. }) => true,
            (
                Call::WorkspaceReserve {
                    task,
                    session,
                    repository,
                    ..
                },
                Self::Workspace { workspace },
            ) => {
                task == &workspace.task
                    && session == &workspace.session
                    && repository == &workspace.repository
            }
            (
                Call::WorkspaceCreate { task, .. }
                | Call::WorkspaceReconcile { task, .. }
                | Call::WorkspaceRetire { task, .. },
                Self::Workspace { workspace },
            ) => task == &workspace.task,
            (Call::WorkspaceInspect { task }, Self::WorkspaceReport { task: id, .. })
            | (Call::WorkspaceDiff { task }, Self::WorkspaceDiff { task: id, .. })
            | (Call::Integration { task }, Self::Integration { task: id, .. })
            | (Call::Evidence { task }, Self::Evidence { task: id, .. }) => task == id,
            (
                Call::Check {
                    task,
                    check,
                    revision,
                    ..
                }
                | Call::Feedback {
                    task,
                    check,
                    revision,
                    ..
                },
                Self::Checked { task: id, evidence },
            ) => task == id && check == &evidence.check && revision == &evidence.revision,
            (
                Call::MemoryBind { session, space, .. },
                Self::MemoryBound {
                    session: s,
                    space: p,
                },
            ) => session == s && space == p,
            (Call::MemoryGrant { fact, to, .. }, Self::MemoryGranted { fact: f, to: t, .. })
            | (Call::MemoryRevoke { fact, to, .. }, Self::MemoryRevoked { fact: f, to: t }) => {
                fact == f && to == t
            }
            (Call::Forget { fact, .. }, Self::Forgotten { fact: id }) => fact == id,
            (
                Call::Attach { task, facts, .. },
                Self::Attached {
                    task: t,
                    facts: ids,
                },
            ) => task == t && facts == ids,
            (Call::Compact { facts, .. }, Self::Compacted { sources, .. }) => {
                !sources.is_empty() && sources.iter().all(|id| facts.contains(id))
            }
            (Call::Remember { .. }, Self::Remembered { .. })
            | (Call::Recall { .. }, Self::Recalled { .. })
            | (Call::Memories { .. }, Self::Memories { .. })
            | (Call::Reindex { .. }, Self::Reindexed { .. })
            | (Call::Submit { .. } | Call::PreparePlan { .. }, Reply::Submitted { .. })
            | (Call::Plans {}, Reply::Plans { .. })
            | (Call::Grants {}, Reply::Grants { .. }) => true,
            (
                Call::ControlPlan {
                    plan,
                    revision,
                    paused,
                    ..
                },
                Reply::PlanControlled {
                    plan: id,
                    revision: next,
                    paused: state,
                },
            ) => plan == id && paused == state && revision.checked_add(1) == Some(*next),
            (Call::Plan { plan }, Reply::Plan { plan: id, .. })
            | (Call::CancelPlan { plan, .. }, Reply::PlanCancelled { plan: id }) => plan == id,
            (Call::Grant { from, to, .. }, Reply::Granted { from: a, to: b, .. })
            | (Call::Revoke { from, to, .. }, Reply::Revoked { from: a, to: b }) => {
                from == a && to == b
            }
            (
                Call::Broadcast {
                    key, recipients, ..
                },
                Reply::Broadcast {
                    correlation,
                    messages,
                },
            ) => key == correlation && recipients.len() == messages.len(),
            (Call::MessageStatus { message }, Reply::Delivery { delivery }) => {
                *message == delivery.message
            }
            (
                Call::Discover { profile },
                Reply::Discovered {
                    profile: actual, ..
                },
            )
            | (
                Call::NativeList { profile },
                Reply::NativeSessions {
                    profile: actual, ..
                },
            ) => profile == actual,
            (
                Call::Inspect { session },
                Reply::Inspection {
                    session: actual, ..
                },
            ) => session == actual,
            (
                Call::Interrupt { session, task },
                Reply::InterruptRequested {
                    session: actual,
                    task: id,
                },
            )
            | (
                Call::Steer { session, task, .. },
                Reply::Steered {
                    session: actual,
                    task: id,
                },
            ) => session == actual && task == id,
            (Call::Watch { session, .. }, Reply::Approval { challenge }) => {
                *session == challenge.session
            }
            (
                Call::Decide {
                    session, id, allow, ..
                },
                Reply::Decided {
                    session: actual,
                    id: returned,
                    allow: approved,
                },
            ) => session == actual && id == returned && allow == approved,
            (
                Call::Execute { task, .. } | Call::Result { task },
                Reply::ProviderCompleted {
                    task: actual,
                    subagents,
                    ..
                },
            ) => task == actual && subagents.is_none_or(SubagentReport::valid),
            (Call::Status {}, Reply::Status { pid, .. }) => *pid > 0,
            (Call::Stop {} | Call::StopIdle { .. }, Reply::Stopping {})
            | (Call::Profiles {}, Reply::Profiles { .. })
            | (Call::Sessions {}, Reply::Sessions { .. })
            | (Call::Create { .. }, Reply::Created { .. })
            | (Call::History { .. }, Reply::History { .. })
            | (Call::Send { .. }, Reply::Sent { .. })
            | (Call::Assign { .. }, Reply::Assigned { .. }) => true,
            (
                Call::Register {
                    profile, provider, ..
                },
                Reply::Registered {
                    profile: actual,
                    provider: adapter,
                },
            ) => profile == actual && provider == adapter,
            (
                Call::CancelAt { session, .. } | Call::Cancel { session, .. },
                Reply::Cancelled { session: actual },
            ) => session == actual,
            (
                Call::Execute { task, .. } | Call::Result { task },
                Reply::Completed { task: actual, .. },
            ) => task == actual,
            _ => false,
        }
    }
}
