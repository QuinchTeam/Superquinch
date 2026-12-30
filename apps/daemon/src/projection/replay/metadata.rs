//! Metadata precedes coordinator events within a commit. Check references
//! against the validated checkpoint, including same-commit assignments.
use super::*;
use superquinch_protocol::{Attempt, FactRef, MemoryAction as ActionKind, WorktreeState};

#[derive(Default)]
pub(super) struct Evidence {
    facts: BTreeMap<FactRef, (SessionRef, Option<TaskRef>)>,
    plans: BTreeMap<PlanRef, Graph>,
    routes: BTreeMap<(SessionRef, SessionRef), u64>,
    native: BTreeMap<SessionRef, String>,
    trees: BTreeMap<TaskRef, WorktreeState>,
}

struct Graph {
    tasks: usize,
    done: bool,
    attempts: Vec<Attempt>,
    claims: usize,
    controls: usize,
}

impl Graph {
    fn control(&mut self, item: &Scheduled, revision: u16, paused: bool) -> Result<()> {
        // Bind each change to its position relative to all claims, including
        // claims rejected before a provider was ever started.
        ensure!(
            !self.done
                && item.control_history().nth(self.controls)
                    == Some((revision, paused, self.claims)),
            "invalid plan control"
        );
        self.controls += 1;
        Ok(())
    }

    fn claim(
        &mut self,
        item: &Scheduled,
        session: SessionRef,
        label: &str,
        dispatched: Option<u8>,
    ) -> Result<()> {
        ensure!(
            !self.done
                && self.controls.is_multiple_of(2)
                && self.claims < plans::ATTEMPT_LIMIT
                && item.matches_claim(self.claims, label, session, dispatched),
            "unexpected plan claim"
        );
        self.claims += 1;
        Ok(())
    }
}

fn owner(state: &Projection, session: SessionRef, task: TaskRef) -> Result<()> {
    ensure!(
        state.tasks[&state.task(task)?].owner == state.session(session)?,
        "wrong event task owner"
    );
    Ok(())
}

impl Evidence {
    pub(super) async fn interrupted(
        &mut self,
        state: &Projection,
        store: &Store,
        id: &str,
        session: SessionRef,
        task: TaskRef,
        code: i32,
    ) -> Result<()> {
        owner(state, session, task)?;
        let Some(previous) = self.trees.get_mut(&task) else {
            // A failed initial reservation never installs a lease.
            return Ok(());
        };
        if code == -32034 {
            *previous = WorktreeState::Uncertain;
        } else if *previous == WorktreeState::Reserved {
            // Both calls can fail with the same code. Only create was
            // authorized to install a checkout. Old journals retain the
            // exact command digest even though the event omits the verb.
            let key = id.parse().ok().context("invalid workspace request key")?;
            let digest = store
                .lookup(id)
                .await?
                .context("missing workspace receipt")?
                .fingerprint;
            if digest == fingerprint(&Call::WorkspaceCreate { key, task })? {
                *previous = WorktreeState::Uncertain;
            } else {
                ensure!(
                    digest == fingerprint(&Call::WorkspaceReconcile { key, task })?,
                    "invalid operation on reserved workspace"
                );
            }
        }
        Ok(())
    }

    pub(super) fn observe(&mut self, state: &Projection, key: &str, change: Change) -> Result<()> {
        use Change::*;
        match change {
            Memory {
                session,
                task,
                fact,
                action,
            } => {
                state.session(session)?;
                if let Some(task) = task {
                    owner(state, session, task)?;
                }
                match (action, fact) {
                    (ActionKind::Bound, None) if task.is_none() => (),
                    (ActionKind::Added | ActionKind::Compacted, Some(id)) => ensure!(
                        self.facts.len() < 256 && self.facts.insert(id, (session, task)).is_none(),
                        "duplicate or excessive fact"
                    ),
                    (
                        ActionKind::Forgotten | ActionKind::Expired | ActionKind::Invalidated,
                        Some(id),
                    ) => ensure!(
                        self.facts.remove(&id) == Some((session, task)),
                        "missing fact at erasure"
                    ),
                    (
                        ActionKind::Granted
                        | ActionKind::Revoked
                        | ActionKind::Attached
                        | ActionKind::Selected,
                        Some(id),
                    ) => ensure!(self.facts.contains_key(&id), "missing fact reference"),
                    _ => bail!("invalid fact event"),
                }
            }
            MemoryIndexRebuilt { facts } => {
                ensure!(self.facts.len() == facts, "invalid index size")
            }
            PlanSubmitted { plan, tasks } | PlanPrepared { plan, tasks } => {
                let item = state.plans.get(&plan).context("unknown plan")?;
                let mut graph = Graph {
                    tasks,
                    done: false,
                    attempts: vec![],
                    claims: 0,
                    controls: 0,
                };
                if matches!(change, PlanPrepared { .. }) {
                    graph.control(item, 1, true)?;
                }
                ensure!(self.plans.insert(plan, graph).is_none(), "duplicate plan");
            }
            PlanControlled {
                plan,
                revision,
                paused,
                guard,
            } => {
                let graph = self.plans.get_mut(&plan).context("unknown plan")?;
                let scheduled = state.plans.get(&plan).context("unknown checkpoint plan")?;
                ensure!(
                    guard.is_none_or(|g| scheduled.includes(g.session)),
                    "control for unrelated session"
                );
                graph.control(scheduled, revision, paused)?;
            }
            PlanUpdated { plan, done } => {
                let graph = self.plans.get_mut(&plan).context("unknown plan")?;
                ensure!(!graph.done || done, "reopened plan");
                graph.done = done;
            }
            PlanAttempt {
                plan,
                session,
                task,
                label,
                attempt,
            } => {
                let graph = self.plans.get_mut(&plan).context("unknown plan")?;
                let item = state.plans.get(&plan).context("unknown checkpoint plan")?;
                graph.claim(item, session, &label, Some(attempt))?;
                let (execution, actor) = state.execution(task)?;
                ensure!(
                    execution.to_string() == key && actor == session,
                    "unexpected plan attempt"
                );
                graph.attempts.push(Attempt {
                    label,
                    attempt,
                    session,
                    task,
                });
            }
            PlanRejectedStep {
                plan,
                session,
                label,
                ..
            } => {
                let item = state.plans.get(&plan).context("unknown checkpoint plan")?;
                let graph = self.plans.get_mut(&plan).context("unknown plan")?;
                graph.claim(item, session, &label, None)?;
            }
            RouteChanged {
                from,
                to,
                expires_at,
            } => {
                state.session(from)?;
                state.session(to)?;
                if let Some(expiry) = expires_at {
                    self.routes.insert((from, to), expiry);
                } else {
                    self.routes.remove(&(from, to));
                }
            }
            NativeBound {
                session,
                task,
                native_id,
            } => {
                owner(state, session, task)?;
                ensure!(
                    state
                        .observation(state.session(session)?)
                        .native_id
                        .as_ref()
                        == Some(&native_id),
                    "changed native binding"
                );
                self.native.insert(session, native_id);
            }
            WorkspaceChanged {
                session,
                task,
                state: next,
            } => {
                owner(state, session, task)?;
                let before = self.trees.insert(task, next);
                ensure!(
                    before.is_none() == (next == WorktreeState::Reserved)
                        && before != Some(WorktreeState::Retired),
                    "invalid reservation history"
                );
            }
            CheckFinished { session, task, .. } => {
                owner(state, session, task)?;
                ensure!(
                    self.trees.get(&task) == Some(&WorktreeState::Ready),
                    "check outside checkout"
                );
            }
            NativeObserved { session, task, .. }
            | NativeChild { session, task, .. }
            | ToolFinished { session, task, .. }
            | PermissionResolved { session, task, .. } => {
                let (execution, actor) = state.execution(task)?;
                ensure!(
                    execution.to_string() == key && actor == session,
                    "unexpected adapter event"
                );
            }
            _ => bail!("unhandled metadata event"),
        }
        Ok(())
    }

    pub(super) fn check(&self, state: &Projection) -> Result<()> {
        ensure!(
            self.facts
                .iter()
                .map(|(&id, &(owner, task))| (id, owner, task))
                .eq(state.memory.origins()),
            "invalid memory history"
        );
        ensure!(
            self.plans.len() == state.plans.len(),
            "incomplete plan history"
        );
        for (&id, expected) in &self.plans {
            let Reply::Plan { view, attempts, .. } = state.plan(id)? else {
                bail!("invalid plan view");
            };
            ensure!(
                view.tasks.len() == expected.tasks
                    && view.done == expected.done
                    && attempts == expected.attempts
                    && view
                        .tasks
                        .iter()
                        .map(|n| usize::from(n.attempts))
                        .sum::<usize>()
                        == expected.claims
                    && state.plans[&id].control_history().count() == expected.controls,
                "inconsistent plan history"
            );
        }
        // Closing a subtree can implicitly remove grants. Every surviving
        // grant must still have matching, unrevoked historical authority.
        for g in state.model.grants() {
            ensure!(
                self.routes
                    .get(&(state.sessions[&g.from], state.sessions[&g.to]))
                    == Some(&g.expires_at),
                "grant absent or revoked in history"
            );
        }
        for (id, value) in &state.observed {
            ensure!(
                self.native.get(&state.sessions[id]) == value.native_id.as_ref(),
                "missing native binding"
            );
        }
        let Reply::Workspaces { workspaces } = state.list_workspaces() else {
            bail!("invalid workspace view");
        };
        ensure!(
            self.trees.len() == workspaces.len()
                && workspaces
                    .iter()
                    .all(|w| self.trees.get(&w.task) == Some(&w.state)),
            "inconsistent workspace history"
        );
        Ok(())
    }
}
