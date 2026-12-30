//! All filesystem and process work runs outside the serialized writer.
use super::*;
use superquinch_protocol::{FileChange, MAX_FRAME, TreeReport};

pub(crate) enum Update {
    Read(Reply),
    Saved(Box<Lease>),
    Checkout {
        state: State,
        tree: Option<Workspace>,
        path: Option<String>,
    },
    Proof(Box<Proof>),
}

pub(crate) struct Job {
    pub(crate) call: Call,
    pub(super) data: PathBuf,
    pub(super) policy: Policy,
    pub(super) digest: [u8; 32],
    pub(super) lease: Option<Lease>,
}

fn safe(value: &str) -> bool {
    !sensitive(value) && !value.chars().any(char::is_control)
}

fn report(r: git::Report) -> Result<TreeReport, Fault> {
    if r.changes.iter().any(|c| !safe(&c.path)) || r.outside_claims.iter().any(|s| !safe(s)) {
        return Err(denied());
    }
    Ok(TreeReport {
        head: r.head,
        locked: r.locked,
        outside_claims: r.outside_claims,
        fingerprint: r.fingerprint,
        changes: r
            .changes
            .into_iter()
            .map(|c| FileChange {
                path: c.path,
                index: c.index,
                worktree: c.worktree,
            })
            .collect(),
    })
}

fn read(reply: Reply) -> Result<Update, Fault> {
    if serde_json::to_vec(&reply).map_err(|_| denied())?.len() > MAX_FRAME - 1024 {
        return Err(conflict());
    }
    Ok(Update::Read(reply))
}

impl Job {
    fn check_policy(&self) -> Result<Policy, Fault> {
        let policy = Policy::load(&self.data, &self.policy.name)?;
        if policy.digest()? != self.digest {
            return Err(denied());
        }
        Ok(policy)
    }

    // A second repository or provider can protect an installation path
    // without changing this lease's digest. Refresh both catalogs at use.
    pub(super) fn check_exclusions(&self, checkout: &Path) -> Result<Vec<PathBuf>, Fault> {
        let mut roots = self.check_policy()?.excluded;
        roots.extend(
            crate::policy::Profile::tool_exclusions(&self.data, checkout).map_err(|_| denied())?,
        );
        roots.sort_unstable();
        roots.dedup();
        Ok(roots)
    }

    pub(crate) async fn run(&self) -> Result<Update, Fault> {
        self.check_policy()?;
        let repo = git::Repository::open(&self.policy.root, &self.policy.managed_root)
            .await
            .map_err(git_error)?;
        let result = self.perform(&repo).await?;
        self.check_policy().map_err(|e| {
            if matches!(
                self.call,
                Call::WorkspaceCreate { .. }
                    | Call::WorkspaceRetire { .. }
                    | Call::WorkspaceReconcile { .. }
            ) {
                uncertain()
            } else {
                e
            }
        })?;
        Ok(result)
    }

    async fn perform(&self, repo: &git::Repository) -> Result<Update, Fault> {
        if let Call::Repo { repository } = &self.call {
            let report = report(repo.original().await.map_err(git_error)?)?;
            return read(Reply::Repository {
                repository: repository.clone(),
                head: report.head.clone(),
                report,
                checks: self.policy.checks.iter().map(|c| c.name.clone()).collect(),
            });
        }
        if let Call::WorkspaceReserve {
            task,
            session,
            repository,
            base,
            claims,
            ..
        } = &self.call
        {
            let reservation = repo
                .reserve(&task.to_string(), base, claims)
                .await
                .map_err(git_error)?;
            return Ok(Update::Saved(Box::new(Lease {
                task: *task,
                session: *session,
                repository: repository.clone(),
                reservation,
                policy: self.digest,
                tree: None,
                state: State::Reserved,
                interrupted_retirement: false,
                deadline_ms: now_ms().saturating_add(self.policy.elapsed_ms),
                proofs: BTreeMap::new(),
            })));
        }
        let lease = self.lease.as_ref().ok_or_else(unknown)?;
        let task = lease.task;
        match &self.call {
            Call::WorkspaceCreate { .. } | Call::WorkspaceReconcile { .. } => {
                self.check_policy()?;
                // A lost receipt for a completed Git removal leaves an owned
                // branch. Only explicit reconciliation of that operation can
                // release the claim without a live checkout.
                if lease.interrupted_retirement
                    && matches!(self.call, Call::WorkspaceReconcile { .. })
                    && repo
                        .retired(lease.tree.as_ref().ok_or_else(conflict)?)
                        .await
                        .map_err(git_error)?
                {
                    return Ok(Update::Checkout {
                        state: State::Retired,
                        tree: None,
                        path: None,
                    });
                }
                let tree = if matches!(self.call, Call::WorkspaceCreate { .. }) {
                    Some(repo.create(&lease.reservation).await.map_err(git_error)?)
                } else {
                    repo.reconcile(&lease.reservation)
                        .await
                        .map_err(git_error)?
                };
                if let Some(tree) = tree {
                    if lease
                        .tree
                        .as_ref()
                        .is_some_and(|previous| previous != &tree)
                    {
                        return Err(conflict());
                    }
                    let path = repo.path(&tree).await.map_err(|_| uncertain())?;
                    Ok(Update::Checkout {
                        state: State::Ready,
                        tree: Some(tree),
                        path: Some(path.to_str().ok_or_else(denied)?.to_owned()),
                    })
                } else {
                    Ok(Update::Checkout {
                        state: State::Retired,
                        tree: None,
                        path: None,
                    })
                }
            }
            Call::WorkspaceInspect { .. } => {
                let report = report(repo.inspect(lease.ready()?).await.map_err(git_error)?)?;
                read(Reply::WorkspaceReport { task, report })
            }
            Call::WorkspaceDiff { .. } => {
                let diff = repo.diff(lease.ready()?).await.map_err(git_error)?;
                if [&diff.staged, &diff.unstaged, &diff.committed]
                    .into_iter()
                    .any(|d| sensitive(d))
                {
                    return Err(denied());
                }
                read(Reply::WorkspaceDiff {
                    task,
                    staged: diff.staged,
                    unstaged: diff.unstaged,
                    committed: diff.committed,
                    truncated: diff.truncated,
                })
            }
            Call::WorkspaceRetire { revision, .. } => {
                let tree = lease.ready()?;
                let current = repo.inspect(tree).await.map_err(git_error)?;
                if &current.fingerprint != revision {
                    return Err(stale());
                }
                if current.locked || !current.changes.is_empty() {
                    return Err(conflict());
                }
                self.check_policy()?;
                repo.retire_at(tree, revision)
                    .await
                    .map_err(|error| match error {
                        git::Error::Git => uncertain(),
                        other => git_error(other),
                    })?;
                Ok(Update::Checkout {
                    state: State::Retired,
                    tree: None,
                    path: None,
                })
            }
            Call::Integration { .. } => self.integration(repo, lease).await,
            Call::Check {
                check, revision, ..
            }
            | Call::Feedback {
                check, revision, ..
            } => Proof::run(self, repo, lease, check, revision)
                .await
                .map(Box::new)
                .map(Update::Proof),
            _ => Err(conflict()),
        }
    }

    async fn integration(&self, repo: &git::Repository, lease: &Lease) -> Result<Update, Fault> {
        let tree = lease.ready()?;
        let location = repo.path(tree).await.map_err(git_error)?;
        let current = repo.inspect(tree).await.map_err(git_error)?;
        let destination = repo.original().await.map_err(git_error)?;
        let review = repo.integration(tree).await.map_err(git_error)?;
        if !review.conflicts.iter().all(|p| safe(p)) {
            return Err(denied());
        }
        let mut ready = !review.conflicted
            && !current.locked
            && current.changes.is_empty()
            && current.outside_claims.is_empty()
            && destination.changes.is_empty()
            && review.source == current.head
            && review.destination == destination.head
            && !self.policy.checks.is_empty();
        if ready {
            let excluded = self.check_exclusions(&location)?;
            for check in &self.policy.checks {
                let digest = check.digest().map_err(|_| denied())?;
                if !lease
                    .proofs
                    .get(&check.name)
                    .is_some_and(|p| p.current(&digest, &current.fingerprint))
                    || superquinch_verification::recheck(check, &digest, &location, &excluded)
                        .await
                        .is_err()
                {
                    ready = false;
                    break;
                }
            }
            ready = ready
                && repo.inspect(tree).await.map_err(git_error)? == current
                && repo.original().await.map_err(git_error)? == destination
                && self.check_exclusions(&location)? == excluded;
        }
        read(Reply::Integration {
            task: lease.task,
            base: review.base,
            source: review.source,
            destination: review.destination,
            conflicts: review.conflicts,
            conflicted: review.conflicted,
            ready,
        })
    }
}
