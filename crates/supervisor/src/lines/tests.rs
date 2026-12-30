use std::io::{Read, Write as _};

use tokio::sync::Semaphore;

use super::*;
use crate::{Program, executable};

const TEST: &str = "lines::tests::controlled_child";
const WATCHDOG: Duration = Duration::from_secs(10);

fn args(mode: &str) -> Vec<String> {
    // Pass a selector through the Rust test harness without adding a production
    // executable or process-construction exception. The skip string never matches TEST.
    [
        "--exact",
        TEST,
        "--nocapture",
        "--skip",
        &format!("sq-fixture-{mode}"),
    ]
    .map(str::to_owned)
    .into()
}

#[test]
fn controlled_child() {
    let Some(mode) =
        std::env::args().find_map(|s| s.strip_prefix("sq-fixture-").map(str::to_owned))
    else {
        return;
    };
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(b"\nready\r\n").unwrap();
    stdout.flush().unwrap();
    match mode.as_str() {
        "echo" => {
            for name in [
                "ANTHROPIC_API_KEY",
                "OPENAI_API_KEY",
                "GEMINI_API_KEY",
                "CARGO",
                "RUST_LOG",
            ] {
                assert!(std::env::var_os(name).is_none());
            }
            let directory = std::env::current_dir().unwrap();
            let profile = std::env::var_os("CODEX_HOME").unwrap();
            assert!(directory.ends_with("workspace"));
            assert!(std::path::Path::new(&profile).ends_with("profile"));
            let mut bytes = Vec::new();
            std::io::stdin().read_to_end(&mut bytes).unwrap();
            assert_eq!(bytes, b"first\nsecond\nraw\nstdin");
            stdout.write_all(b"first\nsecond\n").unwrap();
        }
        "duplex" => {
            // Both pipes can fill before the other side reads its first byte.
            stdout.write_all(&vec![b'x'; LINE_BYTES]).unwrap();
            stdout.write_all(b"\r\n").unwrap();
            stdout.flush().unwrap();
            let mut bytes = vec![0; LINE_BYTES];
            std::io::stdin().read_exact(&mut bytes).unwrap();
            assert!(bytes.iter().all(|b| *b == b'y'));
            stdout.write_all(b"done\n").unwrap();
        }
        "broken" => {
            stdout.write_all(b"complete\ntruncated").unwrap();
        }
        "hang" => std::thread::park_timeout(WATCHDOG * 3),
        "crash" => {
            eprintln!("confidential child diagnostic");
            std::process::exit(19);
        }
        _ => panic!("bad fixture"),
    }
    stdout.flush().unwrap();
    std::process::exit(0);
}

fn fixture(mode: &str, timeout: Duration) -> LineProcess {
    static PERMITS: Semaphore = Semaphore::const_new(16);
    let mut command = executable().unwrap();
    command.args(args(mode));
    LineProcess::spawn(command, timeout, PERMITS.try_acquire().unwrap(), None).unwrap()
}

async fn ready(process: &mut LineProcess) {
    // The native test harness writes a heading before invoking the test.
    while process.recv().await.unwrap().unwrap() != b"ready" {}
}

#[tokio::test]
async fn duplex_uses_a_clean_environment_and_closes_input_once() {
    let temp = crate::program::scratch().unwrap();
    let workspace = temp.path().join("workspace");
    let profile = temp.path().join("profile");
    std::fs::create_dir(&workspace).unwrap();
    std::fs::create_dir(&profile).unwrap();
    let exe = crate::program::fixture_binary(temp.path()).unwrap();
    let program = Program::check(&exe, &workspace).unwrap();
    let mut process = program
        .launch(
            &args("echo"),
            &[("CODEX_HOME", &profile)],
            crate::Authentication::None,
            WATCHDOG,
        )
        .await
        .unwrap();
    ready(&mut process).await;
    assert_eq!(
        process.send(b"two\nlines").await,
        Err(Error::InvalidRequest)
    );
    assert_eq!(
        process.send(b"carriage\rreturn").await,
        Err(Error::InvalidRequest)
    );
    assert_eq!(
        process.send_raw(&vec![0; LINE_BYTES + 1]).await,
        Err(Error::InvalidRequest)
    );
    process.send(b"first").await.unwrap();
    process.send(b"second").await.unwrap();
    // A cancelled read leaves both the line accumulator and owner intact.
    tokio::select! {
        biased;
        result = process.recv() => panic!("unexpected result before EOF: {result:?}"),
        _ = std::future::ready(()) => {}
    }
    process.send_raw(b"raw\nstdin").await.unwrap();
    process.close_input();
    process.close_input();
    assert_eq!(process.send(b"late").await, Err(CLOSED));
    for expected in [b"first".to_vec(), b"second".to_vec()] {
        assert_eq!(process.recv().await.unwrap(), Some(expected));
    }
    assert_eq!(process.recv().await.unwrap(), None);
    assert_eq!(process.recv().await.unwrap(), None);
    process.finish().await.unwrap();
}

#[tokio::test]
async fn stdout_and_stdin_can_exceed_a_pipe_capacity_simultaneously() {
    let mut process = fixture("duplex", WATCHDOG);
    ready(&mut process).await;
    process.send_raw(&vec![b'y'; LINE_BYTES]).await.unwrap();
    assert_eq!(
        process.recv().await.unwrap().unwrap(),
        vec![b'x'; LINE_BYTES]
    );
    assert_eq!(process.recv().await.unwrap().unwrap(), b"done");
    process.finish().await.unwrap();
}

#[tokio::test]
async fn failed_exit_and_incomplete_frame_do_not_become_clean_eof() {
    let mut process = fixture("broken", WATCHDOG);
    ready(&mut process).await;
    assert_eq!(process.recv().await.unwrap().unwrap(), b"complete");
    assert_eq!(process.recv().await, Err(Error::InvalidResponse));
    assert_eq!(process.finish().await, Err(Error::InvalidResponse));
    let mut process = fixture("crash", WATCHDOG);
    ready(&mut process).await;
    let error = process.finish().await.unwrap_err();
    assert_eq!(error, Error::Exited(Some(19)));
    assert!(!format!("{error:?} {error}").contains("confidential"));
}

#[tokio::test]
async fn timeout_and_force_stop_reap_without_waiting_for_readers() {
    let mut child = fixture("hang", WATCHDOG);
    ready(&mut child).await;
    child.terminate().await.unwrap();

    let child = fixture("hang", Duration::from_millis(100));
    assert_eq!(child.finish().await, Err(Error::Timeout));

    static SLOT: Semaphore = Semaphore::const_new(1);
    let mut command = executable().unwrap();
    command.args(args("hang"));
    let mut child =
        LineProcess::spawn(command, WATCHDOG, SLOT.try_acquire().unwrap(), None).unwrap();
    ready(&mut child).await;
    // Release the handle without awaiting any more I/O. The owner still cleans up.
    drop(child);
    let _released = tokio::time::timeout(WATCHDOG, SLOT.acquire())
        .await
        .unwrap()
        .unwrap();
}

#[tokio::test]
async fn bounded_readers_reject_frame_count_byte_and_diagnostic_overflow() {
    for bytes in [vec![b'x'; LINE_BYTES + 1], vec![b'\n'; OUTPUT_LINES + 1]] {
        let (sender, _receiver) = mpsc::channel(OUTPUT_LINES);
        assert_eq!(
            read_lines(bytes.as_slice(), sender, false).await,
            Err(Error::OutputLimit)
        );
    }
    let mut line = vec![b'x'; LINE_BYTES];
    line[LINE_BYTES - 1] = b'\n';
    let bytes = line.repeat(OUTPUT_BYTES / LINE_BYTES + 1);
    let (sender, _receiver) = mpsc::channel(OUTPUT_LINES);
    assert_eq!(
        read_lines(bytes.as_slice(), sender, false).await,
        Err(Error::OutputLimit)
    );
    assert_eq!(
        discard(
            vec![0; DIAGNOSTIC_BYTES as usize + 1].as_slice(),
            DIAGNOSTIC_BYTES
        )
        .await,
        Err(Error::DiagnosticsLimit)
    );
}
