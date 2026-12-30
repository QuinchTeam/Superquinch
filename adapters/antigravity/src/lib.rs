//! One Antigravity CLI conversation or discovery page over ACP v1.
//! The host owns process supervision, trust, profile binding and request policy.
#![forbid(unsafe_code)]

mod permission;
mod turn;

use std::collections::BTreeSet;

use serde_json::{Value, json};
use superquinch_harness::{
    Action, Adapter, Capabilities, Error, Input, Operation, Start, valid_id,
};

use turn::Turn;

type Actions = Result<Vec<Action>, Error>;

// RPC IDs are per connection. Steering uses a separate sequence.
const INIT: u64 = 1;
const SETUP: u64 = 2;
const PROMPT: u64 = 3;
const CLOSE: u64 = 4;
const MODE: u64 = 5;
const FIRST_STEER: u64 = 6;

enum Stage {
    Ready,
    Initializing,
    Opening,
    Selecting(String),
    Listing,
    Active(Box<Turn>),
    Closing {
        outcome: Result<Action, Error>,
        steer: Option<u64>,
    },
    Finished,
}

/// Each instance owns one ACP transport and at most one active session.
pub struct Antigravity {
    start: Start,
    stage: Stage,
    close: bool,
}

impl Antigravity {
    pub fn new(start: Start) -> Self {
        Self {
            start,
            stage: Stage::Ready,
            close: false,
        }
    }

    fn preflight(&self) -> Result<(), Error> {
        if let Operation::Prompt { text, resume } = &self.start.operation {
            plain_text(text)?;
            if let Some(id) = resume {
                native(id)?;
            }
        }
        Ok(())
    }

    fn initialize(&mut self) -> Actions {
        if !matches!(self.stage, Stage::Ready) {
            return Err(Error::Protocol);
        }
        self.preflight()?;
        self.stage = Stage::Initializing;
        Ok(vec![request(
            INIT,
            "initialize",
            json!({
                "protocolVersion": 1,
                "clientCapabilities": {"subagents":{}},
                "clientInfo": {"name":"superquinch","version":env!("CARGO_PKG_VERSION")}
            }),
        )])
    }

    fn negotiate(&mut self, result: &Value) -> Actions {
        if result["protocolVersion"] != 1 {
            return Err(Error::Unsupported);
        }
        if !result["agentCapabilities"].is_object() {
            return Err(Error::Protocol);
        }
        let methods = &result["agentCapabilities"]["sessionCapabilities"];
        self.close = methods["close"].is_object();
        let caps = Capabilities {
            list: methods["list"].is_object(),
            resume: methods["resume"].is_object(),
            // The adapter accepts these documented updates. Actual observations remain optional.
            usage: true,
            children: true,
            steer: true,
            interrupt: true,
            approvals: true,
        };
        let cwd = &self.start.cwd;
        let (stage, setup) = match &self.start.operation {
            Operation::List if caps.list => (
                Stage::Listing,
                request(SETUP, "session/list", json!({"cwd":cwd})),
            ),
            Operation::Prompt {
                resume: Some(id), ..
            } if caps.resume => (
                Stage::Opening,
                request(
                    SETUP,
                    "session/resume",
                    json!({"sessionId":id, "cwd":cwd, "mcpServers":[]}),
                ),
            ),
            Operation::Prompt { resume: None, .. } => (
                Stage::Opening,
                request(SETUP, "session/new", json!({"cwd":cwd,"mcpServers":[]})),
            ),
            _ => return Err(Error::Unsupported),
        };
        self.stage = stage;
        Ok(vec![Action::Negotiated(caps), setup])
    }

    fn opened(&mut self, result: &Value) -> Actions {
        let Operation::Prompt { resume, .. } = &self.start.operation else {
            return Err(Error::Protocol);
        };
        if result.get("cwd").is_some_and(|cwd| cwd != &self.start.cwd) || extra_roots(result) {
            return Err(Error::Denied);
        }
        let id = match resume {
            Some(id) if result.get("sessionId").is_some_and(|echo| echo != id) => {
                return Err(Error::Protocol);
            }
            Some(id) => id,
            None => native(result["sessionId"].as_str().ok_or(Error::Protocol)?)?,
        };
        // CLI may start in Auto on personal accounts. No prompt reaches that mode.
        match mode(result)? {
            Some("default") => self.begin(id.to_owned()),
            Some("auto" | "accept-edits")
                if result["modes"]["availableModes"]
                    .as_array()
                    .is_some_and(|modes| modes.iter().any(|mode| mode["id"] == "default")) =>
            {
                self.stage = Stage::Selecting(id.to_owned());
                Ok(vec![request(
                    MODE,
                    "session/set_mode",
                    json!({"sessionId":id, "modeId":"default"}),
                )])
            }
            _ => Err(Error::Denied),
        }
    }

    fn begin(&mut self, id: String) -> Actions {
        let Operation::Prompt { text, .. } = &self.start.operation else {
            return Err(Error::Protocol);
        };
        let turn = Turn::new(&id);
        let prompt = turn.prompt(PROMPT, text);
        self.stage = Stage::Active(Box::new(turn));
        Ok(vec![Action::Bound(id), prompt])
    }

    fn listed(&self, result: &Value) -> Actions {
        let rows = result["sessions"].as_array().ok_or(Error::Protocol)?;
        let mut ids = Vec::new();
        let mut seen = BTreeSet::new();
        for row in rows {
            if row["cwd"] != self.start.cwd || extra_roots(row) {
                continue;
            }
            let id = native(row["sessionId"].as_str().ok_or(Error::Protocol)?)?;
            if seen.insert(id) {
                ids.push(id.to_owned());
            }
            if ids.len() == 64 {
                break;
            }
        }
        Ok(vec![Action::Listed(ids)])
    }

    fn frame(&mut self, frame: Value) -> Actions {
        if frame["jsonrpc"] != "2.0" || matches!(self.stage, Stage::Ready | Stage::Finished) {
            return Err(Error::Protocol);
        }
        if let Some(method) = frame.get("method") {
            if frame.get("result").is_some() || frame.get("error").is_some() {
                return Err(Error::Protocol);
            }
            return self.incoming(
                method.as_str().ok_or(Error::Protocol)?,
                frame.get("id"),
                &frame["params"],
            );
        }

        let id = frame["id"].as_u64().ok_or(Error::Protocol)?;
        let result = match (frame.get("result"), frame.get("error")) {
            (Some(result), None) if result.is_object() => result,
            (None, Some(error)) => match error["code"].as_i64().ok_or(Error::Protocol)? {
                -32000 => return Err(Error::Authentication),
                -32601 => return Err(Error::Unsupported),
                // ACP close is idempotent. An already absent session counts as closed.
                -32002 if id == CLOSE && matches!(self.stage, Stage::Closing { .. }) => {
                    &Value::Null
                }
                _ => return Err(Error::Failed),
            },
            _ => return Err(Error::Protocol),
        };
        match (&mut self.stage, id) {
            (Stage::Initializing, INIT) => self.negotiate(result),
            (Stage::Listing, SETUP) => self.listed(result),
            (Stage::Opening, SETUP) => self.opened(result),
            (Stage::Selecting(session), MODE) => {
                if mode(result)?.is_some_and(|m| m != "default") {
                    return Err(Error::Denied);
                }
                let id = std::mem::take(session);
                self.begin(id)
            }
            (Stage::Active(turn), PROMPT) => {
                let outcome = turn.stop(result);
                if !self.close {
                    return Ok(vec![outcome?]);
                }
                let close = request(CLOSE, "session/close", json!({"sessionId":turn.id}));
                self.stage = Stage::Closing {
                    outcome,
                    steer: turn.steer,
                };
                Ok(vec![close])
            }
            (Stage::Closing { .. }, CLOSE) => {
                let Stage::Closing { outcome, .. } =
                    std::mem::replace(&mut self.stage, Stage::Finished)
                else {
                    return Err(Error::Protocol);
                };
                Ok(vec![outcome?])
            }
            (Stage::Active(turn), _) if turn.steer == Some(id) => {
                turn.steer = None;
                if !turn.cancelling && result["stopReason"] == "end_turn" {
                    return Ok(vec![Action::Steered]);
                }
                Ok(Vec::new())
            }
            (Stage::Closing { steer, .. }, _) if *steer == Some(id) => {
                *steer = None;
                Ok(Vec::new())
            }
            _ => Err(Error::Protocol),
        }
    }

    fn incoming(&mut self, method: &str, id: Option<&Value>, params: &Value) -> Actions {
        if let Some(id) = id {
            if !(id.is_i64() || id.is_u64() || id.as_str().is_some_and(|s| s.len() <= 128)) {
                return Err(Error::Protocol);
            }
            if method == "session/request_permission" {
                return match &mut self.stage {
                    Stage::Active(turn) => turn.permission(id, params),
                    _ => Ok(vec![permission::cancelled(id)]),
                };
            }
            // No client filesystem, terminal, credential or arbitrary extension methods.
            return Ok(vec![Action::Write(json!({"jsonrpc":"2.0","id":id,
                "error":{"code":-32601,"message":"Method not found"}}))]);
        }
        if method == "session/update" {
            if let Stage::Active(turn) = &mut self.stage {
                return turn.update(params, &self.start.cwd);
            }
            let update = &params["update"];
            if let Stage::Selecting(session) = &self.stage
                && params["sessionId"] == *session
            {
                match update["sessionUpdate"].as_str() {
                    Some("current_mode_update") if update["currentModeId"] == "default" => {
                        return Ok(Vec::new());
                    }
                    Some("config_option_update") if mode(update)? == Some("default") => {
                        return Ok(Vec::new());
                    }
                    _ => {}
                }
            }
            // Command advertisements can arrive before the setup response.
            if !matches!(
                params["update"]["sessionUpdate"].as_str(),
                Some("available_commands_update" | "session_info_update")
            ) {
                return Err(Error::Protocol);
            }
        }
        Ok(Vec::new())
    }
}

impl Adapter for Antigravity {
    fn args(&self) -> Result<Vec<String>, Error> {
        self.preflight()?;
        Ok([
            "acp",
            "--process-per-session",
            "--sandbox",
            "--disable-telemetry",
        ]
        .into_iter()
        .map(String::from)
        .collect())
    }

    fn step(&mut self, input: Input) -> Actions {
        let result = match input {
            Input::Launch => self.initialize(),
            Input::Frame(frame) => self.frame(frame),
            Input::Eof => Err(Error::Protocol),
            control => match &mut self.stage {
                Stage::Active(turn) => return turn.control(control),
                _ => return Err(Error::Unsupported),
            },
        };
        if matches!(
            result.as_deref(),
            Err(_) | Ok([Action::Complete(_) | Action::Interrupted | Action::Listed(_)])
        ) {
            self.stage = Stage::Finished;
        }
        result
    }
}

fn request(id: u64, method: &str, params: Value) -> Action {
    Action::Write(json!({"jsonrpc":"2.0", "id":id, "method":method, "params":params}))
}

fn native(value: &str) -> Result<&str, Error> {
    valid_id(value).then_some(value).ok_or(Error::Protocol)
}

fn plain_text(value: &str) -> Result<(), Error> {
    // ACP can dispatch a leading slash as a native CLI command instead of a turn.
    if value.trim().is_empty() || value.trim_start().starts_with('/') {
        return Err(Error::Denied);
    }
    Ok(())
}

fn extra_roots(value: &Value) -> bool {
    !value["additionalDirectories"].is_null()
        && !value["additionalDirectories"]
            .as_array()
            .is_some_and(Vec::is_empty)
}

fn mode(value: &Value) -> Result<Option<&str>, Error> {
    let mut selected = if value["modes"].is_null() {
        None
    } else {
        Some(
            value["modes"]["currentModeId"]
                .as_str()
                .ok_or(Error::Protocol)?,
        )
    };
    if !value["configOptions"].is_null() {
        let options = value["configOptions"].as_array().ok_or(Error::Protocol)?;
        for opt in options
            .iter()
            .filter(|opt| opt["id"] == "mode" || opt["category"] == "mode")
        {
            let current = opt["currentValue"].as_str().ok_or(Error::Protocol)?;
            if selected
                .replace(current)
                .is_some_and(|other| other != current)
            {
                return Err(Error::Denied);
            }
        }
    }
    Ok(selected)
}
