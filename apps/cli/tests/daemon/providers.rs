//! End-to-end tests against local protocol peers, never an installed coding harness.
use super::*;
use serde_json::json;
use std::{fs, os::unix::fs::PermissionsExt};

#[path = "providers/codex.rs"]
pub(super) mod codex;

#[path = "providers/isolation.rs"]
mod isolation;

fn config(h: &Harness) -> Value {
    let root = h._root.path();
    for dir in ["work", "home"] {
        fs::create_dir(root.join(dir)).unwrap();
        fs::set_permissions(root.join(dir), fs::Permissions::from_mode(0o700)).unwrap();
    }
    let binary = root.join("fixture");
    fs::write(&binary, include_bytes!("../fixtures/agy.sh")).unwrap();
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
    json!({"profiles":[{"name":"unit","provider":"antigravity","workspace":root.join("work"),
        "binary":binary,"home":root.join("home"),"trusted":true,"approvals":true}]})
}

fn save(h: &Harness, config: &Value) {
    let file = h.dir.join("providers.json");
    fs::write(&file, config.to_string()).unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).unwrap();
}

pub(super) fn ready() -> (Harness, String) {
    let h = Harness::new();
    h.ok(&["daemon", "start"]);
    let mut policy = config(&h);
    save(&h, &policy);
    let report = h.ok(&["profile", "discover", "unit"]);
    assert_eq!(report["version"], "1.6.4");
    assert_eq!(report["pinned"], false);
    let register = ["profile", "register", "unit", "--provider", "antigravity"];
    h.rejected(&register, -32012);
    policy["profiles"][0]["sha256"] = report["sha256"].clone();
    save(&h, &policy);
    h.ok(&register);
    let session = field(&h.ok(&["session", "create", "unit"]), "session");
    (h, session)
}

fn assign(h: &Harness, s: &str, input: &str) -> String {
    field(&h.ok(&["task", "assign", s, input]), "task")
}

fn async_cli(h: &Harness, cmd: &[&str]) -> Child {
    h.command(cmd)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap()
}

pub(super) fn wait(h: &Harness, s: &str, ready: impl Fn(&Value) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let evidence = h.ok(&["session", "inspect", s]);
        if ready(&evidence) {
            return;
        }
        assert!(Instant::now() < deadline, "last evidence {evidence}");
        std::thread::yield_now();
    }
}

fn finish(child: Child) -> Value {
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn list_stream_steer_resume_and_interrupt_with_separate_clients() {
    let (h, s) = ready();
    assert_eq!(
        h.ok(&["profile", "sessions", "unit"])["ids"],
        json!(["ag-1"])
    );
    let task = assign(&h, &s, "hold");
    let key = RequestKey::generate().to_string();
    let cmd = ["--key", &key, "task", "execute", &s, &task];
    let child = async_cli(&h, &cmd);
    wait(&h, &s, |e| e["preview"] == "hold");
    h.rejected(&cmd, -32009);
    h.rejected(&["task", "result", &task], -32009);
    h.rejected(
        &[
            "session",
            "steer",
            &s,
            &RequestKey::generate().to_string(),
            "redirect",
        ],
        -32004,
    );
    h.ok(&["session", "steer", &s, &task, "redirect"]);
    let done = finish(child);
    assert_eq!(done["output"], "holdsteered");
    h.ok(&["daemon", "stop"]);
    h.ok(&["daemon", "start"]);
    assert_eq!(h.ok(&cmd), done);
    let evidence = h.ok(&["session", "inspect", &s]);
    assert_eq!(evidence["running"], false);
    assert_eq!(evidence["observed"]["native_id"], "ag-1");
    assert!(evidence["observed"]["usage"].is_null());
    let next = assign(&h, &s, "next");
    assert_eq!(h.ok(&["task", "execute", &s, &next])["output"], "resumed");
    let last = assign(&h, &s, "hold");
    let child = async_cli(&h, &["task", "execute", &s, &last]);
    wait(&h, &s, |e| e["preview"] == "hold");
    h.ok(&["session", "interrupt", &s, &last]);
    assert!(!child.wait_with_output().unwrap().status.success());
    h.rejected(&["task", "result", &last], -32014);
    assert_eq!(h.ok(&["session", "list"])["sessions"][0]["state"], "idle");
}

#[test]
fn approval_requires_live_authority_and_exact_one_use_scope() {
    let (h, s) = ready();
    let first = assign(&h, &s, "approval");
    assert_eq!(h.ok(&["task", "execute", &s, &first])["output"], "denied");
    let watch = async_cli(&h, &["approval", "watch", &s]);
    wait(&h, &s, |e| e["listening"] == true);
    let task = assign(&h, &s, "approval");
    let child = async_cli(&h, &["task", "execute", &s, &task]);
    let challenge = &finish(watch)["challenge"];
    assert_eq!(challenge["arguments"]["rawInput"]["command"], "echo data");
    let id = field(challenge, "id");
    let digest = field(challenge, "digest");
    let approve = ["approval", "allow", &s, &id, &digest];
    h.rejected(&["approval", "allow", &s, &id, "wrong"], -32015);
    h.ok(&approve);
    assert_eq!(finish(child)["output"], "allowed");
    h.rejected(&approve, -32004);
    let events = h.ok(&["session", "history"]).to_string();
    assert!(!events.contains("echo data"));
    assert!(!events.contains(&digest));
    assert!(events.contains("permission_resolved"));
}

#[test]
fn altered_request_invalidates_an_outstanding_grant() {
    let (h, s) = ready();
    let watch = async_cli(&h, &["approval", "watch", &s]);
    wait(&h, &s, |e| e["listening"] == true);
    let task = assign(&h, &s, "changed");
    let child = async_cli(&h, &["task", "execute", &s, &task]);
    let challenge = &finish(watch)["challenge"];
    fs::write(h._root.path().join("home/release"), []).unwrap();
    assert!(!child.wait_with_output().unwrap().status.success());
    h.rejected(
        &[
            "approval",
            "allow",
            &s,
            &field(challenge, "id"),
            &field(challenge, "digest"),
        ],
        -32004,
    );
}

#[test]
fn disallow_unsafe_configuration_and_drift_before_launch() {
    let h = Harness::new();
    h.ok(&["daemon", "start"]);
    let policy = config(&h);
    let discover = ["profile", "discover", "unit"];
    for (key, value) in [
        ("binary", json!("agy")),
        ("binary", json!(h.dir.join("missing"))),
        ("trusted", json!(false)),
        ("credentials", json!("forbidden")),
        ("home", policy["profiles"][0]["workspace"].clone()),
        ("sha256", json!("0".repeat(64))),
    ] {
        let mut bad = policy.clone();
        bad["profiles"][0][key] = value;
        save(&h, &bad);
        h.rejected(&discover, -32012);
    }
    let mut duplicate = policy.clone();
    duplicate["profiles"]
        .as_array_mut()
        .unwrap()
        .push(policy["profiles"][0].clone());
    save(&h, &duplicate);
    h.rejected(&discover, -32012);
    save(&h, &policy);
    let root = h._root.path();
    let settings = root.join("work/.agents");
    fs::create_dir(&settings).unwrap();
    h.rejected(&discover, -32012);
    fs::remove_dir(settings).unwrap();
    fs::write(root.join("fixture"), "#!/bin/sh\necho 999.1.2\n").unwrap();
    h.rejected(&discover, -32013);
    fs::set_permissions(
        h.dir.join("providers.json"),
        fs::Permissions::from_mode(0o644),
    )
    .unwrap();
    h.rejected(&discover, -32012);
}

#[test]
fn duplicate_native_identity_and_indeterminate_failure_never_turn_into_success() {
    let (h, s) = ready();
    let task = assign(&h, &s, "first");
    h.ok(&["task", "execute", &s, &task]);
    let other = field(&h.ok(&["session", "create", "unit"]), "session");
    let collision = assign(&h, &other, "collision");
    h.rejected(&["task", "execute", &other, &collision], -32012);
    let broken = assign(&h, &s, "malformed");
    h.rejected(&["task", "execute", &s, &broken], -32011);
    h.ok(&["daemon", "stop"]);
    h.ok(&["daemon", "start"]);
    h.rejected(&["task", "result", &broken], -32011);
    assert_eq!(
        h.ok(&["session", "list"])["sessions"][0]["state"],
        "disconnected"
    );
}

#[test]
fn workspace_and_home_bindings_survive_relaunch_but_reject_path_replacement() {
    for item in ["work", "home"] {
        let (h, s) = ready();
        let original = h._root.path().join(item);
        let moved = original.with_extension("old");
        fs::rename(&original, &moved).unwrap();
        fs::create_dir(&original).unwrap();
        fs::set_permissions(&original, fs::Permissions::from_mode(0o700)).unwrap();
        h.rejected(&["profile", "sessions", "unit"], -32012);
        fs::remove_dir(&original).unwrap();
        fs::rename(&moved, &original).unwrap();
        let task = assign(&h, &s, "example");
        assert_eq!(h.ok(&["task", "execute", &s, &task])["output"], "created");
    }
}

#[test]
fn incorrect_pin_does_not_reserve_label_and_probe_cannot_introduce_untrusted_settings() {
    let h = Harness::new();
    h.ok(&["daemon", "start"]);
    let mut policy = config(&h);
    let register = ["profile", "register", "unit", "--provider", "antigravity"];
    policy["profiles"][0]["sha256"] = json!("0".repeat(64));
    save(&h, &policy);
    h.rejected(&register, -32012);
    let script = h._root.path().join("fixture");
    fs::write(
        &script,
        r#"#!/bin/sh
set -eu
dir=$(dirname "$0")
if [ "$1" = --version ]; then
    if [ -f "$dir/poison" ]; then mkdir "$dir/work/.agents"; fi
    echo 1.6.4
    exit 0
fi
echo "should not launch" > "$dir/launched"
"#,
    )
    .unwrap();
    policy["profiles"][0]["sha256"] = Value::Null;
    save(&h, &policy);
    policy["profiles"][0]["sha256"] = h.ok(&["profile", "discover", "unit"])["sha256"].clone();
    save(&h, &policy);
    h.ok(&register);
    fs::write(h._root.path().join("poison"), []).unwrap();
    h.rejected(&["profile", "sessions", "unit"], -32012);
    assert!(!h._root.path().join("launched").exists());
}

#[test]
fn sensitive_instructions_are_rejected_before_persistence() {
    let (h, s) = ready();
    let before = h.ok(&["daemon", "status"])["cursor"].clone();
    h.rejected(&["task", "assign", &s, "password=example"], -32005);
    assert_eq!(h.ok(&["daemon", "status"])["cursor"], before);
}

#[test]
fn revoked_profile_refuses_new_input_but_does_not_block_interruption() {
    let (h, session) = ready();
    let task = assign(&h, &session, "hold");
    let child = async_cli(&h, &["task", "execute", &session, &task]);
    wait(&h, &session, |view| view["preview"] == "hold");
    let file = h.dir.join("providers.json");
    let mut policy: Value = serde_json::from_slice(&fs::read(file).unwrap()).unwrap();
    policy["profiles"][0]["trusted"] = json!(false);
    save(&h, &policy);
    h.rejected(&["session", "steer", &session, &task, "redirect"], -32012);
    let view = h.ok(&["tui", "--once", "--session", &session]);
    assert_eq!(view["selected"]["can_steer"], false);
    assert_eq!(view["selected"]["can_interrupt"], true);
    h.ok(&["session", "interrupt", &session, &task]);
    assert!(!child.wait_with_output().unwrap().status.success());
    h.rejected(&["task", "result", &task], -32014);
}
