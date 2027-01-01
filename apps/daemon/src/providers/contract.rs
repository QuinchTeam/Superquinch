//! Exercise the daemon's actual factory with a scripted peer for each native protocol.
//! No binary, account, settings file, clock or network dependency is involved.
use serde_json::{Value, json};
use superquinch_harness::{
    Action, Adapter, Basis, Capabilities, Error, Input, MAX_TEXT, Operation, Start, Usage,
};
use superquinch_protocol::{
    Activity, Harness, MAX_FRAME, Outcome, Reply, RequestKey, Response, RpcId, RuntimeSettings,
    SessionRef, TaskRef,
};

use super::{MAX_NATIVE_AGENTS, Progress, adapter, add, child, provider_frame, screened};

const CWD: &str = "/work/Δ project";
const ID: &str = "aaaaaaaa-1122-4799-9111-bbbbbbbbbbbb";
const OBJECTIVE: &str = "--probe explain changes";
const PRIVATE: &str = "private-marker-never-forward";
const MODEL: &str = "reported-model";
const ANSWER: &str = "One Δ";

#[test]
fn only_distinct_new_children_with_a_completed_result_satisfy_the_requirement() {
    let mut evidence = super::SubagentEvidence::default();
    // A completion received before the matching start is not a result for this turn.
    evidence.observe(2, false, true);
    for id in 0..4 {
        evidence.observe(id, true, false);
    }
    evidence.observe(0, true, true);
    evidence.observe(0, false, true);
    evidence.observe(1, false, true);
    evidence.observe(4, false, true);
    let report = evidence.report(Some(4));
    assert_eq!((report.started, report.completed), (4, 2));
    assert!(report.incomplete());
}

#[test]
fn only_safe_reported_values_and_acyclic_links_survive() {
    let mut progress = Progress::default();
    progress.observed.native_id = Some(ID.into());
    let secret = format!("sk-{}", "example".repeat(4));
    let settings = RuntimeSettings {
        model: Some(secret.clone()),
        service_tier: Some("/private/path".into()),
        reasoning_effort: Some("high".into()),
        fast_mode: Some("internal diagnostic".into()),
    };
    let cleaned = RuntimeSettings {
        reasoning_effort: Some("high".into()),
        ..Default::default()
    };
    assert_eq!(screened(settings.clone()), cleaned);
    let started = || Some("started".to_owned());
    child(&mut progress, "a".into(), None, started(), Some(settings));
    child(&mut progress, "b".into(), Some("a".into()), started(), None);
    let before = progress.observed.clone();
    assert!(super::valid_report(&before));
    let mut recovered = before.clone();
    recovered.native_agents[0].parent_id = Some("b".into());
    assert!(!super::valid_report(&recovered));
    recovered = before.clone();
    recovered
        .native_agents
        .push(before.native_agents[0].clone());
    assert!(!super::valid_report(&recovered));
    recovered = before.clone();
    recovered.settings.model = Some("invalid label".into());
    assert!(!super::valid_report(&recovered));
    for (id, parent) in [
        ("a", "b"),
        ("b", ID),
        ("c", "foreign"),
        ("c", "c"),
        (ID, "a"),
        (&secret, ID),
    ] {
        child(
            &mut progress,
            id.into(),
            Some(parent.into()),
            Some("running".into()),
            None,
        );
    }
    assert_eq!(progress.observed, before);
    child(
        &mut progress,
        "a".into(),
        Some(ID.into()),
        Some("completed".into()),
        None,
    );
    let agent = &progress.observed.native_agents[0];
    assert_eq!(agent.parent_id.as_deref(), Some(ID));
    assert_eq!(agent.status, "completed");
    assert_eq!(agent.settings, cleaned);
    child(
        &mut progress,
        "a".into(),
        None,
        None,
        Some(RuntimeSettings::default()),
    );
    assert_eq!(progress.observed.native_agents.len(), 2);
    assert_eq!(progress.observed.activity.len(), 3);
    assert!(progress.observed.native_agents[0].settings.is_empty());
    assert_eq!(progress.observed.native_agents[0].status, "completed");
}

#[test]
fn full_agent_details_activity_and_escaped_preview_fit_one_inspection_frame() {
    let mut progress = Progress::default();
    progress.observed.native_id = Some("n".repeat(128));
    let label = || Some("m".repeat(96));
    let settings = RuntimeSettings {
        model: label(),
        reasoning_effort: label(),
        service_tier: label(),
        fast_mode: label(),
    };
    progress.observed.settings = settings.clone();
    progress.observed.capabilities = Some(Capabilities::default());
    progress.observed.usage = Some(Usage {
        basis: Basis::Cumulative,
        input: Some(u64::MAX),
        output: Some(u64::MAX),
    });
    progress.observed.context = Some(superquinch_protocol::ContextUsage {
        used: u64::MAX,
        size: u64::MAX,
    });
    for i in 0..=MAX_NATIVE_AGENTS {
        child(
            &mut progress,
            format!("{i:0128}"),
            Some("n".repeat(128)),
            Some("s".repeat(32)),
            Some(settings.clone()),
        );
    }
    for _ in 0..32 {
        add(
            &mut progress,
            Activity::Tool {
                name: "t".repeat(96),
                status: "s".repeat(96),
            },
        );
    }
    assert_eq!(progress.observed.native_agents.len(), MAX_NATIVE_AGENTS);
    assert_eq!(progress.observed.activity.len(), 32);
    assert!(progress.observed.omitted > 0);
    let inspection = Reply::Inspection {
        session: SessionRef::generate(),
        task: Some(TaskRef::generate()),
        running: true,
        listening: true,
        listener: Some(RequestKey::generate()),
        pending_approval: true,
        preview: Some("\0".repeat(4096)),
        observed: Box::new(progress.observed),
    };
    let response = Response::new(RpcId::String("\0".repeat(128)), Outcome::Result(inspection));
    let bytes = serde_json::to_vec(&response).unwrap();
    assert!(
        bytes.len() < MAX_FRAME,
        "inspection requires {} bytes",
        bytes.len()
    );
    assert_eq!(
        serde_json::from_slice::<Response>(&bytes).unwrap(),
        response
    );
}

#[test]
fn provider_frames_fail_closed_before_protocol_dispatch() {
    // Wire duplicates would be lost if these seeds passed through json! first.
    for bytes in [
        r#"{"id":1,"result":{},"id":2}"#,
        r#"{"type":"result","is_error":true,"is_error":false}"#,
        r#"{"params":{"toolCall":{"rawInput":{"command":"first","comm\u0061nd":"last"}}}}"#,
        r#"{"id":3}{"id":4}"#,
        r#"{"status":1e9999}"#,
        r#"{"type":"unterminated"#,
        "null",
        "[]",
    ] {
        assert_eq!(
            provider_frame(bytes.as_bytes()),
            Err(super::uncertain()),
            "{bytes}"
        );
    }
    for kind in Harness::ALL {
        for frame in open(kind, false, CWD) {
            let bytes = serde_json::to_vec(&frame).unwrap();
            assert_eq!(provider_frame(&bytes), Ok(frame));
            for prefix in 0..bytes.len() {
                assert!(
                    provider_frame(&bytes[..prefix]).is_err(),
                    "{kind:?} at {prefix}"
                );
            }
        }
    }
}

fn acp(id: u64, result: Value) -> Value {
    json!({"jsonrpc":"2.0","id":id,"result":result})
}

fn update(update: Value) -> Value {
    json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":ID,"update":update}})
}

fn codex(method: &str, mut params: Value) -> Value {
    params["threadId"] = json!(ID);
    params["turnId"] = json!("t");
    json!({"method":method,"params":params})
}

fn codex_item(method: &str, item: Value) -> Value {
    codex(method, json!({"item":item}))
}

fn init(kind: Harness) -> Value {
    match kind {
        Harness::Codex => json!({"id":1,"result":{"userAgent":"superquinch/0.169.0"}}),
        Harness::Claude => json!({"type":"system","subtype":"init","session_id":ID,"cwd":CWD,
            "permissionMode":"manual","tools":[],"plugins":[],"mcp_servers":[],
            "apiKeySource":"ANTHROPIC_API_KEY","model":MODEL}),
        Harness::Antigravity => acp(
            1,
            json!({"protocolVersion":1,
            "agentCapabilities":{"sessionCapabilities":{"list":{},"resume":{},"close":{}}}}),
        ),
    }
}

fn start(kind: Harness, operation: Operation) -> Box<dyn Adapter> {
    adapter(
        kind,
        Start {
            cwd: CWD.into(),
            operation,
        },
    )
}

fn open(kind: Harness, resume: bool, cwd: &str) -> Vec<Value> {
    let mut init = init(kind);
    match kind {
        Harness::Codex => {
            let thread = json!({"id":ID,"cwd":cwd,"ephemeral":false,"status":{"type":"idle"}});
            let mut frames = vec![init];
            if resume {
                frames.push(json!({"id":2,"result":{"thread":thread}}));
            }
            frames.push(json!({"id":if resume {3} else {2},"result":{
                "thread":thread,"cwd":cwd,"approvalPolicy":"on-request","approvalsReviewer":"user",
                "sandbox":{"type":"readOnly","networkAccess":false},"model":MODEL
            }}));
            frames.push(json!({"id":4,"result":{"turn":{"id":"t","status":"inProgress"}}}));
            frames
        }
        Harness::Claude => {
            init["cwd"] = json!(cwd);
            vec![init]
        }
        Harness::Antigravity => vec![
            init,
            acp(
                2,
                json!({
                    "sessionId":ID,"cwd":cwd,"modes":{"currentModeId":"default"},
                    "configOptions":[{"type":"select","id":"model","currentValue":MODEL,"name":PRIVATE}]
                }),
            ),
        ],
    }
}

struct Peer {
    kind: Harness,
    adapter: Box<dyn Adapter>,
    capabilities: Capabilities,
}

impl Peer {
    fn connect(kind: Harness, resume: bool, cwd: &str) -> Result<Self, Error> {
        let mut adapter = start(
            kind,
            Operation::Prompt {
                text: OBJECTIVE.into(),
                resume: resume.then(|| ID.into()),
            },
        );
        let args = adapter.args()?;
        assert!(
            !args
                .iter()
                .any(|arg| arg.contains("explain changes") || arg.contains(CWD))
        );
        let mut setup = adapter.step(Input::Launch)?;
        for frame in open(kind, resume, cwd) {
            setup.extend(adapter.step(Input::Frame(frame))?);
        }

        let mut negotiated = None;
        let mut bound = None;
        let mut settings = None;
        let mut prompts = 0;
        for action in setup {
            match action {
                Action::Negotiated(caps) => assert!(negotiated.replace(caps).is_none()),
                Action::Bound(id) => {
                    assert!(negotiated.is_some());
                    assert!(bound.replace(id).is_none());
                }
                Action::Settings(snapshot) => {
                    assert_eq!(bound.as_deref(), Some(ID));
                    assert!(settings.replace(snapshot).is_none());
                }
                Action::Prompt(text) => {
                    assert_eq!(text, OBJECTIVE);
                    prompts += 1;
                }
                Action::Write(frame) => {
                    assert!(!frame.to_string().contains(MODEL));
                    if frame.to_string().contains(OBJECTIVE) {
                        assert_eq!(bound.as_deref(), Some(ID));
                        prompts += 1;
                    }
                }
                _ => panic!("{kind:?} emitted an observation before setup"),
            }
        }
        assert_eq!(bound.as_deref(), Some(ID));
        assert_eq!(
            settings,
            Some(RuntimeSettings {
                model: Some(MODEL.into()),
                ..Default::default()
            })
        );
        assert_eq!(prompts, 1);
        Ok(Self {
            kind,
            adapter,
            capabilities: negotiated.ok_or(Error::Protocol)?,
        })
    }

    fn frame(&mut self, frame: Value) -> Result<Vec<Action>, Error> {
        let actions = self.adapter.step(Input::Frame(frame));
        assert!(!format!("{actions:?}").contains(PRIVATE));
        actions
    }

    fn stream(&mut self, text: &str) -> Result<Vec<Action>, Error> {
        let delta = match self.kind {
            Harness::Codex => {
                self.frame(codex_item(
                    "item/started",
                    json!({"id":"msg","type":"agentMessage","text":""}),
                ))?;
                codex(
                    "item/agentMessage/delta",
                    json!({"itemId":"msg","delta":text}),
                )
            }
            Harness::Claude => json!({"type":"stream_event","session_id":ID,
                "event":{"type":"content_block_delta","delta":{"type":"text_delta","text":text}}}),
            Harness::Antigravity => update(json!({"sessionUpdate":"agent_message_chunk",
                "content":{"type":"text","text":text}})),
        };
        self.frame(delta)
    }

    fn finish(&mut self) -> Result<Vec<Action>, Error> {
        match self.kind {
            Harness::Codex => {
                let item =
                    json!({"id":"msg","type":"agentMessage","phase":"final_answer","text":ANSWER});
                assert!(self.frame(codex_item("item/completed", item))?.is_empty());
                self.frame(codex(
                    "turn/completed",
                    json!({"turn":{"id":"t","status":"completed"}}),
                ))
            }
            Harness::Claude => {
                let result = json!({"type":"result","subtype":"success","session_id":ID,
                    "num_turns":1,"is_error":false,"permission_denials":[],"result":ANSWER,
                    "stop_reason":"end_turn","usage":{"output_tokens":7}});
                assert_eq!(
                    self.frame(result)?,
                    [Action::Usage(Usage {
                        input: None,
                        output: Some(7),
                        basis: Basis::Turn,
                    })]
                );
                self.adapter.step(Input::Eof)
            }
            Harness::Antigravity => self.acp_close("end_turn"),
        }
    }

    fn acp_close(&mut self, reason: &str) -> Result<Vec<Action>, Error> {
        let close = self.frame(acp(3, json!({"stopReason":reason})))?;
        assert!(
            matches!(&close[..],[Action::Write(req)] if req["method"]=="session/close"
            && req["params"]["sessionId"]==ID)
        );
        self.frame(acp(4, json!({})))
    }
}

#[test]
fn every_registered_adapter_binds_streams_resumes_and_completes_exactly_once() -> Result<(), Error>
{
    // Exhaustive fixture matches catch new enum variants. This check also catches a
    // variant being silently omitted from ALL, which would otherwise skip its tests.
    use std::collections::BTreeSet;
    let registered = BTreeSet::from(Harness::ALL);
    assert_eq!(registered.len(), Harness::ALL.len());
    assert_eq!(
        registered,
        BTreeSet::from([Harness::Codex, Harness::Claude, Harness::Antigravity])
    );
    for kind in Harness::ALL {
        for resume in [false, true] {
            let mut peer = Peer::connect(kind, resume, CWD)?;
            assert!(peer.capabilities.resume);
            assert_eq!(peer.stream(ANSWER)?, [Action::Delta(ANSWER.into())]);
            assert_eq!(peer.finish()?, [Action::Complete(ANSWER.into())]);
            assert!(peer.adapter.step(Input::Eof).is_err());
            assert!(peer.adapter.step(Input::Launch).is_err());
        }
        assert!(matches!(
            Peer::connect(kind, false, "/different"),
            Err(Error::Denied)
        ));
    }
    Ok(())
}

#[test]
fn authentication_failure_ends_the_attempt_without_relaying_raw_details() -> Result<(), Error> {
    for kind in Harness::ALL {
        let mut peer = Peer::connect(kind, false, CWD)?;
        let rejected = match kind {
            Harness::Codex => codex(
                "turn/completed",
                json!({"turn":{"id":"t","status":"failed",
                "error":{"codexErrorInfo":"unauthorized","message":PRIVATE}}}),
            ),
            Harness::Claude => json!({"type":"result","subtype":"error_during_execution",
                "api_error_status":401,"is_error":true,"session_id":ID,"errors":[PRIVATE]}),
            Harness::Antigravity => json!({"jsonrpc":"2.0","id":3,
                "error":{"code":-32000,"message":PRIVATE}}),
        };
        assert_eq!(peer.frame(rejected), Err(Error::Authentication));
        assert!(peer.adapter.step(Input::Launch).is_err());
        assert!(peer.adapter.step(Input::Eof).is_err());
    }
    Ok(())
}

#[test]
fn partial_overlong_or_malformed_streams_never_finish_as_success() -> Result<(), Error> {
    for kind in Harness::ALL {
        for bad in [Input::Eof, Input::Frame(Value::Null)] {
            let mut peer = Peer::connect(kind, false, CWD)?;
            assert_eq!(peer.stream("partial")?, [Action::Delta("partial".into())]);
            assert_eq!(peer.adapter.step(bad), Err(Error::Protocol));
            assert!(peer.adapter.step(Input::Eof).is_err());
        }
        let mut peer = Peer::connect(kind, false, CWD)?;
        assert_eq!(
            peer.stream(&"Δ".repeat(MAX_TEXT / 2 + 1)),
            Err(Error::Limit)
        );
    }
    Ok(())
}

#[test]
fn native_history_is_bounded_to_the_workspace_or_explicitly_unsupported() -> Result<(), Error> {
    for kind in Harness::ALL {
        let caps = Peer::connect(kind, false, CWD)?.capabilities;
        let mut listing = start(kind, Operation::List);
        if !caps.list {
            assert_eq!(listing.args(), Err(Error::Unsupported));
            continue;
        }
        listing.step(Input::Launch)?;
        listing.step(Input::Frame(init(kind)))?;
        let result = match kind {
            Harness::Codex => json!({"id":2,"result":{"data":[
                {"id":"foreign","cwd":"/other"},{"id":ID,"cwd":CWD,"preview":PRIVATE}
            ]}}),
            Harness::Antigravity => acp(
                2,
                json!({"sessions":[
                    {"sessionId":"foreign","cwd":"/other"},{"sessionId":ID,"cwd":CWD,"title":PRIVATE}
                ]}),
            ),
            Harness::Claude => panic!("provide a structured Claude discovery fixture"),
        };
        assert_eq!(
            listing.step(Input::Frame(result))?,
            [Action::Listed(vec![ID.into()])]
        );
    }
    Ok(())
}

#[test]
fn steering_and_cancellation_wait_for_provider_evidence() -> Result<(), Error> {
    for kind in Harness::ALL {
        let mut peer = Peer::connect(kind, false, CWD)?;
        let steer = peer.adapter.step(Input::Steer("redirect".into()));
        if peer.capabilities.steer {
            let writes = steer?;
            let [Action::Write(request)] = &writes[..] else {
                panic!("expected steer request")
            };
            let id = request["id"].as_u64().ok_or(Error::Protocol)?;
            let ack = match kind {
                Harness::Codex => json!({"id":id,"result":{"turnId":"t"}}),
                Harness::Antigravity => acp(id, json!({"stopReason":"end_turn"})),
                Harness::Claude => panic!("provide a Claude steering fixture"),
            };
            assert_eq!(peer.frame(ack)?, [Action::Steered]);
        } else {
            assert_eq!(steer, Err(Error::Unsupported));
        }

        let cancel = peer.adapter.step(Input::Cancel);
        if !peer.capabilities.interrupt {
            assert_eq!(cancel, Err(Error::Unsupported));
            assert_eq!(peer.stream(ANSWER)?, [Action::Delta(ANSWER.into())]);
            assert_eq!(peer.finish()?, [Action::Complete(ANSWER.into())]);
            continue;
        }
        let writes = cancel?;
        let [Action::Write(request)] = &writes[..] else {
            panic!("expected cancellation request")
        };
        let result = match kind {
            Harness::Codex => {
                assert_eq!(request["method"], "turn/interrupt");
                assert!(
                    peer.frame(json!({"id":request["id"],"result":{}}))?
                        .is_empty()
                );
                peer.frame(codex(
                    "turn/completed",
                    json!({"turn":{"id":"t","status":"interrupted"}}),
                ))
            }
            Harness::Antigravity => {
                assert_eq!(request["method"], "session/cancel");
                peer.acp_close("cancelled")
            }
            Harness::Claude => panic!("provide a Claude interruption fixture"),
        };
        assert_eq!(result?, [Action::Interrupted]);
        assert!(peer.adapter.step(Input::Eof).is_err());
    }
    Ok(())
}

#[test]
fn approval_is_scoped_single_use_and_never_implicit() -> Result<(), Error> {
    for kind in Harness::ALL {
        let mut peer = Peer::connect(kind, false, CWD)?;
        assert_eq!(
            peer.adapter.step(Input::Permit(true)),
            Err(Error::Unsupported)
        );
        let request = match kind {
            Harness::Codex => {
                peer.frame(codex_item(
                    "item/started",
                    json!({"id":"item","type":"commandExecution",
                    "command":"cargo check","cwd":CWD,"status":"inProgress"}),
                ))?;
                json!({"method":"item/commandExecution/requestApproval","id":42,"params":{
                    "threadId":ID,"turnId":"t","itemId":"item","command":"cargo check","cwd":CWD
                }})
            }
            Harness::Claude => {
                json!({"type":"control_request","request":{"subtype":"can_use_tool"}})
            }
            Harness::Antigravity => {
                json!({"jsonrpc":"2.0","id":42,"method":"session/request_permission",
                "params":{"sessionId":ID,"toolCall":{"toolCallId":"i","name":"run",
                "rawInput":{"command":"cargo check"}},"options":[
                    {"optionId":"yes","kind":"allow_once","name":"Allow once"},
                    {"optionId":"no","kind":"reject_once","name":"Deny once"}
                ]}})
            }
        };
        let actions = peer.frame(request);
        if !peer.capabilities.approvals {
            assert_eq!(actions, Err(Error::Denied));
            assert!(peer.adapter.step(Input::Eof).is_err());
            continue;
        }
        assert!(matches!(&actions?[..],[Action::Approval{arguments,..}]
            if arguments.to_string().contains("cargo check")));
        let denied = peer.adapter.step(Input::Permit(false))?;
        assert!(
            matches!(&denied[..],[Action::Write(reply)] if reply["id"]==42 &&
            (reply["result"]["decision"]=="decline" || reply["result"]["outcome"]["optionId"]=="no"))
        );
        assert_eq!(
            peer.adapter.step(Input::Permit(true)),
            Err(Error::Unsupported)
        );
    }
    Ok(())
}

#[test]
fn usage_has_units_and_child_activity_never_supplies_the_parent_answer() -> Result<(), Error> {
    for kind in Harness::ALL {
        let mut peer = Peer::connect(kind, false, CWD)?;
        assert!(peer.capabilities.usage && peer.capabilities.children);
        let child = match kind {
            Harness::Codex => {
                let usage = codex(
                    "thread/tokenUsage/updated",
                    json!({"tokenUsage":{"total":{"inputTokens":3}}}),
                );
                assert_eq!(
                    peer.frame(usage)?,
                    [Action::Usage(Usage {
                        input: Some(3),
                        output: None,
                        basis: Basis::Cumulative,
                    })]
                );
                let item = json!({"type":"collabAgentToolCall","id":"i","senderThreadId":ID,
                    "receiverThreadIds":["child"],"agentsStates":{"child":{"status":"running","message":PRIVATE}}});
                peer.frame(codex_item("item/started", item.clone()))?;
                codex_item("item/completed", item)
            }
            Harness::Claude => {
                json!({"type":"stream_event","session_id":ID,"parent_tool_use_id":"child",
                "event":{"type":"content_block_delta","delta":{"type":"text_delta","text":PRIVATE}}})
            }
            Harness::Antigravity => {
                let usage = update(json!({"sessionUpdate":"usage_update","used":20,"size":100}));
                assert_eq!(
                    peer.frame(usage)?,
                    [Action::ContextUsage {
                        used: 20,
                        size: 100
                    }]
                );
                update(
                    json!({"sessionUpdate":"subagent_update","sessionId":"child","state":{"state":"running"}}),
                )
            }
        };
        let observed = peer.frame(child)?;
        assert!(
            observed
                .iter()
                .any(|a| matches!(a,Action::Child{id,..} if id=="child"))
        );
        if kind == Harness::Antigravity {
            let mut frame = update(json!({"sessionUpdate":"agent_message_chunk",
                "content":{"type":"text","text":PRIVATE}}));
            frame["params"]["sessionId"] = json!("child");
            assert!(peer.frame(frame)?.is_empty());
        }
        assert_eq!(peer.stream(ANSWER)?, [Action::Delta(ANSWER.into())]);
        assert_eq!(peer.finish()?, [Action::Complete(ANSWER.into())]);
    }
    Ok(())
}
