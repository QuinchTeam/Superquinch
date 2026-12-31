use super::*;
use superquinch_harness::{Preferences, Speed, Subagents};

fn choices() -> Preferences {
    Preferences {
        model: Some("gemini-2".into()),
        effort: Some("extra".into()),
        ..Default::default()
    }
}

fn options(model: &str, effort: &str) -> Value {
    let mut levels = vec![json!({"value":"Low","name":"Fastest"})];
    if model == "gemini-2" {
        levels.push(json!({"value":"Extra","name":"Most detail"}));
    }
    json!([
        {"id":"model","category":"model","type":"select","currentValue":model,
         "options":[{"group":"g","name":"Models","options":[
             {"value":"gemini-1","name":"First"},{"value":"gemini-2","name":"Second"}]}]},
        {"id":"thought_level","type":"select","currentValue":effort,"options":levels}
    ])
}

fn opening(resume: Option<&str>, prefs: Preferences) -> Result<Antigravity, Error> {
    let mut adapter = Antigravity::new(Start {
        cwd: CWD.into(),
        operation: prompt(resume),
    })
    .with_preferences(prefs);
    adapter.step(Input::Launch)?;
    adapter.step(init(json!({"resume":{}})))?;
    Ok(adapter)
}

pub(super) fn opened(model: &str, effort: &str) -> Value {
    json!({"sessionId":"ag-1","modes":{"currentModeId":"default"},
        "configOptions":options(model, effort)})
}

fn changed(id: &str, model: &str, effort: &str) -> Input {
    update(
        id,
        json!({"sessionUpdate":"config_option_update","configOptions":options(model,effort)}),
    )
}

#[test]
fn no_unsupported_control_or_unvalidated_setting_reaches_launch() {
    for prefs in [
        Preferences {
            speed: Some(Speed::Standard),
            ..choices()
        },
        Preferences {
            speed: Some(Speed::Fast),
            ..choices()
        },
        Preferences {
            subagents: Subagents::Off,
            ..choices()
        },
        Preferences {
            subagent_model: Some("worker".into()),
            ..choices()
        },
        Preferences {
            subagent_effort: Some("low".into()),
            ..choices()
        },
        Preferences {
            model: Some("../path".into()),
            ..choices()
        },
    ] {
        let mut adapter = Antigravity::new(Start {
            cwd: CWD.into(),
            operation: prompt(None),
        })
        .with_preferences(prefs);
        assert_eq!(adapter.args(), Err(Error::Denied));
        assert_eq!(adapter.step(Input::Launch), Err(Error::Denied));
    }
}

#[test]
fn mode_and_setting_updates_never_replace_the_correlated_responses() -> Result<(), Error> {
    let mut adapter = opening(None, choices())?;
    let mut auto = opened("gemini-1", "Low");
    auto["modes"] = json!({"currentModeId":"auto","availableModes":[{"id":"default"}]});
    assert!(
        matches!(&adapter.step(response(2,auto))?[..], [Action::Write(frame)]
        if frame["method"]=="session/set_mode" && frame["id"]==5)
    );
    assert!(adapter.step(changed("ag-1", "gemini-2", "Low"))?.is_empty());
    assert_eq!(
        adapter.step(response(5, json!({})))?,
        setter(6, "thought_level", "Extra")
    );
    assert!(matches!(&adapter.step(Input::Frame(permission(81)))?[..],
        [Action::Write(frame)] if frame["id"]==81 && frame["result"]["outcome"]["outcome"]=="cancelled"));
    assert!(
        adapter
            .step(changed("ag-1", "gemini-2", "Extra"))?
            .is_empty()
    );
    assert_eq!(adapter.step(response(6, json!({}))), Err(Error::Protocol));
    Ok(())
}

#[test]
fn skips_already_selected_values_and_enforces_choices_only_for_the_root() -> Result<(), Error> {
    let mut adapter = opening(None, choices())?;
    let actions = adapter.step(response(2, opened("gemini-2", "Extra")))?;
    assert!(
        matches!(actions.last(), Some(Action::Write(frame)) if frame["method"]=="session/prompt")
    );
    adapter.step(update(
        "ag-1",
        json!({"sessionUpdate":"subagent_update","sessionId":"other"}),
    ))?;
    assert!(
        matches!(&adapter.step(changed("other","gemini-1","Low"))?[..],
        [Action::Child{id,..}] if id=="other")
    );
    assert!(matches!(
        &adapter.step(changed("ag-1", "gemini-2", "Extra"))?[..],
        [Action::Settings(_)]
    ));
    assert_eq!(
        adapter.step(changed("ag-1", "gemini-2", "Low")),
        Err(Error::Denied)
    );
    assert_eq!(adapter.step(message("late")), Err(Error::Protocol));
    Ok(())
}

#[test]
fn rejects_stale_responses_workspace_changes_and_unavailable_refreshed_levels() -> Result<(), Error>
{
    let mut unavailable = opened("gemini-2", "Low");
    unavailable["configOptions"][1]["options"] = json!([{"value":"Low"}]);
    let mut wrong_workspace = opened("gemini-2", "Low");
    wrong_workspace["cwd"] = json!("/elsewhere");
    let mut extra = opened("gemini-2", "Low");
    extra["additionalDirectories"] = json!(["/other"]);
    let mut different = opened("gemini-2", "Low");
    different["sessionId"] = json!("other");
    let mut auto = opened("gemini-2", "Low");
    auto["modes"]["currentModeId"] = json!("auto");
    for input in [
        response(6, unavailable),
        response(6, wrong_workspace),
        response(6, extra),
        response(6, different),
        response(6, auto),
        response(6, opened("gemini-1", "Low")),
        response(7, opened("gemini-2", "Extra")),
        changed("ag-1", "gemini-1", "Low"),
        update(
            "ag-1",
            json!({"sessionUpdate":"current_mode_update","currentModeId":"auto"}),
        ),
    ] {
        let mut adapter = opening(None, choices())?;
        adapter.step(response(2, opened("gemini-1", "Low")))?;
        assert!(adapter.step(input).is_err());
        assert_eq!(
            adapter.step(response(6, opened("gemini-2", "Extra"))),
            Err(Error::Protocol)
        );
    }
    Ok(())
}

#[test]
fn thought_level_response_cannot_reset_the_confirmed_model() -> Result<(), Error> {
    let mut adapter = opening(None, choices())?;
    adapter.step(response(2, opened("gemini-2", "Low")))?;
    let mut reset = opened("gemini-2", "Extra");
    reset["configOptions"][0]["currentValue"] = json!("gemini-1");
    assert_eq!(adapter.step(response(6, reset)), Err(Error::Denied));
    Ok(())
}

#[test]
fn bare_mode_update_does_not_authorize_prompt_on_open() -> Result<(), Error> {
    let mut result = opened("gemini-2", "Extra");
    result["modes"] = Value::Null;
    result["currentModeId"] = json!("default");
    assert_eq!(
        opening(None, choices())?.step(response(2, result)),
        Err(Error::Denied)
    );
    Ok(())
}

#[test]
fn select_by_published_id_only_and_match_case_only_for_levels() -> Result<(), Error> {
    for prefs in [
        Preferences {
            model: Some("Second".into()),
            ..choices()
        },
        Preferences {
            model: Some("Gemini-2".into()),
            ..choices()
        },
        Preferences {
            effort: Some("Fastest".into()),
            ..choices()
        },
    ] {
        assert_eq!(
            opening(None, prefs)?.step(response(2, opened("gemini-2", "Extra"))),
            Err(Error::Denied)
        );
    }
    let prefs = Preferences {
        effort: Some("lOw".into()),
        ..Default::default()
    };
    assert_eq!(
        opening(None, prefs)?.step(response(2, opened("gemini-2", "Extra")))?,
        setter(6, "thought_level", "Low")
    );
    assert_eq!(
        opening(None, choices())?.step(response(
            2,
            json!({"sessionId":"ag-1",
        "modes":{"currentModeId":"default"}})
        )),
        Err(Error::Unsupported)
    );
    Ok(())
}

fn setter(id: u64, key: &str, value: &str) -> Vec<Action> {
    vec![Action::Write(
        json!({"jsonrpc":"2.0","id":id,"method":"session/set_config_option",
        "params":{"sessionId":"ag-1","configId":key,"value":value}}),
    )]
}

#[test]
fn refreshes_levels_after_model_change_before_prompting_on_new_and_resume() -> Result<(), Error> {
    for resume in [None, Some("ag-1")] {
        let mut adapter = opening(resume, choices())?;
        assert_eq!(
            adapter.step(response(2, opened("gemini-1", "Low")))?,
            setter(6, "model", "gemini-2")
        );
        assert_eq!(
            adapter.step(response(
                6,
                json!({"configOptions":options("gemini-2","Low")})
            ))?,
            setter(7, "thought_level", "Extra")
        );
        let actions = adapter.step(response(
            7,
            json!({"configOptions":options("gemini-2","Extra")}),
        ))?;
        assert!(
            matches!(&actions[..], [Action::Bound(id),Action::Settings(observed),Action::Write(frame)]
            if id=="ag-1" && observed.model.as_deref()==Some("gemini-2")
                && observed.reasoning_effort.as_deref()==Some("Extra") && frame["method"]=="session/prompt")
        );
        assert!(
            matches!(&adapter.step(Input::Steer("Follow-up".into()))?[..],
            [Action::Write(frame)] if frame["id"]==8)
        );
    }
    Ok(())
}
