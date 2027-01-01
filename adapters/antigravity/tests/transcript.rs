//! Scripted ACP v1 peer. All IDs and tool arguments are synthetic.
#[path = "transcript/catalog.rs"]
mod catalog;
#[path = "transcript/preferences.rs"]
mod preferences;

use serde_json::{Value, json};
use superquinch_antigravity::Antigravity;
use superquinch_harness::{
    Action, Adapter, Error, Input, MAX_TEXT, Operation, RuntimeSettings, Start,
};

const CWD: &str = "/work/Δ project";

fn prompt(resume: Option<&str>) -> Operation {
    Operation::Prompt {
        text: "Review this code".into(),
        resume: resume.map(String::from),
    }
}

fn response(id: u64, result: Value) -> Input {
    Input::Frame(json!({"jsonrpc":"2.0","id":id,"result":result}))
}

fn error(id: u64, code: i64) -> Input {
    Input::Frame(
        json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":"private diagnostic"}}),
    )
}

fn update(session: &str, update: Value) -> Input {
    Input::Frame(json!({"jsonrpc":"2.0","method":"session/update",
        "params":{"sessionId":session,"update":update}}))
}

fn message(text: &str) -> Input {
    update(
        "ag-1",
        json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":text}}),
    )
}

fn permission(id: u64) -> Value {
    json!({"jsonrpc":"2.0","id":id,"method":"session/request_permission",
    "params":{"sessionId":"ag-1",
        "toolCall":{"toolCallId":"tool-1","name":"run","rawInput":{"command":"echo example"}},
        "options":[
            {"optionId":"always","kind":"allow_always","name":"Always allow"},
            {"optionId":"yes","kind":"allow_once","name":"Allow once"},
            {"optionId":"no","kind":"reject_once","name":"Deny once"}
        ]}})
}

fn launch(operation: Operation) -> Result<Antigravity, Error> {
    let mut adapter = Antigravity::new(Start {
        cwd: CWD.into(),
        operation,
    });
    assert_eq!(
        adapter.args()?,
        [
            "acp",
            "--process-per-session",
            "--sandbox",
            "--disable-telemetry"
        ]
    );
    let actions = adapter.step(Input::Launch)?;
    assert!(
        matches!(&actions[..], [Action::Write(request)] if request["method"]=="initialize"
        && request["id"]==1 && request["params"]["protocolVersion"]==1
        && request["params"]["clientCapabilities"]==json!({"subagents":{}}))
    );
    Ok(adapter)
}

fn init(sessions: Value) -> Input {
    response(
        1,
        json!({"protocolVersion":1, "agentInfo":{"name":"Antigravity ACP Server","version":"1.6.4"},
        "agentCapabilities":{"sessionCapabilities":sessions,"_meta":{"antigravity":{"turnUsage":true}}}}),
    )
}

fn running() -> Result<Antigravity, Error> {
    let mut adapter = launch(prompt(None))?;
    let actions = adapter.step(init(json!({"list":{},"resume":{},"close":{}})))?;
    assert!(
        matches!(&actions[..], [Action::Negotiated(caps), Action::Write(new)]
        if caps.list && caps.resume && caps.interrupt && caps.approvals && caps.steer
           && new["method"]=="session/new" && new["params"]==json!({"cwd":CWD,"mcpServers":[]}))
    );
    let actions = adapter.step(response(
        2,
        json!({"sessionId":"ag-1","modes":{"currentModeId":"default"}}),
    ))?;
    assert!(
        matches!(&actions[..], [Action::Bound(id),Action::Write(prompt)] if id=="ag-1"
        && prompt["id"]==3 && prompt["method"]=="session/prompt"
        && prompt["params"]==json!({"sessionId":"ag-1","prompt":[{"type":"text","text":"Review this code"}]}))
    );
    Ok(adapter)
}

#[test]
fn reject_unsupported_revisions_missing_capabilities_and_failed_auth() -> Result<(), Error> {
    assert_eq!(
        launch(prompt(None))?.step(response(1, json!({"protocolVersion":2}))),
        Err(Error::Unsupported)
    );
    for operation in [prompt(Some("saved")), Operation::List] {
        assert_eq!(
            launch(operation)?.step(init(json!({"load":{},"list":false}))),
            Err(Error::Unsupported)
        );
    }
    let mut adapter = launch(prompt(None))?;
    adapter.step(init(json!({})))?;
    assert_eq!(adapter.step(error(2, -32000)), Err(Error::Authentication));
    assert_eq!(
        adapter.step(response(2, json!({"sessionId":"other"}))),
        Err(Error::Protocol)
    );
    assert_eq!(
        launch(Operation::List)?.step(error(1, -32601)),
        Err(Error::Unsupported)
    );
    Ok(())
}

#[test]
fn list_exact_cli_root_without_exposing_titles_or_cross_workspace_ids() -> Result<(), Error> {
    let mut adapter = launch(Operation::List)?;
    let actions = adapter.step(init(json!({"list":{}})))?;
    assert!(
        matches!(&actions[..], [Action::Negotiated(_), Action::Write(list)]
        if list["method"]=="session/list" && list["params"]==json!({"cwd":CWD}))
    );
    let rows = json!({"sessions":[
        {"sessionId":"elsewhere","cwd":"/other"},
        {"sessionId":"shared","cwd":CWD,"additionalDirectories":["/other"]},
        {"sessionId":"known","cwd":CWD,"title":"private"},
        {"sessionId":"known","cwd":CWD},
        {"sessionId":"second","cwd":CWD,"additionalDirectories":[]}
    ],"nextCursor":"opaque"});
    assert_eq!(
        adapter.step(response(2, rows))?,
        [Action::Listed(vec!["known".into(), "second".into()])]
    );
    assert_eq!(
        adapter.step(response(2, json!({"sessions":[]}))),
        Err(Error::Protocol)
    );
    Ok(())
}

#[test]
fn resume_reuses_the_bound_id_and_validates_setup_before_sending_text() -> Result<(), Error> {
    let mut adapter = launch(prompt(Some("saved")))?;
    let actions = adapter.step(init(json!({"resume":{}})))?;
    assert!(
        matches!(&actions[..], [Action::Negotiated(_), Action::Write(resume)]
        if resume["method"]=="session/resume" && resume["params"]==json!({"sessionId":"saved","cwd":CWD,"mcpServers":[]}))
    );
    let actions = adapter.step(response(
        2,
        json!({"configOptions":[{"id":"mode","currentValue":"default"}]}),
    ))?;
    assert!(
        matches!(&actions[..], [Action::Bound(id),Action::Write(prompt)]
        if id=="saved" && prompt["params"]["sessionId"]=="saved")
    );
    assert_eq!(
        adapter.step(response(3, json!({"stopReason":"cancelled"})))?,
        [Action::Interrupted]
    );
    for (result, reason) in [
        (json!({"sessionId":"other"}), Error::Protocol),
        (json!({}), Error::Denied),
        (
            json!({"modes":{"currentModeId":"accept-edits"}}),
            Error::Denied,
        ),
        (
            json!({"configOptions":[{"id":"mode","currentValue":"auto"}]}),
            Error::Denied,
        ),
    ] {
        let mut adapter = launch(prompt(Some("saved")))?;
        adapter.step(init(json!({"resume":{}})))?;
        assert_eq!(adapter.step(response(2, result)), Err(reason));
    }
    Ok(())
}

#[test]
fn automatic_modes_require_a_confirmed_switch_to_review_before_prompt() -> Result<(), Error> {
    let automatic = json!({"sessionId":"ag-1","modes":{"currentModeId":"auto",
        "availableModes":[{"id":"auto","name":"Auto"},{"id":"default","name":"Default"}]}});
    let mut adapter = launch(prompt(None))?;
    adapter.step(init(json!({})))?;
    let actions = adapter.step(response(2, automatic.clone()))?;
    assert!(
        matches!(&actions[..], [Action::Write(request)] if request["method"]=="session/set_mode"
        && request["params"]==json!({"sessionId":"ag-1","modeId":"default"}))
    );
    let Action::Write(request) = &actions[0] else {
        return Err(Error::Protocol);
    };
    let id = request["id"].as_u64().ok_or(Error::Protocol)?;
    assert_eq!(
        adapter.step(Input::Steer("early".into())),
        Err(Error::Unsupported)
    );
    let confirmation = update(
        "ag-1",
        json!({"sessionUpdate":"current_mode_update","currentModeId":"default"}),
    );
    assert!(adapter.step(confirmation)?.is_empty());
    let approved = adapter.step(response(id, json!({})))?;
    assert!(
        matches!(&approved[..], [Action::Bound(_),Action::Write(prompt)] if prompt["method"]=="session/prompt")
    );
    let mut adapter = launch(prompt(None))?;
    adapter.step(init(json!({})))?;
    adapter.step(response(2, automatic))?;
    assert!(adapter.step(error(id, -32601)).is_err());
    assert!(adapter.step(response(id, json!({}))).is_err());
    Ok(())
}

#[test]
fn stream_bound_text_then_close_before_completing() -> Result<(), Error> {
    let mut adapter = running()?;
    assert_eq!(
        adapter.step(message("first"))?,
        [Action::Delta("first".into())]
    );
    let thought = update(
        "ag-1",
        json!({"sessionUpdate":"agent_thought_chunk","content":{"type":"text","text":"private"}}),
    );
    assert!(adapter.step(thought)?.is_empty());
    let usage = update(
        "ag-1",
        json!({"sessionUpdate":"usage_update","used":2400,"size":10000,
        "cost":{"amount":0.13,"currency":"USD"}}),
    );
    assert_eq!(
        adapter.step(usage)?,
        [Action::ContextUsage {
            used: 2400,
            size: 10000
        }]
    );
    let tool = update(
        "ag-1",
        json!({"sessionUpdate":"tool_call","toolCallId":"one",
        "kind":"read","title":"private","status":"pending","rawInput":{"path":"private"}}),
    );
    assert_eq!(
        adapter.step(tool)?,
        [Action::Tool {
            name: "read".into(),
            status: "pending".into()
        }]
    );
    adapter.step(message(" second"))?;
    let closing = adapter.step(response(3, json!({"stopReason":"end_turn"})))?;
    assert!(matches!(&closing[..], [Action::Write(close)]
        if close["method"]=="session/close" && close["params"]["sessionId"]=="ag-1"));
    assert_eq!(
        adapter.step(error(4, -32002))?,
        [Action::Complete("first second".into())]
    );
    assert_eq!(adapter.step(response(4, json!({}))), Err(Error::Protocol));
    Ok(())
}

#[test]
fn steering_waits_for_separate_response_without_ending_main_prompt() -> Result<(), Error> {
    let mut adapter = running()?;
    let steer = adapter.step(Input::Steer("redirect".into()))?;
    assert!(matches!(&steer[..], [Action::Write(request)]
        if request["id"]==6 && request["method"]=="session/prompt" && request["params"]["sessionId"]=="ag-1"));
    assert_eq!(
        adapter.step(Input::Steer("duplicate".into())),
        Err(Error::Unsupported)
    );
    assert_eq!(
        adapter.step(response(6, json!({"stopReason":"end_turn"})))?,
        [Action::Steered]
    );
    adapter.step(message("done"))?;
    adapter.step(Input::Steer("late".into()))?;
    adapter.step(response(3, json!({"stopReason":"end_turn"})))?;
    assert!(
        adapter
            .step(response(7, json!({"stopReason":"end_turn"})))?
            .is_empty()
    );
    assert_eq!(
        adapter.step(response(4, json!({})))?,
        [Action::Complete("done".into())]
    );
    Ok(())
}

#[test]
fn permissions_require_one_off_choice_and_exact_input() -> Result<(), Error> {
    for (grant, expected) in [(true, "yes"), (false, "no")] {
        let mut adapter = running()?;
        let actions = adapter.step(Input::Frame(permission(10)))?;
        assert!(
            matches!(&actions[..],[Action::Approval{tool,arguments}] if tool=="run"
            && arguments["toolCallId"]=="tool-1" && arguments["rawInput"]["command"]=="echo example")
        );
        let extra = adapter.step(Input::Frame(permission(11)))?;
        assert!(
            matches!(&extra[..],[Action::Write(denied)] if denied["result"]["outcome"]["optionId"]=="no")
        );
        let answer = adapter.step(Input::Permit(grant))?;
        assert!(
            matches!(&answer[..],[Action::Write(reply)] if reply["id"]==10
            && reply["result"]["outcome"]==json!({"outcome":"selected","optionId":expected}))
        );
        assert_eq!(adapter.step(Input::Permit(true)), Err(Error::Unsupported));
        assert_eq!(
            adapter.step(Input::Frame(permission(10))),
            Err(Error::Protocol)
        );
    }
    let mut adapter = running()?;
    adapter.step(Input::Frame(permission(20)))?;
    let changed = update(
        "ag-1",
        json!({"sessionUpdate":"tool_call_update","toolCallId":"tool-1",
        "rawInput":{"command":"changed"}}),
    );
    assert_eq!(adapter.step(changed), Err(Error::Denied));
    assert_eq!(adapter.step(Input::Permit(true)), Err(Error::Unsupported));
    Ok(())
}

#[test]
fn absent_details_ambiguous_options_and_foreign_sessions_cannot_be_approved() -> Result<(), Error> {
    for case in 0..6 {
        let mut frame = permission(40);
        match case {
            0 => frame["params"]["toolCall"]["rawInput"] = Value::Null,
            1 => frame["params"]["sessionId"] = json!("foreign"),
            2 => frame["params"]["options"][0]["optionId"] = json!("yes"),
            3 => frame["params"]["options"][1]["name"] = json!("Always allow"),
            4 => frame["params"]["toolCall"]["name"] = Value::Null,
            _ => frame["params"]["options"][1]["kind"] = json!("allow_always"),
        }
        let mut adapter = running()?;
        let reply = adapter.step(Input::Frame(frame))?;
        assert!(matches!(&reply[..],[Action::Write(response)] if
            response["result"]["outcome"]["outcome"]=="cancelled" ||
            response["result"]["outcome"]["optionId"]=="no"));
        assert_eq!(adapter.step(Input::Permit(true)), Err(Error::Unsupported));
    }
    let unknown =
        Input::Frame(json!({"jsonrpc":"2.0","id":"f","method":"fs/read_text_file","params":{}}));
    assert!(
        matches!(&running()?.step(unknown)?[..],[Action::Write(err)] if err["error"]["code"]==-32601)
    );
    Ok(())
}

#[test]
fn cancellation_releases_permissions_and_requires_an_interrupted_prompt_result() -> Result<(), Error>
{
    let mut adapter = running()?;
    adapter.step(Input::Frame(permission(40)))?;
    let actions = adapter.step(Input::Cancel)?;
    assert!(
        matches!(&actions[..],[Action::Write(cancel),Action::Write(denial)]
        if cancel["method"]=="session/cancel" && cancel.get("id").is_none()
        && denial["id"]==40 && denial["result"]["outcome"]["outcome"]=="cancelled")
    );
    assert!(adapter.step(Input::Cancel)?.is_empty());
    assert_eq!(adapter.step(Input::Permit(true)), Err(Error::Unsupported));
    assert_eq!(
        adapter.step(Input::Steer("late".into())),
        Err(Error::Unsupported)
    );
    adapter.step(message("partial"))?;
    adapter.step(response(3, json!({"stopReason":"cancelled"})))?;
    assert_eq!(adapter.step(response(4, json!({})))?, [Action::Interrupted]);
    let mut adapter = running()?;
    adapter.step(Input::Cancel)?;
    assert_eq!(adapter.step(Input::Eof), Err(Error::Protocol));
    Ok(())
}

#[test]
fn parentage_prevents_child_traffic_from_contaminating_results() -> Result<(), Error> {
    let mut adapter = running()?;
    let announce = |parent: &str, child: &str| {
        update(
            parent,
            json!({"sessionUpdate":"subagent_update","sessionId":child,"state":{"state":"running"}}),
        )
    };
    assert_eq!(
        adapter.step(announce("ag-1", "child"))?,
        [Action::Child {
            spawned: false,
            id: "child".into(),
            parent_id: Some("ag-1".into()),
            status: Some("running".into()),
            settings: None,
        }]
    );
    assert!(
        adapter
            .step(update(
                "child",
                json!({"sessionUpdate":"agent_message_chunk",
        "content":{"type":"text","text":"private"}})
            ))?
            .is_empty()
    );
    let nested = adapter.step(announce("child", "nested"))?;
    assert_eq!(
        nested,
        [Action::Child {
            spawned: false,
            id: "nested".into(),
            parent_id: Some("child".into()),
            status: Some("running".into()),
            settings: None,
        }]
    );
    assert_eq!(
        adapter.step(announce("ag-1", "nested")),
        Err(Error::Protocol)
    );
    let mut adapter = running()?;
    assert_eq!(
        adapter.step(announce("unknown", "child")),
        Err(Error::Protocol)
    );
    Ok(())
}

fn config(model: &str) -> Value {
    json!([
        {"category":"model","id":"provider-choice","type":"select","currentValue":model,
         "name":"private title","options":[{"value":"other","name":"unselected"}]},
        {"category":"thought_level","id":"effort","type":"select","currentValue":"high"},
        {"category":"speed","id":"response-speed","type":"select","currentValue":"fast"},
        {"category":"_private","id":"serviceTier","type":"select","currentValue":"unknown"}
    ])
}

fn selected(model: &str) -> RuntimeSettings {
    RuntimeSettings {
        model: Some(model.into()),
        reasoning_effort: Some("high".into()),
        fast_mode: Some("fast".into()),
        service_tier: None,
    }
}

#[test]
fn confirmed_config_replaces_selections_and_keeps_child_state_separate() -> Result<(), Error> {
    let mut adapter = launch(prompt(None))?;
    adapter.step(init(json!({})))?;
    let actions = adapter.step(response(
        2,
        json!({"sessionId":"ag-1",
        "modes":{"currentModeId":"default"},"configOptions":config("gemini-3")}),
    ))?;
    assert_eq!(actions[0], Action::Bound("ag-1".into()));
    assert_eq!(actions[1], Action::Settings(selected("gemini-3")));
    assert!(matches!(&actions[2], Action::Write(msg) if msg["method"]=="session/prompt"));
    let changed = |id, options: Value| {
        update(
            id,
            json!({"sessionUpdate":"config_option_update","configOptions":options}),
        )
    };
    assert_eq!(
        adapter.step(changed("ag-1", config("gemini-4")))?,
        [Action::Settings(selected("gemini-4"))]
    );
    let by_id = json!([
        {"type":"select","id":"model","currentValue":"gemini-4"},
        {"type":"select","id":"thought_level","currentValue":"Medium"},
        {"type":"select","id":"speed","currentValue":"fast"}
    ]);
    assert_eq!(
        adapter.step(changed("ag-1", by_id))?,
        [Action::Settings(RuntimeSettings {
            model: Some("gemini-4".into()),
            reasoning_effort: Some("Medium".into()),
            ..Default::default()
        })]
    );
    let ambiguous = json!([
        {"category":"model","type":"select","currentValue":"first"},
        {"category":"model","type":"select","currentValue":"second"},
        {"category":"speed","type":"boolean","currentValue":true},
        {"category":"thought_level","type":"select","currentValue":"/private/path"},
        {"id":"model","type":"select","currentValue":"uncategorized"}
    ]);
    assert_eq!(
        adapter.step(changed("ag-1", ambiguous))?,
        [Action::Settings(RuntimeSettings::default())]
    );
    assert_eq!(
        adapter.step(changed("foreign", config("foreign"))),
        Err(Error::Protocol)
    );
    Ok(())
}

#[test]
fn resume_keeps_pre_response_agent_evidence_private_until_setup_is_confirmed() -> Result<(), Error>
{
    for accept in [true, false] {
        let mut adapter = launch(prompt(Some("saved")))?;
        adapter.step(init(json!({"resume":{}})))?;
        assert!(
            adapter
                .step(update(
                    "saved",
                    json!({"sessionUpdate":"subagent_update","sessionId":"child",
            "cwd":CWD,"title":"private","description":"private task"})
                ))?
                .is_empty()
        );
        assert!(
            adapter
                .step(update(
                    "child",
                    json!({"sessionUpdate":"config_option_update",
            "configOptions":config("gemini-child")})
                ))?
                .is_empty()
        );
        let result = adapter.step(response(
            2,
            json!({"sessionId":"saved",
            "cwd":if accept {CWD} else {"/other"},"modes":{"currentModeId":"default"}}),
        ));
        if !accept {
            assert_eq!(result, Err(Error::Denied));
            continue;
        }
        let actions = result?;
        assert_eq!(actions[0], Action::Bound("saved".into()));
        assert_eq!(
            actions[1],
            Action::Child {
                spawned: false,
                id: "child".into(),
                parent_id: Some("saved".into()),
                status: Some("unknown".into()),
                settings: None
            }
        );
        assert_eq!(
            actions[2],
            Action::Child {
                spawned: false,
                id: "child".into(),
                parent_id: Some("saved".into()),
                status: None,
                settings: Some(selected("gemini-child"))
            }
        );
        assert!(matches!(&actions[3],Action::Write(msg) if msg["method"]=="session/prompt"));
        assert_eq!(
            adapter.step(update(
                "child",
                json!({"sessionUpdate":"config_option_update",
            "configOptions":[]})
            ))?,
            [Action::Child {
                spawned: false,
                id: "child".into(),
                parent_id: Some("saved".into()),
                status: None,
                settings: Some(RuntimeSettings::default())
            }]
        );
        assert_eq!(
            adapter.step(update(
                "child",
                json!({"sessionUpdate":"subagent_update",
            "sessionId":"nested","cwd":"/other"})
            )),
            Err(Error::Denied)
        );
    }
    Ok(())
}

#[test]
fn review_confirmation_uses_the_latest_whole_configuration() -> Result<(), Error> {
    let mut adapter = launch(prompt(None))?;
    adapter.step(init(json!({})))?;
    adapter.step(response(
        2,
        json!({"sessionId":"ag-1","modes":{"currentModeId":"auto",
        "availableModes":[{"id":"default"}]},"configOptions":config("initial")}),
    ))?;
    let mut options = config("current");
    options
        .as_array_mut()
        .unwrap()
        .push(json!({"id":"mode","currentValue":"default"}));
    assert!(
        adapter
            .step(update(
                "ag-1",
                json!({"sessionUpdate":"config_option_update",
        "configOptions":options})
            ))?
            .is_empty()
    );
    let actions = adapter.step(response(5, json!({})))?;
    assert_eq!(actions[1], Action::Settings(selected("current")));
    Ok(())
}

#[test]
fn malformed_large_stale_or_truncated_output_never_completes() -> Result<(), Error> {
    for invalid in [
        Input::Frame(json!({"id":3,"result":{"stopReason":"end_turn"}})),
        response(2, json!({"sessionId":"duplicate"})),
        response(4, json!({})),
        update(
            "wrong",
            json!({"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"unexpected"}}),
        ),
        update(
            "ag-1",
            json!({"sessionUpdate":"usage_update","used":-1,"size":1200}),
        ),
    ] {
        assert_eq!(running()?.step(invalid), Err(Error::Protocol));
    }
    let mut adapter = running()?;
    adapter.step(message(&"x".repeat(MAX_TEXT - 1)))?;
    assert_eq!(adapter.step(message("Δ")), Err(Error::Limit));
    let mut adapter = running()?;
    adapter.step(message("partial"))?;
    adapter.step(response(3, json!({"stopReason":"max_tokens"})))?;
    assert_eq!(adapter.step(response(4, json!({}))), Err(Error::Failed));
    Ok(())
}

#[test]
fn slash_commands_are_never_dispatched_as_plain_objectives() -> Result<(), Error> {
    for command in ["/usage", "  /mcp", "\n/permissions"] {
        let mut adapter = Antigravity::new(Start {
            cwd: CWD.into(),
            operation: Operation::Prompt {
                text: command.into(),
                resume: None,
            },
        });
        assert_eq!(adapter.args(), Err(Error::Denied));
        assert_eq!(adapter.step(Input::Launch), Err(Error::Denied));
        let mut running = running()?;
        assert_eq!(
            running.step(Input::Steer(command.into())),
            Err(Error::Denied)
        );
        assert_eq!(
            running.step(message("still active"))?,
            [Action::Delta("still active".into())]
        );
    }
    Ok(())
}

#[test]
fn mixed_or_unscoped_updates_fail_closed() -> Result<(), Error> {
    let mut parser = running()?;
    parser.step(message("partial"))?;
    let incomplete = update("ag-1", json!({"sessionUpdate":"agent_message_chunk"}));
    assert_eq!(parser.step(incomplete), Err(Error::Protocol));
    let mut parser = running()?;
    parser.step(update(
        "ag-1",
        json!({"sessionUpdate":"subagent_update","sessionId":"child"}),
    ))?;
    let auto = update(
        "child",
        json!({"sessionUpdate":"current_mode_update","currentModeId":"auto"}),
    );
    assert_eq!(parser.step(auto), Err(Error::Denied));
    Ok(())
}
