//! Reject every live operation until trusted Git and filesystem protections
//! are available. Serialized records and portable claim checks remain usable.
use std::path::{Path, PathBuf};

use crate::{Diff, Error, Integration, Report, Reservation, Workspace};

/// This target has no qualified system Git runner.
pub struct Repository {
    _private: (),
}

impl Repository {
    /// Refuse selection on an unsupported host.
    pub async fn open(_: &Path, _: &Path) -> Result<Self, Error> {
        Err(Error::UnsupportedPlatform)
    }
    /// Read the current base commit.
    pub async fn head(&self) -> Result<String, Error> {
        Err(Error::UnsupportedPlatform)
    }
    /// Inspect the original checkout.
    pub async fn original(&self) -> Result<Report, Error> {
        Err(Error::UnsupportedPlatform)
    }
    /// Prepare an effect-free reservation.
    pub async fn reserve(&self, _: &str, _: &str, _: &[String]) -> Result<Reservation, Error> {
        Err(Error::UnsupportedPlatform)
    }
    /// Create the reserved worktree.
    pub async fn create(&self, _: &Reservation) -> Result<Workspace, Error> {
        Err(Error::UnsupportedPlatform)
    }
    /// Reconcile an interrupted creation.
    pub async fn reconcile(&self, _: &Reservation) -> Result<Option<Workspace>, Error> {
        Err(Error::UnsupportedPlatform)
    }
    /// Observe the outcome of a previously authorized retirement.
    pub async fn retired(&self, _: &Workspace) -> Result<bool, Error> {
        Err(Error::UnsupportedPlatform)
    }
    /// Return a verified workspace path.
    pub async fn path(&self, _: &Workspace) -> Result<PathBuf, Error> {
        Err(Error::UnsupportedPlatform)
    }
    /// Capture a complete managed checkout report.
    pub async fn inspect(&self, _: &Workspace) -> Result<Report, Error> {
        Err(Error::UnsupportedPlatform)
    }
    /// Inspect a bounded patch.
    pub async fn diff(&self, _: &Workspace) -> Result<Diff, Error> {
        Err(Error::UnsupportedPlatform)
    }
    /// Evaluate an integration without applying it.
    pub async fn integration(&self, _: &Workspace) -> Result<Integration, Error> {
        Err(Error::UnsupportedPlatform)
    }
    /// Remove a verified clean managed worktree matching the approved fingerprint.
    pub async fn retire_at(&self, _: &Workspace, _: &str) -> Result<(), Error> {
        Err(Error::UnsupportedPlatform)
    }
}
