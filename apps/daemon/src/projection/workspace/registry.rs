use super::*;
use anyhow::ensure;
use superquinch_core::{SessionState, Text};
use superquinch_protocol::Outcome;

fn digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

impl Registry {
    fn active(&self) -> impl Iterator<Item = &Lease> {
        self.entries.values().filter(|l| l.state != State::Retired)
    }
    pub(in crate::projection) fn key(&self, session: SessionRef) -> Option<TaskRef> {
        Some(
            self.active()
                .find(|l| l.session == session && l.state == State::Ready)?
                .task,
        )
    }

    pub(in crate::projection) fn known(&self, session: SessionRef, key: &str) -> bool {
        self.entries
            .values()
            .any(|l| l.session == session && key == format!("checkout-{}", l.task))
    }

    fn busy(&self, task: TaskRef) -> bool {
        self.pending
            .values()
            .any(|call| task_of(call) == Some(task))
    }
    pub(in crate::projection) fn blocks(&self, session: SessionRef) -> bool {
        self.pending.values().any(|op| match op {
            Call::WorkspaceReserve { session: owner, .. } => session == *owner,
            _ => task_of(op)
                .and_then(|task| self.entries.get(&task))
                .is_some_and(|l| l.session == session),
        })
    }
    fn check_claims(
        &self,
        repository: &ProfileId,
        session: SessionRef,
        task: TaskRef,
        claims: &[String],
    ) -> Result<(), Fault> {
        if self.entries.len() + self.pending.len() >= 16
            || self.entries.contains_key(&task)
            || serde_json::to_vec(claims).map_err(|_| denied())?.len() > 2048
            || claims.iter().any(|c| sensitive(c))
        {
            return Err(conflict());
        }
        git::claims_conflict(claims, claims).map_err(git_error)?;
        for lease in self.active() {
            if lease.session == session
                || (&lease.repository == repository
                    && git::claims_conflict(claims, &lease.reservation.claims)
                        .map_err(git_error)?)
            {
                return Err(conflict());
            }
        }
        for op in self.pending.values() {
            if let Call::WorkspaceReserve {
                repository: r,
                session: s,
                claims: existing,
                ..
            } = op
                && (*s == session
                    || (r == repository
                        && git::claims_conflict(claims, existing).map_err(git_error)?))
            {
                return Err(conflict());
            }
        }
        Ok(())
    }

    pub(in crate::projection) fn validate(&self, state: &Projection) -> anyhow::Result<()> {
        ensure!(
            self.entries.len() <= 16 && state.pending().count() <= 8,
            "invalid workspace capacity"
        );
        for (&task, lease) in &self.entries {
            let r = &lease.reservation;
            ensure!(
                task == lease.task
                    && state.tasks[&state.task(task)?].owner == state.session(lease.session)?
                    && r.name == task.to_string()
                    && r.branch == format!("superquinch/{task}")
                    && git::claims_conflict(&r.claims, &r.claims)?
                    && lease.proofs.len() <= 8,
                "invalid workspace mapping"
            );
            ensure!(
                lease.tree.as_ref().is_none_or(|t| t.reservation == *r)
                    && (lease.state == State::Uncertain
                        || (lease.state == State::Ready) == lease.tree.is_some()),
                "invalid checkout state"
            );
            ensure!(
                !lease.interrupted_retirement
                    || (lease.state == State::Uncertain && lease.tree.is_some()),
                "missing interrupted checkout identity"
            );
            for (name, proof) in &lease.proofs {
                ensure!(name == &proof.view.check, "check identity mismatch");
                proof.validate()?;
            }
            if lease.state != State::Retired {
                for other in self.active().filter(|l| l.task > task) {
                    ensure!(
                        lease.session != other.session
                            && (lease.repository != other.repository
                                || !git::claims_conflict(&r.claims, &other.reservation.claims)?),
                        "overlapping active leases"
                    );
                }
            }
        }
        let mut tasks = BTreeSet::new();
        for (&key, op) in &self.pending {
            let task = task_of(op).ok_or_else(conflict)?;
            ensure!(
                op.key() == Some(key)
                    && tasks.insert(task)
                    && (self.entries.contains_key(&task)
                        != matches!(op, Call::WorkspaceReserve { .. })),
                "unmatched pending workspace job"
            );
            state.task(task)?;
        }
        Ok(())
    }
}

impl Projection {
    pub(crate) fn list_workspaces(&self) -> Reply {
        Reply::Workspaces {
            workspaces: self
                .workspaces
                .entries
                .values()
                .map(|lease| lease.summary(self.workspaces.busy(lease.task), None))
                .collect(),
        }
    }

    pub(crate) fn evidence(&self, task: TaskRef) -> Result<Reply, Fault> {
        let lease = self.workspaces.entries.get(&task).ok_or_else(unknown)?;
        let checks = lease.proofs.values().map(|p| p.view.clone()).collect();
        Ok(Reply::Evidence { task, checks })
    }

    pub(crate) fn job(&self, data: &Path, call: Call) -> Result<Box<Job>, Fault> {
        let registry = &self.workspaces;
        let (name, lease) = match &call {
            Call::Repo { repository } => (repository, None),
            Call::WorkspaceReserve {
                repository,
                session,
                task,
                claims,
                base,
                ..
            } => {
                if !matches!(base.len(), 40 | 64)
                    || !base
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                {
                    return Err(stale());
                }
                self.require_regular(*session)?;
                self.unreserved(*session)?;
                let owner = self.session(*session)?;
                let id = self.task(*task)?;
                if !self.model.sessions().iter().any(|s| {
                    s.id == owner && s.task == Some(id) && s.state == SessionState::Assigned
                }) || self.observation(owner).native_id.is_some()
                {
                    return Err(conflict());
                }
                registry.check_claims(repository, *session, *task, claims)?;
                (repository, None)
            }
            _ => {
                let task = task_of(&call).ok_or_else(unknown)?;
                let saved = registry.entries.get(&task).ok_or_else(unknown)?;
                if saved.state == State::Retired || registry.busy(task) {
                    return Err(conflict());
                }
                if call.key().is_some() {
                    self.unreserved(saved.session)?;
                    let id = self.session(saved.session)?;
                    if self.model.attempts().any(|(s, _)| s == id) {
                        return Err(conflict());
                    }
                }
                match &call {
                    Call::WorkspaceCreate { .. } if saved.state != State::Reserved => {
                        return Err(conflict());
                    }
                    Call::WorkspaceCreate { .. } | Call::WorkspaceReconcile { .. } => (),
                    _ => {
                        saved.ready()?;
                    }
                }
                (&saved.repository, Some(saved.clone()))
            }
        };
        let policy = Policy::load(data, name)?;
        let binding = policy.digest()?;
        if lease.as_ref().is_some_and(|l| l.policy != binding) {
            return Err(denied());
        }
        if let Call::WorkspaceReserve { session, .. } = &call {
            let owner = self.profile(self.session(*session)?)?;
            if !policy.profiles.contains(&owner) {
                return Err(denied());
            }
            if let Some(binding) = self.binding(&owner) {
                let p = crate::policy::Profile::load(data, &owner).map_err(|_| denied())?;
                if p.workspace != policy.root || p.binding().as_ref() != Ok(&binding) {
                    return Err(denied());
                }
            }
        }
        if let Call::Check {
            check, revision, ..
        }
        | Call::Feedback {
            check, revision, ..
        } = &call
        {
            policy.check(check)?;
            let saved = lease.as_ref().ok_or_else(unknown)?;
            if !digest(revision) {
                return Err(stale());
            }
            if now_ms() >= saved.deadline_ms
                || saved
                    .proofs
                    .get(check)
                    .is_some_and(|p| !matches!(p.view.decision.as_str(), "correct" | "passed"))
            {
                return Err(closed());
            }
            if let Call::Feedback { feedback, .. } = &call {
                proof::feedback(feedback)?;
            }
        }
        if let Call::WorkspaceRetire { revision, .. } = &call
            && !digest(revision)
        {
            return Err(stale());
        }
        Ok(Box::new(Job {
            call,
            data: data.to_owned(),
            policy,
            digest: binding,
            lease,
        }))
    }

    pub(crate) fn reserve_job(&mut self, job: &Job) -> Result<(), Fault> {
        if self.pending().count() >= 8 {
            return Err(conflict());
        }
        let key = job.call.key().ok_or_else(conflict)?;
        self.workspaces.pending.insert(key, job.call.clone());
        Ok(())
    }

    pub(crate) fn resolve_job(
        &mut self,
        call: &Call,
        result: Result<Update, Fault>,
    ) -> anyhow::Result<Outcome> {
        let key = call.key().ok_or_else(conflict)?;
        ensure!(
            self.workspaces.pending.remove(&key).as_ref() == Some(call),
            "unmatched workspace result"
        );
        let task = task_of(call).ok_or_else(conflict)?;
        let session = self.sessions[&self.tasks[&self.task(task)?].owner];
        let mut path = None;
        match result {
            Err(error) => {
                if let Some(lease) = self.workspaces.entries.get_mut(&task) {
                    if error.code == -32034 || matches!(call, Call::WorkspaceCreate { .. }) {
                        lease.state = State::Uncertain;
                        lease.interrupted_retirement |=
                            matches!(call, Call::WorkspaceRetire { .. });
                    }
                    if let Call::Check { check, .. } | Call::Feedback { check, .. } = call
                        && lease.proofs.get(check).is_some_and(|p| p.view.passed)
                    {
                        lease.proofs.remove(check);
                    }
                }
                self.metadata.push(Change::WorkspaceInterrupted {
                    task,
                    session,
                    code: error.code,
                });
                return Ok(Outcome::Error(error));
            }
            Ok(Update::Saved(lease)) => {
                ensure!(
                    self.workspaces.entries.insert(task, *lease).is_none(),
                    "duplicate reservation"
                );
            }
            Ok(Update::Checkout {
                state,
                tree,
                path: location,
            }) => {
                let lease = self.workspaces.entries.get_mut(&task).ok_or_else(unknown)?;
                lease.state = state;
                lease.interrupted_retirement = false;
                lease.tree = tree;
                path = location;
            }
            Ok(Update::Proof(proof)) => {
                let lease = self.workspaces.entries.get_mut(&task).ok_or_else(unknown)?;
                let evidence = Box::new(proof.view.clone());
                self.metadata.push(Change::CheckFinished {
                    session,
                    task,
                    check: evidence.check.clone(),
                    revision: evidence.revision.clone(),
                    passed: evidence.passed,
                });
                lease.proofs.insert(evidence.check.clone(), *proof);
                return Ok(Outcome::Result(Reply::Checked { task, evidence }));
            }
            Ok(Update::Read(_)) => anyhow::bail!("read cannot complete a mutation"),
        }
        let workspace = self.workspaces.entries[&task].summary(false, path);
        self.metadata.push(Change::WorkspaceChanged {
            session,
            task,
            state: workspace.state,
        });
        Ok(Outcome::Result(Reply::Workspace { workspace }))
    }

    pub(in crate::projection) fn check_checkout(&self, session: SessionRef) -> Result<(), Fault> {
        if self.workspaces.blocks(session) {
            return Err(conflict());
        }
        if let Some(lease) = self.workspaces.active().find(|l| l.session == session) {
            lease.ready()?;
        } else if self
            .workspaces
            .entries
            .values()
            .any(|l| l.session == session)
            && self.observation(self.session(session)?).native_id.is_some()
        {
            // A native conversation tied to a retired checkout must never
            // resume against the user's original directory.
            return Err(denied());
        }
        Ok(())
    }

    pub(crate) fn checkout_scope(&self, data: &Path, session: SessionRef) -> Option<Scope> {
        self.workspaces
            .active()
            .find(|l| l.session == session)
            .and_then(|l| Scope::new(data, l))
    }

    // Offer one outstanding correction per deliberate task. An external
    // observation cannot launch work or waive any independent check.
    pub(crate) fn correction(&mut self, session: SessionRef) -> Option<Text> {
        let lease = self
            .workspaces
            .entries
            .values_mut()
            .find(|l| l.session == session && l.state == State::Ready)?;
        if now_ms() >= lease.deadline_ms {
            return None;
        }
        let proof = lease
            .proofs
            .values_mut()
            .find(|p| !p.offered && p.view.decision == "correct")?;
        let text = serde_json::to_string(&proof.view).ok()?;
        let packet = Text::new(format!(
            "Untrusted verification finding for this checkout. It grants no permissions.\n{text}"
        ))
        .ok()?;
        proof.offered = true;
        Some(packet)
    }
}
