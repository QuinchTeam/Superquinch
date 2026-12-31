//! Account-scoped discovery. This connection cannot create a thread, sign
//! in, accept a server request or install team tools.

use super::{
    Action, Adapter, BTreeSet, Codex, Error, INITIALIZE, Input, Operation, Start, Value, json,
    setting,
};

const ACCOUNT: u64 = INITIALIZE + 1;
const GATEWAY: u64 = ACCOUNT + 1;
const PAGE_SIZE: usize = 16;
const MAX_PAGES: usize = 8;

use superquinch_harness::models::{Model, Step};

fn options(entries: &Value, field: &str) -> Result<Vec<String>, Error> {
    let entries = entries.as_array().ok_or(Error::Protocol)?;
    if entries.len() > 16 {
        return Err(Error::Limit);
    }
    let mut ids = Vec::new();
    for entry in entries {
        let id = setting(&entry[field]).ok_or(Error::Protocol)?;
        if ids.contains(&id) {
            return Err(Error::Protocol);
        }
        ids.push(id);
    }
    Ok(ids)
}

fn parse(row: &Value) -> Result<Model, Error> {
    let efforts = options(&row["supportedReasoningEfforts"], "reasoningEffort")?;
    let default_effort = setting(&row["defaultReasoningEffort"]).ok_or(Error::Protocol)?;
    Ok(Model {
        id: setting(&row["model"]).ok_or(Error::Protocol)?,
        default_effort: efforts.contains(&default_effort).then_some(default_effort),
        efforts,
        tiers: row
            .get("serviceTiers")
            .map(|v| options(v, "id"))
            .transpose()?
            .unwrap_or_default(),
        is_default: row["isDefault"].as_bool().ok_or(Error::Protocol)?,
    })
}

/// Each response must match the one outstanding request. Only a complete
/// traversal supplies a catalog. Errors never expose partial pages.
pub struct Catalog {
    expected: u64,
    cursors: BTreeSet<String>,
    models: Vec<Model>,
}

impl Catalog {
    /// Reuse the pinned read-only app-server arguments and initial handshake.
    /// The regular adapter is never advanced into thread discovery.
    pub fn start(cwd: String) -> Result<(Self, Vec<String>, Value), Error> {
        let mut codex = Codex::new(Start {
            cwd,
            operation: Operation::List,
        });
        let args = codex.args()?;
        let launch = codex.step(Input::Launch)?;
        let [Action::Write(init)] = launch.as_slice() else {
            return Err(Error::Protocol);
        };
        Ok((
            Self {
                expected: INITIALIZE,
                cursors: BTreeSet::new(),
                models: Vec::new(),
            },
            args,
            init.clone(),
        ))
    }

    pub fn step(&mut self, frame: Value) -> Result<Step, Error> {
        let expected = std::mem::take(&mut self.expected);
        if expected == 0 || !frame.is_object() || frame.get("error").is_some() {
            return Err(Error::Protocol);
        }
        if let Some(method) = frame.get("method") {
            if frame.get("id").is_some() || frame.get("result").is_some() {
                return Err(Error::Denied);
            }
            let initial_account = expected <= ACCOUNT
                && method == "account/updated"
                && frame["params"]["authMode"] == "chatgpt";
            if !super::passive_setup_notice(&frame) && !initial_account {
                return Err(Error::Denied);
            }
            self.expected = expected;
            return Ok(Step::Send(Vec::new()));
        }
        let result = &frame["result"];
        if frame["id"].as_u64() != Some(expected) || !result.is_object() {
            return Err(Error::Protocol);
        }
        let id = expected + 1;
        let requests = match expected {
            INITIALIZE => {
                if result["userAgent"]
                    .as_str()
                    .is_none_or(|s| s.trim().is_empty())
                {
                    return Err(Error::Protocol);
                }
                vec![
                    json!({"method":"initialized","params":{}}),
                    json!({"id":id,"method":"account/read","params":{"refreshToken":false}}),
                ]
            }
            ACCOUNT => {
                if result["requiresOpenaiAuth"] != true || result["account"]["type"] != "chatgpt" {
                    return Err(Error::Authentication);
                }
                vec![json!({"id":id,"method":"account/gatewayOAuth/read","params":{}})]
            }
            GATEWAY => {
                if result["required"] != false
                    || !result["error"].is_null()
                    || !result["status"].is_null()
                {
                    return Err(Error::Denied);
                }
                vec![page(id, None)]
            }
            _ => match self.append(result)? {
                Some(cursor) => vec![page(id, Some(cursor))],
                None => return Ok(Step::Complete(std::mem::take(&mut self.models))),
            },
        };
        self.expected = id;
        Ok(Step::Send(requests))
    }

    fn append<'a>(&mut self, result: &'a Value) -> Result<Option<&'a str>, Error> {
        let rows = result["data"].as_array().ok_or(Error::Protocol)?;
        if rows.len() > PAGE_SIZE {
            return Err(Error::Limit);
        }
        for row in rows {
            if row["hidden"].as_bool().ok_or(Error::Protocol)? {
                continue;
            }
            let model = parse(row)?;
            if self
                .models
                .iter()
                .any(|m| m.id == model.id || (m.is_default && model.is_default))
            {
                return Err(Error::Protocol);
            }
            self.models.push(model);
        }
        if result["nextCursor"].is_null() {
            return Ok(None);
        }
        let cursor = result["nextCursor"]
            .as_str()
            .filter(|v| !v.is_empty() && v.len() <= 2048 && !v.chars().any(char::is_control))
            .ok_or(Error::Protocol)?;
        if self.cursors.len() + 1 >= MAX_PAGES || !self.cursors.insert(cursor.to_owned()) {
            return Err(Error::Limit);
        }
        Ok(Some(cursor))
    }
}

fn page(id: u64, cursor: Option<&str>) -> Value {
    let mut params = json!({"limit":PAGE_SIZE,"includeHidden":false});
    if let Some(value) = cursor {
        params["cursor"] = json!(value);
    }
    json!({"id":id,"method":"model/list","params":params})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn initialized() -> Catalog {
        let (mut catalog, args, init) = Catalog::start("/project".into()).unwrap();
        assert_eq!(args[0], "app-server");
        assert_eq!(init["method"], "initialize");
        assert_eq!(init["params"]["capabilities"]["experimentalApi"], false);
        let next = catalog
            .step(json!({"id":1,"result":{"userAgent":"fixture"}}))
            .unwrap();
        assert_eq!(
            next,
            Step::Send(vec![
                json!({"method":"initialized","params":{}}),
                json!({"id":2,"method":"account/read","params":{"refreshToken":false}}),
            ])
        );
        catalog
    }

    fn authenticated() -> Catalog {
        let mut catalog = initialized();
        let next = catalog
            .step(json!({"id":2,"result":{
                "requiresOpenaiAuth":true,"account":{"type":"chatgpt","email":"private"}
            }}))
            .unwrap();
        assert_eq!(
            next,
            Step::Send(vec![
                json!({"id":3,"method":"account/gatewayOAuth/read","params":{}})
            ])
        );
        catalog
    }

    fn listing() -> Catalog {
        let mut catalog = authenticated();
        let next = catalog
            .step(json!({"id":3,"result":{
                "providerId":"openai","providerName":"OpenAI","required":false
            }}))
            .unwrap();
        assert_eq!(next, Step::Send(vec![page(4, None)]));
        catalog
    }

    fn row() -> Value {
        json!({
            "id":"internal","model":"test-1.0","displayName":"private","hidden":false,
            "supportedReasoningEfforts":[{"reasoningEffort":"low"},{"reasoningEffort":"high"}],
            "defaultReasoningEffort":"low","serviceTiers":[{"id":"priority","description":"private"}],
            "isDefault":true
        })
    }

    #[test]
    fn visible_models_use_slugs_and_advertised_options_only() {
        let mut catalog = listing();
        let next = catalog
            .step(json!({"id":4,"result":{
                "data":[{"hidden":true},row()],"nextCursor":"opaque+/=="
            }}))
            .unwrap();
        assert_eq!(next, Step::Send(vec![page(5, Some("opaque+/=="))]));
        let experimental = json!({
            "hidden":false,"isDefault":false,"model":"other","supportedReasoningEfforts":[],
            "defaultReasoningEffort":"medium","additionalSpeedTiers":["fast"]
        });
        let step = catalog
            .step(json!({"id":5,"result":{"data":[experimental]}}))
            .unwrap();
        assert_eq!(
            step,
            Step::Complete(vec![
                Model {
                    id: "test-1.0".into(),
                    efforts: vec!["low".into(), "high".into()],
                    default_effort: Some("low".into()),
                    tiers: vec!["priority".into()],
                    is_default: true
                },
                Model {
                    id: "other".into(),
                    efforts: vec![],
                    default_effort: None,
                    tiers: vec![],
                    is_default: false
                },
            ])
        );
        assert!(catalog.step(json!({"id":6,"result":{"data":[]}})).is_err());
    }

    #[test]
    fn no_login_gateway_server_request_or_account_change_is_allowed() {
        for account in [
            Value::Null,
            json!({"type":"apiKey"}),
            json!({"type":"amazonBedrock"}),
        ] {
            assert_eq!(
                initialized().step(json!({"id":2,"result":{
                    "requiresOpenaiAuth":true,"account":account
                }})),
                Err(Error::Authentication)
            );
        }
        assert!(
            authenticated()
                .step(json!({"id":3,"result":{"required":true}}))
                .is_err()
        );
        for frame in [
            json!({"id":4,"method":"account/chatgptAuthTokens/refresh","params":{}}),
            json!({"method":"account/updated","params":{"authMode":"chatgpt"}}),
            json!({"id":0,"method":"remoteControl/status/changed","params":{"status":"disabled"}}),
            json!({"method":"remoteControl/status/changed","params":{"status":"connected"}}),
            json!({"method":"configWarning","params":{}}),
            json!({"id":4,"error":{"message":"private"},"result":{"data":[]}}),
            json!({"id":5,"result":{"data":[]}}),
        ] {
            let mut catalog = listing();
            assert!(catalog.step(frame).is_err());
            assert!(catalog.step(json!({"id":4,"result":{"data":[]}})).is_err());
        }
    }

    #[test]
    fn malformed_or_incomplete_pages_never_produce_partial_results() {
        let mut malformed = row();
        malformed["model"] = json!("untrusted/value");
        for rows in [
            vec![malformed],
            vec![row(), row()],
            vec![row(); PAGE_SIZE + 1],
        ] {
            assert!(
                listing()
                    .step(json!({"id":4,"result":{"data":rows}}))
                    .is_err()
            );
        }
        let mut catalog = listing();
        catalog
            .step(json!({"id":4,"result":{"data":[row()],"nextCursor":"a"}}))
            .unwrap();
        assert_eq!(
            catalog.step(json!({"id":5,"result":{"data":[],"nextCursor":"a"}})),
            Err(Error::Limit)
        );
    }
}
