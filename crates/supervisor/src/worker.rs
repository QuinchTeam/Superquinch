use std::io;
use std::process::Stdio;
use std::time::Duration;

use process_wrap::tokio::{ChildWrapper, CommandWrap, KillOnDrop};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::{ChildStderr, ChildStdin, ChildStdout, Command};
use tokio::sync::Semaphore;
use tokio::time::{sleep, timeout};

use crate::{Error, executable};

// Eight 4096-byte messages plus an instruction can each expand sixfold when JSON escaped.
const REQUEST_BYTES: usize = 256 * 1024;
const RESPONSE_BYTES: usize = 64 * 1024;
const DIAGNOSTIC_BYTES: u64 = 8 * 1024;
const ATTEMPT_TIMEOUT: Duration = Duration::from_secs(5);
const CLEANUP_TIMEOUT: Duration = Duration::from_secs(2);
const RESTART_DELAY: Duration = Duration::from_millis(50);
pub(super) static WORKERS: Semaphore = Semaphore::const_new(8);

/// Run the pure built-in fake once, with at most one restart after a nonzero exit.
///
/// Send one JSON object (up to 256 KiB) followed by EOF. Return one JSON object
/// (up to 64 KiB) and discard up to 8 KiB of diagnostics. The caller owns schema
/// validation. At most eight workers may be admitted per process. Each attempt
/// gets five seconds, then up to two seconds for forced cleanup. Dropping this
/// future requests immediate termination of the owned group or job.
///
/// This restart policy is valid only for deterministic, side-effect-free work.
pub async fn run_worker(input: &[u8]) -> Result<Vec<u8>, Error> {
    run_in_pool(input, &WORKERS).await
}

async fn run_in_pool(input: &[u8], pool: &Semaphore) -> Result<Vec<u8>, Error> {
    let _permit = pool.try_acquire().map_err(|_| Error::Busy)?;
    if input.len() > REQUEST_BYTES || !is_object(input) {
        return Err(Error::InvalidRequest);
    }
    run_with_restart(input, || {
        let mut command = executable()?;
        command.arg("__worker");
        Ok(command)
    })
    .await
}

fn is_object(bytes: &[u8]) -> bool {
    matches!(
        serde_json::from_slice(bytes),
        Ok(serde_json::Value::Object(_))
    )
}

async fn run_with_restart(
    input: &[u8],
    mut command: impl FnMut() -> Result<Command, Error>,
) -> Result<Vec<u8>, Error> {
    let mut result = attempt(command()?, input, ATTEMPT_TIMEOUT).await;
    if matches!(result, Err(Error::Exited(_))) {
        sleep(RESTART_DELAY).await;
        result = attempt(command()?, input, ATTEMPT_TIMEOUT).await;
    }
    let output = result?;
    if !is_object(&output) {
        return Err(Error::InvalidResponse);
    }
    Ok(output)
}

async fn attempt(command: Command, input: &[u8], deadline: Duration) -> Result<Vec<u8>, Error> {
    let mut worker = Worker::spawn(command)?;
    let result = timeout(deadline, worker.exchange(input))
        .await
        .unwrap_or(Err(Error::Timeout));
    if !worker.reaped {
        worker.terminate().await?;
    }
    result
}

// KillOnDrop handles the direct child. The explicit guard also signals its Unix group
// when a caller cancels while a pipe or wait operation is pending.
pub(super) struct Worker {
    child: Box<dyn ChildWrapper>,
    reaped: bool,
}

impl Worker {
    pub(super) fn reaped(&self) -> bool {
        self.reaped
    }

    pub(super) fn spawn(mut command: Command) -> Result<Self, Error> {
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut group = CommandWrap::from(command);
        group.wrap(KillOnDrop);
        #[cfg(unix)]
        group.wrap(process_wrap::tokio::ProcessGroup::leader());
        #[cfg(target_os = "linux")]
        group.wrap(process_wrap::tokio::PropagateThreadDeath::default());
        #[cfg(windows)]
        {
            use process_wrap::tokio::{CreationFlags, JobObject};
            use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
            // Spawn suspended, assign the job, then resume. A worker cannot race assignment.
            group.wrap(CreationFlags(CREATE_NO_WINDOW)).wrap(JobObject);
        }
        let child = group.spawn().map_err(|e| Error::Launch(e.kind()))?;
        Ok(Self {
            child,
            reaped: false,
        })
    }

    pub(super) fn pipes(&mut self) -> Result<(ChildStdin, ChildStdout, ChildStderr), Error> {
        let missing = Error::Communication(io::ErrorKind::BrokenPipe);
        Ok((
            self.child.stdin().take().ok_or(missing)?,
            self.child.stdout().take().ok_or(missing)?,
            self.child.stderr().take().ok_or(missing)?,
        ))
    }

    async fn exchange(&mut self, input: &[u8]) -> Result<Vec<u8>, Error> {
        let (mut stdin, stdout, stderr) = self.pipes()?;
        let send = async move {
            stdin.write_all(input).await.map_err(communication)?;
            drop(stdin); // EOF is the graceful end-of-request signal.
            Ok(())
        };
        // Never serialize writes and reads. A child may fill either output pipe before
        // reading its input. Keep the leader unreaped until inherited pipes reach EOF.
        let ((), output, ()) = tokio::try_join!(
            send,
            read_response(stdout),
            discard(stderr, DIAGNOSTIC_BYTES)
        )?;
        self.wait().await?;
        Ok(output)
    }

    pub(super) async fn wait(&mut self) -> Result<(), Error> {
        #[cfg(unix)]
        let (termination, group) = self.stop_descendants().await?;
        let status = self.child.wait().await.map_err(communication)?;
        self.reaped = true;
        #[cfg(unix)]
        after_reap(termination, Some(group))?;
        if !status.success() {
            return Err(Error::Exited(status.code()));
        }
        Ok(())
    }

    #[cfg(unix)]
    async fn stop_descendants(&mut self) -> Result<(io::Result<()>, u32), Error> {
        use rustix::process::{Pid, WaitId, WaitIdOptions, waitid};

        // EOF alone misses grandchildren that redirected all their pipes.
        // Observe leader exit without reaping it. Its unreaped PID pins the
        // group until we signal remaining members, preserving the exit status
        // and avoiding signals to an unrelated process after PID reuse.
        let group = self.child.id().filter(|&id| id > 1).ok_or(Error::Cleanup)?;
        let pid = Pid::from_raw(i32::try_from(group).map_err(|_| Error::Cleanup)?)
            .ok_or(Error::Cleanup)?;
        let flags = WaitIdOptions::EXITED | WaitIdOptions::NOHANG | WaitIdOptions::NOWAIT;
        let mut interval = Duration::from_millis(1);
        loop {
            if rustix::io::retry_on_intr(|| waitid(WaitId::Pid(pid), flags))
                .map_err(|_| Error::Cleanup)?
                .is_some()
            {
                return Ok((self.child.start_kill(), group));
            }
            // Only reached after both pipes reach EOF. Nonblocking checks keep
            // the normal attempt deadline and cancellation path in control.
            sleep(interval).await;
            interval = (interval * 2).min(Duration::from_millis(64));
        }
    }

    pub(super) async fn terminate(&mut self) -> Result<(), Error> {
        // A process may have exited concurrently. Always try to reap it.
        let group = self.child.id();
        let termination = self.child.start_kill();
        timeout(CLEANUP_TIMEOUT, self.child.wait())
            .await
            .map_err(|_| Error::Cleanup)?
            .map_err(|_| Error::Cleanup)?;
        self.reaped = true;
        // A reaped leader alone doesn't establish that its whole group received the signal.
        after_reap(termination, group)
    }
}

fn after_reap(termination: io::Result<()>, group: Option<u32>) -> Result<(), Error> {
    #[cfg(unix)]
    {
        use rustix::io::Errno;
        use rustix::process::{Pid, test_kill_process_group};
        // Darwin may return EPERM for a group containing only zombies.
        // After a successful wait, probe with signal zero. No signal is sent.
        // A live, inaccessible or reused group still fails closed. Never probe
        // the special targets 0 (our own group) or -1 (all processes).
        if let Err(error) = &termination
            && Errno::from_io_error(error) == Some(Errno::PERM)
            && let Some(id) = group.filter(|&id| id > 1)
            && let Ok(raw) = i32::try_from(id)
            && let Some(pid) = Pid::from_raw(raw)
            && test_kill_process_group(pid) == Err(Errno::SRCH)
        {
            return Ok(());
        }
    }
    #[cfg(not(unix))]
    let _ = group;
    crate::group_signal_result(termination).map_err(|_| Error::Cleanup)
}

impl Drop for Worker {
    fn drop(&mut self) {
        if !self.reaped {
            let _ = self.child.start_kill();
        }
    }
}

pub(super) fn communication(error: io::Error) -> Error {
    Error::Communication(error.kind())
}

async fn read_response(stdout: impl AsyncRead + Unpin) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    stdout
        .take(RESPONSE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(communication)?;
    if bytes.len() > RESPONSE_BYTES {
        return Err(Error::OutputLimit);
    }
    Ok(bytes)
}

pub(super) async fn discard(stderr: impl AsyncRead + Unpin, limit: u64) -> Result<(), Error> {
    let count = tokio::io::copy(&mut stderr.take(limit + 1), &mut tokio::io::sink())
        .await
        .map_err(communication)?;
    if count > limit {
        return Err(Error::DiagnosticsLimit);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
