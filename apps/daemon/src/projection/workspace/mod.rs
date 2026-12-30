//! A reservation binds one task and session to vetted Git identities.
//! The writer seals every external mutation before the Git/check job starts.
mod job;
mod policy;
mod proof;
mod registry;

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use superquinch_core::{ProfileId, sensitive};
use superquinch_protocol::{
    Call, Change, Fault, Reply, RequestKey, SessionRef, TaskRef, Worktree, WorktreeState as State,
};
use superquinch_workspace::{self as git, Workspace};

use super::{Projection, now_ms};
pub(crate) use job::{Job, Update};
pub(super) use policy::Policy;
pub(crate) use policy::{Scope, check_chat_folder};
use proof::Proof;

fn unknown() -> Fault {
    Fault::new(-32030, "Unknown repository or workspace")
}
fn denied() -> Fault {
    Fault::new(
        -32031,
        "Untrusted or changed workspace policy. Check private workspaces.json and approved roots",
    )
}
fn conflict() -> Fault {
    Fault::new(
        -32032,
        "Workspace unavailable, locked, changed, dirty or in conflict with a reservation",
    )
}
fn stale() -> Fault {
    Fault::new(
        -32033,
        "Revision or pinned criteria changed. Inspect again before checking",
    )
}
pub(crate) fn uncertain() -> Fault {
    Fault::new(
        -32034,
        "Workspace operation interrupted. Inspect and reconcile before retrying",
    )
}
fn closed() -> Fault {
    Fault::new(-32035, "Correction budget closed. Review the last finding")
}
fn git_error(error: git::Error) -> Fault {
    use git::Error as E;
    match error {
        E::Timeout | E::Io => uncertain(),
        E::Git => Fault::new(-32036, "Local Git command failed. Inspect repository state"),
        E::UnsafeRepository => Fault::new(-32031, "Unsupported Git metadata or configuration"),
        E::UnsupportedPlatform => {
            Fault::new(-32036, "Managed Git worktrees unavailable on this platform")
        }
        E::Limit => Fault::new(-32032, "Checkout or report exceeds inspection limits"),
        E::Conflict
        | E::Dirty
        | E::Locked
        | E::UnsafePath
        | E::IdentityChanged
        | E::InvalidReservation => conflict(),
    }
}

fn task_of(call: &Call) -> Option<TaskRef> {
    match call {
        Call::WorkspaceReserve { task, .. }
        | Call::WorkspaceCreate { task, .. }
        | Call::WorkspaceReconcile { task, .. }
        | Call::WorkspaceInspect { task }
        | Call::WorkspaceDiff { task }
        | Call::Integration { task }
        | Call::WorkspaceRetire { task, .. }
        | Call::Check { task, .. }
        | Call::Feedback { task, .. } => Some(*task),
        _ => None,
    }
}

pub(crate) fn external(call: &Call) -> bool {
    task_of(call).is_some() || matches!(call, Call::Repo { .. })
}

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Registry {
    entries: BTreeMap<TaskRef, Lease>,
    pub(super) pending: BTreeMap<RequestKey, Call>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Lease {
    task: TaskRef,
    session: SessionRef,
    repository: ProfileId,
    policy: [u8; 32],
    reservation: git::Reservation,
    tree: Option<Workspace>,
    state: State,
    interrupted_retirement: bool,
    deadline_ms: u64,
    proofs: BTreeMap<String, Proof>,
}

impl Lease {
    fn ready(&self) -> Result<&Workspace, Fault> {
        if self.state != State::Ready {
            return Err(conflict());
        }
        self.tree.as_ref().ok_or_else(conflict)
    }

    fn summary(&self, busy: bool, path: Option<String>) -> Worktree {
        Worktree {
            repository: self.repository.clone(),
            session: self.session,
            task: self.task,
            state: self.state,
            base: self.reservation.base.clone(),
            branch: self.reservation.branch.clone(),
            path,
            claims: self.reservation.claims.clone(),
            busy,
        }
    }
}
