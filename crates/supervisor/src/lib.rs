//! Supervised daemon, fake workers and explicitly authorized local programs.
//! Requires a Tokio runtime with I/O and time enabled. This is not a sandbox.
#![forbid(unsafe_code)]
#![deny(missing_docs)]

use std::io;
use std::path::Path;
use std::process::{ExitStatus, Stdio};

use process_wrap::tokio::{ChildWrapper, CommandWrap};
use thiserror::Error;
use tokio::process::Command;

mod check;
mod lines;
mod program;
mod worker;

pub use check::CheckOutput;
pub use lines::LineProcess;
pub use program::{
    Authentication, ClaudeAction, ClaudeSettings, Program, claude_terminal_available,
};
pub use worker::run_worker;

/// Bounded failure categories. No child output, input, paths or environment values.
#[derive(Debug, Clone, Copy, Error, PartialEq, Eq)]
pub enum Error {
    /// The caller must resolve the data directory before detaching.
    #[error("daemon data directory must be absolute")]
    RelativeDirectory,
    /// The path, access mode, interpreter or immutable identity failed preflight.
    #[error("program or workspace is untrusted or changed")]
    UntrustedPath,
    /// A provider's installation directory permits writes outside the supported trust policy.
    #[error("harness installation directory is not protected against shared writes")]
    SharedInstallation,
    /// An environment choice was unauthorized or a required variable was unavailable.
    #[error("required program environment is unavailable or invalid")]
    Environment,
    /// Executable discovery, platform supervision or process creation failed.
    #[error("could not launch local process ({0})")]
    Launch(io::ErrorKind),
    /// No process slot is available. The request has not been submitted.
    #[error("worker capacity exhausted")]
    Busy,
    /// The request must be a bounded JSON object.
    #[error("invalid worker request")]
    InvalidRequest,
    /// The worker exited successfully but did not return one JSON object.
    #[error("invalid worker response")]
    InvalidResponse,
    /// A worker exceeded its stdout budget.
    #[error("worker response exceeded the byte limit")]
    OutputLimit,
    /// A worker exceeded its stderr budget.
    #[error("worker diagnostics exceeded the byte limit")]
    DiagnosticsLimit,
    /// Communication failed before the worker completed.
    #[error("worker communication failed ({0})")]
    Communication(io::ErrorKind),
    /// A worker failed. The exit code may be absent after a signal.
    #[error("worker exited unsuccessfully (code {0:?})")]
    Exited(Option<i32>),
    /// The worker did not finish the exchange and exit within its deadline.
    #[error("worker timed out")]
    Timeout,
    /// The supervisor could not confirm termination within its cleanup budget.
    #[error("worker cleanup could not be confirmed")]
    Cleanup,
}

fn executable() -> Result<Command, Error> {
    // On Linux, even an update which replaces the path must not change the running worker.
    #[cfg(target_os = "linux")]
    let path = Path::new("/proc/self/exe");
    #[cfg(not(target_os = "linux"))]
    let path = std::env::current_exe().map_err(|e| Error::Launch(e.kind()))?;
    clean_command(path)
}

#[expect(
    clippy::disallowed_methods,
    reason = "The sole launcher requires an absolute, preflighted program"
)]
fn clean_command(path: impl AsRef<Path>) -> Result<Command, Error> {
    let path = path.as_ref();
    if !path.is_absolute() {
        return Err(Error::UntrustedPath);
    }
    let mut command = Command::new(path);
    command.env_clear();
    #[cfg(unix)]
    command.current_dir("/");
    #[cfg(windows)]
    {
        // Required by Windows side-by-side assembly loading. Never inherit PATH or user secrets.
        let root = std::env::var_os("SystemRoot").ok_or(Error::Launch(io::ErrorKind::NotFound))?;
        command.env("SystemRoot", &root).current_dir(root);
    }
    Ok(command)
}

/// Startup handle for the independent daemon. Dropping it after readiness leaves the daemon alive.
/// Use the daemon protocol for orderly shutdown after the startup handshake.
pub struct Daemon(Box<dyn ChildWrapper>);

// A worker can finish between a pipe error and killpg. ESRCH means no process
// remains in the group to signal. Callers must still reap the child and check
// that wait succeeds. A signal failure alone cannot prove group absence.
fn group_signal_result(result: io::Result<()>) -> io::Result<()> {
    #[cfg(unix)]
    if let Err(error) = &result
        && rustix::io::Errno::from_io_error(error) == Some(rustix::io::Errno::SRCH)
    {
        return Ok(());
    }
    result
}

impl Daemon {
    /// Inspect the startup process ID. A PID is never an authentication credential.
    pub fn id(&self) -> Option<u32> {
        self.0.id()
    }

    /// Detect an early exit without blocking.
    pub fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        self.0.try_wait()
    }

    /// Reap the daemon after exit.
    pub async fn wait(&mut self) -> io::Result<ExitStatus> {
        self.0.wait().await
    }

    /// Abort a failed startup and reap the child. Never signal a previously reaped group.
    pub async fn kill(&mut self) -> io::Result<()> {
        if self.try_wait()?.is_none() {
            group_signal_result(self.0.start_kill())?;
            self.wait().await?;
        }
        Ok(())
    }
}

/// Start this executable's `daemon run` with an explicit absolute data directory.
///
/// All standard streams go to the null device. A new Unix session or detached Windows
/// process keeps terminal closure independent of daemon lifetime. The caller must
/// verify readiness over authenticated IPC before reporting a successful start.
pub fn start_daemon(data_dir: &Path) -> Result<Daemon, Error> {
    if !data_dir.is_absolute() {
        return Err(Error::RelativeDirectory);
    }
    let mut command = executable()?;
    command
        .arg("--data-dir")
        .arg(data_dir)
        .args(["daemon", "run"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        // Redirecting the standard streams alone leaves inheritable copies of the
        // launcher's pipes in a detached process. Capturing clients then wait for
        // EOF until the daemon dies. Only the worker needs inherited pipe handles.
        use std::os::windows::process::CommandExt;
        command.as_std_mut().inherit_handles(false);
    }
    let mut detached = CommandWrap::from(command);
    #[cfg(unix)]
    detached.wrap(process_wrap::tokio::ProcessSession);
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS};
        detached.wrap(process_wrap::tokio::CreationFlags(
            DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP,
        ));
    }
    detached
        .spawn()
        .map(Daemon)
        .map_err(|e| Error::Launch(e.kind()))
}
