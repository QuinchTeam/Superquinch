//! Explicit discovery creates and closes one ACP session and may leave history.
//! There is no prompt, mode change, client capability or permission handler.

use serde_json::{Value, json};
use superquinch_harness::{
    Adapter, Error, Operation, Start,
    models::{Model, Step},
};

use crate::{
    Antigravity, CLOSE, INIT, SETUP, initialize, mode, native, options::Options, rpc, rpc_result,
    scope,
};

pub struct Catalog {
    cwd: String,
    expected: u64,
    session: Option<String>,
    result: Result<Vec<Model>, Error>,
}

impl Catalog {
    pub fn start(cwd: String) -> Result<(Self, Vec<String>, Value), Error> {
        if !cwd.starts_with('/') && !std::path::Path::new(&cwd).is_absolute() {
            return Err(Error::Denied);
        }
        let args = Antigravity::new(Start {
            cwd: cwd.clone(),
            operation: Operation::List,
        })
        .args()?;
        Ok((
            Self {
                cwd,
                expected: INIT,
                session: None,
                result: Err(Error::Protocol),
            },
            args,
            initialize(json!({})),
        ))
    }

    pub fn step(&mut self, frame: Value) -> Result<Step, Error> {
        let expected = std::mem::take(&mut self.expected);
        if expected == 0 || frame["jsonrpc"] != "2.0" {
            return Err(Error::Protocol);
        }
        if let Some(method) = frame.get("method") {
            let params = &frame["params"];
            if expected == INIT
                || method != "session/update"
                || frame.get("id").is_some()
                || frame.get("result").is_some()
                || frame.get("error").is_some()
                || !matches!(
                    params["update"]["sessionUpdate"].as_str(),
                    Some("available_commands_update" | "session_info_update")
                )
            {
                return Err(Error::Denied);
            }
            scope(params, &self.cwd)?;
            scope(&params["update"], &self.cwd)?;
            self.bind(params)?;
            self.expected = expected;
            return Ok(Step::Send(Vec::new()));
        }
        if frame["id"].as_u64() != Some(expected) {
            return Err(Error::Protocol);
        }
        let result = rpc_result(&frame, expected == CLOSE)?;
        match expected {
            INIT => {
                if result["protocolVersion"] != 1
                    || !result["agentCapabilities"]["sessionCapabilities"]["close"].is_object()
                {
                    return Err(Error::Unsupported);
                }
                self.expected = SETUP;
                Ok(Step::Send(vec![rpc(
                    SETUP,
                    "session/new",
                    json!({"cwd":self.cwd,"mcpServers":[]}),
                )]))
            }
            SETUP => {
                self.bind(result)?;
                // A correlated session should still be closed if its options are malformed.
                self.result = scope(result, &self.cwd)
                    .and_then(|_| mode(result))
                    .and_then(|_| Options::parse(result))
                    .and_then(Options::models);
                self.expected = CLOSE;
                Ok(Step::Send(vec![rpc(
                    CLOSE,
                    "session/close",
                    json!({"sessionId":self.session}),
                )]))
            }
            CLOSE
                if result.is_null()
                    || result.as_object().is_some_and(|obj| {
                        obj.is_empty() || (obj.len() == 1 && result["_meta"].is_object())
                    }) =>
            {
                self.complete()
            }
            _ => Err(Error::Protocol),
        }
    }

    fn bind(&mut self, value: &Value) -> Result<(), Error> {
        let id = native(value["sessionId"].as_str().ok_or(Error::Protocol)?)?;
        if self.session.as_ref().is_some_and(|old| old != id) {
            return Err(Error::Protocol);
        }
        self.session = Some(id.into());
        Ok(())
    }

    fn complete(&mut self) -> Result<Step, Error> {
        std::mem::replace(&mut self.result, Err(Error::Protocol)).map(Step::Complete)
    }
}
