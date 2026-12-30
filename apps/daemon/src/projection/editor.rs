//! Durable editor identity is a local session with immutable root, account and
//! tool grants. ACP request ids live on a connection and never address work.
mod tools;
pub(crate) use tools::Invocation;

use super::*;
use std::path::{Path, PathBuf};
use superquinch_core::{Text, sensitive};
use superquinch_protocol::{EditorPrompt, EditorScope, ServerSpec};
use workspace::Policy;

const PAGE: usize = 16;
const TURN_LIMIT: usize = 64;

fn denied() -> Fault {
    Fault::new(
        -32005,
        "Editor session denied. Check approved repository, profile and server policy",
    )
}
fn limit() -> Fault {
    Fault::new(
        -32006,
        "Editor transcript limit reached. Start a new session",
    )
}

#[derive(Default, Clone, Serialize, Deserialize)]
pub(super) struct Catalog(BTreeMap<SessionRef, Thread>);

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Thread {
    scope: EditorScope,
    policy: [u8; 32],
    tools: BTreeMap<String, String>,
    entries: Vec<Entry>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    task: TaskRef,
    text: Text,
    activity: Vec<Activity>,
}

/// Recheck private authority at external boundaries, including decisions that
/// waited on a human. No executable name or auth material lives in a transcript.
#[derive(Clone)]
pub(crate) struct Permit {
    data: PathBuf,
    scope: EditorScope,
    policy: [u8; 32],
    provider: Option<Binding>,
}

impl Permit {
    fn policy(&self) -> Result<Policy, Fault> {
        let p = Policy::load(&self.data, &self.scope.repository).map_err(|_| denied())?;
        if p.digest().map_err(|_| denied())? != self.policy
            || !p.profiles.contains(&self.scope.profile)
        {
            return Err(denied());
        }
        if let Some(provider) = &self.provider {
            let current = policy::Profile::load(&self.data, &self.scope.profile)?;
            if current.binding()? != *provider || current.workspace != p.root {
                return Err(denied());
            }
        }
        Ok(p)
    }
    pub(crate) fn recheck(&self) -> Result<(), Fault> {
        self.policy().map(drop)
    }
}

impl Catalog {
    pub(super) fn validate(&self, state: &Projection) -> Result<()> {
        let mut tasks = BTreeSet::new();
        for (&session, thread) in &self.0 {
            let id = state.session(session)?;
            ensure!(
                state.profile(id)? == thread.scope.profile
                    && thread.entries.len() <= TURN_LIMIT
                    && thread.tools.len() <= 16
                    && thread.tools.values().all(|digest| digest.len() == 64
                        && digest.bytes().all(|b| b.is_ascii_hexdigit())),
                "invalid editor binding"
            );
            ensure!(
                state
                    .model
                    .sessions()
                    .iter()
                    .any(|s| s.id == id && s.parent.is_none() && s.queued == 0)
                    && state.tasks.values().filter(|t| t.owner == id).count()
                        == thread.entries.len(),
                "invalid editor owner"
            );
            for entry in &thread.entries {
                ensure!(
                    entry.activity.len() <= 32
                        && !sensitive(entry.text.as_str())
                        && tasks.insert(entry.task)
                        && state.execution(entry.task)?.1 == session,
                    "invalid transcript reference"
                );
            }
        }
        Ok(())
    }
}

impl Projection {
    pub(super) fn require_regular(&self, session: SessionRef) -> Result<(), Fault> {
        if self.editors.0.contains_key(&session) {
            return Err(denied());
        }
        Ok(())
    }
    fn selection(
        &self,
        data: &Path,
        scope: &EditorScope,
        cwd: Option<&str>,
    ) -> Result<Policy, Fault> {
        let policy = Policy::load(data, &scope.repository).map_err(|_| denied())?;
        if !policy.profiles.contains(&scope.profile)
            || !self.model.profiles().contains_key(&scope.profile)
            || cwd.is_some_and(|path| policy.root.to_str() != Some(path))
        {
            return Err(denied());
        }
        if let Some(binding) = self.binding(&scope.profile) {
            let profile = policy::Profile::load(data, &scope.profile)?;
            if profile.workspace != policy.root || profile.binding()? != binding {
                return Err(denied());
            }
        }
        Ok(policy)
    }

    fn thread(
        &self,
        data: &Path,
        scope: &EditorScope,
        session: SessionRef,
    ) -> Result<&Thread, Fault> {
        let policy = self.selection(data, scope, None)?;
        let thread = self.editors.0.get(&session).ok_or_else(denied)?;
        if &thread.scope != scope || thread.policy != policy.digest().map_err(|_| denied())? {
            return Err(denied());
        }
        tools::recheck(data, scope, &thread.tools)?;
        Ok(thread)
    }

    /// An idempotency key avoids duplicate execution. It cannot restore a
    /// revoked workspace or tool grant, including for a finished result.
    pub(crate) fn authorize_receipt(
        &self,
        data: &Path,
        call: &Call,
        outcome: &Outcome,
    ) -> Result<(), Fault> {
        match (call, outcome) {
            (Call::EditorRun { prompt, .. }, _) => {
                self.thread(data, &prompt.scope, prompt.session)?;
            }
            (
                Call::EditorNew { scope, .. },
                Outcome::Result(Reply::EditorReady { session, .. }),
            ) => {
                self.thread(data, scope, *session)?;
            }
            _ => (),
        }
        Ok(())
    }

    pub(crate) fn editor_new(
        &mut self,
        data: &Path,
        key: RequestKey,
        scope: EditorScope,
        cwd: String,
        servers: Vec<ServerSpec>,
    ) -> Result<Action, Fault> {
        let policy = self
            .selection(data, &scope, Some(&cwd))?
            .digest()
            .map_err(|_| denied())?;
        let tools = tools::select(data, &scope, &servers)?;
        let Action::Complete(Reply::Created { session }) = self.apply(Call::Create {
            key,
            profile: scope.profile.clone(),
            parent: None,
        })?
        else {
            return Err(Fault::internal());
        };
        self.editors.0.insert(
            session,
            Thread {
                scope,
                policy,
                tools,
                entries: Vec::new(),
            },
        );
        Ok(Action::Complete(Reply::EditorReady { session, turns: 0 }))
    }

    pub(crate) fn editor_read(&self, data: &Path, call: Call) -> Result<Reply, Fault> {
        match call {
            Call::EditorOpen {
                session,
                scope,
                cwd,
                servers,
            } => {
                self.selection(data, &scope, Some(&cwd))?;
                let thread = self.thread(data, &scope, session)?;
                if tools::select(data, &scope, &servers)? != thread.tools {
                    return Err(denied());
                }
                Ok(Reply::EditorReady {
                    session,
                    turns: thread.entries.len() as u32,
                })
            }
            Call::EditorList { scope, cwd, after } => {
                let policy = self.selection(data, &scope, cwd.as_deref())?;
                let root = policy.root.to_str().ok_or_else(denied)?.to_owned();
                let digest = policy.digest().map_err(|_| denied())?;
                let mut visible = self.sessions.values().rev().copied().filter(|s| {
                    self.editors.0.get(s).is_some_and(|t| {
                        t.scope == scope
                            && t.policy == digest
                            && tools::recheck(data, &scope, &t.tools).is_ok()
                    })
                });
                if let Some(id) = after
                    && !visible.any(|s| s == id)
                {
                    return Err(Fault::invalid_params());
                }
                let sessions: Vec<_> = visible.by_ref().take(PAGE).collect();
                let next = visible.next().and_then(|_| sessions.last().copied());
                Ok(Reply::EditorPage {
                    cwd: root,
                    sessions,
                    next,
                })
            }
            Call::EditorActivity {
                session,
                scope,
                task,
            } => {
                let entry = self
                    .thread(data, &scope, session)?
                    .entries
                    .iter()
                    .find(|e| e.task == task)
                    .ok_or_else(missing)?;
                Ok(Reply::EditorActivity {
                    session,
                    task,
                    activity: entry.activity.clone(),
                })
            }
            Call::EditorHistory {
                session,
                scope,
                offset,
            } => {
                let entry = self
                    .thread(data, &scope, session)?
                    .entries
                    .get(offset as usize)
                    .ok_or_else(missing)?;
                Ok(Reply::EditorEntry {
                    session,
                    offset,
                    task: entry.task,
                    text: entry.text.clone(),
                    activity: entry.activity.clone(),
                })
            }
            _ => Err(Fault::invalid_params()),
        }
    }

    pub(crate) fn editor_turn(
        &mut self,
        data: &Path,
        key: RequestKey,
        prompt: EditorPrompt,
    ) -> Result<Action, Fault> {
        let EditorPrompt {
            scope,
            session,
            task,
            text,
        } = prompt;
        let thread = self.thread(data, &scope, session)?;
        if thread.entries.len() >= TURN_LIMIT {
            return Err(limit());
        }
        if self.task(task).is_ok() || sensitive(text.as_str()) {
            return Err(denied());
        }
        self.unreserved(session)?;
        let instruction = if text.as_str().starts_with("/mcp ") {
            // Admission validates arguments and rechecks authority before
            // committing this candidate or asking the user for a decision.
            Text::new("mcp").map_err(|_| Fault::internal())?
        } else if self.binding(&scope.profile).is_none() {
            Text::new(superquinch_fake::COUNT).map_err(|_| Fault::internal())?
        } else {
            text.clone()
        };
        let id = self
            .model
            .assign(self.session(session)?, instruction)
            .map_err(domain)?;
        self.tasks.insert(
            id,
            Assignment {
                public: task,
                owner: self.session(session)?,
                execution: None,
            },
        );
        let thread = self.editors.0.get_mut(&session).ok_or_else(denied)?;
        thread.entries.push(Entry {
            task,
            text,
            activity: Vec::new(),
        });
        self.begin(key, session, task, now_ms() / 1000)
            .map(Action::Start)
    }

    pub(crate) fn record_editor_activity(
        &mut self,
        session: SessionRef,
        task: TaskRef,
        activity: &[Activity],
    ) {
        if let Some(entry) = self
            .editors
            .0
            .get_mut(&session)
            .and_then(|thread| thread.entries.last_mut())
            .filter(|e| e.task == task)
        {
            entry.activity = activity.to_vec();
        }
    }

    pub(crate) fn execution_request(
        &self,
        key: RequestKey,
        session: SessionRef,
        task: TaskRef,
    ) -> Call {
        if let Some(thread) = self.editors.0.get(&session)
            && let Some(entry) = thread.entries.iter().find(|e| e.task == task)
        {
            Call::EditorRun {
                key,
                prompt: Box::new(EditorPrompt {
                    scope: thread.scope.clone(),
                    session,
                    task,
                    text: entry.text.clone(),
                }),
            }
        } else {
            Call::Execute { key, session, task }
        }
    }

    pub(crate) fn editor_dispatch(
        &self,
        data: &Path,
        session: SessionRef,
        task: TaskRef,
    ) -> Result<Option<Dispatch>, Fault> {
        let Some(thread) = self.editors.0.get(&session) else {
            return Ok(None);
        };
        tools::recheck(data, &thread.scope, &thread.tools)?;
        let entry = thread
            .entries
            .last()
            .filter(|e| e.task == task)
            .ok_or_else(denied)?;
        let provider = self.binding(&thread.scope.profile);
        let permit = Permit {
            data: data.into(),
            scope: thread.scope.clone(),
            provider,
            policy: thread.policy,
        };
        permit.recheck()?;
        let tool = tools::prepare(data, thread, &entry.text)?;
        let context = (tool.is_none() && permit.provider.is_none()).then(|| entry.text.clone());
        Ok(Some(Dispatch {
            permit,
            context,
            tool,
        }))
    }
}

pub(crate) struct Dispatch {
    pub(crate) permit: Permit,
    pub(crate) context: Option<Text>,
    pub(crate) tool: Option<Invocation>,
}
