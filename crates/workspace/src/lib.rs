//! Git worktrees managed under an independently approved local directory.
//! The caller owns persistent reservations, operator approvals and writer locks.
//! This library exposes no arbitrary Git commands, merge or publication actions.
#![forbid(unsafe_code)]
#![deny(missing_docs)]

use serde::{Deserialize, Serialize};

mod claims;
pub use claims::claims_conflict;

#[cfg(unix)]
mod evidence;
#[cfg(unix)]
mod git;
#[cfg(unix)]
mod scan;
#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::Repository;

#[cfg(all(test, unix))]
mod tests;

#[cfg(not(unix))]
mod unsupported;
#[cfg(not(unix))]
pub use unsupported::Repository;

/// Safe diagnostic categories. Paths, credentials and Git diagnostics never
/// form part of these errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// The host lacks the required platform protections.
    #[error("workspace management is unsupported on this platform")]
    UnsupportedPlatform,
    /// An unsupported path or filesystem entry was found.
    #[error("unsafe path, link, file type or workspace boundary")]
    UnsafePath,
    /// Repository settings or metadata are outside the supported subset.
    #[error("unsupported Git layout, repository configuration or metadata")]
    UnsafeRepository,
    /// The requested branch, commit, claims or ownership information is invalid.
    #[error("invalid workspace name, base, reservation or claims")]
    InvalidReservation,
    /// One of the verified paths, identities or references changed.
    #[error("workspace identity or revision changed, inspect before continuing")]
    IdentityChanged,
    /// The target, branch or a file claim is already reserved.
    #[error("branch, checkout or file reservation conflicts with existing work")]
    Conflict,
    /// The operation requires a pristine checkout.
    #[error("workspace has changes or cannot be proven clean")]
    Dirty,
    /// A worktree is locked.
    #[error("workspace is locked, inspect its ownership before continuing")]
    Locked,
    /// A bound was reached. Partial evidence must never authorize a mutation.
    #[error("workspace scan, Git output or response exceeds the supported limit")]
    Limit,
    /// A Git operation failed.
    #[error("system Git failed, inspect repository state before retrying")]
    Git,
    /// Operation may have produced an effect before reaching its deadline.
    #[error("Git timed out, reconcile the workspace before retrying")]
    Timeout,
    /// Non-specific filesystem failure.
    #[error("workspace filesystem operation failed")]
    Io,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Roots {
    source: [u64; 2],
    git: [u64; 2],
    managed: [u64; 2],
}

/// A prepared, effect-free request. Persist before calling [`Repository::create`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reservation {
    /// One safe directory component under the managed root.
    pub name: String,
    /// Exact starting commit.
    pub base: String,
    /// New local branch, without the refs/heads prefix.
    pub branch: String,
    /// Paths or directory prefixes approved by the owner.
    pub claims: Vec<String>,
    roots: Roots,
    token: String,
}

/// A completed reservation, bound to its checkout and administrative directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Workspace {
    /// The immutable request that created the checkout.
    pub reservation: Reservation,
    checkout: [u64; 2],
    admin: [u64; 2],
}

/// One repo-relative path using Git porcelain status characters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Change {
    /// UTF-8 relative path. Renames appear as a deletion and an addition.
    pub path: String,
    /// Index status. A space indicates no staged change.
    pub index: char,
    /// Working-tree status. Untracked files use `??`, ignored files use `!!`.
    pub worktree: char,
}

/// A complete bounded checkout snapshot. Refuse oversized or unstable evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    /// Full commit object ID.
    pub head: String,
    /// Staged, modified, untracked and ignored changes.
    pub changes: Vec<Change>,
    /// Pending or committed changes outside approved paths.
    pub outside_claims: Vec<String>,
    /// Git has a worktree lock.
    pub locked: bool,
    /// Lowercase SHA-256 binding the checkout, HEAD, index and all file contents.
    pub fingerprint: String,
}

/// Bounded, human-reviewable patches. Never use truncated output as evidence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Diff {
    /// HEAD to index.
    pub staged: String,
    /// Index to working tree.
    pub unstaged: String,
    /// Reserved base to current source HEAD.
    pub committed: String,
    /// At least one patch exceeded its display budget.
    pub truncated: bool,
}

/// A review-only plan for the exact commits observed. No branch is updated.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Integration {
    /// Reserved starting revision.
    pub base: String,
    /// Managed branch tip.
    pub source: String,
    /// Current destination HEAD.
    pub destination: String,
    /// Paths identified by Git. Some conflict types have no path.
    pub conflicts: Vec<String>,
    /// Git's conflict result, independent of the number of listed paths.
    pub conflicted: bool,
}
