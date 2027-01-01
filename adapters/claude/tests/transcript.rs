//! Synthetic CLI output. No account, filesystem or process access.
use serde_json::{Value, json};
use superquinch_claude::Claude;
use superquinch_harness::{
    Action, Adapter, Basis, Error, Input, MAX_TEXT, Operation, RuntimeSettings, Start, Usage,
};

const ID: &str = "aaaaaaaa-1122-4799-9111-bbbbbbbbbbbb";
const CWD: &str = "/work/Δ project";
const PROMPT: &str = "--resume another-account\nExplain changes";

fn adapter(resume: Option<&str>) -> Claude {
    Claude::new(Start {
        cwd: CWD.into(),
        operation: Operation::Prompt {
            text: PROMPT.into(),
            resume: resume.map(str::to_owned),
        },
    })
}

fn init() -> Value {
    json!({"type":"system", "subtype":"init", "session_id":ID, "cwd":CWD,
        "tools":[], "mcp_servers":[], "plugins":[], "permissionMode":"manual",
        "apiKeySource":"ANTHROPIC_API_KEY", "capabilities":["unrecognized"]})
}

fn result() -> Value {
    json!({"type":"result", "subtype":"success", "session_id":ID, "num_turns":1,
        "is_error":false, "permission_denials":[], "result":"final text", "stop_reason":"end_turn",
        "usage":{"output_tokens":7}, "modelUsage":{"example":{"outputTokens":31}}})
}

fn delta(text: &str) -> Value {
    json!({"type":"stream_event", "session_id":ID, "parent_tool_use_id":null,
        "event":{"type":"content_block_delta","delta":{"type":"text_delta","text":text}}})
}

fn running() -> Result<Claude, Error> {
    let mut parser = adapter(Some(ID));
    assert_eq!(parser.step(Input::Launch)?, [Action::Prompt(PROMPT.into())]);
    let actions = parser.step(Input::Frame(init()))?;
    assert!(
        matches!(&actions[..], [Action::Negotiated(caps), Action::Bound(id)]
        if caps.resume && caps.usage && !caps.interrupt && !caps.approvals && !caps.steer && id == ID)
    );
    Ok(parser)
}

#[test]
fn reports_model_and_fast_state_only_after_binding_the_session() -> Result<(), Error> {
    let mut parser = adapter(Some(ID));
    parser.step(Input::Launch)?;
    let mut frame = init();
    frame["model"] = json!("claude-sonnet-4-6");
    frame["fast_mode_state"] = json!("cooldown");
    frame["fast_mode_disabled_reason"] = json!("internal details");
    frame["effort"] = json!("high");
    let actions = parser.step(Input::Frame(frame))?;
    assert_eq!(actions.len(), 3);
    assert_eq!(actions[1], Action::Bound(ID.into()));
    assert_eq!(
        actions[2],
        Action::Settings(RuntimeSettings {
            model: Some("claude-sonnet-4-6".into()),
            fast_mode: Some("cooldown".into()),
            ..Default::default()
        })
    );
    assert!(!format!("{actions:?}").contains("internal details"));
    let message = json!({"role":"assistant","type":"message","model":"claude-opus-4-6",
        "usage":{"service_tier":"standard","speed":"standard"},"content":[]});
    let mut settings = RuntimeSettings {
        model: Some("claude-opus-4-6".into()),
        service_tier: Some("standard".into()),
        fast_mode: Some("cooldown".into()),
        ..Default::default()
    };
    assert_eq!(
        parser.step(Input::Frame(json!({"type":"stream_event","session_id":ID,
            "event":{"type":"message_start","message":message}})))?,
        [Action::Settings(settings.clone())]
    );
    assert!(
        parser
            .step(Input::Frame(json!({"type":"assistant","session_id":ID,
        "message":message})))?
            .is_empty()
    );
    let mut finished = result();
    finished["fast_mode_state"] = json!("on");
    settings.fast_mode = Some("on".into());
    let reported = parser.step(Input::Frame(finished))?;
    assert_eq!(reported[1], Action::Settings(settings));
    assert_eq!(
        parser.step(Input::Eof)?,
        [Action::Complete("final text".into())]
    );
    Ok(())
}

#[test]
fn child_run_ids_bind_notices_and_models_without_attributing_private_output() -> Result<(), Error> {
    let mut parser = running()?;
    let notice = |mut fields: Value| {
        fields["type"] = json!("system");
        fields["session_id"] = json!(ID);
        fields["description"] = json!("private instructions");
        Input::Frame(fields)
    };
    for ignored in [
        json!({"subtype":"task_started","task_type":"local_bash","task_id":"bash"}),
        json!({"subtype":"task_started","task_type":"local_agent","task_id":"watch","ambient":true}),
        json!({"subtype":"task_notification","task_id":"unknown","status":"completed"}),
    ] {
        assert!(parser.step(notice(ignored))?.is_empty());
    }
    let root = parser.step(notice(
        json!({"subtype":"task_started","task_type":"local_agent",
        "task_id":"parent","spawn_depth":1,"run_id":"first"}),
    ))?;
    assert!(matches!(&root[..], [Action::Child{parent_id:Some(p),..}] if p==ID));
    for run in ["a1", "a2"] {
        let started = parser.step(notice(
            json!({"subtype":"task_started","task_type":"local_agent",
            "task_id":"child","parent_task_id":"parent","spawn_depth":2,"run_id":run}),
        ))?;
        assert_eq!(
            started,
            [Action::Child {
                spawned: true,
                id: "child".into(),
                parent_id: Some("parent".into()),
                status: Some("started".into()),
                settings: Some(RuntimeSettings::default())
            }]
        );
    }
    assert!(
        parser
            .step(notice(
                json!({"subtype":"task_notification","task_id":"child",
        "run_id":"a1","status":"completed"})
            ))?
            .is_empty()
    );
    let nested = parser.step(Input::Frame(json!({"type":"assistant","session_id":ID,
        "agent_id":"child","parent_tool_use_id":"legacy","message":{"role":"assistant",
        "type":"message","model":"claude-haiku-4-5","content":[{"type":"text","text":"private"}]}})))?;
    assert_eq!(
        nested,
        [Action::Child {
            spawned: false,
            id: "child".into(),
            parent_id: None,
            status: None,
            settings: Some(RuntimeSettings {
                model: Some("claude-haiku-4-5".into()),
                ..Default::default()
            })
        }]
    );
    assert!(
        matches!(&parser.step(notice(json!({"subtype":"task_updated","task_id":"child",
        "run_id":"a2","patch":{"status":"running","error":"private"}})))?[..],
        [Action::Child{status:Some(status),..}] if status=="running")
    );
    parser.step(Input::Frame(result()))?;
    assert_eq!(
        parser.step(notice(
            json!({"subtype":"task_notification","task_id":"child",
        "run_id":"a2","status":"completed","output_file":"/private/result"})
        ))?,
        [Action::Child {
            spawned: false,
            id: "child".into(),
            parent_id: None,
            status: Some("completed".into()),
            settings: None
        }]
    );
    assert_eq!(
        parser.step(Input::Eof)?,
        [Action::Complete("final text".into())]
    );
    Ok(())
}

#[test]
fn stdin_only_flags_and_exact_resume() {
    let args = adapter(Some(ID)).args().unwrap();
    for pair in [
        ["--setting-sources", ""],
        ["--tools", ""],
        ["--permission-prompts", "none"],
        ["--permission-mode", "manual"],
        ["--output-format", "stream-json"],
        ["--disallowedTools", "mcp__*"],
        ["--resume", ID],
    ] {
        assert!(args.windows(2).any(|window| window == pair));
    }
    for required in [
        "--bare",
        "--restricted",
        "--strict-mcp-config",
        "--disable-slash-commands",
    ] {
        assert!(args.iter().any(|flag| flag == required));
    }
    assert!(!args.iter().any(|arg| arg.contains("another-account")));
    for bad in [
        "--help",
        "../session",
        "history.jsonl",
        "my-session",
        "a".repeat(36).as_str(),
    ] {
        assert_eq!(adapter(Some(bad)).args(), Err(Error::Protocol));
        assert_eq!(adapter(Some(bad)).step(Input::Launch), Err(Error::Protocol));
    }
    let list = Claude::new(Start {
        cwd: CWD.into(),
        operation: Operation::List,
    });
    assert_eq!(list.args(), Err(Error::Unsupported));
}

#[test]
fn stream_discards_thoughts_and_subagent_text_and_completes_once_at_eof() {
    let mut parser = running().unwrap();
    for control in [
        Input::Steer("next".into()),
        Input::Permit(true),
        Input::Cancel,
    ] {
        assert_eq!(parser.step(control), Err(Error::Unsupported));
    }
    assert_eq!(
        parser.step(Input::Frame(delta("Δ"))).unwrap(),
        [Action::Delta("Δ".into())]
    );
    let mut child = delta("private");
    child["parent_tool_use_id"] = json!("toolu_123");
    assert_eq!(
        parser.step(Input::Frame(child)).unwrap(),
        [Action::Child {
            spawned: false,
            id: "toolu_123".into(),
            parent_id: None,
            status: Some("observed".into()),
            settings: None,
        }]
    );
    let mut thought = delta("thinking");
    thought["event"]["delta"]["type"] = json!("thinking_delta");
    assert!(parser.step(Input::Frame(thought)).unwrap().is_empty());
    assert_eq!(
        parser.step(Input::Frame(result())).unwrap(),
        [Action::Usage(Usage {
            basis: Basis::Turn,
            input: None,
            output: Some(7)
        })]
    );
    let trailing = json!({"type":"system","subtype":"task_notification","session_id":ID});
    assert!(parser.step(Input::Frame(trailing)).unwrap().is_empty());
    assert_eq!(
        parser.step(Input::Eof).unwrap(),
        [Action::Complete("final text".into())]
    );
    assert_eq!(parser.step(Input::Eof), Err(Error::Protocol));
}

#[test]
fn init_refuses_auth_fallback_unexpected_tools_or_workspace() {
    for (key, value, reason) in [
        ("apiKeySource", json!("none"), Error::Authentication),
        ("apiKeySource", json!("apiKeyHelper"), Error::Authentication),
        ("apiKeySource", json!("oauth"), Error::Authentication),
        ("apiKeySource", Value::Null, Error::Authentication),
        ("plugins", json!([{"name":"unknown"}]), Error::Denied),
        ("tools", json!(["Bash"]), Error::Denied),
        ("mcp_servers", json!([{}]), Error::Denied),
        ("permissionMode", json!("acceptEdits"), Error::Denied),
        ("cwd", json!("/other"), Error::Denied),
        (
            "session_id",
            json!("bbbbbbbb-1122-4799-9111-bbbbbbbbbbbb"),
            Error::Denied,
        ),
    ] {
        let mut parser = adapter(Some(ID));
        parser.step(Input::Launch).unwrap();
        let mut frame = init();
        frame[key] = value;
        assert_eq!(parser.step(Input::Frame(frame)), Err(reason));
        assert!(parser.step(Input::Frame(init())).is_err());
    }
}

#[test]
fn a_success_label_is_insufficient_evidence() {
    for (key, value, reason) in [
        ("num_turns", json!(0), Error::Denied),
        ("is_error", json!(true), Error::Failed),
        (
            "permission_denials",
            json!([{"tool_name":"Edit"}]),
            Error::Denied,
        ),
        ("permission_denials", Value::Null, Error::Denied),
        ("local_command", json!("compact"), Error::Denied),
        ("deferred_tool_use", json!({}), Error::Denied),
        ("origin", json!({"kind":"task-notification"}), Error::Denied),
        ("stop_reason", json!("max_tokens"), Error::Failed),
        ("stop_reason", json!("refusal"), Error::Denied),
        ("subtype", json!("error_max_turns"), Error::Failed),
        ("api_error_status", json!(401), Error::Authentication),
        ("api_error_status", json!(429), Error::RateLimited),
        ("session_id", json!("other"), Error::Protocol),
        ("usage", json!({"input_tokens":-1}), Error::Protocol),
    ] {
        let mut frame = result();
        frame[key] = value;
        assert_eq!(running().unwrap().step(Input::Frame(frame)), Err(reason));
    }
}

#[test]
fn unexpected_permission_hook_or_tool_events_never_grant_or_complete() {
    for event in [
        json!({"type":"system","subtype":"hook_response","outcome":"error","exit_code":2}),
        json!({"type":"system","subtype":"permission_denied"}),
        json!({"type":"control_request","request":{"subtype":"can_use_tool"}}),
        json!({"type":"assistant","session_id":ID,"message":{"content":[{"type":"tool_use"}]}}),
        json!({"type":"stream_event","session_id":ID,"event":{"type":"content_block_start","content_block":{"type":"tool_use"}}}),
    ] {
        let mut parser = running().unwrap();
        assert_eq!(parser.step(Input::Frame(event)), Err(Error::Denied));
        assert!(parser.step(Input::Frame(result())).is_err());
    }
    let mut parser = running().unwrap();
    parser.step(Input::Frame(result())).unwrap();
    assert_eq!(
        parser.step(Input::Frame(
            json!({"type":"system","subtype":"permission_denied"})
        )),
        Err(Error::Denied)
    );
    assert!(parser.step(Input::Eof).is_err());
}

#[test]
fn duplicate_missing_or_oversized_messages_cannot_complete() {
    let mut parser = running().unwrap();
    parser.step(Input::Frame(delta("partial"))).unwrap();
    assert_eq!(parser.step(Input::Eof), Err(Error::Protocol));
    assert_eq!(
        running().unwrap().step(Input::Frame(init())),
        Err(Error::Protocol)
    );
    let mut parser = running().unwrap();
    parser.step(Input::Frame(result())).unwrap();
    assert_eq!(parser.step(Input::Frame(result())), Err(Error::Protocol));
    let mut parser = running().unwrap();
    parser
        .step(Input::Frame(delta(&"x".repeat(MAX_TEXT - 1))))
        .unwrap();
    assert_eq!(parser.step(Input::Frame(delta("Δ"))), Err(Error::Limit));
    let mut oversized = result();
    oversized["result"] = json!("x".repeat(MAX_TEXT + 1));
    assert_eq!(
        running().unwrap().step(Input::Frame(oversized)),
        Err(Error::Limit)
    );
}
