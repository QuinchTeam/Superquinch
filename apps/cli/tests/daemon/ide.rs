//! Drive the compiled CLI over ACP stdio. Every checkout, policy, provider
//! and independent invocation journal lives under the disposable harness.
use super::{Harness, editor_process, field, git, providers};
use serde_json::{Value, json};
use std::{
    fmt::Write as _,
    fs::{self, DirBuilder, Permissions},
    io::{BufRead, BufReader, Write as _},
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
    process::Child,
    sync::mpsc::{Receiver, RecvTimeoutError, sync_channel},
    thread,
    time::{Duration, Instant},
};
use superquinch_supervisor::Program;

#[path = "ide/team.rs"]
mod team;

const WAIT: Duration = Duration::from_secs(15);
const PROMPT: &str = r#"/mcp notes {"text":"needle"}"#;

fn save(path: &Path, value: &Value) {
    fs::write(path, value.to_string()).unwrap();
    fs::set_permissions(path, Permissions::from_mode(0o600)).unwrap();
}

fn repository(h: &Harness, profiles: &[&str]) -> PathBuf {
    let root = h._root.path().join("work");
    let managed = h._root.path().join("managed");
    for dir in [&root, &managed] {
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
            .unwrap();
    }
    git(&root, &["init", "--quiet", "--template="]);
    git(
        &root,
        &["commit", "--quiet", "--allow-empty", "-m", "fixture"],
    );
    save(
        &h.dir.join("workspaces.json"),
        &json!({"repositories":[{
            "name":"demo","root":root,"managed_root":managed,"profiles":profiles,
            "trusted":true,"checks":[],"max_corrections":2,"elapsed_ms":900000
        }]}),
    );
    root
}

struct Fixture {
    h: Harness,
    params: Value,
    journal: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let h = Harness::new();
        h.ok(&["daemon", "start"]);
        h.ok(&["profile", "register", "dev"]);
        h.ok(&["profile", "register", "other"]);
        let root = repository(&h, &["dev", "other"]);
        let binary = h._root.path().join("mcp fixture");
        fs::write(&binary, include_bytes!("../fixtures/ide-mcp.sh")).unwrap();
        fs::set_permissions(&binary, Permissions::from_mode(0o700)).unwrap();
        let mut pin = String::new();
        for byte in Program::check(&binary, &root).unwrap().sha256() {
            write!(pin, "{byte:02x}").unwrap();
        }
        let journal = h._root.path().join("mcp-events");
        save(
            &h.dir.join("mcp.json"),
            &json!({"tools":[{
                "name":"notes","principal":"dev","workspace":"demo","server":"local-notes",
                "binary":binary,"args":["--stdio"],"sha256":pin,"tool":"find.note",
                "schema_sha256":"e3dce8d1afb8d03604af3bc6729219a5cd7df05558807b6e44e391d56fdf75d9",
                "timeout_ms":10000
            }]}),
        );
        let params = json!({"cwd":root,"mcpServers":[{
            "name":"local-notes","command":binary,"args":["--stdio"],"env":[]
        }]});
        Self { h, params, journal }
    }

    fn once(&self) {
        assert_eq!(
            fs::read_to_string(&self.journal).unwrap(),
            "started\ncalled\n"
        );
    }
}

// A reader thread lets the test observe live requests, send interleaved
// decisions and fail on a missing response instead of hanging CI indefinitely.
struct Editor {
    child: Child,
    frames: Receiver<String>,
    reader: Option<thread::JoinHandle<()>>,
    id: u64,
}

impl Editor {
    fn connect(h: &Harness, profile: &str) -> Self {
        Self::open(h, profile, None)
    }

    fn open(h: &Harness, profile: &str, team: Option<&str>) -> Self {
        let mut child = editor_process(h, profile, "demo", team);
        let output = child.stdout.take().unwrap();
        let (tx, frames) = sync_channel(64);
        let reader = thread::spawn(move || {
            for line in BufReader::new(output).lines() {
                if tx.send(line.unwrap()).is_err() {
                    break;
                }
            }
        });
        let mut editor = Self {
            child,
            reader: Some(reader),
            frames,
            id: 0,
        };
        let (init, _) = editor.call(
            "initialize",
            json!({
                "protocolVersion":1,"clientCapabilities":{"session":{"notices":{}}},
                "clientInfo":{"name":"test-editor","version":"1"}
            }),
        );
        assert_eq!(init["protocolVersion"], 1);
        let caps = &init["agentCapabilities"];
        assert_eq!(caps["loadSession"], true);
        assert!(caps["sessionCapabilities"]["list"].is_object());
        assert!(caps["sessionCapabilities"]["resume"].is_object());
        editor
    }

    fn send(&mut self, value: Value) {
        let input = self.child.stdin.as_mut().unwrap();
        writeln!(input, "{value}").unwrap();
        input.flush().unwrap();
    }

    fn request(&mut self, method: &str, params: Value) {
        self.id += 1;
        self.send(json!({"jsonrpc":"2.0","id":self.id,"method":method,"params":params}));
    }

    fn prompt(&mut self, session: &str, text: &str) {
        self.request(
            "session/prompt",
            json!({
                "sessionId":session,"prompt":[{"type":"text","text":text}]
            }),
        );
    }

    fn read(&self) -> Value {
        let line = self.frames.recv_timeout(WAIT).expect("expected ACP frame");
        let frame: Value = serde_json::from_str(&line).expect("ACP stdout must contain only JSON");
        assert_eq!(frame["jsonrpc"], "2.0");
        frame
    }

    fn reply(&self) -> (Value, Vec<Value>) {
        let mut updates = Vec::new();
        loop {
            let frame = self.read();
            if frame["method"] == "session/update" {
                assert!(frame.get("id").is_none());
                assert!(updates.len() < 128);
                updates.push(frame["params"].clone());
            } else {
                assert!(
                    frame.get("method").is_none(),
                    "unexpected agent request {frame}"
                );
                assert_eq!(frame["id"], self.id, "duplicate or unrelated reply {frame}");
                assert_ne!(frame.get("result").is_some(), frame.get("error").is_some());
                return (frame, updates);
            }
        }
    }

    fn success(&self) -> (Value, Vec<Value>) {
        let (frame, updates) = self.reply();
        assert!(frame["result"].is_object(), "expected success, got {frame}");
        (frame["result"].clone(), updates)
    }

    fn call(&mut self, method: &str, params: Value) -> (Value, Vec<Value>) {
        self.request(method, params);
        self.success()
    }

    fn create(&mut self, params: &Value) -> String {
        field(&self.call("session/new", params.clone()).0, "sessionId")
    }

    fn permission(&self, session: &str) -> Value {
        for _ in 0..128 {
            let frame = self.read();
            assert_eq!(
                frame["params"]["sessionId"], session,
                "missing decision {frame}"
            );
            if frame["method"] == "session/update" {
                continue;
            }
            assert_eq!(frame["method"], "session/request_permission");
            assert!(!frame["id"].is_null());
            assert!(frame["params"]["toolCall"]["toolCallId"].is_string());
            let options = frame["params"]["options"].as_array().unwrap();
            assert_eq!(options.len(), 2);
            for kind in ["allow_once", "reject_once"] {
                assert!(options.iter().any(|entry| entry["kind"] == kind));
            }
            return frame;
        }
        panic!("no ACP permission request");
    }

    fn choose(&mut self, request: &Value, kind: &str) {
        let choice = request["params"]["options"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["kind"] == kind)
            .unwrap();
        self.send(json!({"jsonrpc":"2.0","id":request["id"],"result":{
            "outcome":{"outcome":"selected","optionId":choice["optionId"]}
        }}));
    }

    fn cancel(&mut self, session: &str) {
        self.send(
            json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":session}}),
        );
    }

    fn terminal(&self, reason: &str) -> Vec<Value> {
        let (reply, updates) = self.success();
        assert_eq!(reply["stopReason"], reason);
        updates
    }

    fn eof(self) {
        self.disconnect(None);
    }

    fn disconnect(mut self, active: Option<&str>) {
        drop(self.child.stdin.take());
        let deadline = Instant::now() + WAIT;
        loop {
            match self
                .frames
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            {
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => panic!("ACP bridge did not detach"),
                Ok(line) => {
                    let frame: Value = serde_json::from_str(&line).unwrap();
                    let session = active.expect("unexpected trailing ACP frame");
                    assert_eq!(frame["method"], "session/update");
                    assert_eq!(frame["params"]["sessionId"], session);
                }
            }
        }
        self.reader.take().unwrap().join().unwrap();
        loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                assert!(status.success(), "{status}");
                break;
            }
            assert!(Instant::now() < deadline, "ACP process did not exit on EOF");
            thread::yield_now();
        }
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn text(updates: &[Value], session: &str, kind: &str) -> String {
    let mut result = String::new();
    for event in updates {
        assert_eq!(event["sessionId"], session);
        let update = &event["update"];
        if update["sessionUpdate"] == kind {
            result.push_str(update["content"]["text"].as_str().unwrap());
        }
    }
    result
}

#[test]
fn approved_mcp_output_survives_daemon_restart_without_reinvocation() {
    let f = Fixture::new();
    let mut editor = Editor::connect(&f.h, "dev");
    let session = editor.create(&f.params);
    editor.prompt(&session, PROMPT);
    let permission = editor.permission(&session);
    let operation = &permission["params"]["toolCall"];
    assert_eq!(operation["rawInput"], json!({"text":"needle"}));
    assert!(operation["title"].as_str().unwrap().contains("find.note"));
    assert!(!f.journal.exists());
    editor.choose(&permission, "allow_once");
    let live = editor.terminal("end_turn");
    let answer = text(&live, &session, "agent_message_chunk");
    assert!(answer.contains("fixture reply"), "{live:?}");
    f.once();
    editor.eof();
    f.h.ok(&["daemon", "stop"]);
    f.h.ok(&["daemon", "start"]);

    let mut reopen = f.params.clone();
    reopen["sessionId"] = json!(session);
    let mut editor = Editor::connect(&f.h, "dev");
    let (list, _) = editor.call("session/list", json!({"cwd":f.params["cwd"]}));
    assert!(
        list["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["sessionId"] == session)
    );
    let (_, loaded) = editor.call("session/load", reopen.clone());
    assert_eq!(text(&loaded, &session, "user_message_chunk"), PROMPT);
    assert!(
        loaded
            .iter()
            .all(|u| u["update"]["sessionUpdate"] != "notice")
    );
    assert_eq!(text(&loaded, &session, "agent_message_chunk"), answer);
    editor.eof();

    let mut editor = Editor::connect(&f.h, "dev");
    let (_, resumed) = editor.call("session/resume", reopen);
    for kind in ["agent_message_chunk", "user_message_chunk"] {
        assert!(text(&resumed, &session, kind).is_empty());
    }
    editor.prompt(&session, PROMPT);
    let again = editor.permission(&session);
    editor.choose(&again, "reject_once");
    editor.terminal("refusal");
    editor.eof();
    f.once();
}

#[test]
fn ambiguous_arguments_are_denied_and_tool_errors_fail_only_the_assignment() {
    let f = Fixture::new();
    let mut editor = Editor::connect(&f.h, "dev");
    let session = editor.create(&f.params);
    editor.prompt(&session, r#"/mcp notes {"text":"ignored","text":"needle"}"#);
    assert!(editor.reply().0["error"].is_object());
    assert!(!f.journal.exists());
    editor.prompt(&session, r#"/mcp notes {"text":"error"}"#);
    let permission = editor.permission(&session);
    editor.choose(&permission, "allow_once");
    let (reply, updates) = editor.reply();
    assert!(reply["error"].is_object());
    assert!(!text(&updates, &session, "agent_message_chunk").contains("fixture reply"));
    let history = f.h.ok(&["session", "history"]);
    let events = history["events"].as_array().unwrap();
    assert!(
        events
            .iter()
            .any(|e| e["type"] == "tool_finished" && e["failed"] == true)
    );
    assert!(
        events
            .iter()
            .any(|e| e["type"] == "task_finished" && e["outcome"] == "failed")
    );
    editor.prompt(&session, "still usable");
    editor.terminal("end_turn");
    editor.eof();
    f.once();
}

#[test]
fn editor_cannot_supply_command_overrides_or_replace_the_approved_scope() {
    let f = Fixture::new();
    let mut editor = Editor::connect(&f.h, "dev");
    for (field, value) in [
        ("args", json!(["--different"])),
        ("env", json!([{"name":"CUSTOM","value":"denied"}])),
        ("command", json!("mcp fixture")),
        ("name", json!("renamed")),
    ] {
        let mut bad = f.params.clone();
        bad["mcpServers"][0][field] = value;
        editor.request("session/new", bad);
        let (reply, _) = editor.reply();
        assert!(reply["error"]["code"].is_number(), "{reply}");
        if field == "env" {
            assert_eq!(reply["error"]["code"], -32602);
        }
    }
    let mut wrong_root = f.params.clone();
    wrong_root["cwd"] = json!(f.h._root.path());
    editor.request("session/new", wrong_root);
    assert!(editor.reply().0["error"].is_object());
    let session = editor.create(&f.params);
    editor.eof();
    let mut other = Editor::connect(&f.h, "other");
    other.request("session/new", f.params.clone());
    assert!(other.reply().0["error"].is_object());
    let (listed, _) = other.call("session/list", json!({}));
    assert!(listed["sessions"].as_array().unwrap().is_empty());
    other.request(
        "session/load",
        json!({"sessionId":session,"cwd":f.params["cwd"],"mcpServers":[]}),
    );
    let (response, updates) = other.reply();
    assert!(response["error"].is_object() && updates.is_empty());
    other.eof();
    assert!(!f.journal.exists());
}

#[test]
fn one_mcp_server_label_cannot_select_two_launch_configurations() {
    let f = Fixture::new();
    let path = f.h.dir.join("mcp.json");
    let mut policy: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let mut other = policy["tools"][0].clone();
    other["name"] = json!("alt");
    other["tool"] = json!("alt.lookup");
    other["args"] = json!(["--different"]);
    policy["tools"].as_array_mut().unwrap().push(other);
    save(&path, &policy);
    let mut editor = Editor::connect(&f.h, "dev");
    editor.request("session/new", f.params.clone());
    assert!(editor.reply().0["error"].is_object());
    editor.eof();
    assert!(!f.journal.exists());
}

#[test]
fn cancelled_and_stale_editor_grants_cannot_authorize_a_later_tool() {
    let f = Fixture::new();
    let mut editor = Editor::connect(&f.h, "dev");
    let session = editor.create(&f.params);
    editor.prompt(&session, PROMPT);
    let stale = editor.permission(&session);
    editor.cancel(&session);
    editor.send(json!({"jsonrpc":"2.0","id":stale["id"],"result":{
        "outcome":{"outcome":"cancelled"}
    }}));
    editor.terminal("cancelled");

    editor.prompt(&session, PROMPT);
    let live = editor.permission(&session);
    assert_ne!(stale["id"], live["id"]);
    // A delayed duplicate response cannot grant the new prompt, even for
    // byte-identical arguments. The live response must win.
    editor.choose(&stale, "allow_once");
    editor.choose(&live, "reject_once");
    editor.terminal("refusal");
    editor.eof();
    assert!(!f.journal.exists());
}

#[test]
fn changed_policy_during_permission_rejects_approval_before_server_launch() {
    let f = Fixture::new();
    let mut editor = Editor::connect(&f.h, "dev");
    let session = editor.create(&f.params);
    editor.prompt(&session, PROMPT);
    let permission = editor.permission(&session);
    let file = f.h.dir.join("mcp.json");
    let mut policy: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    policy["tools"][0]["timeout_ms"] = json!(9000);
    save(&file, &policy);
    editor.choose(&permission, "allow_once");
    let (outcome, updates) = editor.reply();
    assert!(
        outcome["error"].is_object() || outcome["result"]["stopReason"] == "refusal",
        "{outcome}"
    );
    assert!(!text(&updates, &session, "agent_message_chunk").contains("fixture reply"));
    editor.eof();
    assert!(!f.journal.exists());
}

#[test]
fn native_permissions_and_active_cancellation_use_separate_acp_request_ids() {
    let (h, _) = providers::ready();
    let root = repository(&h, &["unit"]);
    let mut editor = Editor::connect(&h, "unit");
    let session = editor.create(&json!({"cwd":root,"mcpServers":[]}));
    for (choice, expected) in [("reject_once", "denied"), ("allow_once", "allowed")] {
        editor.prompt(&session, "approval");
        let request = editor.permission(&session);
        assert_ne!(
            request["id"], 55,
            "native permission ID leaked to the editor"
        );
        assert_eq!(
            request["params"]["toolCall"]["rawInput"]["rawInput"]["command"],
            "echo data"
        );
        editor.choose(&request, choice);
        let updates = editor.terminal("end_turn");
        assert_eq!(text(&updates, &session, "agent_message_chunk"), expected);
    }
    editor.prompt(&session, "hold");
    providers::wait(&h, &session, |e| {
        e["running"] == true && e["preview"] == "hold"
    });
    editor.cancel(&session);
    editor.terminal("cancelled");
    editor.prompt(&session, "continue");
    let updates = editor.terminal("end_turn");
    assert_eq!(text(&updates, &session, "agent_message_chunk"), "resumed");
    editor.eof();
    assert!(
        !h.ok(&["session", "history"])
            .to_string()
            .contains("echo data")
    );
}

#[test]
fn editor_eof_detaches_while_daemon_finishes_the_original_native_task() {
    let (h, _) = providers::ready();
    let root = repository(&h, &["unit"]);
    let mut editor = Editor::connect(&h, "unit");
    let session = editor.create(&json!({"cwd":root,"mcpServers":[]}));
    editor.prompt(&session, "hold");
    providers::wait(&h, &session, |e| {
        e["running"] == true && e["preview"] == "hold"
    });
    let inspect = || h.ok(&["session", "inspect", &session]);
    let task = field(&inspect(), "task");
    editor.disconnect(Some(&session));
    assert_eq!(inspect()["running"], true);
    h.ok(&["session", "steer", &session, &task, "redirect"]);
    providers::wait(&h, &session, |e| e["running"] == false);
    assert_eq!(h.ok(&["task", "result", &task])["output"], "holdsteered");

    let mut reopened = Editor::connect(&h, "unit");
    let (_, updates) = reopened.call(
        "session/load",
        json!({
            "sessionId":session,"cwd":root,"mcpServers":[]
        }),
    );
    assert_eq!(text(&updates, &session, "user_message_chunk"), "hold");
    assert_eq!(
        text(&updates, &session, "agent_message_chunk"),
        "holdsteered"
    );
    reopened.eof();
    assert_eq!(inspect()["running"], false);
}

#[test]
fn session_pages_filter_before_paging_and_reject_revoked_cursors() {
    let f = Fixture::new();
    f.h.ok(&["session", "create", "dev"]);
    let params = json!({"cwd":f.params["cwd"],"mcpServers":[]});
    let mut editor = Editor::connect(&f.h, "dev");
    let mut expected = (0..17).map(|_| editor.create(&params)).collect::<Vec<_>>();
    expected.reverse();
    let mut other = Editor::connect(&f.h, "other");
    other.create(&params);

    let (page, _) = editor.call("session/list", json!({}));
    let cursor = field(&page, "nextCursor");
    let (last, _) = editor.call("session/list", json!({"cursor":cursor}));
    assert!(last.get("nextCursor").is_none());
    let listed = [page, last]
        .iter()
        .flat_map(|p| p["sessions"].as_array().unwrap())
        .map(|s| {
            assert_eq!(s["cwd"], f.params["cwd"]);
            field(s, "sessionId")
        })
        .collect::<Vec<_>>();
    assert_eq!(listed, expected);
    other.request("session/list", json!({"cursor":cursor}));
    assert!(other.reply().0["error"].is_object());
    other.eof();

    // Reopening with more servers than originally granted must not widen the scope.
    let mut altered = f.params.clone();
    altered["sessionId"] = json!(expected[0]);
    editor.request("session/load", altered);
    assert!(editor.reply().0["error"].is_object());
    f.h.rejected(&["task", "assign", &expected[0], "count"], -32005);

    let path = f.h.dir.join("workspaces.json");
    let mut policy: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    policy["repositories"][0]["profiles"] = json!(["dev"]);
    save(&path, &policy);
    editor.request("session/list", json!({"cursor":cursor}));
    assert!(editor.reply().0["error"].is_object());
    let (page, _) = editor.call("session/list", json!({}));
    assert!(page["sessions"].as_array().unwrap().is_empty());
    editor.eof();
    assert!(!f.journal.exists());
}

#[tokio::test]
async fn lost_editor_ipc_receipt_replays_once_and_rejects_substitution() {
    use superquinch_core::{ProfileId, Text};
    use superquinch_ipc::{DataDir, Stream, connect};
    use superquinch_protocol::{
        Call, EditorPrompt, EditorScope, Outcome, Reply, Request, RequestKey, Response, RpcId,
        ServerSpec, TaskRef, read_frame, write_frame,
    };
    use tokio::time::timeout;

    async fn send(h: &Harness, call: Call) -> (Stream, RpcId) {
        let data = DataDir::open(&h.dir).unwrap();
        let mut stream = timeout(WAIT, connect(&data)).await.unwrap().unwrap();
        let request = Request::new(RpcId::String(RequestKey::generate().to_string()), call);
        timeout(WAIT, write_frame(&mut stream, &request))
            .await
            .unwrap()
            .unwrap();
        (stream, request.id)
    }

    async fn response((stream, id): (Stream, RpcId)) -> Outcome {
        let mut reader = tokio::io::BufReader::new(stream);
        let bytes = timeout(WAIT, read_frame(&mut reader))
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let reply: Response = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(reply.id, Some(id));
        reply.outcome
    }

    let f = Fixture::new();
    let h = &f.h;
    let rpc = async |call| response(send(h, call).await).await;
    let scope = EditorScope {
        repository: ProfileId::new("demo").unwrap(),
        profile: ProfileId::new("dev").unwrap(),
        team: None,
    };
    let server = &f.params["mcpServers"][0];
    let create = Call::EditorNew {
        key: RequestKey::generate(),
        scope: scope.clone(),
        cwd: field(&f.params, "cwd"),
        servers: vec![ServerSpec {
            name: field(server, "name"),
            command: field(server, "command"),
            args: vec!["--stdio".into()],
        }],
    };
    let opened = rpc(create.clone()).await;
    assert_eq!(rpc(create).await, opened);
    let Outcome::Result(Reply::EditorReady { session, turns: 0 }) = opened else {
        panic!("expected an empty editor session");
    };
    let task = TaskRef::generate();
    let key = RequestKey::generate();
    let run = |text: &str| Call::EditorRun {
        key,
        prompt: Box::new(EditorPrompt {
            scope: scope.clone(),
            session,
            task,
            text: Text::new(text).unwrap(),
        }),
    };
    let watch = send(
        h,
        Call::Watch {
            session,
            listener: None,
        },
    )
    .await;
    providers::wait(h, &session.to_string(), |e| e["listening"] == true);
    let original = send(h, run(PROMPT)).await;
    let Outcome::Result(Reply::Approval { challenge }) = response(watch).await else {
        panic!("expected approval before dispatch");
    };
    assert_eq!(challenge.task, task);
    assert_eq!(challenge.session, session);
    assert!(matches!(rpc(run(PROMPT)).await,Outcome::Error(e) if e.code == -32009));
    assert!(!f.journal.exists());
    // Simulate a lost reply without cancelling the admitted operation.
    drop(original);
    let grant = Call::Decide {
        session,
        id: challenge.id,
        digest: challenge.digest,
        allow: true,
    };
    assert!(matches!(
        rpc(grant).await,
        Outcome::Result(Reply::Decided { allow: true, .. })
    ));
    providers::wait(h, &session.to_string(), |e| e["running"] == false);
    f.once();

    let before = h.ok(&["session", "history"]);
    assert!(!before.to_string().contains("needle"));
    h.ok(&["daemon", "stop"]);
    h.ok(&["daemon", "start"]);
    let expected = Outcome::Result(Reply::ProviderCompleted {
        task,
        subagents: None,
        output: "fixture reply".into(),
    });
    assert_eq!(rpc(run(PROMPT)).await, expected);
    let altered = run(r#"/mcp notes {"text":"changed"}"#);
    assert!(matches!(rpc(altered).await,Outcome::Error(e) if e.code == -32010));
    assert_eq!(h.ok(&["session", "history"]), before);
    f.once();
}
