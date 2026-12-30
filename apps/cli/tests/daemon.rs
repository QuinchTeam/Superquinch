#![cfg(test)]
#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;
use superquinch_ipc::{DataDir, connect};
use superquinch_protocol::{RequestKey, read_frame};
use tempfile::TempDir;
use tokio::io::{AsyncWriteExt, BufReader};

#[cfg(unix)]
#[path = "daemon/ide.rs"]
mod ide;

#[cfg(unix)]
fn editor_process(h: &Harness, profile: &str, repo: &str, team: Option<&str>) -> Child {
    let mut editor = fixture_binary(false);
    editor
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .arg("--data-dir")
        .arg(&h.dir)
        .args(["acp", "--profile", profile, "--repository", repo]);
    if let Some(name) = team {
        editor.args(["--team", name]);
    }
    editor
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .unwrap()
}

#[cfg(unix)]
#[path = "daemon/providers.rs"]
mod providers;

#[cfg(unix)]
#[path = "daemon/chat.rs"]
mod chat;

#[cfg(unix)]
#[path = "daemon/workspace.rs"]
mod workspace;

#[path = "daemon/concurrency.rs"]
mod concurrency;

#[path = "daemon/dashboard.rs"]
mod dashboard;

#[path = "daemon/memory.rs"]
mod memory;

#[path = "daemon/plans.rs"]
mod plans;

#[path = "daemon/recovery.rs"]
mod recovery;

#[expect(
    clippy::disallowed_methods,
    reason = "Launch only the compiled CLI or /usr/bin/git for a disposable integration fixture"
)]
fn fixture_binary(git: bool) -> Command {
    Command::new(if git {
        "/usr/bin/git"
    } else {
        env!("CARGO_BIN_EXE_superquinch")
    })
}

#[cfg(unix)]
fn git(root: &std::path::Path, args: &[&str]) -> String {
    let output = fixture_binary(true)
        .current_dir(root)
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .args([
            "-c",
            "core.hooksPath=/dev/null",
            "-c",
            "user.name=Fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .unwrap()
        .trim_end()
        .to_owned()
}

struct Harness {
    _root: TempDir,
    dir: PathBuf,
}

impl Harness {
    fn new() -> Self {
        let mut builder = tempfile::Builder::new();
        builder.prefix("sq-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        #[cfg(target_os = "macos")]
        let root = builder.tempdir_in("/private/tmp").unwrap();
        #[cfg(not(target_os = "macos"))]
        let root = builder.tempdir().unwrap();
        let dir = root.path().join("private");
        Self { _root: root, dir }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = fixture_binary(false);
        command
            .arg("--data-dir")
            .arg(&self.dir)
            .arg("--json")
            .args(args);
        command
    }

    fn output(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn ok(&self, args: &[&str]) -> Value {
        let output = self.output(args);
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(output.stderr.is_empty());
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn rejected(&self, args: &[&str], code: i64) {
        let output = self.output(args);
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        let error: Value = serde_json::from_slice(&output.stderr).unwrap();
        assert_eq!(error["code"], code, "{args:?}: {error}");
    }

    fn foreground(&self) -> Child {
        self.start_foreground(&mut self.command(&["daemon", "run"]))
    }

    fn start_foreground(&self, command: &mut Command) -> Child {
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if child.try_wait().unwrap().is_some() {
                break;
            }
            let output = self.output(&["daemon", "status"]);
            if output.status.success() {
                let status: Value = serde_json::from_slice(&output.stdout).unwrap();
                assert_eq!(status["pid"], child.id());
                return child;
            }
            std::thread::yield_now();
        }
        let _ = child.kill();
        panic!(
            "foreground startup failed: {:?}",
            child.wait_with_output().unwrap()
        );
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        // Unexpected test exits must not leave a detached owner serving the temporary database.
        let _ = self.command(&["daemon", "stop"]).output();
    }
}

fn field(reply: &Value, name: &str) -> String {
    reply[name].as_str().unwrap().to_owned()
}

#[test]
fn detached_sessions_and_receipts_survive_two_restarts_and_cascade_cancellation() {
    let h = Harness::new();
    h.rejected(&["daemon", "status"], -32090);
    let start = h.ok(&["daemon", "start"]);
    assert_eq!(start["cursor"], 0);
    h.rejected(&["daemon", "start"], -32094);
    h.rejected(
        &["profile", "register", "dev", "--provider", "unknown"],
        -32007,
    );
    h.ok(&["profile", "register", "dev"]);
    let root = field(&h.ok(&["session", "create", "dev"]), "session");
    let child = field(
        &h.ok(&["session", "create", "dev", "--parent", &root]),
        "session",
    );
    let message = h.ok(&["message", "send", &root, &child, "three private words"]);
    let task = field(&h.ok(&["task", "assign", &child, "count"]), "task");
    let before = h.ok(&["session", "history"]);
    let cursor = before["next"].as_u64().unwrap();
    h.ok(&["daemon", "stop"]);
    let boot = h.ok(&["daemon", "start"]);
    assert_eq!(boot["cursor"], cursor);
    assert_eq!(h.ok(&["profile", "list"])["profiles"][0], "dev");
    assert_eq!(h.ok(&["session", "history"]), before);
    let listing = h.ok(&["session", "list"]);
    assert_eq!(listing["sessions"][1]["task"], task);
    assert_eq!(listing["sessions"][1]["parent"], root);
    assert_eq!(listing["sessions"][1]["queued"], 1);
    h.rejected(&["task", "execute", &root, &task], -32004);

    let key = RequestKey::generate().to_string();
    let command = ["--key", &key, "task", "execute", &child, &task];
    let result = h.ok(&command);
    assert_eq!(result["output"], "words=3 lines=1 bytes=19");
    assert_eq!(result["acknowledged_through"], message["message"]);
    let page = h.ok(&[
        "session",
        "history",
        &child,
        "--after",
        &cursor.to_string(),
        "--limit",
        "2",
    ]);
    assert_eq!(page["events"][0]["cursor"], cursor + 1);
    assert_eq!(page["events"][1]["type"], "message_acknowledged");
    assert_eq!(page["next"], cursor + 2);
    let head = h.ok(&["daemon", "status"])["cursor"].clone();
    h.ok(&["daemon", "stop"]);
    h.ok(&["daemon", "start"]);
    assert_eq!(h.ok(&command), result);
    assert_eq!(h.ok(&["task", "result", &task]), result);
    h.rejected(&["task", "execute", &child, &task], -32004);
    h.rejected(&["--key", &key, "session", "cancel", &child], -32010);
    assert_eq!(h.ok(&["daemon", "status"])["cursor"], head);
    let history = h.ok(&["session", "history"]);
    assert!(!history.to_string().contains("private words"));
    assert_eq!(
        history["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["type"] == "task_finished")
            .count(),
        1
    );
    h.ok(&["session", "cancel", &root]);
    let terminal = h.ok(&["session", "history"]);
    h.ok(&["session", "cancel", &root]);
    assert_eq!(h.ok(&["session", "history"]), terminal);
    let sessions = h.ok(&["session", "list"]);
    assert!(
        sessions["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["state"] == "cancelled")
    );
    h.ok(&["daemon", "stop"]);
    h.rejected(&["daemon", "status"], -32090);
}

#[test]
fn concurrent_clients_coalesce_a_retry_and_never_cross_profiles() {
    let h = Harness::new();
    h.ok(&["daemon", "start"]);
    h.ok(&["profile", "register", "one"]);
    h.ok(&["profile", "register", "two"]);
    let key = RequestKey::generate().to_string();
    let args = ["--key", &key, "session", "create", "one"];
    let created = std::thread::scope(|scope| {
        let other = scope.spawn(|| h.ok(&args));
        let result = h.ok(&args);
        assert_eq!(result, other.join().unwrap());
        result
    });
    let first = field(&created, "session");
    let second = field(&h.ok(&["session", "create", "two"]), "session");
    h.rejected(&["session", "create", "two", "--parent", &first], -32005);
    h.rejected(&["message", "send", &first, &second, "denied"], -32005);
    assert_eq!(
        h.ok(&["session", "list"])["sessions"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let task = field(&h.ok(&["task", "assign", &second, "count"]), "task");
    h.rejected(&["task", "execute", &second, &task], -32008);
    h.rejected(&["task", "result", &task], -32008);
    assert_eq!(h.ok(&["session", "list"])["sessions"][1]["state"], "failed");
    h.ok(&["daemon", "stop"]);
}

#[tokio::test]
async fn malformed_and_interrupted_clients_do_not_block_the_owner() {
    let h = Harness::new();
    h.ok(&["daemon", "start"]);
    let data = DataDir::open(&h.dir).unwrap();
    let mut partial = connect(&data).await.unwrap();
    partial.write_all(b"{").await.unwrap();
    let mut bad = connect(&data).await.unwrap();
    bad.write_all(b"{\n").await.unwrap();
    let bytes = read_frame(&mut BufReader::new(bad)).await.unwrap().unwrap();
    let error: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(error["error"]["code"], -32700);
    assert_eq!(h.ok(&["daemon", "status"])["cursor"], 0);
    drop(partial);
    let mut silent = connect(&data).await.unwrap();
    silent
        .write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"v1/daemon.stop\",\"params\":{}}\n")
        .await
        .unwrap();
    assert!(
        read_frame(&mut BufReader::new(silent))
            .await
            .unwrap()
            .is_none()
    );
    let _slow = connect(&data).await.unwrap();
    h.ok(&["daemon", "stop"]);
}

#[test]
fn abrupt_owner_exit_releases_endpoint_and_recovers_committed_state() {
    let h = Harness::new();
    let mut first = h.foreground();
    h.ok(&["profile", "register", "recovery"]);
    let committed = h.ok(&["session", "history"]);
    first.kill().unwrap();
    first.wait().unwrap();
    #[cfg(windows)]
    {
        // Verify the actual SQLite sidecars left behind by abrupt shutdown.
        // A detached launcher intentionally suppresses private storage details.
        let data = DataDir::open(&h.dir).unwrap();
        for name in ["state.sqlite3", "state.sqlite3-wal", "state.sqlite3-shm"] {
            data.validate_file(name)
                .unwrap_or_else(|e| panic!("recovery preflight for {name} failed: {e}"));
        }
    }
    h.ok(&["daemon", "start"]);
    assert_eq!(h.ok(&["session", "history"]), committed);
    h.ok(&["daemon", "stop"]);
}

#[cfg(unix)]
#[test]
fn signal_shutdown_drains_the_owner_without_logging_user_data() {
    use rustix::process::{Pid, Signal, kill_process};
    let h = Harness::new();
    let owner = h.foreground();
    h.ok(&["profile", "register", "quiet-profile"]);
    let id = field(&h.ok(&["session", "create", "quiet-profile"]), "session");
    h.ok(&["task", "assign", &id, "not-for-logs"]);
    kill_process(Pid::from_child(&owner), Signal::TERM).unwrap();
    let output = owner.wait_with_output().unwrap();
    assert!(output.status.success());
    assert!(output.stdout.is_empty());
    let logs = String::from_utf8(output.stderr).unwrap();
    assert!(logs.contains("daemon ready") && logs.contains("daemon stopped"));
    assert!(
        !logs.contains("not-for-logs") && !logs.contains("quiet-profile") && !logs.contains(&id)
    );
    assert!(!h.dir.join("rpc.sock").exists());
}
