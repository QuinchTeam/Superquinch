//! Exercise the compiled CLI and durable owner with independent, offline clients.
use super::*;
use serde_json::json;
use std::{fs, io::Write};
use superquinch_protocol::{MAX_FRAME, SessionRef};

#[path = "plans/controls.rs"]
mod controls;

fn ready() -> (Harness, String) {
    let h = Harness::new();
    h.ok(&["daemon", "start"]);
    h.ok(&["profile", "register", "work"]);
    let lead = field(&h.ok(&["session", "create", "work"]), "session");
    (h, lead)
}

fn submit(h: &Harness, key: &str, spec: &Value) -> Value {
    let mut cli = h
        .command(&["--key", key, "plan", "submit", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    cli.stdin
        .take()
        .unwrap()
        .write_all(spec.to_string().as_bytes())
        .unwrap();
    let output = cli.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    serde_json::from_slice(&output.stdout).unwrap()
}

fn delivery(h: &Harness, id: &str) -> Value {
    h.ok(&["message", "status", id])["delivery"].take()
}

fn task_id(view: &Value, label: &str) -> String {
    let attempt = view["attempts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["label"] == label)
        .unwrap();
    assert_eq!(attempt["attempt"], 1);
    field(attempt, "task")
}

fn incomplete(h: &Harness, plan: &str) -> Value {
    let terminal = h.output(&["plan", "wait", plan, "--timeout", "15"]);
    assert!(!terminal.status.success());
    assert!(terminal.stderr.is_empty(), "{terminal:?}");
    let done: Value = serde_json::from_slice(&terminal.stdout).unwrap();
    assert_eq!(done, h.ok(&["plan", "show", plan]));
    assert_eq!(done["view"]["done"], true);
    done
}

#[test]
fn fanout_and_fanin_recover_without_executing_the_plan_again() {
    let (h, lead) = ready();
    let child = || {
        field(
            &h.ok(&["session", "create", "work", "--parent", &lead]),
            "session",
        )
    };
    let (left, right) = (child(), child());
    let left_id = field(
        &h.ok(&["message", "send", &lead, &left, "one two"]),
        "message",
    );
    let right_id = field(
        &h.ok(&["message", "send", &lead, &right, "three"]),
        "message",
    );
    let spec = json!({
        "limits": {"parallel":2, "per_profile":2, "per_workspace":2},
        "tasks": [
            {"label":"left", "session":left, "instruction":"count"},
            {"label":"right", "session":right, "instruction":"count"},
            {"label":"summary", "session":lead, "instruction":"report",
             "depends_on":["left","right"], "include_results":true}
        ]
    });
    let key = RequestKey::generate().to_string();
    let submitted = submit(&h, &key, &spec);
    let plan = field(&submitted, "plan");
    let done = h.ok(&["plan", "wait", &plan, "--timeout", "15"]);
    assert_eq!(done["plan"], plan);
    assert_eq!(done["view"]["done"], true);
    let steps = done["view"]["tasks"].as_array().unwrap();
    assert_eq!(steps.len(), 3);
    assert!(
        steps
            .iter()
            .all(|t| t["state"] == "completed" && t["attempts"] == 1)
    );
    assert_eq!(done["attempts"].as_array().unwrap().len(), 3);
    let dashboard = h.ok(&["tui", "--once", "--session", &lead]);
    let detail = &dashboard["selected"];
    assert_eq!(detail["assignments"].as_array().unwrap().len(), 1);
    assert!(
        detail["assignments"][0]
            .as_str()
            .unwrap()
            .contains("summary · Completed")
    );
    assert!(
        detail["metrics"]
            .as_array()
            .unwrap()
            .contains(&json!({"label":"Plan concurrency", "value":"2"}))
    );
    assert!(!dashboard.to_string().contains("one two"));
    let summary = task_id(&done, "summary");
    let report = h.ok(&["task", "result", &summary]);
    let text = field(&report, "output");
    assert_eq!(text.lines().count(), 2);
    assert!(text.contains("words=2 lines=1 bytes=7"), "{text}");
    assert!(text.contains("words=1 lines=1 bytes=5"), "{text}");
    for (id, label) in [(&left_id, "left"), (&right_id, "right")] {
        let receipt = delivery(&h, id);
        assert_eq!(receipt["state"], "acknowledged");
        assert_eq!(receipt["task"], task_id(&done, label));
        assert_eq!(receipt["attempts"], 1);
    }

    let history = h.ok(&["session", "history"]);
    assert!(!history.to_string().contains("one two"));
    h.ok(&["daemon", "stop"]);
    h.ok(&["daemon", "start"]);
    // Replay via a relative file with the same semantic input and different whitespace.
    let filename = "proposal.json";
    fs::write(
        h._root.path().join(filename),
        serde_json::to_vec_pretty(&spec).unwrap(),
    )
    .unwrap();
    let replay = h
        .command(&["--key", &key, "plan", "submit", filename])
        .current_dir(h._root.path())
        .output()
        .unwrap();
    assert!(replay.status.success(), "{replay:?}");
    assert_eq!(
        serde_json::from_slice::<Value>(&replay.stdout).unwrap(),
        submitted
    );
    let list = h.ok(&["plan", "list"]);
    assert_eq!(list["plans"].as_array().unwrap().len(), 1);
    assert_eq!(list["plans"][0]["plan"], plan);
    assert_eq!(list["plans"][0]["done"], true);
    assert_eq!(h.ok(&["plan", "show", &plan]), done);
    assert_eq!(h.ok(&["task", "result", &summary]), report);
    assert_eq!(h.ok(&["session", "history"]), history);
    h.rejected(&["--key", &key, "plan", "cancel", &plan], -32010);
}

#[test]
fn invalid_graphs_have_no_effect_and_failed_work_is_visible_to_waiters() {
    let (h, lead) = ready();
    let child = field(
        &h.ok(&["session", "create", "work", "--parent", &lead]),
        "session",
    );
    let sessions = h.ok(&["session", "list"]);
    let history = h.ok(&["session", "history"]);
    let key = RequestKey::generate().to_string();
    let path = h._root.path().join("graph.json");
    let mut spec = json!({"tasks":[
        {"label":"first","session":child,"instruction":"count","depends_on":["second"]},
        {"label":"second","session":lead,"instruction":"report","depends_on":["first"]}
    ]});
    let rejected = |data: &Value, code| {
        fs::write(&path, data.to_string()).unwrap();
        h.rejected(
            &["--key", &key, "plan", "submit", path.to_str().unwrap()],
            code,
        );
    };
    rejected(&spec, -32020);
    spec["tasks"][0]["depends_on"] = json!([]);
    spec["tasks"][1]["session"] = json!(SessionRef::generate());
    rejected(&spec, -32002);
    assert_eq!(h.ok(&["plan", "list"])["plans"], json!([]));
    assert_eq!(h.ok(&["session", "list"]), sessions);
    assert_eq!(h.ok(&["session", "history"]), history);

    // Rejections must not consume the key. A valid count with an empty inbox
    // fails in the fake provider and must block its dependent without dispatch.
    spec["tasks"][1]["session"] = json!(lead);
    let plan = field(&submit(&h, &key, &spec), "plan");
    let done = incomplete(&h, &plan);
    let tasks = &done["view"]["tasks"];
    assert_eq!(tasks[0]["state"], "failed");
    assert_eq!(tasks[1]["state"], "blocked");
    assert_eq!(tasks[1]["attempts"], 0);
    assert_eq!(done["attempts"].as_array().unwrap().len(), 1);
}

#[cfg(unix)]
#[test]
fn wait_timeout_does_not_cancel_but_explicit_cancellation_stops_a_live_branch() {
    let (h, session) = providers::ready();
    let spec = json!({"tasks":[
        {"label":"worker","session":session,"instruction":"hold"},
        {"label":"dependent","session":session,"instruction":"next","depends_on":["worker"]}
    ]});
    let plan = field(
        &submit(&h, &RequestKey::generate().to_string(), &spec),
        "plan",
    );
    providers::wait(&h, &session, |state| state["preview"] == "hold");
    h.rejected(&["plan", "wait", &plan, "--timeout", "1"], -32091);
    let running = h.ok(&["plan", "show", &plan]);
    assert_eq!(running["view"]["done"], false);
    assert_eq!(running["view"]["tasks"][0]["state"], "running");
    h.rejected(&["task", "assign", &session, "extra"], -32009);
    let key = RequestKey::generate().to_string();
    let cancel = ["--key", &key, "plan", "cancel", &plan, "--label", "worker"];
    let receipt = h.ok(&cancel);
    let done = incomplete(&h, &plan);
    assert_eq!(done["attempts"].as_array().unwrap().len(), 1);
    assert_eq!(done["view"]["tasks"][0]["state"], "cancelled");
    assert_eq!(done["view"]["tasks"][1]["state"], "cancelled");
    assert_eq!(done["view"]["tasks"][1]["attempts"], 0);
    assert_eq!(h.ok(&["session", "inspect", &session])["running"], false);
    h.ok(&["daemon", "stop"]);
    h.ok(&["daemon", "start"]);
    assert_eq!(h.ok(&cancel), receipt);
    assert_eq!(h.ok(&["plan", "show", &plan]), done);
}

#[test]
fn peer_broadcast_is_atomic_directional_and_revocable_across_restarts() {
    let (h, source) = ready();
    let peer = field(&h.ok(&["session", "create", "work"]), "session");
    h.ok(&["profile", "register", "personal"]);
    let other = field(&h.ok(&["session", "create", "personal"]), "session");
    h.rejected(&["message", "send", &source, &peer, "blocked"], -32005);
    h.rejected(&["message", "grant", &source, &other], -32005);
    h.ok(&["message", "grant", &source, &peer, "--ttl", "300"]);
    h.rejected(&["message", "send", &peer, &source, "reverse"], -32005);
    let key = RequestKey::generate().to_string();
    let command = [
        "--key",
        &key,
        "message",
        "broadcast",
        &source,
        "--to",
        &peer,
        "--to",
        &other,
        "--ttl",
        "300",
        "two words",
    ];
    let before = h.ok(&["session", "list"]);
    h.rejected(&command, -32005);
    assert_eq!(h.ok(&["session", "list"]), before);
    h.ok(&["message", "grant", &source, &other, "--cross-profile"]);
    let grants = h.ok(&["message", "grants"]);
    assert_eq!(grants["grants"].as_array().unwrap().len(), 2);
    assert!(
        grants["grants"]
            .as_array()
            .unwrap()
            .iter()
            .any(|g| g["from"] == source && g["to"] == other && g["cross_profile"] == true)
    );
    let sent = h.ok(&command);
    assert_eq!(sent["correlation"], key);
    let copies = sent["messages"].as_array().unwrap();
    assert_eq!(copies.len(), 2);
    let first = copies[0].as_str().unwrap();
    let second = copies[1].as_str().unwrap();
    assert_ne!(first, second);
    for (id, recipient) in [(first, &peer), (second, &other)] {
        let d = delivery(&h, id);
        assert_eq!(d["state"], "queued");
        assert_eq!(d["to"], *recipient);
        assert_eq!(d["attempts"], 0);
        assert_eq!(d["correlation"], key);
        assert!(!d.to_string().contains("two words"));
    }

    h.ok(&["daemon", "stop"]);
    h.ok(&["daemon", "start"]);
    assert_eq!(h.ok(&command), sent);
    h.rejected(
        &["--key", &key, "message", "send", &source, &peer, "again"],
        -32010,
    );
    assert_eq!(h.ok(&["message", "grants"]), grants);
    h.ok(&["message", "revoke", &source, &peer]);
    let revoked = delivery(&h, first);
    assert_eq!(revoked["state"], "revoked");
    assert!(revoked["task"].is_null());
    h.rejected(&["message", "send", &source, &peer, "blocked"], -32005);
    let task = field(&h.ok(&["task", "assign", &other, "count"]), "task");
    let result = h.ok(&["task", "execute", &other, &task]);
    assert_eq!(result["output"], "words=2 lines=1 bytes=9");
    let consumed = delivery(&h, second);
    assert_eq!(consumed["state"], "acknowledged");
    assert_eq!(consumed["task"], task);
    assert_eq!(consumed["attempts"], 1);
    h.ok(&["daemon", "stop"]);
    h.ok(&["daemon", "start"]);
    assert_eq!(delivery(&h, first), revoked);
    assert_eq!(delivery(&h, second), consumed);
    assert!(
        h.ok(&["session", "list"])["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .all(|session| session["queued"] == 0)
    );
}

#[test]
fn expired_copy_never_becomes_a_delivery_receipt() {
    let (h, lead) = ready();
    let child = field(
        &h.ok(&["session", "create", "work", "--parent", &lead]),
        "session",
    );
    let sent = h.ok(&[
        "message",
        "broadcast",
        &lead,
        "--to",
        &child,
        "--ttl",
        "1",
        "short lived",
    ]);
    let id = sent["messages"][0].as_str().unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let status = delivery(&h, id);
        if status["state"] == "expired" {
            assert_eq!(status["attempts"], 0);
            assert!(status["task"].is_null());
            break;
        }
        assert_eq!(status["state"], "queued");
        assert!(Instant::now() < deadline, "expiry never observed: {status}");
        std::thread::yield_now();
    }
    assert_eq!(h.ok(&["session", "list"])["sessions"][1]["queued"], 0);
    h.ok(&["daemon", "stop"]);
    h.ok(&["daemon", "start"]);
    assert_eq!(delivery(&h, id)["state"], "expired");
}

#[test]
fn invalid_input_is_private_and_never_contacts_the_daemon() {
    let h = Harness::new();
    let path = h._root.path().join("proposal.json");
    let args = ["plan", "submit", path.to_str().unwrap()];
    fs::write(&path, r#"{"tasks":[],"private-input":true}"#).unwrap();
    let output = h.output(&args);
    assert!(!output.status.success());
    assert!(output.stdout.is_empty());
    assert!(!String::from_utf8_lossy(&output.stderr).contains("private-input"));
    let error: Value = serde_json::from_slice(&output.stderr).unwrap();
    assert_eq!(error["code"], -32602);
    fs::write(&path, vec![b' '; MAX_FRAME + 1]).unwrap();
    h.rejected(&args, -32602);
    h.rejected(
        &["plan", "submit", h._root.path().to_str().unwrap()],
        -32602,
    );
    assert!(!h.dir.exists());
}

#[cfg(unix)]
#[test]
fn plan_files_cannot_be_links_devices_or_redirected_by_parent_links() {
    use std::os::unix::fs::symlink;
    let h = Harness::new();
    let root = h._root.path();
    let real = root.join("input");
    fs::create_dir(&real).unwrap();
    let file = real.join("proposal.json");
    fs::write(&file, r#"{"tasks":[]}"#).unwrap();
    let alias = root.join("alias");
    let link = root.join("proposal.json");
    symlink(real, &alias).unwrap();
    symlink(file, &link).unwrap();
    for path in [
        alias.join("proposal.json"),
        link,
        PathBuf::from("/dev/null"),
    ] {
        h.rejected(&["plan", "submit", path.to_str().unwrap()], -32602);
    }
    assert!(!h.dir.exists());
}
