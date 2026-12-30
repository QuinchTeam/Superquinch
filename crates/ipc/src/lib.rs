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
pub use unix::{DataDir, Listener, Stream, connect, directory_identity};

#[cfg(windows)]
#[allow(
    unsafe_code,
    reason = "Win32 token, ACL and pipe security calls are isolated here"
)]
mod windows;
#[cfg(windows)]
pub use windows::{DataDir, Listener, Stream, connect, directory_identity};

use std::io;
use std::path::{Component, Path};

impl DataDir {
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
