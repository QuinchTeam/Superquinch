//! One ACP thread across three separately pinned, offline protocol peers.
//! No executable discovery from PATH, sign-in cache or network access.
use super::*;
use rustix::fs::{Mode, mkfifoat};

fn owner(h: &Harness) -> Child {
    // A foreground daemon can explicitly forward the synthetic marker to the
    // Claude print-mode peer. The other programs reject it, even on probes.
    h.start_foreground(
        h.command(&["daemon", "run"])
            .env_clear()
            .env("ANTHROPIC_API_KEY", "offline"),
    )
}

fn configure(h: &Harness) {
    let workspace = repository(h, &["dev", "unit", "writer"]);
    let root = h._root.path();
    let mut profiles = Vec::new();
    for (label, provider, dir, script) in [
        (
            "dev",
            "codex",
            "home",
            include_str!("../../../fixtures/codex.sh"),
        ),
        (
            "unit",
            "antigravity",
            "agy-home",
            include_str!("../../../fixtures/agy.sh"),
        ),
        (
            "writer",
            "claude",
            "claude-home",
            include_str!("../../../fixtures/claude.sh"),
        ),
    ] {
        let home = root.join(dir);
        let binary = root.join(format!("{provider}-peer"));
        DirBuilder::new().mode(0o700).create(&home).unwrap();
        fs::write(&binary, script).unwrap();
        fs::set_permissions(&binary, Permissions::from_mode(0o700)).unwrap();
        profiles.push(
            json!({"name":label, "provider":provider, "workspace":workspace,
            "home":home, "binary":binary, "trusted":true, "approvals":false}),
        );
    }
    let home = root.join("home");
    providers::codex::replies(&home, &workspace, "logic");
    let gate = fs::File::open(root.join("agy-home")).unwrap();
    mkfifoat(&gate, "release", Mode::RUSR | Mode::WUSR).unwrap();
    save(
        &root.join("claude-home/init"),
        &json!({"type":"system", "subtype":"init", "cwd":workspace,
            "session_id":"aaaaaaaa-1122-4799-9111-bbbbbbbbbbbb",
            "tools":[], "mcp_servers":[], "plugins":[], "permissionMode":"manual",
            "apiKeySource":"ANTHROPIC_API_KEY"}),
    );
    let path = h.dir.join("providers.json");
    save(&path, &json!({"profiles":profiles}));
    for profile in &mut profiles {
        let label = field(profile, "name");
        profile["sha256"] = h.ok(&["profile", "discover", &label])["sha256"].clone();
    }
    save(&path, &json!({"profiles":profiles}));
    for profile in profiles {
        h.ok(&[
            "profile",
            "register",
            &field(&profile, "name"),
            "--provider",
            &field(&profile, "provider"),
        ]);
    }
    let mut policy = template("unit", true);
    policy["teams"][0]["parallel"] = json!(3);
    policy["teams"][0]["roles"]
        .as_array_mut()
        .unwrap()
        .push(json!({"label":"docs","profile":"writer","brief":"Read the guide."}));
    save(&h.dir.join("teams.json"), &policy);
}

fn thread(h: &Harness) -> (Editor, String, String) {
    let mut editor = team(h);
    let lead = editor.create(&scope(h));
    let list = h.ok(&["session", "list"]);
    let rows = list["sessions"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    let id = |profile: &str| field(rows.iter().find(|s| s["profile"] == profile).unwrap(), "id");
    assert_eq!(id("dev"), lead);
    (editor, lead, id("unit"))
}

fn turn(h: &Harness, editor: &mut Editor, lead: &str, middle: &str) -> (String, String) {
    editor.prompt(lead, "teamcheckpoint");
    providers::wait(h, middle, |s| {
        s["running"] == true && s["preview"] == "ready"
    });
    let list = h.ok(&["plan", "list"]);
    let mut pending = list["plans"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["done"] == false);
    let plan = field(pending.next().unwrap(), "plan");
    assert!(pending.next().is_none());
    let at_gate = h.ok(&["plan", "show", &plan]);
    // Even with three slots, a shared native root has just one workspace
    // permit. The print-mode peer must still be waiting for the ACP peer.
    let tasks = at_gate["view"]["tasks"].as_array().unwrap();
    assert_eq!(
        tasks.iter().map(|t| field(t, "state")).collect::<Vec<_>>(),
        ["completed", "running", "ready"],
        "{at_gate}"
    );
    assert_eq!(at_gate["attempts"].as_array().unwrap().len(), 2);
    release(&h._root.path().join("agy-home/release"));
    let reply = text(&editor.terminal("end_turn"), lead, "agent_message_chunk");
    assert!(reply.starts_with(&format!("[Plan {plan}]\n")), "{reply}");
    let completed = h.ok(&["plan", "show", &plan]);
    assert_eq!(completed["view"]["done"], true);
    let attempts = completed["attempts"].as_array().unwrap();
    assert_eq!(attempts.len(), 3);
    assert!(attempts.iter().all(|a| a["attempt"] == 1));
    (plan, reply)
}

fn check_observations(h: &Harness) {
    let list = h.ok(&["session", "list"]);
    let rows = list["sessions"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    for (profile, native, usage) in [
        ("dev", "same-thread", Value::Null),
        ("unit", "ag-1", Value::Null),
        (
            "writer",
            "aaaaaaaa-1122-4799-9111-bbbbbbbbbbbb",
            json!({"basis":"turn","input":4,"output":7}),
        ),
    ] {
        let row = rows.iter().find(|s| s["profile"] == profile).unwrap();
        let view = h.ok(&["session", "inspect", &field(row, "id")]);
        assert_eq!(view["running"], false);
        assert_eq!(view["observed"]["native_id"], native);
        assert_eq!(view["observed"]["usage"], usage);
    }
}

fn expect_success(reply: &str, operation: &str) {
    let results = format!(
        "\n### logic\n\nlogic-{operation}\n\n### tests\n\nreadyreleased\n\n### docs\n\nguide-{operation}\n"
    );
    assert!(reply.ends_with(&results), "{reply}");
}

#[test]
fn one_editor_objective_coordinates_all_three_protocols_and_resumes_each_role_once() {
    let h = Harness::new();
    let daemon = owner(&h);
    configure(&h);
    let (mut editor, lead, middle) = thread(&h);
    let (first, reply) = turn(&h, &mut editor, &lead, &middle);
    expect_success(&reply, "start");
    editor.eof();
    let history = h.ok(&["session", "history"]);
    for private in ["teamcheckpoint", "logic-start", "guide-start", "offline"] {
        assert!(!history.to_string().contains(private));
    }
    h.ok(&["daemon", "stop"]);
    assert!(daemon.wait_with_output().unwrap().status.success());

    let daemon = owner(&h);
    let mut editor = team(&h);
    let (_, loaded) = editor.call("session/load", reopen(&h, &lead));
    let replay = text(&loaded, &lead, "agent_message_chunk");
    for expected in [&first, "logic-start", "readyreleased", "guide-start"] {
        assert_eq!(replay.matches(expected).count(), 1, "{replay}");
    }
    assert_eq!(h.ok(&["session", "history"]), history);
    check_observations(&h);
    let (next, reply) = turn(&h, &mut editor, &lead, &middle);
    expect_success(&reply, "resume");
    assert_ne!(first, next);
    check_observations(&h);
    editor.eof();
    h.ok(&["daemon", "stop"]);
    assert!(daemon.wait_with_output().unwrap().status.success());
    for (path, proof) in [
        ("home/invocations", "start\nresume\n"),
        ("agy-home/operations", "created\nresumed\n"),
        ("claude-home/invocations", "start\nresume\n"),
    ] {
        assert_eq!(
            fs::read_to_string(h._root.path().join(path)).unwrap(),
            proof
        );
    }
}

#[test]
fn malformed_print_stream_preserves_other_reports_without_authorizing_a_retry() {
    let h = Harness::new();
    let daemon = owner(&h);
    configure(&h);
    let (mut editor, lead, middle) = thread(&h);
    // Reproduce two JSON objects on one line. The peer still emits a
    // success after that line, which must not resolve an uncertain effect.
    let path = h._root.path().join("claude-home/init");
    let mut contents = fs::read_to_string(&path).unwrap();
    contents.push_str("{}");
    fs::write(path, contents).unwrap();
    let (plan, reply) = turn(&h, &mut editor, &lead, &middle);
    let expected = "\n### logic\n\nlogic-start\n\n### tests\n\nreadyreleased\n\n### docs\n\n[Outcome unknown. Check external effects before retrying.]\n";
    assert!(reply.ends_with(expected), "{reply}");
    assert!(!reply.contains("guide-start"));
    let snapshot = h.ok(&["plan", "show", &plan]);
    assert_eq!(snapshot["view"]["tasks"][2]["state"], "uncertain");
    editor.eof();
    h.ok(&["daemon", "stop"]);
    assert!(daemon.wait_with_output().unwrap().status.success());

    let daemon = owner(&h);
    let prior = h.ok(&["session", "history"]);
    let mut editor = team(&h);
    let (_, loaded) = editor.call("session/load", reopen(&h, &lead));
    assert!(text(&loaded, &lead, "agent_message_chunk").ends_with(expected));
    editor.prompt(&lead, "Retry the unknown work");
    editor.terminal("refusal");
    editor.eof();
    assert_eq!(h.ok(&["session", "history"]), prior);
    assert_eq!(only_plan(&h), plan);
    h.ok(&["daemon", "stop"]);
    assert!(daemon.wait_with_output().unwrap().status.success());
    assert_eq!(
        fs::read_to_string(h._root.path().join("claude-home/invocations")).unwrap(),
        "start\n"
    );
}
