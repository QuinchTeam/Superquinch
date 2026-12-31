//! The supervisor starts a second copy of this executable, never a program from PATH.

use std::{ffi::OsString, io::ErrorKind, path::Path, process::ExitCode, time::Duration};

use superquinch_client::{CONNECT_TIMEOUT, request, status_on, stop_on};
use superquinch_core::SessionState;
use superquinch_ipc::{DataDir, Stream, connect, peer_pid};
use superquinch_protocol::{Call, Reply};
use superquinch_supervisor::{Daemon, start_daemon};
use tokio::time::{sleep, timeout};

const START_TIMEOUT: Duration = Duration::from_secs(10);
const HANDSHAKE_FAILED: &str = "Could not verify the local daemon. Check its status and try again.";
const START_FAILED: &str = "The daemon could not start. Check the private data directory.";
const CHANGED: &str = "The daemon or its work changed. Refresh before trying again.";
const BUSY: &str =
    "Finish active tasks, approvals, plans and workspace operations before restarting.";
const STOP_UNKNOWN: &str =
    "Shutdown was not confirmed. Reconnect to check the daemon before retrying.";

/// Dispatch only the two fixed supervisor invocations, before opening any windows.
pub(super) fn headless(args: &[OsString]) -> Option<ExitCode> {
    let success = match args {
        [command] if command == "__worker" => superquinch_daemon::worker().is_ok(),
        [flag, path, command, action]
            if flag == "--data-dir" && command == "daemon" && action == "run" =>
        {
            let Ok(data) = DataDir::open(Path::new(path)) else {
                return Some(ExitCode::FAILURE);
            };
            let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return Some(ExitCode::FAILURE);
            };
            // run acquires the exclusive endpoint and validates recovery state
            // before opening the store, just as it does for the CLI.
            runtime.block_on(superquinch_daemon::run(&data)).is_ok()
        }
        _ => return None,
    };
    Some(if success {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

/// Reuse a compatible daemon or launch this executable in its service mode.
pub(super) async fn start(path: &Path) -> Result<u32, String> {
    let data = DataDir::open(path).map_err(|_| "Cannot open the private data directory.")?;
    connect_or_start(&data).await
}

pub(super) async fn stop_idle(path: &Path, pid: u32, cursor: u64) -> Result<(), String> {
    let data = DataDir::existing(path).map_err(|_| CHANGED)?;
    match request(&data, Call::StopIdle { pid, cursor }).await {
        Ok(Reply::Stopping {}) => Ok(()),
        Err(e) if e.fault.code == -32009 => Err(
            "Service busy or changed. Finish work, close approval listeners and refresh.".into(),
        ),
        _ => Err(STOP_UNKNOWN.into()),
    }
}

/// Only the explicitly confirmed restart invokes this path. Ordinary startup
/// and reconnect never stop another service.
pub(super) async fn upgrade(path: &Path, expected_pid: u32) -> Result<u32, String> {
    let data = DataDir::existing(path).map_err(|_| CHANGED)?;
    stop_old(&data, expected_pid).await?;
    // The daemon replies only after draining work, closing SQLite and releasing
    // its listener. Keep the original directory handle across that boundary.
    data.revalidate().map_err(|_| CHANGED)?;
    connect_or_start(&data).await
}

async fn stop_old(data: &DataDir, expected_pid: u32) -> Result<(), String> {
    // Legacy RPC accepts a single command per connection. Reserve the stop
    // stream first so a new owner can never receive the shutdown. Stay below
    // the server's five-second frame deadline while inspecting other streams.
    let (stream, cursor) = timeout(Duration::from_secs(4), async {
        let stream = connect(data).await.map_err(|_| HANDSHAKE_FAILED)?;
        if peer_pid(&stream).ok() != Some(expected_pid) {
            return Err(CHANGED);
        }
        let cursor = review_idle(data, expected_pid).await?;
        Ok((stream, cursor))
    })
    .await
    .map_err(|_| HANDSHAKE_FAILED)??;
    // Services with chat support can refuse a stale cursor or pending work
    // atomically. Older services only support the double review above.
    timeout(
        Duration::from_secs(65),
        stop_on(stream, expected_pid, cursor),
    )
    .await
    .map_err(|_| STOP_UNKNOWN)?
    .map_err(|e| {
        if e.code == -32009 {
            BUSY.into()
        } else {
            STOP_UNKNOWN.into()
        }
    })
}

async fn review_idle(data: &DataDir, expected_pid: u32) -> Result<Option<u64>, &'static str> {
    let stream = connect(data).await.map_err(|_| HANDSHAKE_FAILED)?;
    if peer_pid(&stream).ok() != Some(expected_pid) {
        return Err(CHANGED);
    }
    let Ok(Reply::Status {
        pid,
        cursor,
        sessions,
        profiles,
    }) = status_on(stream).await
    else {
        return Err(HANDSHAKE_FAILED);
    };
    if pid != expected_pid {
        return Err(CHANGED);
    }
    match request(data, Call::DesktopTeams {}).await {
        Err(failure) if failure.fault.code == -32601 => {}
        Ok(Reply::Chats { .. }) => {
            return Err("This daemon already supports automatic team routing. Reconnect instead.");
        }
        _ => return Err(HANDSHAKE_FAILED),
    }
    let before = request(data, Call::Monitor {})
        .await
        .map_err(|_| HANDSHAKE_FAILED)?;
    let Reply::Monitor {
        pid: owner,
        cursor: at,
        sessions: rows,
        profiles: labels,
        ..
    } = &before
    else {
        return Err(HANDSHAKE_FAILED);
    };
    if *owner != pid || *at != cursor || sessions != rows.len() || profiles != labels.len() {
        return Err(CHANGED);
    }
    let mut ids = std::collections::BTreeSet::new();
    for row in rows {
        if !labels.contains_key(&row.session.profile) || !ids.insert(row.session.id) {
            return Err(HANDSHAKE_FAILED);
        }
        if row.running
            || row.remaining_ms.is_some()
            || row.session.task.is_some()
            || row.can_steer
            || row.can_interrupt
            || matches!(
                row.session.state,
                SessionState::Starting | SessionState::Assigned | SessionState::Running
            )
        {
            return Err(BUSY);
        }
    }
    let Ok(Reply::Plans { plans }) = request(data, Call::Plans {}).await else {
        return Err(HANDSHAKE_FAILED);
    };
    if plans.iter().any(|plan| !plan.done) {
        return Err(BUSY);
    }
    let Ok(Reply::Workspaces { workspaces }) = request(data, Call::Workspaces {}).await else {
        return Err(HANDSHAKE_FAILED);
    };
    if workspaces.iter().any(|workspace| workspace.busy) {
        return Err(BUSY);
    }
    // Monitor includes the owner PID, journal cursor, revision and live flags.
    // Chat support predates automatic routing. Only pre-chat daemons lack StopIdle.
    match request(data, Call::Monitor {}).await {
        Ok(after) if before == after => match request(data, Call::Chats {}).await {
            Ok(Reply::Chats { chats }) if chats.iter().any(|room| !room.queued.is_empty()) => {
                Err(BUSY)
            }
            Ok(Reply::Chats { .. }) => Ok(Some(cursor)),
            Err(failure) if failure.fault.code == -32601 => Ok(None),
            _ => Err(HANDSHAKE_FAILED),
        },
        _ => Err(CHANGED),
    }
}

async fn connect_or_start(data: &DataDir) -> Result<u32, String> {
    if let Some(pid) = probe(data).await? {
        return Ok(pid);
    }

    let mut child = start_daemon(data.path()).map_err(|_| START_FAILED)?;
    let ready = timeout(START_TIMEOUT, wait_for_child(data, &mut child))
        .await
        .unwrap_or_else(|_| Err("The local daemon took too long to start.".into()));
    if let Ok(Some(pid)) = ready {
        return Ok(pid);
    }
    // Only our retained launch handle can be signalled, even if another
    // instance won the race. Never send Stop to a shared endpoint.
    if !matches!(timeout(CONNECT_TIMEOUT, child.kill()).await, Ok(Ok(()))) {
        return Err("Could not confirm cleanup after the daemon failed to start.".into());
    }
    let _ = ready?;
    // A competing starter may have claimed the endpoint. Authenticate it
    // independently after our own process has exited.
    probe(data).await?.ok_or_else(|| START_FAILED.into())
}

async fn probe(data: &DataDir) -> Result<Option<u32>, String> {
    let stream = match timeout(CONNECT_TIMEOUT, connect(data)).await {
        Ok(Ok(stream)) => stream,
        Ok(Err(error)) if absent(error.kind()) => return Ok(None),
        // A busy, inaccessible or unresponsive service can still own the store.
        _ => return Err(HANDSHAKE_FAILED.into()),
    };
    timeout(START_TIMEOUT, async {
        let pid = status(stream).await?;
        verify_teams(data, pid).await.map(Some)
    })
    .await
    .map_err(|_| HANDSHAKE_FAILED)?
}

fn absent(kind: ErrorKind) -> bool {
    matches!(kind, ErrorKind::NotFound | ErrorKind::ConnectionRefused)
}

async fn status(stream: Stream) -> Result<u32, String> {
    let actual = peer_pid(&stream).map_err(|_| HANDSHAKE_FAILED)?;
    match status_on(stream).await {
        Ok(Reply::Status { pid, .. }) if pid == actual => Ok(pid),
        _ => Err(HANDSHAKE_FAILED.into()),
    }
}

async fn verify_teams(data: &DataDir, pid: u32) -> Result<u32, String> {
    match request(data, Call::DesktopTeams {}).await {
        Ok(Reply::Chats { .. }) => {}
        Err(failure) if matches!(failure.fault.code, -32601 | -32001) => {
            return Err(
                "Restart the service when idle to enable automatic routing in team chats.".into(),
            );
        }
        _ => return Err(HANDSHAKE_FAILED.into()),
    }
    // Each RPC uses a separate authenticated connection. A valid reply from
    // a replacement process cannot complete an earlier startup handshake.
    let stream = connect(data).await.map_err(|_| HANDSHAKE_FAILED)?;
    match status(stream).await {
        Ok(current) if current == pid => Ok(pid),
        _ => Err(HANDSHAKE_FAILED.into()),
    }
}

async fn wait_for_child(data: &DataDir, child: &mut Daemon) -> Result<Option<u32>, String> {
    let expected = child.id().ok_or(START_FAILED)?;
    let mut delay = Duration::from_millis(10);
    loop {
        if child.try_wait().map_err(|_| START_FAILED)?.is_some() {
            return Ok(None);
        }
        match connect(data).await {
            Ok(stream) => {
                if status(stream).await? != expected {
                    return Ok(None);
                }
                verify_teams(data, expected).await?;
                return Ok(child
                    .try_wait()
                    .map_err(|_| START_FAILED)?
                    .is_none()
                    .then_some(expected));
            }
            // The new socket may briefly exist before the final chmod.
            Err(error) if absent(error.kind()) || error.kind() == ErrorKind::PermissionDenied => {
                sleep(delay).await;
                delay = (delay * 2).min(Duration::from_millis(200));
            }
            Err(_) => return Err(HANDSHAKE_FAILED.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use superquinch_ipc::Listener;
    use superquinch_protocol::{
        Fault, Incoming, Outcome, Response, decode, read_frame, write_frame,
    };
    use tokio::io::BufReader;

    fn temporary_root() -> tempfile::TempDir {
        let mut builder = tempfile::Builder::new();
        builder.prefix("sq-service-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        #[cfg(target_os = "macos")]
        return builder.tempdir_in("/private/tmp").unwrap();
        #[cfg(not(target_os = "macos"))]
        builder.tempdir().unwrap()
    }

    #[test]
    fn only_the_supervisors_exact_arguments_select_an_internal_mode() {
        assert!(headless(&[]).is_none());
        assert!(headless(&["--data-dir".into(), "relative".into()]).is_none());
        assert!(headless(&["__worker".into(), "payload".into()]).is_none());
        assert!(headless(&["daemon".into(), "run".into()]).is_none());
        let invalid = ["--data-dir", "relative", "daemon", "run"].map(OsString::from);
        assert_eq!(headless(&invalid), Some(ExitCode::FAILURE));
    }

    #[test]
    fn the_embedded_daemon_rejects_an_unfinished_restore_before_opening_sqlite() {
        let root = temporary_root();
        let path = root.path().join("restore");
        DataDir::create_new(&path).unwrap();
        std::fs::write(path.join("recovery-incomplete"), b"").unwrap();
        let args = [
            "--data-dir".into(),
            path.clone().into_os_string(),
            "daemon".into(),
            "run".into(),
        ];
        assert_eq!(headless(&args), Some(ExitCode::FAILURE));
        assert!(!path.join("state.sqlite3").exists());
    }

    #[tokio::test]
    async fn a_real_headless_service_can_be_reused_without_a_gui_or_provider() {
        let root = temporary_root();
        let path = root.path().join("store");
        let data = DataDir::create_new(&path).unwrap();
        let args = [
            "--data-dir".into(),
            path.clone().into_os_string(),
            "daemon".into(),
            "run".into(),
        ];
        let service = std::thread::spawn(move || headless(&args));
        timeout(START_TIMEOUT, async {
            while !service.is_finished() {
                if let Ok(Some(pid)) = probe(&data).await {
                    assert_eq!(pid, std::process::id());
                    return;
                }
                sleep(Duration::from_millis(10)).await;
            }
            panic!("test daemon exited before accepting chats");
        })
        .await
        .unwrap();
        assert!(upgrade(&path, std::process::id()).await.is_err());
        assert!(stop_idle(&path, std::process::id(), 1).await.is_err());
        assert!(stop_idle(&path, 0, 0).await.is_err());
        let store = path.clone();
        let result = tokio::spawn(async move { start(&path).await })
            .await
            .unwrap();
        stop_idle(&store, std::process::id(), 0).await.unwrap();
        assert_eq!(service.join().unwrap(), Some(ExitCode::SUCCESS));
        assert_eq!(result, Ok(std::process::id()));
    }

    fn status(pid: u32) -> Outcome {
        Outcome::Result(Reply::Status {
            pid,
            profiles: 0,
            sessions: 0,
            cursor: 0,
        })
    }

    async fn existing(responses: Vec<(Call, Outcome)>) -> Result<u32, String> {
        scripted(None, responses).await
    }

    // A stop can only arrive on the connection held across the review. A
    // rejected review must close that stream without sending a single frame.
    async fn scripted(
        upgrade_pid: Option<u32>,
        responses: Vec<(Call, Outcome)>,
    ) -> Result<u32, String> {
        let root = temporary_root();
        let path = root.path().join("store");
        let data = DataDir::create_new(&path).unwrap();
        let mut listener = Listener::bind(&data).unwrap();
        let peer = async {
            let mut held = if upgrade_pid.is_some() {
                Some(listener.accept().await.unwrap())
            } else {
                None
            };
            for (call, outcome) in responses {
                let stream = if matches!(call, Call::Stop {} | Call::StopIdle { .. }) {
                    held.take().unwrap()
                } else {
                    listener.accept().await.unwrap()
                };
                let mut stream = BufReader::new(stream);
                let bytes = read_frame(&mut stream).await.unwrap().unwrap();
                let Incoming::Request(request) = decode(&bytes) else {
                    panic!("expected a local request");
                };
                assert_eq!(request.call, call);
                let reply = Response::new(request.id, outcome);
                write_frame(stream.get_mut(), &reply).await.unwrap();
                #[cfg(windows)]
                assert!(read_frame(&mut stream).await.unwrap().is_none());
            }
            if let Some(unused) = held {
                assert!(
                    read_frame(&mut BufReader::new(unused))
                        .await
                        .unwrap()
                        .is_none()
                );
            }
        };
        let client = async {
            match upgrade_pid {
                Some(pid) => stop_old(&data, pid).await.map(|()| pid),
                None => start(&path).await,
            }
        };
        let (result, ()) = timeout(Duration::from_secs(3), async { tokio::join!(client, peer) })
            .await
            .unwrap();
        result
    }

    #[tokio::test]
    async fn reuse_only_a_stable_peer_that_supports_team_routing() {
        let expected = std::process::id();
        assert!(
            existing(vec![(Call::Status {}, status(expected + 1))])
                .await
                .is_err()
        );
        for pid in [expected, expected + 1] {
            let result = existing(vec![
                (Call::Status {}, status(expected)),
                (
                    Call::DesktopTeams {},
                    Outcome::Result(Reply::Chats { chats: vec![] }),
                ),
                (Call::Status {}, status(pid)),
            ])
            .await;
            if pid == expected {
                assert_eq!(result, Ok(pid));
            } else {
                assert!(result.is_err());
            }
        }
    }

    #[tokio::test]
    async fn leave_an_older_daemon_running_and_suppress_its_diagnostics() {
        let result = existing(vec![
            (Call::Status {}, status(std::process::id())),
            (
                Call::DesktopTeams {},
                Outcome::Error(Fault::new(-32601, "private path")),
            ),
        ])
        .await;
        let message = result.unwrap_err();
        assert!(message.contains("team chats"));
        assert!(!message.contains("private path"));
    }

    fn old_service() -> Vec<(Call, Outcome)> {
        use superquinch_protocol::{Session, SessionRef, SessionStatus};
        let pid = std::process::id();
        let profile = superquinch_core::ProfileId::new("offline").unwrap();
        let monitor = Outcome::Result(Reply::Monitor {
            pid,
            revision: 7,
            cursor: 2,
            profiles: [(profile.clone(), "fake".into())].into(),
            sessions: vec![SessionStatus {
                session: Session {
                    id: SessionRef::generate(),
                    profile,
                    parent: None,
                    state: SessionState::Idle,
                    task: None,
                    queued: 0,
                },
                editor: false,
                running: false,
                remaining_ms: None,
                can_arm: false,
                can_cancel: true,
                can_steer: false,
                can_interrupt: false,
            }],
        });
        vec![
            (
                Call::Status {},
                Outcome::Result(Reply::Status {
                    pid,
                    cursor: 2,
                    sessions: 1,
                    profiles: 1,
                }),
            ),
            (
                Call::DesktopTeams {},
                Outcome::Error(Fault::new(-32601, "Method not found")),
            ),
            (Call::Monitor {}, monitor.clone()),
            (
                Call::Plans {},
                Outcome::Result(Reply::Plans { plans: vec![] }),
            ),
            (
                Call::Workspaces {},
                Outcome::Result(Reply::Workspaces { workspaces: vec![] }),
            ),
            (Call::Monitor {}, monitor),
            (
                Call::Chats {},
                Outcome::Error(Fault::new(-32601, "No chat support")),
            ),
            (Call::Stop {}, Outcome::Result(Reply::Stopping {})),
        ]
    }

    #[tokio::test]
    async fn explicit_upgrade_requires_an_idle_old_service_and_confirmed_shutdown() {
        let pid = std::process::id();
        let root = temporary_root();
        let absent = root.path().join("absent");
        assert!(upgrade(&absent, pid).await.is_err());
        assert!(!absent.exists());
        assert_eq!(scripted(Some(pid), old_service()).await, Ok(pid));
        let mut refused = old_service();
        refused.last_mut().unwrap().1 = Outcome::Error(Fault::internal());
        assert_eq!(
            scripted(Some(pid), refused).await.unwrap_err(),
            STOP_UNKNOWN
        );
    }

    #[tokio::test]
    async fn chat_service_without_team_routing_requires_an_atomic_idle_stop() {
        let pid = std::process::id();
        let mut calls = old_service();
        calls[6].1 = Outcome::Result(Reply::Chats { chats: vec![] });
        calls[7].0 = Call::StopIdle { pid, cursor: 2 };
        assert_eq!(scripted(Some(pid), calls.clone()).await, Ok(pid));
        calls[7].1 = Outcome::Error(Fault::new(-32009, "changed"));
        assert_eq!(scripted(Some(pid), calls).await.unwrap_err(), BUSY);
    }

    #[tokio::test]
    async fn queued_chat_blocks_an_upgrade_even_with_an_idle_session() {
        let mut calls = old_service();
        calls.truncate(7);
        let Outcome::Result(Reply::Monitor { sessions, .. }) = &calls[2].1 else {
            unreachable!()
        };
        let lead = sessions[0].session.id;
        calls[6].1 = Outcome::Result(Reply::Chats {
            chats: vec![superquinch_protocol::ChatSummary {
                lead,
                scope: None,
                title: None,
                members: vec![lead],
                total: 1,
                updated_ms: 1,
                queued: [(lead, 1)].into(),
            }],
        });
        assert_eq!(
            scripted(Some(std::process::id()), calls).await.unwrap_err(),
            BUSY
        );
    }

    #[tokio::test]
    async fn an_unverified_compatible_or_changing_peer_never_receives_stop() {
        let pid = std::process::id();
        assert_eq!(scripted(Some(pid + 1), vec![]).await.unwrap_err(), CHANGED);
        let wrong_pid = vec![(Call::Status {}, status(pid + 1))];
        assert_eq!(scripted(Some(pid), wrong_pid).await.unwrap_err(), CHANGED);
        for response in [
            Outcome::Result(Reply::Chats { chats: vec![] }),
            Outcome::Error(Fault::new(-32001, "Unverified request")),
            Outcome::Error(Fault::internal()),
        ] {
            let mut calls = old_service();
            calls.truncate(2);
            calls[1].1 = response;
            assert!(scripted(Some(pid), calls).await.is_err());
        }
        let mut changed = old_service();
        changed.truncate(6);
        let Outcome::Result(Reply::Monitor { revision, .. }) = &mut changed[5].1 else {
            unreachable!()
        };
        *revision += 1;
        assert_eq!(scripted(Some(pid), changed).await.unwrap_err(), CHANGED);
    }

    #[tokio::test]
    async fn running_work_pending_approvals_plans_and_busy_workspaces_block_an_upgrade() {
        use superquinch_protocol::{
            PlanRef, PlanSummary, SessionRef, TaskRef, Worktree, WorktreeState,
        };
        let pid = std::process::id();
        for (running, remaining_ms, task) in [
            (true, None, None),
            (false, Some(100), None),
            (false, None, Some(TaskRef::generate())),
        ] {
            let mut calls = old_service();
            calls.truncate(3);
            let Outcome::Result(Reply::Monitor { sessions, .. }) = &mut calls[2].1 else {
                unreachable!()
            };
            let row = &mut sessions[0];
            row.running = running;
            row.remaining_ms = remaining_ms;
            row.session.task = task;
            assert_eq!(scripted(Some(pid), calls).await.unwrap_err(), BUSY);
        }
        let unfinished = Reply::Plans {
            plans: vec![PlanSummary {
                plan: PlanRef::generate(),
                started_ms: 1,
                tasks: 1,
                done: false,
                paused: true,
            }],
        };
        let busy = Reply::Workspaces {
            workspaces: vec![Worktree {
                repository: superquinch_core::ProfileId::new("repo").unwrap(),
                session: SessionRef::generate(),
                task: TaskRef::generate(),
                state: WorktreeState::Ready,
                branch: "work".into(),
                base: "base".into(),
                path: None,
                claims: vec![],
                busy: true,
            }],
        };
        for (index, reply) in [(3, unfinished), (4, busy)] {
            let mut calls = old_service();
            calls.truncate(index + 1);
            calls[index].1 = Outcome::Result(reply);
            assert_eq!(scripted(Some(pid), calls).await.unwrap_err(), BUSY);
        }
    }
}
