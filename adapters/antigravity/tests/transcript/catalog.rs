use super::{preferences::opened, *};
use superquinch_antigravity::models::Catalog;
use superquinch_harness::models::{Model, Step};

fn wire(input: Input) -> Result<Value, Error> {
    let Input::Frame(frame) = input else {
        return Err(Error::Protocol);
    };
    Ok(frame)
}

fn start() -> Result<Catalog, Error> {
    let (catalog, args, launch) = Catalog::start(CWD.into())?;
    assert_eq!(
        args,
        [
            "acp",
            "--process-per-session",
            "--sandbox",
            "--disable-telemetry"
        ]
    );
    assert_eq!(launch["method"], "initialize");
    assert_eq!(launch["id"], 1);
    assert_eq!(launch["params"]["protocolVersion"], 1);
    assert_eq!(launch["params"]["clientCapabilities"], json!({}));
    Ok(catalog)
}

fn create() -> Result<Catalog, Error> {
    let mut catalog = start()?;
    assert_eq!(
        catalog.step(wire(init(json!({"close":{}})))?)?,
        Step::Send(vec![json!({
            "jsonrpc":"2.0","id":2,"method":"session/new","params":{"cwd":CWD,"mcpServers":[]}
        })])
    );
    Ok(catalog)
}

fn closing(result: Value) -> Result<Catalog, Error> {
    let mut catalog = create()?;
    assert_eq!(
        catalog.step(wire(response(2, result))?)?,
        Step::Send(vec![json!({
            "jsonrpc":"2.0","id":4,"method":"session/close","params":{"sessionId":"ag-1"}
        })])
    );
    Ok(catalog)
}

#[test]
fn exports_only_published_ids_and_current_models_levels_after_closing() -> Result<(), Error> {
    let mut result = opened("gemini-2", "Extra");
    result["modes"]["currentModeId"] = json!("auto");
    result["private"] = json!("ignored");
    for close in [response(4, json!({})), error(4, -32002)] {
        let mut catalog = closing(result.clone())?;
        assert_eq!(
            catalog.step(wire(close)?)?,
            Step::Complete(vec![
                Model {
                    id: "gemini-1".into(),
                    efforts: vec![],
                    default_effort: None,
                    tiers: vec![],
                    is_default: false
                },
                Model {
                    id: "gemini-2".into(),
                    efforts: vec!["low".into(), "extra".into()],
                    default_effort: Some("extra".into()),
                    tiers: vec![],
                    is_default: true
                }
            ])
        );
        assert_eq!(
            catalog.step(wire(response(4, json!({})))?),
            Err(Error::Protocol)
        );
    }
    Ok(())
}

#[test]
fn discover_flat_models_without_assuming_effort_support() -> Result<(), Error> {
    let mut catalog = closing(json!({"sessionId":"ag-1","configOptions":[
        {"type":"select","id":"model","currentValue":"m","options":[{"value":"m","name":"Label"}]}
    ]}))?;
    assert_eq!(
        catalog.step(wire(response(4, json!({})))?)?,
        Step::Complete(vec![Model {
            id: "m".into(),
            efforts: vec![],
            default_effort: None,
            tiers: vec![],
            is_default: true
        }])
    );
    Ok(())
}

#[test]
fn no_session_without_close_support_and_no_results_on_uncertain_close() -> Result<(), Error> {
    for cwd in ["", "relative", "/bad\0cwd"] {
        assert!(Catalog::start(cwd.into()).is_err());
    }
    for caps in [json!({}), json!({"close":true})] {
        assert_eq!(start()?.step(wire(init(caps))?), Err(Error::Unsupported));
    }
    for input in [
        response(3, json!({})),
        response(4, json!({"error":"failed"})),
        error(4, -32603),
        Input::Frame(json!({"jsonrpc":"2.0","id":4,"result":{},"error":{"code":-32002}})),
    ] {
        let mut catalog = closing(opened("gemini-2", "Low"))?;
        assert!(catalog.step(wire(input)?).is_err());
        assert_eq!(
            catalog.step(wire(response(4, json!({})))?),
            Err(Error::Protocol)
        );
    }
    Ok(())
}

#[test]
fn rejects_permissions_tools_foreign_sessions_and_unexpected_frames() -> Result<(), Error> {
    for frame in [
        permission(9),
        json!({"jsonrpc":"2.0","id":2,"method":"fs/read_text_file","params":{}}),
        json!({"jsonrpc":"2.0","method":"authenticate"}),
        wire(update("ag-1", json!({"sessionUpdate":"tool_call"})))?,
        wire(response(2, json!({"sessionId":"invalid/id"})))?,
    ] {
        assert!(create()?.step(frame).is_err());
    }
    assert_eq!(
        create()?.step(wire(error(2, -32000))?),
        Err(Error::Authentication)
    );
    let mut catalog = create()?;
    let notice = update("ag-1", json!({"sessionUpdate":"available_commands_update"}));
    assert_eq!(catalog.step(wire(notice)?)?, Step::Send(vec![]));
    assert_eq!(
        catalog.step(wire(response(2, json!({"sessionId":"other"})))?),
        Err(Error::Protocol)
    );
    Ok(())
}

#[test]
fn invalid_config_is_closed_and_never_partially_returned() -> Result<(), Error> {
    let model =
        json!({"id":"model","type":"select","currentValue":"ok","options":[{"value":"ok"}]});
    for invalid in [
        json!({"cwd":"/another"}),
        json!({"additionalDirectories":["/another"]}),
        json!({"mcpServers":[{"name":"extra"}]}),
        json!({"configOptions":[model,model]}),
        json!({"configOptions":[model,{"id":"thought_level","type":"select","currentValue":"Low",
            "options":[{"value":"Low"},{"value":"low"}]}]}),
        json!({"configOptions":[{"id":"model","type":"select","currentValue":"ok","options":[
            {"value":"ok"},{"group":"g","options":[{"value":"also"}]}]}]}),
        json!({"configOptions":[{"id":"model","type":"select","currentValue":"ok","options":[
            {"group":"g","options":[{"value":"ok"}]},{"group":"g","options":[{"value":"also"}]}]}]}),
        json!({"configOptions":[{"id":"model","type":"select","currentValue":"ok","options":[
            {"value":"ok"},{"value":"/private/path"}]}]}),
        json!({"configOptions":[{"id":"model","type":"select","currentValue":"ok","options":[
            {"name":"ok","value":"other"}]}]}),
        json!({"configOptions":[{"id":"alias","category":"model","type":"select","currentValue":"ok",
            "options":[{"value":"ok"}]}]}),
        json!({"configOptions":[{"id":"model","type":"select","currentValue":"ok",
            "options":vec![json!({"value":"ok"});129]}]}),
    ] {
        let mut result = opened("gemini-2", "Low");
        for (key, value) in invalid.as_object().ok_or(Error::Protocol)? {
            result[key] = value.clone();
        }
        assert!(
            closing(result)?
                .step(wire(response(4, json!({})))?)
                .is_err()
        );
    }
    Ok(())
}
