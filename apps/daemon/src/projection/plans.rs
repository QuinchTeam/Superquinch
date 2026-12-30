//! Bind verified local session authority to a pure scheduler. This module never
//! performs provider I/O. Its candidate state becomes visible only on commit.
use super::*;
use superquinch_core::{SessionState, Text};
use superquinch_protocol::{Attempt, PlanGuard, PlanSpec, PlanSummary, TaskState};
use superquinch_scheduler::{Claim, Meter, Outcome as End, Owner, Plan};

const PLAN_LIMIT: usize = 16;
// A single plan status, including all prior task references, fits one frame.
pub(super) const ATTEMPT_LIMIT: usize = 80;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Scheduled {
    plan: Plan,
    attempts: Vec<Attempt>,
}

impl Scheduled {
    pub(super) fn spec(&self) -> &PlanSpec {
        self.plan.spec()
    }
    pub(super) fn control_history(&self) -> impl Iterator<Item = (u16, bool, usize)> + '_ {
        self.plan.control_history()
    }
    pub(super) fn matches_claim(
        &self,
        ordinal: usize,
        label: &str,
        session: SessionRef,
        dispatched: Option<u8>,
    ) -> bool {
        let Some((name, owner, attempt)) = self.plan.claim_history().nth(ordinal) else {
            return false;
        };
        name == label
            && owner == session.to_string()
            && match dispatched {
                Some(number) => number == attempt,
                None => !self
                    .attempts
                    .iter()
                    .any(|a| a.label == name && a.attempt == attempt),
            }
    }
    pub(super) fn includes(&self, session: SessionRef) -> bool {
        let id = session.to_string();
        self.plan.owners().iter().any(|owner| owner.session == id)
    }
    pub(super) fn attempts(&self) -> &[Attempt] {
        &self.attempts
    }
}

pub(crate) struct Dispatch {
    pub(crate) plan: PlanRef,
    pub(crate) claim: Claim,
    pub(crate) session: SessionRef,
    pub(crate) inputs: Vec<Attempt>,
}

pub(crate) enum Step {
    Idle,
    Updated,
    Run(Dispatch),
}

fn invalid() -> Fault {
    Fault::new(
        -32020,
        "Invalid task graph, session binding, join, timing or budget",
    )
}
fn busy() -> Fault {
    Fault::new(
        -32009,
        "Session tree reserved. Inspect active plans and tasks",
    )
}
fn canonical(value: &str) -> Result<SessionRef, Fault> {
    let id = value.parse::<SessionRef>().map_err(|_| invalid())?;
    if value != id.to_string() {
        return Err(invalid());
    }
    Ok(id)
}

impl Projection {
    fn authority(&self, session: SessionRef) -> Result<Owner, Fault> {
        let id = self.session(session)?;
        let profile = self.profile(id)?;
        let fake = !self.bindings.contains_key(&profile);
        let tree = self.model.sessions();
        let mut ancestors = Vec::new();
        let mut current = id;
        while let Some(parent) = tree.iter().find(|s| s.id == current).and_then(|s| s.parent) {
            ancestors.push(self.sessions[&parent].to_string());
            current = parent;
        }
        ancestors.reverse();
        // Pure workers own no files. Native profiles can share nested roots,
        // so treat them as one contention domain until a checkout is reserved.
        Ok(Owner {
            session: session.to_string(),
            profile,
            workspace: if let Some(checkout) = self.workspaces.key(session) {
                format!("checkout-{checkout}")
            } else if fake {
                format!("fake-{session}")
            } else {
                "native".into()
            },
            ancestors,
            max_tokens: fake.then_some(0),
            max_cost_micros: fake.then_some(0),
            safe_retry: fake,
        })
    }

    pub(super) fn unreserved(&self, session: SessionRef) -> Result<(), Fault> {
        let id = self.session(session)?;
        // Cancellation affects the whole subtree. A pending workspace effect
        // keeps the owning child reserved until its durable receipt settles.
        if self.sessions.iter().any(|(child, reference)| {
            self.workspaces.blocks(*reference) && (id == *child || self.model.covers(id, *child))
        }) {
            return Err(busy());
        }
        for item in self.plans.values().filter(|s| !s.plan.done()) {
            for owner in item.plan.owners() {
                let other = self.session(canonical(&owner.session)?)?;
                if self.model.covers(id, other) || self.model.covers(other, id) {
                    return Err(busy());
                }
            }
        }
        Ok(())
    }

    pub(super) fn submit_plan(
        &mut self,
        spec: PlanSpec,
        now: u64,
        paused: bool,
    ) -> Result<Reply, Fault> {
        for node in &spec.tasks {
            self.require_regular(canonical(&node.session)?)?;
        }
        let plan = self.admit_plan(spec, now, paused)?;
        Ok(Reply::Submitted { plan })
    }

    pub(super) fn submit_team(
        &mut self,
        proposal: editor::TeamPlan,
        now: u64,
    ) -> Result<PlanRef, Fault> {
        self.admit_plan(proposal.into_spec(), now, false)
    }

    pub(super) fn plan_capacity(&self) -> Result<(), Fault> {
        if self.plans.len() >= PLAN_LIMIT {
            return Err(Fault::new(-32006, "Plan limit reached"));
        }
        Ok(())
    }

    fn admit_plan(&mut self, spec: PlanSpec, now: u64, paused: bool) -> Result<PlanRef, Fault> {
        self.plan_capacity()?;
        let tasks = spec.tasks.len();
        if tasks > 32
            || spec
                .tasks
                .iter()
                .map(|s| usize::from(s.max_attempts))
                .sum::<usize>()
                > ATTEMPT_LIMIT
        {
            return Err(invalid());
        }
        let mut owners = BTreeMap::new();
        let tree = self.model.sessions();
        for task in &spec.tasks {
            let session = canonical(&task.session)?;
            if owners.contains_key(&session) {
                continue;
            }
            self.unreserved(session)?;
            self.check_checkout(session)?;
            let id = self.session(session)?;
            if tree.iter().any(|s| {
                (s.id == id && s.state != SessionState::Idle)
                    || (s.task.is_some()
                        && (self.model.covers(id, s.id) || self.model.covers(s.id, id)))
            }) {
                return Err(busy());
            }
            owners.insert(session, self.authority(session)?);
        }
        let mut proposed =
            Plan::admit(spec, owners.into_values().collect(), now).map_err(|_| invalid())?;
        let nodes = &proposed.spec().tasks;
        for join in nodes.iter().filter(|t| t.include_results) {
            let to = self.session(canonical(&join.session)?)?;
            for label in &join.depends_on {
                let source = nodes
                    .iter()
                    .find(|n| n.label == *label)
                    .ok_or_else(invalid)?;
                let from = self.session(canonical(&source.session)?)?;
                self.model.authorize(from, to, now / 1000).map_err(domain)?;
            }
        }
        let plan = PlanRef::generate();
        // Preparing and pausing must commit together. A subsequent RPC
        // cannot reliably arrive before the first scheduling pass.
        let event = if paused {
            proposed.set_paused(true, 0, now).map_err(|_| invalid())?;
            Change::PlanPrepared { plan, tasks }
        } else {
            Change::PlanSubmitted { plan, tasks }
        };
        self.plans.insert(
            plan,
            Scheduled {
                plan: proposed,
                attempts: Vec::new(),
            },
        );
        self.metadata.push(event);
        Ok(plan)
    }

    pub(crate) fn plans(&self) -> Reply {
        let mut plans: Vec<_> = self
            .plans
            .iter()
            .map(|(&plan, item)| {
                let view = item.plan.view();
                PlanSummary {
                    plan,
                    started_ms: view.started_ms,
                    done: view.done,
                    tasks: view.tasks.len(),
                    paused: item.plan.control().paused,
                }
            })
            .collect();
        plans.sort_by_key(|p| (p.started_ms, p.plan));
        Reply::Plans { plans }
    }

    pub(crate) fn plan_includes(&self, plan: PlanRef, session: SessionRef) -> bool {
        self.plans
            .get(&plan)
            .is_some_and(|item| item.includes(session))
    }

    pub(crate) fn plan(&self, plan: PlanRef) -> Result<Reply, Fault> {
        let item = self
            .plans
            .get(&plan)
            .ok_or_else(|| Fault::new(-32002, "Unknown plan"))?;
        Ok(Reply::Plan {
            plan,
            view: Box::new(item.plan.view_at(now_ms())),
            attempts: item.attempts.clone(),
        })
    }

    pub(super) fn control_plan(
        &mut self,
        plan: PlanRef,
        revision: u16,
        paused: bool,
        guard: Option<PlanGuard>,
        now: u64,
    ) -> Result<Reply, Fault> {
        let item = self
            .plans
            .get_mut(&plan)
            .ok_or_else(|| Fault::new(-32002, "Unknown plan"))?;
        let stale = || {
            Fault::new(
                -32009,
                "Plan changed or control unavailable. Review plan show",
            )
        };
        if guard.is_some_and(|g| !item.includes(g.session)) {
            return Err(stale());
        }
        let next = item
            .plan
            .set_paused(paused, revision, now)
            .map_err(|_| stale())?;
        let revision = next.revision;
        self.metadata.push(Change::PlanControlled {
            plan,
            revision,
            paused,
            guard,
        });
        Ok(Reply::PlanControlled {
            plan,
            revision,
            paused,
        })
    }

    pub(super) fn cancel_plan(
        &mut self,
        plan: PlanRef,
        label: Option<&str>,
    ) -> Result<Reply, Fault> {
        let item = self
            .plans
            .get_mut(&plan)
            .ok_or_else(|| Fault::new(-32002, "Unknown plan"))?;
        if item.plan.cancel(label).map_err(|_| invalid())? {
            self.metadata.push(Change::PlanUpdated {
                plan,
                done: item.plan.done(),
            });
        }
        Ok(Reply::PlanCancelled { plan })
    }

    pub(crate) fn cancellations(&self) -> Vec<TaskRef> {
        let mut cancel = Vec::new();
        for item in self.plans.values().filter(|s| !s.plan.done()) {
            for node in item.plan.view().tasks.iter().filter(|x| x.requires_cancel) {
                if let Some(a) = item
                    .attempts
                    .iter()
                    .find(|a| a.label == node.label && a.attempt == node.attempts)
                {
                    cancel.push(a.task);
                }
            }
        }
        cancel
    }

    pub(crate) fn next_wake(&self) -> Option<u64> {
        self.plans
            .values()
            .filter_map(|s| s.plan.next_wake())
            .chain(self.memory.expiry().map(|t| t.saturating_mul(1000)))
            .chain(self.model.next_expiry().map(|t| t.saturating_mul(1000)))
            .min()
    }

    pub(super) fn plans_done(&self) -> bool {
        self.plans.values().all(|item| item.plan.done())
    }

    pub(crate) fn active_plans(&self) -> bool {
        self.plans
            .values()
            .any(|item| !item.plan.done() && !item.plan.control().paused)
    }

    pub(crate) fn advance(&mut self, now: u64) -> Result<Step> {
        let mut changed = self.expire_routes(now / 1000);
        changed |= self.expire_memory(now / 1000);
        let mut plans = Vec::new();
        for (&plan, item) in &mut self.plans {
            if item.plan.tick(now) {
                self.metadata.push(Change::PlanUpdated {
                    plan,
                    done: item.plan.done(),
                });
                changed = true;
            }
            if !item.plan.done() && !item.plan.control().paused {
                plans.push(plan);
            }
        }
        let active: Vec<_> = self
            .model
            .attempts()
            .map(|(id, _)| self.authority(self.sessions[&id]))
            .collect::<Result<_, _>>()?;
        if active.len() + self.workspaces.pending.len() < 8 {
            // Resume just after the previous winner even when its plan has ended.
            if let Some(cursor) = self.last_plan {
                let split = plans.partition_point(|id| *id <= cursor);
                plans.rotate_left(split);
            }
            for plan in plans {
                let item = self
                    .plans
                    .get_mut(&plan)
                    .ok_or_else(|| anyhow::anyhow!("lost plan"))?;
                let busy: Vec<_> = active
                    .iter()
                    .filter(|owner| !item.plan.owners().contains(owner))
                    .cloned()
                    .collect();
                if let Some(claim) = item.plan.claim(now, &busy) {
                    self.last_plan = Some(plan);
                    let session = canonical(&claim.session)?;
                    // Safe retries retain the existing unconsumed inbox. Enqueue
                    // a given dependency output at most once.
                    let inputs = if claim.attempt == 1 {
                        claim
                            .forward
                            .iter()
                            .map(|label| {
                                item.attempts
                                    .iter()
                                    .rev()
                                    .find(|a| a.label == *label)
                                    .cloned()
                                    .ok_or_else(|| anyhow::anyhow!("missing predecessor receipt"))
                            })
                            .collect::<Result<Vec<_>>>()?
                    } else {
                        Vec::new()
                    };
                    return Ok(Step::Run(Dispatch {
                        plan,
                        claim,
                        session,
                        inputs,
                    }));
                }
            }
        }
        Ok(if changed { Step::Updated } else { Step::Idle })
    }

    pub(crate) fn dispatch(
        &mut self,
        step: &Dispatch,
        outputs: Vec<Text>,
        key: RequestKey,
        now: u64,
    ) -> Result<Turn, Fault> {
        let Dispatch {
            plan,
            claim,
            session,
            inputs,
        } = step;
        if now >= claim.deadline_ms || outputs.len() != inputs.len() {
            return Err(invalid());
        }
        for (input, text) in inputs.iter().zip(outputs) {
            let source = self
                .tasks
                .get(&self.task(input.task)?)
                .ok_or_else(missing)?;
            // The persisted assignment is the sender authority. Nothing from
            // provider output can name a recipient or choose another identity.
            let from = self.sessions[&source.owner];
            self.broadcast(key, from, &[*session], text, now / 1000, 3600)?;
        }
        let task = self.assign(*session, claim.instruction.clone())?;
        let turn = self.begin(key, *session, task, now / 1000)?;
        if claim.attempt > 1 && !claim.forward.is_empty() {
            let first = self.plans[plan]
                .attempts
                .iter()
                .find(|a| a.label == claim.label)
                .ok_or_else(invalid)?;
            let original = self.execution(first.task)?.0;
            if turn
                .inbox
                .iter()
                .filter(|m| self.messages[&m.id].correlation == Some(original))
                .count()
                != claim.forward.len()
            {
                return Err(Fault::new(
                    -32005,
                    "Forwarded join input expired or was revoked",
                ));
            }
        }
        let entry = Attempt {
            session: *session,
            task,
            label: claim.label.clone(),
            attempt: claim.attempt,
        };
        self.plans
            .get_mut(plan)
            .ok_or_else(invalid)?
            .attempts
            .push(entry);
        self.metadata.push(Change::PlanAttempt {
            plan: *plan,
            session: *session,
            task,
            label: claim.label.clone(),
            attempt: claim.attempt,
        });
        Ok(turn)
    }

    pub(crate) fn reject(&mut self, step: Dispatch, code: i32, now: u64) -> Result<()> {
        let Dispatch {
            plan,
            session,
            claim,
            ..
        } = step;
        let item = self.plans.get_mut(&plan).ok_or_else(invalid)?;
        item.plan
            .finish(&claim.label, claim.attempt, End::Failed, Meter::ZERO, now)?;
        self.metadata.push(Change::PlanRejectedStep {
            plan,
            session,
            label: claim.label,
            code,
        });
        self.metadata.push(Change::PlanUpdated {
            plan,
            done: item.plan.done(),
        });
        Ok(())
    }

    pub(crate) fn scheduled(&self, task: TaskRef) -> bool {
        self.plans
            .values()
            .any(|s| s.attempts.iter().any(|a| a.task == task))
    }

    pub(crate) fn settle(&mut self, task: TaskRef, end: End, usage: Meter, now: u64) -> Result<()> {
        for (&plan, item) in &mut self.plans {
            if let Some(a) = item.attempts.iter().find(|a| a.task == task) {
                item.plan.finish(&a.label, a.attempt, end, usage, now)?;
                self.metadata.push(Change::PlanUpdated {
                    plan,
                    done: item.plan.done(),
                });
                break;
            }
        }
        Ok(())
    }

    pub(crate) fn retry_fake(&mut self, turn: &Turn, now: u64) -> Result<Outcome> {
        self.model
            .release_unstarted(turn.task.owner, turn.task.id, now / 1000)?;
        Ok(Outcome::Error(Fault::new(
            -32008,
            "Pure worker unavailable",
        )))
    }

    // Dependency copies are bound to their join. User messages remain
    // session-scoped. Terminating a retry cannot donate private output to the
    // next, unrelated assignment on the same recipient.
    pub(super) fn withdraw_finished_inputs(&mut self) -> Result<()> {
        let keys: BTreeSet<_> = self
            .model
            .queued_routes()
            .filter_map(|(id, _, _)| self.messages[&id].correlation)
            .collect();
        if keys.is_empty() {
            return Ok(());
        }
        let mut finished = BTreeSet::new();
        for item in self.plans.values() {
            let nodes = item.plan.view().tasks;
            for a in item.attempts.iter().filter(|a| a.attempt == 1) {
                if nodes
                    .iter()
                    .any(|n| n.label == a.label && n.include_results && n.state.terminal())
                {
                    let key = self.execution(a.task)?.0;
                    if keys.contains(&key) {
                        finished.insert(key);
                    }
                }
            }
        }
        let ids: Vec<_> = self
            .model
            .queued_routes()
            .filter_map(|(id, _, _)| {
                self.messages[&id]
                    .correlation
                    .is_some_and(|key| finished.contains(&key))
                    .then_some(id)
            })
            .collect();
        for id in ids {
            self.model.withdraw(id)?;
        }
        Ok(())
    }

    pub(super) fn validate_editor_plans(&self, teams: &BTreeSet<PlanRef>) -> Result<()> {
        for (plan, item) in &self.plans {
            for owner in item.plan.owners() {
                let session = canonical(&owner.session)?;
                ensure!(
                    self.require_regular(session).is_err() == teams.contains(plan),
                    "foreign editor plan"
                );
            }
        }
        Ok(())
    }

    pub(super) fn validate_plans(&self) -> Result<()> {
        ensure!(
            self.plans.len() <= PLAN_LIMIT
                && self.last_plan.is_none_or(|id| self.plans.contains_key(&id)),
            "invalid plan index"
        );
        let mut claims = BTreeSet::new();
        let mut reserved = Vec::new();
        for item in self.plans.values() {
            item.plan.validate()?;
            for owner in item.plan.owners() {
                let session = canonical(&owner.session)?;
                let mut current = self.authority(session)?;
                if item.plan.done() {
                    // Completed plans can predate a reservation or its retirement.
                    // A historical checkout key must still belong to this session.
                    let original = if current.safe_retry {
                        format!("fake-{session}")
                    } else {
                        "native".to_owned()
                    };
                    if owner.workspace == original
                        || self.workspaces.known(session, &owner.workspace)
                    {
                        current.workspace.clone_from(&owner.workspace);
                    }
                }
                ensure!(&current == owner, "stale plan authority");
                if !item.plan.done() {
                    let id = self.session(session)?;
                    ensure!(
                        reserved
                            .iter()
                            .all(|&other| !self.model.covers(id, other)
                                && !self.model.covers(other, id)),
                        "overlapping plan owners"
                    );
                }
            }
            if !item.plan.done() {
                for owner in item.plan.owners() {
                    reserved.push(self.session(canonical(&owner.session)?)?);
                }
            }
            let view = item.plan.view();
            let mut seen = BTreeSet::new();
            ensure!(item.attempts.len() <= ATTEMPT_LIMIT, "too many attempts");
            for a in &item.attempts {
                let id = self.task(a.task)?;
                let t = &self.tasks[&id];
                let node = view
                    .tasks
                    .iter()
                    .find(|n| n.label == a.label)
                    .ok_or_else(invalid)?;
                let running = matches!(node.state, TaskState::Running | TaskState::Cancelling)
                    && a.attempt == node.attempts;
                ensure!(
                    claims.insert(a.task)
                        && seen.insert((&a.label, a.attempt))
                        && t.execution.is_some()
                        && self.sessions[&t.owner] == a.session
                        && a.session.to_string() == node.session
                        && (1..=node.attempts).contains(&a.attempt)
                        && self.model.attempts().any(|p| p == (t.owner, id)) == running,
                    "invalid scheduled attempt"
                );
            }
            for node in &view.tasks {
                if matches!(
                    node.state,
                    TaskState::Running
                        | TaskState::Cancelling
                        | TaskState::Completed
                        | TaskState::Uncertain
                        | TaskState::Retrying
                ) {
                    ensure!(
                        seen.contains(&(&node.label, node.attempts)),
                        "missing scheduled attempt"
                    );
                }
            }
        }
        Ok(())
    }
}
