use std::io::{Read, Write};

use tokio::io::{AsyncBufReadExt, BufReader};

use super::*;

const MODE: &str = "SUPERQUINCH_SUPERVISOR_TEST_CHILD";
const TEST: &str = "worker::tests::same_binary_gets_exact_input_and_no_user_environment";
const WATCHDOG: Duration = Duration::from_secs(10);

// Re-enter this test binary so the tests need no installed CLIs, interpreter or shell.
fn fixture(mode: &str) -> Command {
    let mut command = executable().unwrap();
    command
        .args(["--exact", TEST, "--nocapture"])
        .env(MODE, mode);
    command
}

#[tokio::test]
async fn same_binary_gets_exact_input_and_no_user_environment() {
    if let Ok(mode) = std::env::var(MODE) {
        child(&mode).await;
    }
    let input = vec![b'x'; REQUEST_BYTES];
    let output = attempt(fixture("echo"), &input, WATCHDOG).await.unwrap();
    // The Rust test harness prints its heading to stdout before invoking the fixture.
    assert!(output.ends_with(b"received 262144 bytes"));
}

async fn child(mode: &str) -> ! {
    #[cfg(unix)]
    if mode == "hidden" || mode == "leader" {
        hidden_descendant(mode).await;
    }
    // These fixtures deliberately retain inherited stdout. EOF proves both processes
    // have relinquished the pipe, even when the grandchild outlives the leader.
    if mode == "tree" || mode == "orphan" {
        let mut descendant = fixture("hang").spawn().unwrap();
        if mode == "tree" {
            descendant.wait().await.unwrap();
        }
        std::process::exit(0);
    }
    if mode == "hang" {
        println!("\nready");
        std::io::stdout().flush().unwrap();
        // Bound any stray fixture if the test runner is itself terminated.
        std::thread::park_timeout(WATCHDOG * 3);
        std::process::exit(42);
    }

    if mode == "burst" {
        // Push beyond the usual pipe buffer before touching stdin. A write-then-read
        // implementation would now block on the parent's own large request.
        std::io::stdout()
            .write_all(&vec![b'x'; RESPONSE_BYTES + 1])
            .unwrap();
        std::io::stdout().flush().unwrap();
    }
    let mut input = Vec::new();
    std::io::stdin().read_to_end(&mut input).unwrap();
    match mode {
        "echo" => {
            for name in ["HOME", "USERPROFILE", "PATH", "RUST_LOG"] {
                assert!(std::env::var_os(name).is_none());
            }
            assert!(input.iter().all(|&byte| byte == b'x'));
            print!("received {} bytes", input.len());
        }
        "crash" => {
            eprintln!("private fixture diagnostics");
            std::process::exit(42);
        }
        "malformed" => print!("{{corrupt"),
        "burst" => {}
        "stderr" => std::io::stderr()
            .write_all(&vec![b'y'; DIAGNOSTIC_BYTES as usize + 1])
            .unwrap(),
        _ => panic!("unknown fixture"),
    }
    std::io::stdout().flush().unwrap();
    std::process::exit(0)
}

#[cfg(unix)]
async fn hidden_descendant(mode: &str) -> ! {
    use std::os::unix::net::UnixStream;

    let witness = std::env::var_os("WITNESS").unwrap();
    if mode == "hidden" {
        let mut stream = UnixStream::connect(witness).unwrap();
        stream.set_read_timeout(Some(WATCHDOG * 3)).unwrap();
        println!("\nconnected");
        std::io::stdout().flush().unwrap();
        // If the supervisor fails to clean up, the test's socket closing also
        // releases this fixture. No test process is allowed to wait forever.
        let _ = stream.read(&mut [0]);
        std::process::exit(0);
    }
    let mut child = fixture("hidden")
        .env("WITNESS", witness)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut reader = BufReader::new(child.stdout.take().unwrap()).lines();
    while reader.next_line().await.unwrap().unwrap() != "connected" {}
    // Close every inherited pipe on the grandchild and exit without reaping it.
    std::process::exit(0)
}

#[cfg(unix)]
#[tokio::test]
async fn a_clean_exit_also_stops_descendants_that_redirected_all_pipes() {
    use std::os::unix::net::UnixListener;

    let temp = tempfile::tempdir_in("/tmp").unwrap();
    let path = temp.path().join("witness");
    let listener = UnixListener::bind(&path).unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut command = fixture("leader");
    command.env("WITNESS", &path);
    attempt(command, b"", WATCHDOG).await.unwrap();
    let (mut stream, _) = listener.accept().unwrap();
    stream.set_nonblocking(false).unwrap();
    // Darwin can reject SO_RCVTIMEO on this already disconnected socket
    // with EINVAL. Bound the wait outside the socket and still require EOF.
    // The fixture's own watchdog bounds the read even if cleanup regresses.
    let eof = tokio::task::spawn_blocking(move || stream.read(&mut [0]));
    let bytes = timeout(Duration::from_secs(2), eof)
        .await
        .expect("a grandchild survived")
        .unwrap()
        .unwrap();
    assert_eq!(bytes, 0);
}

#[tokio::test]
async fn validates_requests_and_capacity_before_launch() {
    for invalid in [b"".as_slice(), b"[]", b"{}{}", b"{", &[0xff]] {
        assert_eq!(run_worker(invalid).await, Err(Error::InvalidRequest));
    }
    let oversized = format!("{{\"data\":\"{}\"}}", "x".repeat(REQUEST_BYTES));
    assert!(is_object(oversized.as_bytes()));
    assert_eq!(
        run_worker(oversized.as_bytes()).await,
        Err(Error::InvalidRequest)
    );
    assert!(matches!(
        crate::start_daemon(std::path::Path::new("relative")),
        Err(Error::RelativeDirectory)
    ));
    let pool = Semaphore::new(8);
    let _full = pool.try_acquire_many(8).unwrap();
    assert_eq!(run_in_pool(b"{}", &pool).await, Err(Error::Busy));
}

#[tokio::test]
async fn accepts_exact_stream_limits_and_stops_on_the_next_byte() {
    let full = vec![b'x'; RESPONSE_BYTES];
    assert_eq!(read_response(full.as_slice()).await.unwrap(), full);
    discard(
        vec![b'y'; DIAGNOSTIC_BYTES as usize].as_slice(),
        DIAGNOSTIC_BYTES,
    )
    .await
    .unwrap();
    for (mode, error) in [
        ("burst", Error::OutputLimit),
        ("stderr", Error::DiagnosticsLimit),
    ] {
        let input = vec![b'x'; REQUEST_BYTES];
        assert_eq!(attempt(fixture(mode), &input, WATCHDOG).await, Err(error));
    }
}

#[cfg(unix)]
#[test]
fn only_an_absent_process_group_can_race_a_successful_reap() {
    use crate::group_signal_result;
    use rustix::io::Errno;

    assert!(group_signal_result(Ok(())).is_ok());
    assert!(group_signal_result(Err(Errno::SRCH.into())).is_ok());
    for error in [Errno::PERM, Errno::INVAL, Errno::NOENT] {
        let failure = group_signal_result(Err(error.into())).unwrap_err();
        assert_eq!(Errno::from_io_error(&failure), Some(error));
    }
}

#[cfg(unix)]
#[tokio::test]
async fn a_denied_signal_needs_independent_evidence_that_the_group_is_gone() {
    use rustix::io::Errno;

    let mut worker = Worker::spawn(fixture("malformed")).unwrap();
    let group = worker.child.id();
    let denied = |id| after_reap(Err(Errno::PERM.into()), id);
    // The fixture waits for stdin. The group still exists, so an apparent
    // permission failure cannot be treated as proof that cleanup succeeded.
    assert_eq!(denied(group), Err(Error::Cleanup));
    timeout(WATCHDOG, worker.exchange(b"{}"))
        .await
        .unwrap()
        .unwrap();
    assert!(worker.reaped);
    assert_eq!(denied(group), Ok(()));
    for invalid in [None, Some(0), Some(1), Some(u32::MAX)] {
        assert_eq!(denied(invalid), Err(Error::Cleanup));
    }
    assert_eq!(
        after_reap(Err(Errno::INVAL.into()), group),
        Err(Error::Cleanup)
    );
}

#[tokio::test]
async fn restarts_one_crash_but_never_retries_bad_data_or_exposes_diagnostics() {
    for (mode, expected, attempts) in [
        ("crash", Error::Exited(Some(42)), 2),
        ("malformed", Error::InvalidResponse, 1),
    ] {
        let mut count = 0;
        let error = run_with_restart(b"{}", || {
            count += 1;
            Ok(fixture(mode))
        })
        .await
        .unwrap_err();
        assert_eq!(error, expected);
        assert_eq!(count, attempts);
        assert!(!format!("{error:?} {error}").contains("private fixture diagnostics"));
    }
}

#[tokio::test]
async fn deadline_covers_output_and_process_exit() {
    let result = attempt(fixture("hang"), b"{}", Duration::from_millis(100)).await;
    assert_eq!(result, Err(Error::Timeout));
}

#[tokio::test]
async fn force_stop_and_cancellation_close_the_entire_process_tree() {
    for mode in ["tree", "orphan"] {
        let mut worker = Worker::spawn(fixture(mode)).unwrap();
        let mut output = BufReader::new(worker.child.stdout().take().unwrap()).lines();
        timeout(WATCHDOG, async {
            loop {
                let line = output
                    .next_line()
                    .await
                    .unwrap()
                    .expect("fixture ready handshake");
                if line == "ready" {
                    break;
                }
            }
        })
        .await
        .expect("grandchild did not start");
        if mode == "tree" {
            worker.terminate().await.unwrap();
            assert!(worker.reaped);
        }
        drop(worker);
        let eof = timeout(WATCHDOG, output.next_line())
            .await
            .expect("grandchild survived");
        assert_eq!(eof.unwrap(), None);
    }
}
