use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};
use superquinch_harness::{Action, Error};

use crate::Actions;

const COMMAND: &str = "item/commandExecution/requestApproval";
const LIMIT: usize = 128;

/// Only a first, exact callback for a witnessed local command can reach the operator.
/// Keep at most one pending callback, and never replay an RPC ID or a prior decision.
#[derive(Default)]
pub(super) struct Approvals {
    commands: BTreeMap<String, String>,
    pending: Option<(Value, String)>,
}

impl Approvals {
    pub(super) fn started(&mut self, id: &str, item: &Value, cwd: &str) -> Result<(), Error> {
        if self.commands.len() >= LIMIT {
            return Err(Error::Limit);
        }
        if item["cwd"] == cwd
            && item["status"] == "inProgress"
            && local(&item["environmentId"])
            && let Some(command) = item["command"].as_str()
            && !command.trim().is_empty()
            && command.len() <= 4096
            && !command.chars().any(char::is_control)
        {
            self.commands.insert(id.to_owned(), command.to_owned());
        }
        Ok(())
    }

    pub(super) fn completed(&mut self, item: &str) -> Result<(), Error> {
        self.commands.remove(item);
        if self.pending.as_ref().is_some_and(|(_, id)| id == item) {
            return Err(Error::Protocol);
        }
        Ok(())
    }

    pub(super) fn unresolved(&self) -> bool {
        self.pending.is_some()
    }

    pub(super) fn resolved(&self, id: &Value) -> Result<(), Error> {
        // If another client cleared a request while the user was answering it, abort
        // the attempt. A late answer must never authorize a different request.
        if self
            .pending
            .as_ref()
            .is_some_and(|(pending, _)| pending == id)
        {
            return Err(Error::Denied);
        }
        Ok(())
    }

    pub(super) fn request(
        &mut self,
        method: &str,
        id: &Value,
        params: &Value,
        cwd: &str,
    ) -> Actions {
        if method != COMMAND {
            return refuse(method, id);
        }
        let item = params["itemId"].as_str().ok_or(Error::Protocol)?;
        let Some(command) = self.commands.remove(item) else {
            return refuse(method, id);
        };
        if self.pending.is_some()
            || params["command"] != command
            || params["cwd"] != cwd
            || !local(&params["environmentId"])
            || params.get("kind").is_some_and(|kind| kind != "command")
            || [
                "approvalId",
                "networkApprovalContext",
                "additionalPermissions",
                "proposedNetworkPolicyAmendments",
                "proposedExecpolicyAmendment",
            ]
            .iter()
            .any(|key| !params[key].is_null())
            || params.get("availableDecisions").is_some_and(|v| {
                v.as_array()
                    .is_none_or(|values| !values.iter().any(|v| v == "accept"))
            })
        {
            return refuse(method, id);
        }
        self.pending = Some((id.clone(), item.to_owned()));
        Ok(vec![Action::Approval {
            tool: "commandExecution".into(),
            arguments: json!({
                "command":command, "cwd":cwd, "itemId":item, "threadId":params["threadId"],
                "turnId":params["turnId"]
            }),
        }])
    }

    pub(super) fn permit(&mut self, allow: bool) -> Result<Action, Error> {
        let (id, _) = self.pending.take().ok_or(Error::Unsupported)?;
        let decision = if allow { "accept" } else { "decline" };
        Ok(Action::Write(
            json!({"id":id,"result":{"decision":decision}}),
        ))
    }
}

fn local(environment: &Value) -> bool {
    environment.is_null() || environment == "local"
}

pub(super) fn record(seen: &mut BTreeSet<String>, id: &Value) -> Result<(), Error> {
    if seen.len() >= LIMIT {
        return Err(Error::Limit);
    }
    let valid = id.is_i64()
        || id
            .as_str()
            .is_some_and(|v| (1..=128).contains(&v.len()) && !v.chars().any(char::is_control));
    if !valid || !seen.insert(id.to_string()) {
        return Err(Error::Protocol);
    }
    Ok(())
}

pub(super) fn refuse(method: &str, id: &Value) -> Actions {
    let result = match method {
        COMMAND | "item/fileChange/requestApproval" => json!({"decision":"decline"}),
        "item/permissions/requestApproval" => json!({"permissions":{},"scope":"turn"}),
        "mcpServer/elicitation/request" => json!({"action":"decline","content":null}),
        _ => {
            return Ok(vec![Action::Write(json!({
                "id":id, "error":{"code":-32601,"message":"Unsupported client method"}
            }))]);
        }
    };
    Ok(vec![Action::Write(json!({"id":id,"result":result}))])
}
