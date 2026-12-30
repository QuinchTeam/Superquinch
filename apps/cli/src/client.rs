//! Daemon startup belongs to the installed CLI. Other clients only connect.
use std::{io::ErrorKind, time::Duration};
use superquinch_ipc::{DataDir, connect};
use superquinch_protocol::{Fault, Reply};
use superquinch_supervisor::{Daemon, start_daemon};
use tokio::time::{sleep, timeout};

use superquinch_client::{CONNECT_TIMEOUT, connection_error, status_on};
pub(super) use superquinch_client::{Failure, request};

const START_TIMEOUT: Duration = Duration::from_secs(10);
#[cfg(unix)]
const UNAVAILABLE: i32 = -32090;
const TIMEOUT: i32 = -32091;
const START_FAILED: i32 = -32094;

pub(super) async fn start(data: &DataDir) -> Result<Reply, Fault> {
    // An inaccessible, busy or unresponsive endpoint is never evidence of absence.
    match timeout(CONNECT_TIMEOUT, connect(data)).await {
        Ok(Err(e)) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) => {}
        // If a previous daemon died between bind and chmod, only the daemon's
        // locked, identity-checked bind can safely reclaim its stale socket.
        #[cfg(unix)]
        Ok(Err(e)) if e.kind() == ErrorKind::PermissionDenied => {
            return Err(Fault::new(
                UNAVAILABLE,
                "Daemon endpoint authentication failed. For stale sockets try superquinch daemon run",
            ));
        }
        Ok(Err(e)) => return Err(connection_error(e.kind())),
        Ok(Ok(_)) => {
            return Err(Fault::new(
                START_FAILED,
                "Daemon already running or endpoint in use",
            ));
        }
        Err(_) => return Err(Fault::new(TIMEOUT, "Daemon endpoint check timed out")),
    }
    let mut child = start_daemon(data.path())
        .map_err(|_| Fault::new(START_FAILED, "Could not launch the daemon"))?;
    let ready = timeout(START_TIMEOUT, wait_for_status(data, &mut child))
        .await
        .unwrap_or_else(|_| Err(Fault::new(TIMEOUT, "Daemon startup timed out")));
    // Only this attempt's retained child handle can be signalled. A racing
    // starter may own the endpoint, so never stop it through IPC or by PID.
    if ready.is_err() && !matches!(timeout(CONNECT_TIMEOUT, child.kill()).await, Ok(Ok(()))) {
        return Err(Fault::new(
            START_FAILED,
            "Could not confirm cleanup after failed startup",
        ));
    }
    ready
}

async fn wait_for_status(data: &DataDir, child: &mut Daemon) -> Result<Reply, Fault> {
    let exited = || {
        Fault::new(
            START_FAILED,
            "Daemon exited during startup. Check the data directory or run daemon run",
        )
    };
    let expected = child.id().ok_or_else(exited)?;
    let mut delay = Duration::from_millis(10);
    loop {
        if child.try_wait().map_err(|_| exited())?.is_some() {
            return Err(exited());
        }
        match connect(data).await {
            Ok(stream) => {
                // Binding precedes storage checks. The child can close a pipe
                // before replying if the store fails validation. An incomplete
                // handshake is a startup failure even before the child exits.
                return match status_on(stream)
                    .await
                    .map_err(|_| Fault::new(START_FAILED, "Daemon failed its startup handshake"))?
                {
                    reply @ Reply::Status { pid, .. } if pid == expected => {
                        if child.try_wait().map_err(|_| exited())?.is_some() {
                            return Err(exited());
                        }
                        Ok(reply)
                    }
                    _ => Err(Fault::new(
                        START_FAILED,
                        "Another process owns the daemon endpoint",
                    )),
                };
            }
            // A new Unix socket may exist briefly before its final chmod.
            Err(e)
                if matches!(
                    e.kind(),
                    ErrorKind::NotFound
                        | ErrorKind::ConnectionRefused
                        | ErrorKind::PermissionDenied
                ) =>
            {
                sleep(delay).await;
                delay = (delay * 2).min(Duration::from_millis(200));
            }
            Err(e) => return Err(connection_error(e.kind())),
        }
    }
}
