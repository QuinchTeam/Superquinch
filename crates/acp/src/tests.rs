//! A fake backend behind a real, deliberately small, duplex byte stream.
use std::{
    io,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::Duration,
};

use serde_json::{Value, json};
use superquinch_core::ProfileId;
use superquinch_protocol::{
    Activity, Challenge, MAX_FRAME, RequestKey, TaskRef, read_frame, write_frame,
};
use tokio::{
    io::{AsyncWriteExt, BufReader, DuplexStream, ReadHalf, WriteHalf, duplex, split},
    sync::Notify,
    task::JoinHandle,
    time::{advance, timeout},
};

use super::*;

#[cfg(unix)]
const ROOT: &str = "/checked";
#[cfg(windows)]
const ROOT: &str = r"C:\checked";

#[derive(Default)]
struct State {
    turns: AtomicUsize,
    running: AtomicBool,
    cancelled: AtomicBool,
    release: Notify,
}

struct Fixture(Arc<State>);

struct Running(Arc<State>);

impl Drop for Running {
    fn drop(&mut self) {
        self.0.running.store(false, Ordering::SeqCst);
    }
}

impl Backend for Fixture {
    async fn open(
        &self,
        cwd: String,
        servers: Vec<Server>,
        mode: Mode,
        updates: Updates,
    ) -> Result<SessionRef, Error> {
        if cwd != ROOT
            || servers
                .iter()
                .any(|s| s.name != "fixture" || s.command != ROOT || s.args != ["--stdio"])
        {
            return Err(Error::Denied);
        }
        match mode {
            Mode::New => Ok(SessionRef::generate()),
            Mode::Load(id) => {
                updates.user("recorded question").await?;
                updates.agent("recorded answer").await?;
                Ok(id)
            }
            Mode::Resume(id) => {
                assert_eq!(updates.agent("no history").await, Err(Error::Invalid));
                Ok(id)
            }
        }
    }

    async fn list(&self, cwd: Option<String>, cursor: Option<String>) -> Result<Page, Error> {
        if cwd.as_deref() != Some(ROOT) {
            return Err(Error::Denied);
        }
        match cursor.as_deref() {
            None => Ok(Page {
                sessions: vec![Session {
                    id: SessionRef::generate(),
                    cwd: ROOT.into(),
                    title: None,
                }],
                next: Some("opaque".into()),
            }),
            Some("opaque") => Ok(Page {
                sessions: Vec::new(),
                next: None,
            }),
            Some(_) => Err(Error::Invalid),
        }
    }

    async fn prompt(
        &self,
        session: SessionRef,
        text: Text,
        updates: Updates,
        mut cancel: watch::Receiver<bool>,
    ) -> Result<Stop, Error> {
        self.0.turns.fetch_add(1, Ordering::SeqCst);
        match text.as_str() {
            "hold" => {
                let _guard = Running(self.0.clone());
                self.0.running.store(true, Ordering::SeqCst);
                updates.agent("started").await?;
                let _ = cancel.wait_for(|cancelled| *cancelled).await;
                self.0.cancelled.store(*cancel.borrow(), Ordering::SeqCst);
                return Ok(Stop::Cancelled);
            }
            "pause" => {
                updates.agent("started").await?;
                self.0.release.notified().await;
                updates.agent("resumed").await?;
            }
            "observations" => {
                updates
                    .activity(&Activity::Child {
                        id: "child-one".into(),
                        status: "running".into(),
                    })
                    .await?;
                updates
                    .activity(&Activity::Tool {
                        name: "reader".into(),
                        status: "completed".into(),
                    })
                    .await?;
            }
            "permission" => {
                let challenge = Challenge {
                    id: RequestKey::generate(),
                    task: TaskRef::generate(),
                    session,
                    profile: ProfileId::new("fixture").unwrap(),
                    workspace: ROOT.to_owned(),
                    tool: "reader".into(),
                    arguments: json!({"path":"input.txt"}),
                    digest: "private-digest".into(),
                };
                let allowed = updates.permission(&challenge).await;
                if *cancel.borrow() {
                    assert!(!allowed);
                    return Ok(Stop::Cancelled);
                }
                updates
                    .agent(if allowed { "allowed" } else { "denied" })
                    .await?;
            }
            _ => updates.agent(text.as_str()).await?,
        }
        Ok(Stop::EndTurn)
    }
}

struct Peer {
    read: BufReader<ReadHalf<DuplexStream>>,
    write: WriteHalf<DuplexStream>,
    task: JoinHandle<io::Result<()>>,
    state: Arc<State>,
}

impl Peer {
    fn connect() -> Self {
        let (editor, server) = duplex(512);
        let (read, write) = split(server);
        let state = Arc::new(State::default());
        let task = tokio::spawn(serve(
            BufReader::new(read),
            write,
            "test-agent",
            Fixture(state.clone()),
        ));
        let (read, write) = split(editor);
        Self {
            read: BufReader::new(read),
            write,
            task,
            state,
        }
    }

    async fn send(&mut self, value: Value) {
        write_frame(&mut self.write, &value).await.unwrap();
    }

    async fn recv(&mut self) -> Value {
        let line = timeout(Duration::from_secs(5), read_frame(&mut self.read))
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        serde_json::from_slice(&line).unwrap()
    }

    async fn call(&mut self, id: i64, method: &str, params: Value) -> Value {
        self.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
            .await;
        let frame = self.recv().await;
        assert_eq!(frame["id"], id, "{frame}");
        frame
    }

    async fn init(&mut self, capabilities: Value) {
        let result = self
            .call(
                0,
                "initialize",
                json!({
                    "protocolVersion":2, "clientCapabilities":capabilities
                }),
            )
            .await;
        let response = &result["result"];
        assert_eq!(response["protocolVersion"], 1);
        assert_eq!(response["agentInfo"]["name"], "test-agent");
        assert_eq!(
            response["agentCapabilities"]["sessionCapabilities"],
            json!({"list":{}, "resume":{}})
        );
        assert_eq!(response["agentCapabilities"]["loadSession"], true);
    }

    async fn new_session(&mut self, id: i64) -> Value {
        let response = self
            .call(id, "session/new", json!({"cwd":ROOT,"mcpServers":[]}))
            .await;
        assert!(response["result"]["sessionId"].is_string(), "{response}");
        response["result"]["sessionId"].clone()
    }

    async fn prompt(&mut self, id: i64, session: &Value, text: &str) {
        self.send(json!({"jsonrpc":"2.0", "method":"session/prompt", "id":id,
            "params":{"sessionId":session,"prompt":[{"type":"text","text":text}]}}))
            .await;
    }

    async fn cancel(&mut self, session: &Value) {
        self.send(
            json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":session}}),
        )
        .await;
    }

    async fn chunk(&mut self, session: &Value, kind: &str) -> String {
        let frame = self.recv().await;
        assert_eq!(frame["method"], "session/update", "{frame}");
        assert_eq!(&frame["params"]["sessionId"], session);
        let update = &frame["params"]["update"];
        assert_eq!(update["sessionUpdate"], kind);
        update["content"]["text"].as_str().unwrap().to_owned()
    }

    async fn agent(&mut self, session: &Value, text: &str) {
        assert_eq!(self.chunk(session, "agent_message_chunk").await, text);
    }

    async fn terminal(&mut self, id: i64, reason: &str) {
        assert_eq!(
            self.recv().await,
            json!({"jsonrpc":"2.0","id":id,"result":{"stopReason":reason}})
        );
    }

    async fn close(mut self) -> io::Result<()> {
        let _ = self.write.shutdown().await;
        timeout(Duration::from_secs(5), self.task)
            .await
            .unwrap()
            .unwrap()
    }
}

#[tokio::test]
async fn negotiation_validation_and_mcp_selectors_are_fail_closed() {
    let mut p = Peer::connect();
    p.write.write_all(b"{\n").await.unwrap();
    assert_eq!(p.recv().await["error"]["code"], -32700);
    assert_eq!(
        p.call(9, "session/list", json!({})).await["error"]["code"],
        -32600
    );
    p.init(json!({})).await;
    assert_eq!(
        p.call(1, "initialize", json!({"protocolVersion":1})).await["error"]["code"],
        -32600
    );
    assert_eq!(
        p.call(2, "session/close", json!({})).await["error"]["code"],
        -32601
    );

    let selector = json!({"name":"fixture","command":ROOT,"args":["--stdio"],"env":[]});
    let mut secret = selector.clone();
    secret["env"] = json!([{"name":"SECRET","value":"do-not-echo"}]);
    for (index, params) in [
        json!({"cwd":"relative","mcpServers":[]}),
        json!({"cwd":ROOT,"mcpServers":[secret]}),
        json!({"cwd":ROOT,"mcpServers":[selector,selector]}),
        json!({"cwd":ROOT,"mcpServers":[{"type":"http","url":"https://invalid"}]}),
        json!({"cwd":ROOT,"mcpServers":[],"additionalDirectories":[ROOT]}),
        json!({"cwd":ROOT,"mcpServers":[],"systemPrompt":{"mode":"override"}}),
    ]
    .into_iter()
    .enumerate()
    {
        let frame = p.call(index as i64 + 10, "session/new", params).await;
        assert_eq!(frame["error"]["code"], -32602);
        assert!(!frame.to_string().contains("do-not-echo"));
    }
    let allowed = p
        .call(
            21,
            "session/new",
            json!({"cwd":ROOT,"mcpServers":[selector]}),
        )
        .await;
    assert!(allowed["result"]["sessionId"].is_string());
    let denied = p
        .call(
            22,
            "session/new",
            json!({"cwd":ROOT,"mcpServers":[
                {"name":"untrusted","command":ROOT,"args":[],"env":[]}
            ]}),
        )
        .await;
    assert_eq!(denied["error"]["code"], -31001);
    p.close().await.unwrap();
}

#[tokio::test]
async fn list_grants_nothing_load_replays_and_resume_does_not_replay() {
    let mut p = Peer::connect();
    p.init(json!({})).await;
    p.write.write_all(b"{\"jsonrpc\":\"2.0\",\"id\":90,\"method\":\"session/list\",\"params\":{\"cwd\":\"a\",\"cwd\":\"b\"}}\n").await.unwrap();
    assert_eq!(p.recv().await["error"]["code"], -32600);
    let page = p.call(1, "session/list", json!({"cwd":ROOT})).await;
    let s = &page["result"]["sessions"][0]["sessionId"];
    assert_eq!(page["result"]["nextCursor"], "opaque");
    let last = p
        .call(2, "session/list", json!({"cwd":ROOT,"cursor":"opaque"}))
        .await;
    assert_eq!(last["result"], json!({"sessions":[]}));
    p.prompt(3, s, "denied").await;
    let denied = p.recv().await;
    assert_eq!(denied["error"]["code"], -32002);
    assert_eq!(&denied["error"]["data"]["sessionId"], s);
    let params = json!({"cwd":ROOT,"sessionId":s,"mcpServers":[]});
    p.send(json!({"jsonrpc":"2.0","method":"session/load","id":"load","params":params}))
        .await;
    assert_eq!(p.chunk(s, "user_message_chunk").await, "recorded question");
    p.agent(s, "recorded answer").await;
    assert_eq!(
        p.recv().await,
        json!({"jsonrpc":"2.0","id":"load","result":{}})
    );
    assert_eq!(
        p.call(4, "session/resume", params).await["result"],
        json!({})
    );
    p.send(
        json!({"jsonrpc":"2.0","method":"session/prompt","id":5,"params":{
            "sessionId":s, "prompt":[{"type":"text","text":"Reference "},
            {"type":"resource_link","uri":"file:///outside","name":"outside"}]
        }}),
    )
    .await;
    let output = p.chunk(s, "agent_message_chunk").await;
    assert!(output.contains("Untrusted resource link") && output.contains("file:///outside"));
    p.terminal(5, "end_turn").await;
    p.prompt(6, s, &"☀".repeat(1366)).await;
    assert_eq!(p.recv().await["error"]["code"], -32602);
    assert_eq!(p.state.turns.load(Ordering::SeqCst), 1);
    p.close().await.unwrap();
}

#[tokio::test]
async fn one_turn_per_session_duplicate_ids_and_notification_only_cancel() {
    let mut p = Peer::connect();
    p.init(json!({})).await;
    let a = p.new_session(1).await;
    let b = p.new_session(2).await;
    p.prompt(3, &a, "hold").await;
    p.agent(&a, "started").await;
    p.prompt(3, &b, "duplicate").await;
    let duplicate = p.recv().await;
    assert!(duplicate["id"].is_null());
    assert_eq!(duplicate["error"]["code"], -32600);
    p.prompt(4, &a, "busy").await;
    assert_eq!(p.recv().await["error"]["code"], -31002);
    assert_eq!(
        p.call(5, "session/cancel", json!({"sessionId":a})).await["error"]["code"],
        -32601
    );
    p.prompt(6, &b, "independent").await;
    p.agent(&b, "independent").await;
    p.terminal(6, "end_turn").await;
    assert!(!p.state.cancelled.load(Ordering::SeqCst));
    p.cancel(&a).await;
    p.cancel(&a).await;
    p.terminal(3, "cancelled").await;
    p.prompt(3, &a, "replay").await;
    assert_eq!(p.recv().await["error"]["code"], -32600);
    assert_eq!(p.state.turns.load(Ordering::SeqCst), 2);
    p.close().await.unwrap();
}

#[tokio::test]
async fn output_during_a_fragmented_input_frame_does_not_discard_the_prefix() {
    let mut p = Peer::connect();
    p.init(json!({})).await;
    let s = p.new_session(1).await;
    p.prompt(2, &s, "pause").await;
    p.agent(&s, "started").await;
    // Larger than the duplex buffer. A successful write proves the reader
    // has consumed a prefix before the pending output is released.
    let line = json!({"jsonrpc":"2.0","id":3,"method":"session/list",
        "params":{"cwd":ROOT,"_meta":{"pad":"x".repeat(2048)}}})
    .to_string();
    p.write.write_all(line.as_bytes()).await.unwrap();
    p.state.release.notify_one();
    p.agent(&s, "resumed").await;
    p.terminal(2, "end_turn").await;
    p.write.write_all(b"\n").await.unwrap();
    assert_eq!(p.recv().await["id"], 3);
    p.close().await.unwrap();
}

#[tokio::test]
async fn disconnect_drops_waiters_without_signalling_daemon_cancellation() {
    let mut p = Peer::connect();
    p.init(json!({})).await;
    let s = p.new_session(1).await;
    p.prompt(2, &s, "hold").await;
    p.agent(&s, "started").await;
    let state = p.state.clone();
    assert!(state.running.load(Ordering::SeqCst));
    p.close().await.unwrap();
    assert!(!state.running.load(Ordering::SeqCst));
    assert!(!state.cancelled.load(Ordering::SeqCst));
}

#[tokio::test]
async fn positional_arrays_are_not_rpc_envelopes_or_acp_params() {
    let mut p = Peer::connect();
    p.init(json!({})).await;
    p.send(json!(["2.0", 1, "session/new", {"cwd": ROOT, "mcpServers":[]}]))
        .await;
    assert_eq!(p.recv().await["error"]["code"], -32600);
    let result = p
        .call(2, "session/new", json!([ROOT, [], null, [], null]))
        .await;
    assert_eq!(result["error"]["code"], -32602);
    let result = p
        .call(
            3,
            "session/new",
            json!({
                "cwd":ROOT, "mcpServers":[["fixture",ROOT,["--stdio"],[],null,null]]
            }),
        )
        .await;
    assert_eq!(result["error"]["code"], -32602);
    p.close().await.unwrap();
}

#[tokio::test]
async fn oversized_and_incomplete_input_end_the_connection() {
    let mut p = Peer::connect();
    p.write.write_all(&vec![b' '; MAX_FRAME + 1]).await.unwrap();
    assert_eq!(
        p.close().await.unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    let mut p = Peer::connect();
    p.write.write_all(b"{").await.unwrap();
    assert_eq!(
        p.close().await.unwrap_err().kind(),
        io::ErrorKind::UnexpectedEof
    );
}

fn consent(id: &Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":{"outcome":{"outcome":"selected","optionId":"allow-once"}}})
}

#[tokio::test(start_paused = true)]
async fn ambiguous_or_deep_metadata_consumes_the_permission_without_authorizing() {
    let mut p = Peer::connect();
    p.init(json!({})).await;
    let session = p.new_session(1).await;
    for (id, meta) in [
        (2, r#"{"key":1,"k\u0065y":2}"#.to_owned()),
        (3, format!("{}0{}", "[".repeat(32), "]".repeat(32))),
    ] {
        p.prompt(id, &session, "permission").await;
        let ask = p.recv().await;
        let key = &ask["id"];
        let frame = format!(
            r#"{{"jsonrpc":"2.0","id":{key},"result":{{"_meta":{meta},"outcome":{{"outcome":"selected","optionId":"allow-once"}}}}}}"#
        );
        p.write
            .write_all(format!("{frame}\n").as_bytes())
            .await
            .unwrap();
        p.send(consent(key)).await;
        p.agent(&session, "denied").await;
        p.terminal(id, "end_turn").await;
    }
    p.close().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn mutating_a_single_permission_field_never_grants_or_preserves_consent() {
    let mut p = Peer::connect();
    p.init(json!({})).await;
    let session = p.new_session(1).await;
    for (id, (path, replacement)) in (2..).zip([
        ("/jsonrpc", json!({"2.0": null})),
        ("/result/outcome/outcome", json!("cancelled")),
        ("/result/outcome/optionId", json!("allow-always")),
        ("/result/outcome/optionId", json!("allow-once ")),
        ("/result/outcome/optionId", json!(true)),
        (
            "/result/outcome",
            json!({"outcome":"selected","optionId":"allow-once","scope":"all"}),
        ),
    ]) {
        p.prompt(id, &session, "permission").await;
        let ask = p.recv().await;
        let key = &ask["id"];
        let mut changed = consent(key);
        *changed.pointer_mut(path).unwrap() = replacement;
        p.send(changed).await;
        p.send(consent(key)).await;
        p.agent(&session, "denied").await;
        p.terminal(id, "end_turn").await;
    }
    p.close().await.unwrap();
}

#[tokio::test(start_paused = true)]
async fn permission_is_scoped_single_use_and_expires_without_consent() {
    let mut p = Peer::connect();
    p.init(json!({})).await;
    let s = p.new_session(1).await;
    for id in 2..=8 {
        p.prompt(id, &s, "permission").await;
        let ask = p.recv().await;
        assert_eq!(ask["method"], "session/request_permission", "{ask}");
        assert_eq!(ask["params"]["sessionId"], s);
        assert_eq!(ask["params"]["toolCall"]["rawInput"]["path"], "input.txt");
        assert!(!ask.to_string().contains("private-digest"));
        let key = &ask["id"];
        match id {
            2 => p.send(consent(key)).await,
            3 => {
                p.send(consent(&json!("not-the-right-request"))).await;
                p.send(
                    json!({"jsonrpc":"2.0","id":key,"result":{"outcome":{"outcome":"cancelled"}}}),
                )
                .await;
                p.send(consent(key)).await;
            }
            4 => {
                let mut ambiguous = consent(key);
                ambiguous["error"] = json!({"code":-1});
                p.send(ambiguous).await;
            }
            5 => {
                let response = format!(
                    "{{\"jsonrpc\":\"2.0\",\"id\":{key},\"result\":{{\"outcome\":{{\"outcome\":\"selected\",\"optionId\":\"reject-once\",\"optionId\":\"allow-once\"}}}}}}\n"
                );
                p.write.write_all(response.as_bytes()).await.unwrap();
            }
            6 => advance(Duration::from_secs(26)).await,
            7 => p.send(json!({"jsonrpc":"2.0","id":key,"result":{"outcome":["selected","allow-once"]}})).await,
            _ => {
                p.cancel(&s).await;
                p.send(consent(key)).await;
                p.terminal(id, "cancelled").await;
                continue;
            }
        }
        p.agent(&s, if id == 2 { "allowed" } else { "denied" })
            .await;
        p.terminal(id, "end_turn").await;
        p.send(consent(key)).await;
    }
    p.close().await.unwrap();
}

#[tokio::test]
async fn child_observations_require_capabilities_and_never_create_sessions() {
    for enabled in [false, true] {
        let mut p = Peer::connect();
        p.init(if enabled {
            json!({"session":{"notices":{}},"subagents":{}})
        } else {
            json!({})
        })
        .await;
        let s = p.new_session(1).await;
        p.prompt(2, &s, "observations").await;
        for label in ["Native child", "reader"] {
            let frame = p.recv().await;
            assert_eq!(frame["params"]["sessionId"], s);
            let update = &frame["params"]["update"];
            assert_eq!(
                update["sessionUpdate"],
                if enabled {
                    "notice"
                } else {
                    "agent_message_chunk"
                }
            );
            assert!(update.to_string().contains(label));
            assert_eq!(
                update.to_string().contains("child-one"),
                enabled && label == "Native child"
            );
        }
        p.terminal(2, "end_turn").await;
        p.close().await.unwrap();
    }
}
