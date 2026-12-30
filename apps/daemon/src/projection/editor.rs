//! Durable editor identity is a local session with immutable root, account and
//! tool grants. ACP request ids live on a connection and never address work.
mod team;
mod tools;
pub(super) use team::TeamPlan;
use team::{Selection, Team};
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    team: Option<Team>,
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
    profile: ProfileId,
    provider: Option<Binding>,
}

impl Permit {
    fn policy(&self) -> Result<Policy, Fault> {
        let selection = Selection::load(&self.data, &self.scope)?;
        if selection.digest != self.policy
            || !selection.profiles(&self.scope).contains(&&self.profile)
        {
            return Err(denied());
        }
        selection.authorize(&self.data, &self.profile, self.provider.as_ref())?;
        Ok(selection.workspace)
    }
    pub(crate) fn recheck(&self) -> Result<(), Fault> {
        self.policy().map(drop)
    }
}

impl Thread {
    fn turns(&self) -> usize {
        self.team.as_ref().map_or(self.entries.len(), Team::len)
    }

    fn members<'a>(&'a self, lead: &'a SessionRef) -> &'a [SessionRef] {
        self.team
            .as_ref()
            .map_or(std::slice::from_ref(lead), |t| &t.members)
    }
}

impl Catalog {
    fn owner(&self, member: SessionRef) -> Option<(SessionRef, &Thread)> {
        self.0
            .iter()
            .find(|(lead, t)| t.members(lead).contains(&member))
            .map(|(&lead, t)| (lead, t))
    }

    pub(super) fn turn_offset(&self, session: SessionRef, task: TaskRef) -> Option<usize> {
        self.0
            .get(&session)?
            .entries
            .iter()
            .position(|entry| entry.task == task)
    }

    pub(super) fn validate(&self, state: &Projection) -> Result<()> {
        let mut tasks = BTreeSet::new();
        let mut members = BTreeSet::new();
        let mut plans = BTreeSet::new();
        let tree = state.model.sessions();
        for (lead, thread) in &self.0 {
            ensure!(
                state.profile(state.session(*lead)?)? == thread.scope.profile
                    && thread.turns() <= TURN_LIMIT
                    && thread.team.is_some() == thread.scope.team.is_some()
                    && thread.tools.len() <= 16
                    && thread.tools.values().all(|digest| digest.len() == 64
                        && digest.bytes().all(|b| b.is_ascii_hexdigit())),
                "invalid editor binding"
            );
            for &session in thread.members(lead) {
                let id = state.session(session)?;
                ensure!(
                    members.insert(id)
                        && tree
                            .iter()
                            .any(|s| s.id == id && s.parent.is_none() && s.queued == 0)
                        && state.workspaces.key(session).is_none(),
                    "invalid editor owner"
                );
            }
            if let Some(team) = &thread.team {
                ensure!(
                    thread.entries.is_empty() && thread.tools.is_empty(),
                    "mixed editor modes"
                );
                team.validate(state, *lead, &mut plans, &mut tasks)?;
            }
            for entry in &thread.entries {
                ensure!(
                    entry.activity.len() <= 32
                        && !sensitive(entry.text.as_str())
                        && tasks.insert(entry.task)
                        && state.execution(entry.task)?.1 == *lead,
                    "invalid transcript reference"
                );
            }
        }
        ensure!(
            state
                .tasks
                .values()
                .all(|a| members.contains(&a.owner) == tasks.contains(&a.public))
                && !tree
                    .iter()
                    .any(|s| s.parent.is_some_and(|p| members.contains(&p)))
                && !state
                    .model
                    .grants()
                    .iter()
                    .any(|g| members.contains(&g.from) || members.contains(&g.to)),
            "invalid editor delegation"
        );
        state.validate_editor_plans(&plans)
    }
}

impl Projection {
    pub(super) fn is_editor(&self, session: SessionRef) -> bool {
        self.editors.owner(session).is_some()
    }

    pub(super) fn require_regular(&self, session: SessionRef) -> Result<(), Fault> {
        if self.chats.contains(session) {
            return Err(Fault::new(-32005, "Use the chat to address this session"));
        }
        if self.is_editor(session) {
            return Err(denied());
        }
        Ok(())
    }

    fn selection(
        &self,
        data: &Path,
        scope: &EditorScope,
        cwd: Option<&str>,
    ) -> Result<Selection, Fault> {
        let selection = Selection::load(data, scope)?;
        if cwd.is_some_and(|path| selection.workspace.root.to_str() != Some(path)) {
            return Err(denied());
        }
        for profile in selection.profiles(scope) {
            if !self.model.profiles().contains_key(profile) {
                return Err(denied());
            }
            selection.authorize(data, profile, self.bindings.get(profile))?;
        }
        Ok(selection)
    }

    fn selected_thread(
        &self,
        scope: &EditorScope,
        session: SessionRef,
        selection: &Selection,
    ) -> Result<&Thread, Fault> {
        let thread = self.editors.0.get(&session).ok_or_else(denied)?;
        let members = thread.members(&session);
        let labels = selection.profiles(scope);
        if &thread.scope != scope
            || thread.policy != selection.digest
            || members.len() != labels.len()
        {
            return Err(denied());
        }
        for (&member, label) in members.iter().zip(labels) {
            if &self.profile(self.session(member)?)? != label {
                return Err(denied());
            }
        }
        Ok(thread)
    }

    fn thread(
        &self,
        data: &Path,
        scope: &EditorScope,
        session: SessionRef,
    ) -> Result<&Thread, Fault> {
        let selection = self.selection(data, scope, None)?;
        let thread = self.selected_thread(scope, session, &selection)?;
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
            (Call::EditorSubmit { scope, session, .. }, _) => {
                self.thread(data, scope, *session)?;
            }
            (Call::Execute { session, .. }, _) => {
                if let Some((lead, owner)) = self.editors.owner(*session) {
                    self.thread(data, &owner.scope, lead)?;
                }
            }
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
        let selection = self.selection(data, &scope, Some(&cwd))?;
        if selection.team.is_some() {
            if !servers.is_empty() {
                return Err(denied());
            }
            self.plan_capacity()?;
        }
        let tools = tools::select(data, &scope, &servers)?;
        let mut members = Vec::new();
        for profile in selection.profiles(&scope) {
            let Action::Complete(Reply::Created { session }) = self.apply(Call::Create {
                key,
                profile: profile.clone(),
                parent: None,
            })?
            else {
                return Err(Fault::internal());
            };
            members.push(session);
        }
        let session = members[0];
        self.editors.0.insert(
            session,
            Thread {
                scope,
                policy: selection.digest,
                tools,
                entries: Vec::new(),
                team: selection.team.map(|_| Team::new(members)),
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
                let selection = self.selection(data, &scope, Some(&cwd))?;
                let thread = self.selected_thread(&scope, session, &selection)?;
                if tools::select(data, &scope, &servers)? != thread.tools {
                    return Err(denied());
                }
                Ok(Reply::EditorReady {
                    session,
                    turns: thread.turns() as u32,
                })
            }
            Call::EditorList { scope, cwd, after } => {
                let selection = self.selection(data, &scope, cwd.as_deref())?;
                let root = selection
                    .workspace
                    .root
                    .to_str()
                    .ok_or_else(denied)?
                    .to_owned();
                let mut visible = self.sessions.values().rev().copied().filter(|s| {
                    self.selected_thread(&scope, *s, &selection)
                        .is_ok_and(|thread| tools::recheck(data, &scope, &thread.tools).is_ok())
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
            Call::EditorPlan {
                session,
                scope,
                plan,
            } => {
                let thread = self.thread(data, &scope, session)?;
                if !thread.team.as_ref().is_some_and(|team| team.contains(plan)) {
                    return Err(denied());
                }
                self.plan(plan)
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
                let thread = self.thread(data, &scope, session)?;
                if let Some(team) = &thread.team {
                    return team.history(session, offset);
                }
                let entry = thread.entries.get(offset as usize).ok_or_else(missing)?;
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
        if thread.team.is_some() {
            return Err(denied());
        }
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
            profile: thread.scope.profile.clone(),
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
