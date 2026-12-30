//! Exercises dispatch and persisted bindings with disposable peers. No account
//! or provider-managed authentication state is involved.
use super::*;
use std::path::Path;

fn private(path: &Path) {
    fs::create_dir(path).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

fn policy(h: &Harness) -> Value {
    serde_json::from_slice(&fs::read(h.dir.join("providers.json")).unwrap()).unwrap()
}

#[test]
fn distinct_label_and_home_cannot_replace_a_bound_provider_even_after_restart() {
    let (h, session) = ready();
    let original = policy(&h);
    let first = &original["profiles"][0];
    let mut second = first.clone();
    let home = h._root.path().join("other");
    private(&home);
    second["name"] = json!("other");
    second["home"] = json!(home);

    let discover = ["profile", "discover", "other"];
    let register = ["profile", "register", "other", "--provider", "antigravity"];
    let history = h.ok(&["session", "history"]);
    // The two entries differ in label and home. Only their provider collides.
    save(&h, &json!({"profiles":[first, second]}));
    h.rejected(&discover, -32012);
    h.rejected(&register, -32012);

    // A replacement alone passes preflight. The store must still remember its
    // binding, including when it reopens with the replacement policy on disk.
    save(&h, &json!({"profiles":[second]}));
    let assert_bound = || {
        assert_eq!(h.ok(&discover)["pinned"], true);
        h.rejected(&register, -32012);
        assert_eq!(h.ok(&["profile", "list"])["profiles"], json!(["unit"]));
        assert_eq!(h.ok(&["session", "history"]), history);
    };
    assert_bound();
    h.ok(&["daemon", "stop"]);
    h.ok(&["daemon", "start"]);
    assert_bound();
    save(&h, &original);
    let task = assign(&h, &session, "original");
    assert_eq!(
        h.ok(&["task", "execute", &session, &task])["output"],
        "created"
    );
}

// The same script and synthetic native thread ID are used in both stores.
// Responses come from the assigned home. No prompt or path is evaluated.
const CODEX_PEER: &str = r#"#!/bin/sh
set -eu
[ -z "${OPENAI_API_KEY+x}${CODEX_ACCESS_TOKEN+x}${ANTHROPIC_API_KEY+x}${DBUS_SESSION_BUS_ADDRESS+x}" ]
if [ "$1" = --version ]; then echo 'codex-cli 0.169.0'; exit 0; fi
[ "$1" = app-server ] && [ "$2" = --stdio ] || exit 2
[ "$CODEX_HOME" = "$HOME" ] && [ "$HOME" = "${PWD%/*}/home" ] || exit 3
case " $* " in *' -c cli_auth_credentials_store="file" '*) ;; *) exit 6 ;; esac
read_frame() { IFS= read -r frame; case "$frame" in *'"method":"'"$1"'"'*) ;; *) exit 4 ;; esac; }
read_frame initialize
echo '{"id":1,"result":{"userAgent":"fixture"}}'
read_frame initialized
IFS= read -r frame
case "$frame" in
  *'"method":"thread/start"'*) op=start ;;
  *'"method":"thread/read"'*)
    case "$frame" in *'"threadId":"same-thread"'*) ;; *) exit 7 ;; esac
    cat "$HOME/inspect"
    read_frame thread/resume
    op=resume ;;
  *) exit 5 ;;
esac
cat "$HOME/$op"
read_frame turn/start
cat "$HOME/answer-$op"
"#;

fn frames(home: &Path, file: &str, values: &[Value]) {
    let mut lines = String::new();
    for frame in values {
        lines.push_str(&frame.to_string());
        lines.push('\n');
    }
    fs::write(home.join(file), lines).unwrap();
}

fn store(binary: &Path, marker: &str) -> (Harness, String) {
    let h = Harness::new();
    let home = h._root.path().join("home");
    let cwd = h._root.path().join("work");
    private(&home);
    private(&cwd);
    let thread = json!({"id":"same-thread","cwd":cwd,"ephemeral":false,"status":{"type":"idle"}});
    frames(
        &home,
        "inspect",
        &[json!({"id":2,"result":{"thread":thread}})],
    );
    for (op, id) in [("start", 2), ("resume", 3)] {
        frames(
            &home,
            op,
            &[json!({"id":id,"result":{
                "thread":thread,"cwd":cwd,"approvalPolicy":"on-request","approvalsReviewer":"user",
                "sandbox":{"type":"readOnly","networkAccess":false}
            }})],
        );
        frames(
            &home,
            &format!("answer-{op}"),
            &[
                json!({"id":4,"result":{"turn":{"id":"t","status":"inProgress"}}}),
                json!({"method":"item/started","params":{"threadId":"same-thread","turnId":"t",
                "item":{"id":"msg","type":"agentMessage","text":""}}}),
                json!({"method":"item/completed","params":{"threadId":"same-thread","turnId":"t",
                "item":{"id":"msg","type":"agentMessage","phase":"final_answer","text":format!("{marker}-{op}")}}}),
                json!({"method":"turn/completed","params":{"threadId":"same-thread","turn":{"id":"t","status":"completed"}}}),
            ],
        );
    }
    let mut policy = json!({"profiles":[{"name":"review","provider":"codex","workspace":cwd,
        "home":home,"binary":binary,"trusted":true}]});
    let output = h
        .command(&["daemon", "start"])
        .env_clear()
        .env("OPENAI_API_KEY", "discard")
        .env("CODEX_ACCESS_TOKEN", "discard")
        .env("ANTHROPIC_API_KEY", "discard")
        .env("DBUS_SESSION_BUS_ADDRESS", "discard")
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    save(&h, &policy);
    policy["profiles"][0]["sha256"] = h.ok(&["profile", "discover", "review"])["sha256"].clone();
    save(&h, &policy);
    h.ok(&["profile", "register", "review", "--provider", "codex"]);
    let session = field(&h.ok(&["session", "create", "review"]), "session");
    (h, session)
}

#[test]
fn separate_stores_route_identical_profile_and_native_ids_to_their_own_homes() {
    let fixture = Harness::new();
    let executable = fixture._root.path().join("codex-peer");
    fs::write(&executable, CODEX_PEER).unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o700)).unwrap();
    let (a, left) = store(&executable, "red");
    let (b, right) = store(&executable, "blue");
    for op in ["start", "resume"] {
        let key = RequestKey::generate().to_string();
        let first = assign(&a, &left, "report");
        let second = assign(&b, &right, "report");
        let launch = |h, session: &str, task: &str| {
            async_cli(h, &["--key", &key, "task", "execute", session, task])
        };
        let red = launch(&a, &left, &first);
        let blue = launch(&b, &right, &second);
        assert_eq!(finish(red)["output"], format!("red-{op}"));
        assert_eq!(finish(blue)["output"], format!("blue-{op}"));
        for (h, own, other, marker) in [(&a, &first, &second, "red"), (&b, &second, &first, "blue")]
        {
            h.ok(&["daemon", "stop"]);
            h.ok(&["daemon", "start"]);
            assert_eq!(
                h.ok(&["task", "result", own])["output"],
                format!("{marker}-{op}")
            );
            h.rejected(&["task", "result", other], -32002);
        }
    }

    // An otherwise valid home from the other store cannot be substituted.
    let mut switched = policy(&a);
    switched["profiles"][0]["home"] = policy(&b)["profiles"][0]["home"].clone();
    save(&a, &switched);
    a.rejected(&["profile", "sessions", "review"], -32012);
}
