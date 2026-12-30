use super::*;
use superquinch_harness::{Basis, MAX_TEXT, Usage};

fn initialized(operation: Operation) -> (Codex, Value) {
    let mut codex = Codex::new(Start {
        cwd: "/project".into(),
        operation,
    });
    let actions = codex.step(Input::Launch).unwrap();
    let Action::Write(first) = &actions[0] else {
        panic!("expected initialization")
    };
    assert_eq!(first["method"], "initialize");
    assert_eq!(first["id"], 1);
    assert_eq!(first["params"]["capabilities"]["experimentalApi"], false);
    assert!(first.get("jsonrpc").is_none());
    let actions = codex
        .step(Input::Frame(
            json!({"id":1,"result":{"userAgent":"superquinch/0.169.0"}}),
        ))
        .unwrap();
    assert_eq!(
        actions[0],
        Action::Write(json!({"method":"initialized","params":{}}))
    );
    assert_eq!(actions[1], Action::Negotiated(FEATURES));
    let Action::Write(next) = &actions[2] else {
        panic!("expected thread request")
    };
    (codex, next.clone())
}

fn prompt(resume: Option<&str>) -> Operation {
    Operation::Prompt {
        text: "Private objective".into(),
        resume: resume.map(str::to_string),
    }
}

fn opened() -> Value {
    json!({
        "thread":{"id":"thr","cwd":"/project","ephemeral":false,"status":{"type":"idle"},
            "environments":[{"environmentId":"local","cwd":"/project","runtimeWorkspaceRoots":["/project"]}]},
        "runtimeWorkspaceRoots":["/project"],
        "cwd":"/project","approvalPolicy":"on-request","approvalsReviewer":"user",
        "sandbox":{"type":"readOnly","networkAccess":false}
    })
}

fn unloaded() -> Value {
    json!({"id":"thr","cwd":"/project","ephemeral":false,
        "status":{"type":"notLoaded"},"environments":null})
}

fn turn_pending() -> Codex {
    let (mut codex, next) = initialized(prompt(None));
    assert_eq!(next["method"], "thread/start");
    assert_eq!(next["params"]["cwd"], "/project");
    assert_eq!(next["params"]["sandbox"], "read-only");
    let actions = codex
        .step(Input::Frame(json!({"id":2,"result":opened()})))
        .unwrap();
    assert_eq!(actions[0], Action::Bound("thr".into()));
    let Action::Write(req) = &actions[1] else {
        panic!("expected prompt")
    };
    assert_eq!(req["method"], "turn/start");
    assert_eq!(req["params"]["input"][0]["text"], "Private objective");
    assert_eq!(req["params"]["sandboxPolicy"]["type"], "readOnly");
    codex
}

fn active() -> Codex {
    let mut codex = turn_pending();
    codex
        .step(Input::Frame(
            json!({"id":4,"result":{"turn":{"id":"t","status":"inProgress"}}}),
        ))
        .unwrap();
    codex
}

fn event(method: &str, mut params: Value) -> Input {
    params["threadId"] = json!("thr");
    params["turnId"] = json!("t");
    Input::Frame(json!({"method":method,"params":params}))
}

fn complete(status: &str) -> Input {
    Input::Frame(json!({"method":"turn/completed","params":{
        "threadId":"thr","turn":{"id":"t","status":status}
    }}))
}

fn assistant(done: bool, id: &str, phase: &str, text: &str) -> Input {
    event(
        if done {
            "item/completed"
        } else {
            "item/started"
        },
        json!({"item":{"id":id,"type":"agentMessage","phase":phase,"text":text}}),
    )
}

fn command(id: &str) -> Input {
    event(
        "item/started",
        json!({"item":{
            "id":id,"type":"commandExecution","command":"cargo check","cwd":"/project","status":"inProgress"
        }}),
    )
}

#[test]
fn reports_only_confirmed_settings_on_the_bound_thread_and_turn() -> Result<(), Error> {
    for resume in [false, true] {
        let (mut codex, _) = initialized(prompt(resume.then_some("thr")));
        if resume {
            codex.step(Input::Frame(json!({"id":2,"result":{"thread":unloaded()}})))?;
        }
        let mut result = opened();
        result["model"] = json!("gpt-6.1-sol");
        result["reasoningEffort"] = json!("high");
        result["serviceTier"] = json!("priority");
        result["summary"] = json!("private details");
        let actions = codex.step(Input::Frame(
            json!({"id":if resume {3} else {2},"result":result}),
        ))?;
        assert_eq!(actions.len(), 3);
        assert!(matches!(&actions[0], Action::Bound(id) if id == "thr"));
        assert_eq!(
            actions[1],
            Action::Settings(RuntimeSettings {
                model: Some("gpt-6.1-sol".into()),
                reasoning_effort: Some("high".into()),
                service_tier: Some("priority".into()),
                fast_mode: Some("on".into()),
            })
        );
        assert!(matches!(&actions[2], Action::Write(req) if req["params"].get("model").is_none()));
        assert!(!format!("{actions:?}").contains("private details"));
    }
    Ok(())
}

#[test]
fn settings_follow_authorized_updates_and_scoped_reroutes() -> Result<(), Error> {
    let mut codex = active();
    let mut settings = opened();
    settings["sandboxPolicy"] = settings["sandbox"].take();
    settings["model"] = json!("gpt-6.1-terra");
    settings["effort"] = json!("low");
    settings["reasoningEffort"] = json!("wrong");
    settings["serviceTier"] = Value::Null;
    let update = json!({"threadSettings":settings});
    assert_eq!(
        codex.step(event("thread/settings/updated", update))?,
        [Action::Settings(RuntimeSettings {
            model: Some("gpt-6.1-terra".into()),
            reasoning_effort: Some("low".into()),
            ..Default::default()
        })]
    );
    for (thread, turn) in [("other", "t"), ("thr", "stale")] {
        assert!(
            codex
                .step(Input::Frame(json!({"method":"model/rerouted",
                    "params":{"threadId":thread,"turnId":turn,"toModel":"foreign"}
                })))?
                .is_empty()
        );
    }
    assert_eq!(
        codex.step(event(
            "model/rerouted",
            json!({"toModel":"gpt-6.1-sol","reason":"private"})
        ))?,
        [Action::Settings(RuntimeSettings {
            model: Some("gpt-6.1-sol".into()),
            ..Default::default()
        })]
    );
    settings["model"] = json!("/private/path");
    settings["effort"] = json!("text with spaces");
    settings["serviceTier"] = json!("x".repeat(97));
    assert_eq!(
        codex.step(event(
            "thread/settings/updated",
            json!({"threadSettings":settings})
        ))?,
        [Action::Settings(RuntimeSettings::default())]
    );
    Ok(())
}

#[test]
fn agent_settings_are_resolved_on_creation_and_parentage_on_confirmed_spawn() -> Result<(), Error> {
    let mut codex = active();
    let mut spawn = json!({"id":"create","type":"collabAgentToolCall","senderThreadId":"thr",
        "status":"inProgress","tool":"spawnAgent","model":"requested","reasoningEffort":"high",
        "receiverThreadIds":[],"agentsStates":{},"prompt":"private instructions"});
    codex.step(event("item/started", json!({"item":spawn})))?;
    spawn["status"] = json!("completed");
    spawn["receiverThreadIds"] = json!(["agent"]);
    spawn["agentsStates"] = json!({"agent":{"status":"running","message":"private reply"}});
    let actions = codex.step(event("item/completed", json!({"item":spawn})))?;
    assert_eq!(
        actions[1],
        Action::Child {
            id: "agent".into(),
            parent_id: Some("thr".into()),
            status: Some("running".into()),
            settings: None,
        }
    );
    for kind in ["started", "completed"] {
        let item = json!({"type":"subAgentActivity","id":kind,"kind":kind,
            "agentThreadId":"agent","agentPath":"/private/path","model":"resolved",
            "reasoningEffort":"medium","serviceTier":"unverified"});
        assert!(
            codex
                .step(event("item/started", json!({"item":item})))?
                .is_empty()
        );
        assert_eq!(
            codex.step(event("item/completed", json!({"item":item})))?,
            [Action::Child {
                id: "agent".into(),
                parent_id: Some("thr".into()),
                status: Some(kind.into()),
                settings: (kind == "started").then(|| RuntimeSettings {
                    model: Some("resolved".into()),
                    reasoning_effort: Some("medium".into()),
                    ..Default::default()
                }),
            }]
        );
    }
    Ok(())
}

fn approval() -> Value {
    json!({"id":"check-1","method":"item/commandExecution/requestApproval","params":{
        "threadId":"thr","turnId":"t","itemId":"item","command":"cargo check","cwd":"/project"
    }})
}

#[test]
fn thread_notifications_only_link_observed_agents_in_this_workspace() -> Result<(), Error> {
    let mut codex = active();
    let link = |id: &str, parent: &str, cwd: &str| {
        Input::Frame(json!({"method":"thread/started","params":{"thread":{
            "id":id,"parentThreadId":parent,"cwd":cwd,"preview":"private prompt",
            "source":{"subAgent":{"thread_spawn":{"parent_thread_id":parent,"agent_path":"/private"}}}
        }}}))
    };
    let observe = |codex: &mut Codex, id: &str| {
        let item = json!({"type":"subAgentActivity","id":id,"agentThreadId":id,
            "kind":"interacted","agentPath":"/private"});
        codex.step(event("item/started", json!({"item":item})))?;
        codex.step(event("item/completed", json!({"item":item})))
    };
    assert!(codex.step(link("child", "thr", "/project"))?.is_empty());
    assert!(matches!(&observe(&mut codex,"child")?[..],
        [Action::Child{parent_id:Some(parent),..}] if parent=="thr"));
    assert!(matches!(
        &observe(&mut codex, "nested")?[..],
        [Action::Child {
            parent_id: None,
            ..
        }]
    ));
    for (parent, cwd) in [("foreign", "/project"), ("child", "/elsewhere")] {
        assert!(codex.step(link("nested", parent, cwd))?.is_empty());
    }
    assert_eq!(
        codex.step(link("nested", "child", "/project"))?,
        [Action::Child {
            id: "nested".into(),
            parent_id: Some("child".into()),
            status: None,
            settings: None,
        }]
    );
    assert!(codex.step(link("child", "nested", "/project"))?.is_empty());
    Ok(())
}

#[test]
fn fixed_launch_arguments_and_opaque_ids() {
    let codex = turn_pending();
    let args = codex.args().unwrap();
    assert_eq!(args[..2], ["app-server", "--stdio"]);
    assert!(
        !args
            .iter()
            .any(|s| s.contains("Private objective") || s.contains("/project"))
    );
    for setting in [
        r#"cli_auth_credentials_store="file""#,
        r#"sandbox_mode="read-only""#,
        "analytics.enabled=false",
        "features.hooks=false",
        "features.plugins=false",
    ] {
        assert!(args.iter().any(|s| s == setting));
    }
    for bad in ["", "--help", "../outside", "x\ny"] {
        let mut codex = Codex::new(Start {
            cwd: "/project".into(),
            operation: prompt(Some(bad)),
        });
        assert_eq!(codex.args(), Err(Error::Protocol));
        assert_eq!(codex.step(Input::Launch), Err(Error::Protocol));
    }
}

#[test]
fn listing_filters_roots_duplicates_and_subagents_without_exposing_previews() {
    let (mut codex, req) = initialized(Operation::List);
    assert_eq!(req["method"], "thread/list");
    assert_eq!(req["params"]["cwd"], "/project");
    assert_eq!(req["params"]["currentAccountOnly"], true);
    let data = json!([
        {"id":"a","cwd":"/project","preview":"private"},
        {"id":"b","cwd":"/project-other"},
        {"id":"c","cwd":"/project","parentThreadId":"a"},
        {"id":"a","cwd":"/project"},
        {"id":"d","cwd":"/project","ephemeral":true},
        unloaded(),
        {"id":"hidden","cwd":"/project","ephemeral":false,"status":{"type":"idle"},"environments":null}
    ]);
    assert_eq!(
        codex
            .step(Input::Frame(json!({"id":2,"result":{"data":data}})))
            .unwrap(),
        vec![Action::Listed(vec!["a".into(), "thr".into()])]
    );
    assert!(codex.step(Input::Launch).is_err());
}

#[test]
fn inspect_before_resume_and_drop_history() {
    let (mut codex, req) = initialized(prompt(Some("thr")));
    assert_eq!(req["method"], "thread/read");
    assert_eq!(req["params"]["includeTurns"], false);
    let actions = codex
        .step(Input::Frame(json!({"id":2,"result":{"thread":unloaded()}})))
        .unwrap();
    let [Action::Write(resume)] = actions.as_slice() else {
        panic!("expected resume")
    };
    assert_eq!(resume["method"], "thread/resume");
    assert_eq!(resume["params"]["threadId"], "thr");
    assert_eq!(resume["params"]["excludeTurns"], true);
    assert!(!resume.to_string().contains("Private objective"));
    let actions = codex
        .step(Input::Frame(json!({"id":3,"result":opened()})))
        .unwrap();
    assert_eq!(actions[0], Action::Bound("thr".into()));
    assert!(
        matches!(&actions[1], Action::Write(req) if req["method"] == "turn/start" && req["params"]["threadId"] == "thr")
    );
}

#[test]
fn unloaded_metadata_must_identify_a_durable_thread_in_the_same_scope() {
    for (key, value) in [
        ("id", json!("other")),
        ("cwd", json!("/outside")),
        ("ephemeral", json!(true)),
        ("status", json!({"type":"active"})),
        ("status", json!({"type":"idle"})),
        ("status", Value::Null),
        ("parentThreadId", json!("parent")),
        ("attachedToThreadId", json!("attached")),
        ("runtimeWorkspaceRoots", json!(["/project", "/outside"])),
        ("environments", json!([])),
        (
            "environments",
            json!([{"environmentId":"remote","cwd":"/project"}]),
        ),
    ] {
        let (mut codex, _) = initialized(prompt(Some("thr")));
        let mut thread = unloaded();
        thread[key] = value;
        assert_eq!(
            codex.step(Input::Frame(json!({"id":2,"result":{"thread":thread}}))),
            Err(Error::ResumeDenied)
        );
    }
}

#[test]
fn a_resumed_thread_must_confirm_the_live_workspace_before_prompting() {
    for (path, value) in [
        ("/thread/id", json!("other")),
        ("/thread/status/type", json!("notLoaded")),
        ("/thread/ephemeral", json!(true)),
        (
            "/thread/environments",
            json!([{"environmentId":"local","cwd":"/project"},{"environmentId":"remote","cwd":"/other"}]),
        ),
        ("/thread/environments", Value::Null),
        ("/thread/environments", json!([])),
        ("/thread/environments/0/environmentId", json!("remote")),
        ("/thread/environments/0/cwd", json!("/outside")),
        (
            "/thread/environments/0/runtimeWorkspaceRoots",
            json!(["/project", "/outside"]),
        ),
        ("/runtimeWorkspaceRoots", json!(["/outside"])),
        ("/sandbox/networkAccess", json!(true)),
        ("/approvalsReviewer", json!("auto_review")),
    ] {
        let (mut codex, _) = initialized(prompt(Some("thr")));
        codex
            .step(Input::Frame(json!({"id":2,"result":{"thread":unloaded()}})))
            .unwrap();
        let mut result = opened();
        *result.pointer_mut(path).unwrap() = value;
        assert_eq!(
            codex.step(Input::Frame(json!({"id":3,"result":result}))),
            Err(Error::ResumeDenied),
            "{path}"
        );
    }
}

#[test]
fn a_server_cannot_stop_reporting_environments_on_resume() {
    for reports_environments in [false, true] {
        let (mut codex, _) = initialized(prompt(Some("thr")));
        let mut thread = unloaded();
        if !reports_environments {
            thread.as_object_mut().unwrap().remove("environments");
        }
        codex
            .step(Input::Frame(json!({"id":2,"result":{"thread":thread}})))
            .unwrap();
        let mut result = opened();
        result["thread"]
            .as_object_mut()
            .unwrap()
            .remove("environments");
        let actions = codex.step(Input::Frame(json!({"id":3,"result":result})));
        if reports_environments {
            assert_eq!(actions, Err(Error::ResumeDenied));
        } else {
            assert_eq!(actions.unwrap()[0], Action::Bound("thr".into()));
        }
    }
}

#[test]
fn refuse_policy_drift_before_prompt() {
    for (key, value) in [
        ("sandbox", json!({"type":"workspaceWrite"})),
        ("sandbox", json!({"type":"readOnly","networkAccess":true})),
        ("cwd", json!("/tmp")),
        ("approvalPolicy", json!("never")),
        ("approvalsReviewer", json!("auto_review")),
        ("runtimeWorkspaceRoots", json!(["/project", "/outside"])),
    ] {
        let (mut codex, _) = initialized(prompt(None));
        let mut result = opened();
        result[key] = value;
        assert_eq!(
            codex.step(Input::Frame(json!({"id":2,"result":result}))),
            Err(Error::Denied)
        );
        assert_eq!(
            codex.step(Input::Frame(json!({"id":2,"result":opened()}))),
            Err(Error::Protocol)
        );
    }
}

#[test]
fn reorders_start_ack_and_uses_only_authoritative_output_from_this_turn() {
    let mut codex = turn_pending();
    let turn = json!({"id":"t","status":"inProgress"});
    codex
        .step(event("turn/started", json!({"turn":turn})))
        .unwrap();
    codex
        .step(Input::Frame(json!({"id":4,"result":{"turn":turn}})))
        .unwrap();
    codex
        .step(assistant(false, "m0", "commentary", ""))
        .unwrap();
    codex
        .step(assistant(true, "m0", "commentary", "transient"))
        .unwrap();
    codex
        .step(assistant(false, "m", "final_answer", ""))
        .unwrap();
    let stale = json!({"method":"item/agentMessage/delta",
        "params":{"threadId":"thr","turnId":"old","itemId":"m","delta":"ignore me"}});
    assert!(codex.step(Input::Frame(stale)).unwrap().is_empty());
    assert!(
        codex
            .step(event(
                "item/reasoning/textDelta",
                json!({"delta":"private"})
            ))
            .unwrap()
            .is_empty()
    );
    assert!(
        codex
            .step(event(
                "item/completed",
                json!({"item":{"type":"futureExtension"}})
            ))
            .unwrap()
            .is_empty()
    );
    let actions = codex
        .step(event(
            "item/agentMessage/delta",
            json!({"itemId":"m","delta":"old"}),
        ))
        .unwrap();
    assert_eq!(actions, vec![Action::Delta("old".into())]);
    codex
        .step(assistant(true, "m", "final_answer", "new"))
        .unwrap();
    assert_eq!(
        codex.step(complete("completed")).unwrap(),
        vec![Action::Complete("new".into())]
    );
    assert_eq!(codex.step(complete("completed")), Err(Error::Protocol));
}

#[test]
fn stream_requires_current_item_and_bounded_utf8_text() {
    let mut codex = active();
    let delta = || event("item/agentMessage/delta", json!({"itemId":"m","delta":"!"}));
    assert_eq!(codex.step(delta()), Err(Error::Protocol));
    let mut codex = active();
    codex
        .step(assistant(false, "m", "final_answer", ""))
        .unwrap();
    codex
        .step(event(
            "item/agentMessage/delta",
            json!({"itemId":"m","delta":"é".repeat(MAX_TEXT/2)}),
        ))
        .unwrap();
    assert_eq!(codex.step(delta()), Err(Error::Limit));
    let mut codex = active();
    codex
        .step(assistant(false, "m", "final_answer", ""))
        .unwrap();
    assert_eq!(
        codex.step(assistant(
            true,
            "m",
            "final_answer",
            &"x".repeat(MAX_TEXT + 1)
        )),
        Err(Error::Limit)
    );
}

#[test]
fn unsupported_steers_and_duplicate_cancellation_preserve_turn() {
    let mut codex = active();
    let steer = codex.step(Input::Steer("Wait".into())).unwrap();
    let Action::Write(req) = &steer[0] else {
        panic!("expected steer")
    };
    assert_eq!(req["method"], "turn/steer");
    assert_eq!(req["params"]["expectedTurnId"], "t");
    assert_eq!(
        codex.step(Input::Steer("duplicate".into())),
        Err(Error::Unsupported)
    );
    assert_eq!(
        codex
            .step(Input::Frame(json!({"id":5,"result":{"turnId":"t"}})))
            .unwrap(),
        vec![Action::Steered]
    );
    assert_eq!(
        codex.step(Input::Cancel).unwrap(),
        vec![request(
            6,
            "turn/interrupt",
            json!({"threadId":"thr","turnId":"t"})
        )]
    );
    assert!(
        codex
            .step(Input::Frame(json!({"id":6,"result":{}})))
            .unwrap()
            .is_empty()
    );
    assert_eq!(codex.step(Input::Cancel), Err(Error::Unsupported));
    assert_eq!(
        codex.step(complete("interrupted")).unwrap(),
        vec![Action::Interrupted]
    );
}

#[test]
fn premature_eof_stale_acks_and_missing_finals_never_succeed() {
    let mut codex = active();
    codex.step(Input::Steer("Wait".into())).unwrap();
    assert_eq!(
        codex.step(Input::Frame(json!({"id":5,"result":{"turnId":"stale"}}))),
        Err(Error::Protocol)
    );
    assert_eq!(active().step(Input::Eof), Err(Error::Protocol));
    assert_eq!(active().step(complete("completed")), Err(Error::Protocol));
    let mut codex = active();
    codex.step(assistant(false, "m", "commentary", "")).unwrap();
    codex
        .step(assistant(true, "m", "commentary", "partial"))
        .unwrap();
    assert_eq!(codex.step(complete("completed")), Err(Error::Protocol));
    assert_eq!(
        active().step(event(
            "turn/completed",
            json!({"turn":{"id":"stale","status":"interrupted"}})
        )),
        Err(Error::Protocol)
    );
}

#[test]
fn only_exact_witnessed_command_can_receive_a_one_time_decision() {
    for (allow, decision) in [(true, "accept"), (false, "decline")] {
        let mut codex = active();
        codex.step(command("item")).unwrap();
        let request = approval();
        assert_eq!(
            codex.step(Input::Frame(request.clone())).unwrap(),
            vec![Action::Approval {
                tool: "commandExecution".into(),
                arguments: request["params"].clone()
            }]
        );
        assert_eq!(
            codex.step(Input::Permit(allow)).unwrap(),
            vec![Action::Write(
                json!({"id":"check-1","result":{"decision":decision}})
            )]
        );
        assert_eq!(codex.step(Input::Permit(true)), Err(Error::Unsupported));
        assert_eq!(codex.step(Input::Frame(request)), Err(Error::Protocol));
    }
}

#[test]
fn reject_changed_or_extended_requests_and_unrelated_operations() {
    for (field, value) in [
        ("command", json!("other")),
        ("cwd", json!("/elsewhere")),
        ("networkApprovalContext", json!({"host":"localhost"})),
        ("additionalPermissions", json!({"network":{}})),
        ("kind", json!("stdin")),
        ("itemId", json!("unknown")),
        ("threadId", json!("other")),
        ("turnId", json!("old")),
        ("availableDecisions", json!(["acceptForSession", "decline"])),
    ] {
        let mut codex = active();
        codex.step(command("item")).unwrap();
        let mut req = approval();
        req["params"][field] = value;
        assert_eq!(
            codex.step(Input::Frame(req)).unwrap(),
            vec![Action::Write(
                json!({"id":"check-1","result":{"decision":"decline"}})
            )]
        );
        assert_eq!(codex.step(Input::Permit(true)), Err(Error::Unsupported));
    }
    for (method, result) in [
        (
            "item/fileChange/requestApproval",
            json!({"decision":"decline"}),
        ),
        (
            "item/permissions/requestApproval",
            json!({"permissions":{},"scope":"turn"}),
        ),
        (
            "mcpServer/elicitation/request",
            json!({"action":"decline","content":null}),
        ),
    ] {
        let mut req = approval();
        req["method"] = json!(method);
        assert_eq!(
            active().step(Input::Frame(req)).unwrap(),
            vec![Action::Write(json!({"id":"check-1","result":result}))]
        );
    }
}

#[test]
fn cancellation_and_remote_resolution_revoke_pending_decisions() {
    let pending = || {
        let mut codex = active();
        codex.step(command("item")).unwrap();
        codex.step(Input::Frame(approval())).unwrap();
        codex
    };
    let mut codex = pending();
    assert_eq!(
        codex.step(Input::Cancel).unwrap(),
        vec![
            Action::Write(json!({"id":"check-1","result":{"decision":"decline"}})),
            request(5, "turn/interrupt", json!({"threadId":"thr","turnId":"t"}))
        ]
    );
    assert_eq!(codex.step(Input::Permit(true)), Err(Error::Unsupported));
    let mut codex = pending();
    assert_eq!(
        codex.step(event(
            "serverRequest/resolved",
            json!({"requestId":"check-1"})
        )),
        Err(Error::Denied)
    );
    assert_eq!(codex.step(Input::Permit(true)), Err(Error::Protocol));
}

#[test]
fn observations_omit_tool_output_child_messages_and_unreported_counters() {
    let mut codex = active();
    let actions = codex
        .step(event(
            "thread/tokenUsage/updated",
            json!({
                "tokenUsage":{"total":{"inputTokens":10},"last":{"inputTokens":5}}
            }),
        ))
        .unwrap();
    assert_eq!(
        actions,
        vec![Action::Usage(Usage {
            basis: Basis::Cumulative,
            input: Some(10),
            output: None
        })]
    );
    let item = json!({
        "id":"i","type":"collabAgentToolCall","senderThreadId":"thr","status":"inProgress",
        "receiverThreadIds":["child"],"agentsStates":{"child":{"status":"running","message":"private"}}
    });
    let actions = codex
        .step(event("item/started", json!({"item":item})))
        .unwrap();
    assert_eq!(
        actions,
        vec![
            Action::Tool {
                name: "collabAgentToolCall".into(),
                status: "inProgress".into()
            },
            Action::Child {
                id: "child".into(),
                parent_id: None,
                status: Some("running".into()),
                settings: None,
            }
        ]
    );
    assert_eq!(
        codex.step(command("item")).unwrap(),
        vec![Action::Tool {
            name: "commandExecution".into(),
            status: "inProgress".into()
        }]
    );
}

#[test]
fn map_terminal_errors_without_diagnostic_text() {
    for (code, expected) in [
        ("usageLimitExceeded", Error::RateLimited),
        ("unauthorized", Error::Authentication),
        ("other", Error::Failed),
        ("sandboxError", Error::Denied),
    ] {
        let mut codex = active();
        assert!(
            codex
                .step(event("error", json!({"willRetry":true})))
                .unwrap()
                .is_empty()
        );
        assert_eq!(codex.step(event("turn/completed",json!({
            "turn":{"id":"t","status":"failed","error":{"codexErrorInfo":code,"message":"private"}}
        }))),Err(expected));
    }
}

#[test]
fn do_not_approve_before_turn_ack_or_after_a_scope_change() {
    let mut codex = turn_pending();
    codex
        .step(event(
            "turn/started",
            json!({"turn":{"id":"t","status":"inProgress"}}),
        ))
        .unwrap();
    codex.step(command("item")).unwrap();
    assert_eq!(
        codex.step(Input::Frame(approval())).unwrap(),
        vec![Action::Write(
            json!({"id":"check-1","result":{"decision":"decline"}})
        )]
    );
    for warning in ["configWarning", "windows/worldWritableWarning"] {
        let (mut codex, _) = initialized(prompt(None));
        assert_eq!(
            codex.step(Input::Frame(json!({"method":warning,"params":{}}))),
            Err(Error::Denied)
        );
    }
    for notification in [
        event(
            "thread/settings/updated",
            json!({"threadSettings":{
                "approvalPolicy":"on-request","approvalsReviewer":"user","cwd":"/project",
                "sandboxPolicy":{"type":"workspaceWrite"}
            }}),
        ),
        event(
            "thread/environment/connected",
            json!({"environmentId":"remote"}),
        ),
    ] {
        let mut codex = active();
        codex.step(command("item")).unwrap();
        codex.step(Input::Frame(approval())).unwrap();
        assert_eq!(codex.step(notification), Err(Error::Denied));
        assert_eq!(codex.step(Input::Permit(true)), Err(Error::Protocol));
    }
}

#[test]
fn server_request_id_cannot_be_reused_for_another_operation() {
    let mut codex = active();
    codex.step(command("item")).unwrap();
    codex.step(Input::Frame(approval())).unwrap();
    let mut reused = approval();
    reused["method"] = json!("item/fileChange/requestApproval");
    assert_eq!(codex.step(Input::Frame(reused)), Err(Error::Protocol));
    assert_eq!(codex.step(Input::Permit(true)), Err(Error::Protocol));
}

#[test]
fn a_partial_final_message_is_never_a_success() {
    let mut codex = active();
    codex
        .step(assistant(false, "first", "final_answer", ""))
        .unwrap();
    codex
        .step(assistant(true, "first", "final_answer", "superseded"))
        .unwrap();
    codex
        .step(assistant(false, "replacement", "final_answer", ""))
        .unwrap();
    assert_eq!(codex.step(complete("completed")), Err(Error::Protocol));
}
