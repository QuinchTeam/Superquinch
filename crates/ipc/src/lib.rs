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
pub use unix::{DataDir, Listener, Stream, connect};

#[cfg(windows)]
#[allow(
    unsafe_code,
    reason = "Win32 token, ACL and pipe security calls are isolated here"
)]
mod windows;
#[cfg(windows)]
pub use windows::{DataDir, Listener, Stream, connect};

use std::io;
use std::path::{Component, Path};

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
