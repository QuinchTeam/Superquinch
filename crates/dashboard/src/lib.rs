//! A shared local observer. No presentation surface handles RPC keys, launch
//! authority or approval digests. Failed controls are never replayed.
#![forbid(unsafe_code)]

mod chat;
pub use chat::{
    Agent, ChatAction, ChatReceipt, Conversation, Conversations, Delivery, Member, Post,
};
mod control;
mod history;
mod project;
mod view;

pub use view::*;

use std::{collections::BTreeMap, path::PathBuf, time::Duration};
use superquinch_core::ProfileId;
use superquinch_ipc::DataDir;
use superquinch_protocol::{Call, Reply, SessionRef, SessionStatus, WorktreeState};
use tokio::{
    sync::{Mutex, Semaphore},
    time::timeout,
};

use control::Listener;

const INVALID: &str = "Invalid dashboard response";
const STALE: &str = "Selection changed or expired. Refresh before acting";
const UNAVAILABLE: &str = "Cannot open the private state directory. Check --data-dir";
const READ_LIMIT: Duration = Duration::from_secs(5);

#[derive(Default)]
struct State {
    selection: Option<(u32, SessionRef)>,
    history: history::Window,
    listener: Option<Listener>,
    facts: Option<project::Facts>,
}

impl State {
    fn clear(&mut self) {
        *self = Self::default();
    }
}

pub struct Dashboard {
    path: Option<PathBuf>,
    state: Mutex<State>,
    chat: Mutex<chat::Window>,
    controls: Semaphore,
    reads: Semaphore,
    patches: Semaphore,
}

struct Frame {
    pid: u32,
    revision: u64,
    cursor: u64,
    profiles: BTreeMap<ProfileId, String>,
    sessions: Vec<SessionStatus>,
}

async fn call(data: &DataDir, call: Call) -> Result<Reply, String> {
    superquinch_client::request(data, call).await.map_err(|e| {
        if e.request_key.is_some() || matches!(e.fault.code, -32092..=-32090 | -32603) {
            return "Lost contact with the daemon. Refresh and inspect the outcome before retrying"
                .into();
        }
        format!("{} ({})", project::safe(&e.fault.message), e.fault.code)
    })
}

async fn frame(data: &DataDir) -> Result<Frame, String> {
    let Reply::Monitor {
        pid,
        revision,
        cursor,
        profiles,
        sessions,
    } = call(data, Call::Monitor {}).await?
    else {
        return Err(INVALID.into());
    };
    Ok(Frame {
        pid,
        revision,
        cursor,
        profiles,
        sessions,
    })
}

impl Dashboard {
    pub fn new(path: Option<PathBuf>) -> Self {
        Self {
            path: path.or_else(superquinch_client::default_directory),
            state: Mutex::new(State::default()),
            chat: Mutex::default(),
            controls: Semaphore::new(1),
            reads: Semaphore::new(1),
            patches: Semaphore::new(1),
        }
    }

    fn connect(&self) -> Result<DataDir, String> {
        let path = self.path.as_ref().ok_or(UNAVAILABLE)?;
        DataDir::open(path).map_err(|_| UNAVAILABLE.into())
    }

    /// Read one bounded snapshot. Waiting for a slow renderer never holds the
    /// daemon's mailbox. Reconnect starts a new approval and event context.
    pub async fn read(&self, selected: Option<String>) -> Result<Snapshot, String> {
        let _permit = self
            .reads
            .try_acquire()
            .map_err(|_| "Refresh already in progress")?;
        let mut state = timeout(READ_LIMIT, self.state.lock())
            .await
            .map_err(|_| "Dashboard busy")?;
        let result = timeout(READ_LIMIT, self.refresh(&mut state, selected))
            .await
            .unwrap_or_else(|_| Err("Dashboard refresh timed out".into()));
        if result.is_err() {
            state.clear();
        }
        result
    }

    async fn refresh(
        &self,
        state: &mut State,
        selected: Option<String>,
    ) -> Result<Snapshot, String> {
        let data = self.connect()?;
        control::harvest(state)?;
        let raw = frame(&data).await?;
        let sessions = project::tree(&raw)?;
        let target = match selected {
            Some(text) => {
                let id = control::session(&text)?;
                raw.sessions
                    .iter()
                    .find(|s| s.session.id == id)
                    .or(raw.sessions.first())
            }
            None => raw.sessions.first(),
        };
        let selection = target.map(|item| (raw.pid, item.session.id));
        if selection != state.selection || raw.cursor < state.history.cursor() {
            state.clear();
            state.selection = selection;
        }
        let id = selection.map(|(_, id)| id);
        state.history.update(&data, id, raw.cursor).await?;
        let detail = if let Some(row) = target {
            match &mut state.facts {
                Some(facts) if facts.revision == raw.revision => {
                    facts.refresh_control(&data).await?
                }
                _ => state.facts = Some(project::facts(&data, row.session.id, raw.revision).await?),
            }
            let facts = state.facts.as_ref().ok_or(INVALID)?;
            let mut detail = project::detail(&data, row, facts).await?;
            control::review(state, row, &mut detail)?;
            Some(detail)
        } else {
            None
        };
        let profiles = raw
            .profiles
            .iter()
            .map(|(name, provider)| Profile {
                name: project::safe(&name.to_string()),
                provider: project::safe(provider),
            })
            .collect();
        Ok(Snapshot {
            brand: project::safe(option_env!("SUPERQUINCH_BRAND").unwrap_or("Superquinch")),
            pid: raw.pid,
            cursor: raw.cursor,
            profiles,
            sessions,
            selected: detail,
            events: state.history.events(),
            earlier: state.history.earlier(),
        })
    }

    /// Read a patch on demand for a workspace already visible to the selected
    /// owner. Never let the UI choose an arbitrary path or command.
    pub async fn diff(&self, session: String, task: String) -> Result<Patch, String> {
        let _permit = self
            .patches
            .try_acquire()
            .map_err(|_| "Diff already in progress")?;
        timeout(Duration::from_secs(30), self.read_diff(session, task))
            .await
            .map_err(|_| "Diff timed out")?
    }

    async fn read_diff(&self, session: String, task: String) -> Result<Patch, String> {
        let id = control::session(&session)?;
        let task_id = control::task(&task)?;
        let data = self.connect()?;
        let pid = {
            let state = self.state.lock().await;
            let (pid, selected) = state.selection.ok_or(STALE)?;
            if selected != id
                || !state
                    .facts
                    .as_ref()
                    .is_some_and(|f| f.workspaces.iter().any(|w| w.can_diff && w.task == task))
            {
                return Err(STALE.into());
            }
            pid
        };
        let Reply::Workspaces { workspaces } = call(&data, Call::Workspaces {}).await? else {
            return Err(INVALID.into());
        };
        if !workspaces.iter().any(|w| {
            w.session == id && w.task == task_id && w.state == WorktreeState::Ready && !w.busy
        }) {
            return Err(STALE.into());
        }
        let Reply::WorkspaceDiff {
            staged,
            unstaged,
            committed,
            truncated,
            ..
        } = call(&data, Call::WorkspaceDiff { task: task_id }).await?
        else {
            return Err(INVALID.into());
        };
        if self.state.lock().await.selection != Some((pid, id)) || frame(&data).await?.pid != pid {
            return Err(STALE.into());
        }
        Ok(Patch {
            session,
            task,
            staged: project::patch(&staged),
            unstaged: project::patch(&unstaged),
            committed: project::patch(&committed),
            truncated,
        })
    }
}
