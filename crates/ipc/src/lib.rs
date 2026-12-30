//! Private IPC for a daemon and its same-user clients.
//!
//! Unix peers prove their effective user ID. Windows peers must pass both the
//! named pipe ACL and an OS identity check. These checks identify an account,
//! not an individual application or agent running under that account.
//!
//! Call listener and stream operations inside a Tokio runtime with I/O enabled.
//! Use a dedicated, absolute local state directory outside the workspace.
//! Linux uses procfs to address open descriptors. macOS needs a short path
//! with no symlink aliases. Windows requires a fixed local drive with ACLs.
#![deny(missing_docs)]
#![cfg_attr(not(windows), forbid(unsafe_code))]

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub use unix::{DataDir, Listener, Stream, connect, directory_identity, file_identity};

#[cfg(windows)]
#[allow(
    unsafe_code,
    reason = "Win32 token, ACL and pipe security calls are isolated here"
)]
mod windows;
#[cfg(windows)]
pub use windows::{DataDir, Listener, Stream, connect, directory_identity, file_identity};

use std::io;
use std::path::{Component, Path};

/// OS process ID of the authenticated peer on this connection. A reported
/// process ID alone cannot authorize a request or a subsequent connection.
pub fn peer_pid(stream: &Stream) -> io::Result<u32> {
    #[cfg(unix)]
    let pid = stream
        .peer_cred()?
        .pid()
        .and_then(|id| u32::try_from(id).ok());
    #[cfg(windows)]
    let pid = Some(stream.1);
    pid.filter(|id| *id != 0)
        .ok_or_else(|| denied("cannot identify the connected peer process"))
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Access {
    OpenOrCreate,
    Existing,
    CreateNew,
}

/// Exclusive maintenance ownership, released when the guard is dropped.
pub struct MaintenanceGuard {
    #[cfg(unix)]
    _directory: std::fs::File,
    #[cfg(windows)]
    _endpoint: Listener,
}

impl DataDir {
    /// Exclude service startup and other offline maintenance. Unix takes the
    /// daemon's directory lock without probing or replacing a socket. Windows
    /// reserves the first local pipe instance without accepting a client.
    pub fn maintenance(&self) -> io::Result<MaintenanceGuard> {
        Ok(MaintenanceGuard {
            #[cfg(unix)]
            _directory: unix::maintenance(self)?,
            #[cfg(windows)]
            _endpoint: Listener::bind(self)?,
        })
    }

    /// Open a private directory, creating missing directories with owner-only
    /// access. Reject links, unsafe paths and untrusted directory identities.
    pub fn open(path: &Path) -> io::Result<Self> {
        Self::private(path, Access::OpenOrCreate)
    }

    /// Pin an existing private directory. Never create a missing source.
    pub fn existing(path: &Path) -> io::Result<Self> {
        Self::private(path, Access::Existing)
    }

    /// Create a new owner-only directory under existing, checked ancestors.
    /// Fail if the destination already exists, even when empty or private.
    pub fn create_new(path: &Path) -> io::Result<Self> {
        Self::private(path, Access::CreateNew)
    }

    /// Open a single-link private regular file for reading and validate the
    /// resulting handle. Callers must bound reads according to the file type.
    pub fn open_private(&self, name: &str) -> io::Result<std::fs::File> {
        self.open_policy(name)
    }

    /// Read a bounded private policy file, rejecting foreign entries and repository configuration.
    pub fn read_policy(&self, name: &str) -> io::Result<Vec<u8>> {
        use std::io::Read;
        for parent in self.path().ancestors() {
            match std::fs::symlink_metadata(parent.join(".git")) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => (),
                _ => return Err(denied("policy must be outside any repository")),
            }
        }
        let mut bytes = Vec::new();
        self.open_policy(name)?
            .take(65537)
            .read_to_end(&mut bytes)?;
        if bytes.len() > 65536 {
            return Err(denied("policy too large"));
        }
        Ok(bytes)
    }
}

fn validate_path(path: &Path) -> io::Result<()> {
    if !path.is_absolute()
        || path.file_name().is_none()
        || path.components().any(|c| matches!(c, Component::ParentDir))
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "use an absolute, dedicated state directory without parent traversal",
        ));
    }
    Ok(())
}

fn denied(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, message)
}

#[cfg(test)]
mod tests;
