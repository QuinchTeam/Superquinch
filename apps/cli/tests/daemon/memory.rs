//! Exercise the real CLI and owner. Fact bodies enter only through stdin.
use super::*;
use serde_json::json;
use std::io::Write;

fn ready() -> (Harness, String) {
    let h = Harness::new();
    h.ok(&["daemon", "start"]);
    h.ok(&["profile", "register", "work"]);
    let owner = field(&h.ok(&["session", "create", "work"]), "session");
    (h, owner)
}

fn bind(h: &Harness, session: &str) {
    h.ok(&[
        "memory",
        "bind",
        session,
        "--project",
        "product",
        "--workspace",
        "main",
    ]);
}

fn input(h: &Harness, args: &[&str], body: &[u8]) -> Output {
    let mut cli = h
        .command(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    cli.stdin.take().unwrap().write_all(body).unwrap();
    cli.wait_with_output().unwrap()
}

fn remember(h: &Harness, session: &str, body: &str, options: &[&str]) -> Value {
    let mut args = vec!["memory", "add", session, "--source", "QNC-050"];
    args.extend_from_slice(options);
    let result = input(h, &args, body.as_bytes());
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(result.stderr.is_empty());
    assert!(!String::from_utf8_lossy(&result.stdout).contains(body));
    serde_json::from_slice(&result.stdout).unwrap()
}

fn search(h: &Harness, session: &str, term: &str) -> Value {
    h.ok(&["memory", "search", session, term])["packet"].take()
}

#[test]
fn private_facts_require_binding_and_grants_never_cross_profiles_or_partitions() {
    let (h, owner) = ready();
    h.rejected(&["memory", "list", &owner], -32005);
    bind(&h, &owner);
    let peer = field(
        &h.ok(&["session", "create", "work", "--parent", &owner]),
        "session",
    );
    bind(&h, &peer);
    h.ok(&["profile", "register", "separate"]);
    let separate = field(&h.ok(&["session", "create", "separate"]), "session");
    bind(&h, &separate);
    let org = field(&h.ok(&["session", "create", "work"]), "session");
    h.ok(&[
        "memory",
        "bind",
        &org,
        "--organization",
        "company",
        "--project",
        "product",
        "--workspace",
        "main",
    ]);
    h.rejected(
        &["memory", "bind", &owner, "--organization", "company"],
        -32005,
    );

    let key = RequestKey::generate().to_string();
    let body = "Distinctive cobalt contract";
    let first = remember(&h, &owner, body, &["--key", &key, "--kind", "contract"]);
    let id = field(&first, "fact");
    for reader in [&peer, &separate, &org] {
        assert_eq!(search(&h, reader, "cobalt")["ids"], json!([]));
    }
    for disallowed in [&separate, &org] {
        h.rejected(&["memory", "grant", &owner, &id, disallowed], -32005);
    }
    h.ok(&["memory", "grant", &owner, &id, &peer, "--ttl", "300"]);
    h.ok(&["daemon", "stop"]);
    h.ok(&["daemon", "start"]);
    assert_eq!(
        remember(&h, &owner, body, &["--key", &key, "--kind", "contract"]),
        first
    );
    let packet = search(&h, &peer, "cobalt");
    assert_eq!(packet["ids"], json!([id]));
    assert!(field(&packet, "text").contains(body));
    let metadata = h.ok(&["memory", "list", &peer]);
    assert_eq!(metadata["facts"].as_array().unwrap().len(), 1);
    assert_eq!(metadata["facts"][0]["owner"], owner);
    assert_eq!(metadata["facts"][0]["kind"], "contract");
    assert_eq!(metadata["facts"][0]["source"], "QNC-050");
    assert!(!metadata.to_string().contains(body));
    h.rejected(&["memory", "forget", &peer, &id], -32005);
    h.ok(&["memory", "revoke", &owner, &id, &peer]);
    assert_eq!(search(&h, &peer, "cobalt")["ids"], json!([]));
    assert_eq!(search(&h, &owner, "cobalt")["ids"], json!([id]));
    let shared = remember(
        &h,
        &owner,
        "Project cobalt convention",
        &["--scope", "project"],
    );
    assert_eq!(search(&h, &peer, "cobalt")["ids"], json!([shared["fact"]]));
    for reader in [&separate, &org] {
        assert_eq!(search(&h, reader, "cobalt")["ids"], json!([]));
    }
    assert!(!h.ok(&["session", "history"]).to_string().contains(body));
}

#[test]
fn shared_facts_observe_their_scope_within_a_profile() {
    let (h, owner) = ready();
    bind(&h, &owner);
    let create = |options: &[&str]| {
        let id = field(&h.ok(&["session", "create", "work"]), "session");
        let mut args = vec!["memory", "bind", &id];
        args.extend_from_slice(options);
        h.ok(&args);
        id
    };
    let same = create(&["--project", "product", "--workspace", "main"]);
    let elsewhere = create(&["--project", "product", "--workspace", "other"]);
    let personal = create(&[]);
    let org = create(&["--organization", "studio"]);
    let teammate = create(&["--organization", "studio", "--project", "film"]);
    for (scope, kind, term) in [
        ("workspace", "knowledge", "granite"),
        ("profile", "verification", "limestone"),
        ("global", "preference", "sandstone"),
    ] {
        let fact = remember(&h, &owner, term, &["--scope", scope, "--kind", kind]);
        for reader in [&same, &elsewhere, &personal, &teammate] {
            let allowed = reader != &teammate && (scope != "workspace" || reader == &same);
            let ids = if allowed {
                json!([fact["fact"]])
            } else {
                json!([])
            };
            assert_eq!(search(&h, reader, term)["ids"], ids, "{scope}: {reader}");
        }
    }
    let fact = remember(&h, &org, "marble", &["--scope", "organization"]);
    assert_eq!(
        search(&h, &teammate, "marble")["ids"],
        json!([fact["fact"]])
    );
    assert_eq!(search(&h, &personal, "marble")["ids"], json!([]));
}

#[test]
fn revoked_access_invalidates_derivatives_and_blocks_pending_context() {
    let (h, owner) = ready();
    bind(&h, &owner);
    let peer = field(&h.ok(&["session", "create", "work"]), "session");
    bind(&h, &peer);
    let id = field(
        &remember(&h, &owner, "Saffron reference design", &[]),
        "fact",
    );
    h.ok(&["memory", "grant", &owner, &id, &peer]);
    h.ok(&["memory", "compact", &peer, "--fact", &id]);
    let task = field(&h.ok(&["task", "assign", &peer, "count"]), "task");
    h.ok(&["memory", "attach", &peer, &task, "--fact", &id]);
    h.ok(&["memory", "revoke", &owner, &id, &peer]);
    h.ok(&["daemon", "stop"]);
    h.ok(&["daemon", "start"]);
    assert_eq!(h.ok(&["memory", "reindex"])["facts"], 1);
    assert_eq!(h.ok(&["memory", "list", &peer])["facts"], json!([]));
    h.rejected(&["task", "execute", &peer, &task], -32005);
    // The selected grant is gone. A replacement can still run the assignment.
    let alternative = field(&remember(&h, &peer, "Violet revision", &[]), "fact");
    h.ok(&["memory", "attach", &peer, &task, "--fact", &alternative]);
    h.ok(&["task", "execute", &peer, &task]);
}

#[test]
fn search_respects_reservations_compaction_lineage_and_source_erasure() {
    let (h, owner) = ready();
    bind(&h, &owner);
    let left = field(
        &remember(
            &h,
            &owner,
            "Heliotrope requires validation.",
            &["--kind", "decision"],
        ),
        "fact",
    );
    let right = field(
        &remember(
            &h,
            &owner,
            "Juniper passed verification.",
            &["--kind", "verification"],
        ),
        "fact",
    );
    let page = h.ok(&["memory", "list", &owner, "--limit", "1"]);
    let cursor = field(&page, "next");
    let second = h.ok(&["memory", "list", &owner, "--after", &cursor, "--limit", "1"]);
    assert_eq!(page["facts"].as_array().unwrap().len(), 1);
    assert_eq!(second["facts"].as_array().unwrap().len(), 1);
    assert_ne!(page["facts"][0]["id"], second["facts"][0]["id"]);

    let tiny = h.ok(&[
        "memory",
        "search",
        &owner,
        "heliotrope",
        "--window",
        "5",
        "--policy",
        "1",
        "--objective",
        "1",
        "--tools",
        "1",
        "--response",
        "1",
    ]);
    assert_eq!(tiny["packet"]["ids"], json!([]));
    assert_eq!(tiny["packet"]["over_budget"], 1);
    let summary = h.ok(&[
        "memory",
        "compact",
        &owner,
        "--fact",
        &left,
        "--fact",
        &right,
        "--max-bytes",
        "1024",
    ]);
    let derived = field(&summary, "fact");
    let listed = h.ok(&["memory", "list", &owner]);
    let info = listed["facts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["id"] == derived)
        .unwrap();
    assert_eq!(info["kind"], "summary");
    assert_eq!(info["sources"], summary["sources"]);
    let sources = info["sources"].as_array().unwrap();
    assert_eq!(sources.len(), 2);
    assert!(sources.contains(&json!(left)) && sources.contains(&json!(right)));
    assert_eq!(h.ok(&["memory", "reindex"])["facts"], 3);
    h.ok(&["memory", "forget", &owner, &left]);
    h.ok(&["daemon", "stop"]);
    h.ok(&["daemon", "start"]);
    assert_eq!(h.ok(&["memory", "reindex"])["facts"], 1);
    assert_eq!(search(&h, &owner, "heliotrope")["ids"], json!([]));
    assert_eq!(search(&h, &owner, "juniper")["ids"], json!([right]));
    let remaining = h.ok(&["memory", "list", &owner]);
    assert_eq!(remaining["facts"].as_array().unwrap().len(), 1);
    assert_eq!(remaining["facts"][0]["id"], right);
}

#[test]
fn task_context_survives_restart_without_copying_content_into_receipts() {
    let (h, owner) = ready();
    bind(&h, &owner);
    let task = field(&h.ok(&["task", "assign", &owner, "count"]), "task");
    let body = "Manganese experiment under review";
    let added = remember(
        &h,
        &owner,
        body,
        &["--scope", "task", "--task", &task, "--kind", "progress"],
    );
    let fact = field(&added, "fact");
    assert_eq!(search(&h, &owner, "manganese")["ids"], json!([]));
    let hit = h.ok(&["memory", "search", &owner, "manganese", "--task", &task]);
    assert_eq!(hit["packet"]["ids"], json!([fact]));
    let packet = field(&hit["packet"], "text");
    assert!(packet.contains(body));
    h.rejected(
        &[
            "memory",
            "attach",
            &owner,
            &task,
            "--fact",
            &fact,
            "--window",
            "5",
            "--policy",
            "1",
            "--objective",
            "1",
            "--tools",
            "1",
            "--response",
            "1",
        ],
        -32021,
    );
    remember(
        &h,
        &owner,
        "Ephemeral task scratch",
        &["--scope", "temporary", "--task", &task],
    );
    let attached = h.ok(&["memory", "attach", &owner, &task, "--fact", &fact]);
    assert_eq!(attached["facts"], json!([fact]));
    assert!(!attached.to_string().contains(body));
    h.ok(&["daemon", "stop"]);
    h.ok(&["daemon", "start"]);
    let done = h.ok(&["task", "execute", &owner, &task]);
    let text = field(&done, "output");
    assert!(text.ends_with(&format!("bytes={}", packet.len())), "{text}");
    assert!(!done.to_string().contains(body));
    assert_eq!(h.ok(&["task", "result", &task]), done);
    assert_eq!(
        h.ok(&["memory", "search", &owner, "ephemeral", "--task", &task])["packet"]["ids"],
        json!([])
    );
    assert!(!h.ok(&["session", "history"]).to_string().contains(body));
}

#[test]
fn invalid_input_and_suspected_secrets_never_echo_back_or_reach_search() {
    let (h, owner) = ready();
    bind(&h, &owner);
    let args = ["memory", "add", &owner, "--source", "fixture"];
    let sentinel = "do-not-echo";
    for (body, code) in [
        (
            format!("{sentinel}{}", "a".repeat(4097 - sentinel.len())).into_bytes(),
            -32602,
        ),
        ([sentinel.as_bytes(), b"\xff"].concat(), -32602),
        (["password", "=", sentinel].concat().into_bytes(), -32005),
    ] {
        let rejected = input(&h, &args, &body);
        assert!(!rejected.status.success());
        assert!(rejected.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&rejected.stderr).contains(sentinel));
        let error: Value = serde_json::from_slice(&rejected.stderr).unwrap();
        assert_eq!(error["code"], code, "{error}");
    }
    assert_eq!(h.ok(&["memory", "list", &owner])["facts"], json!([]));
    assert_eq!(search(&h, &owner, "echo")["ids"], json!([]));
}

#[test]
fn expired_content_cannot_return_after_reindex() {
    let (h, owner) = ready();
    bind(&h, &owner);
    remember(&h, &owner, "Transient bismuth finding", &["--ttl", "1"]);
    let deadline = Instant::now() + Duration::from_secs(10);
    while !h.ok(&["memory", "list", &owner])["facts"]
        .as_array()
        .unwrap()
        .is_empty()
    {
        assert!(Instant::now() < deadline, "expiry never observed");
        std::thread::yield_now();
    }
    h.ok(&["memory", "reindex"]);
    assert_eq!(h.ok(&["memory", "list", &owner])["facts"], json!([]));
    assert_eq!(search(&h, &owner, "bismuth")["ids"], json!([]));
}
