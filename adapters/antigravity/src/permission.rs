//! A choice belongs to exactly one request and cannot become a remembered grant.
use std::collections::BTreeSet;

use serde_json::{Value, json};
use superquinch_harness::{Action, Error, valid_id};

use crate::Actions;

#[derive(Default)]
pub(super) struct Permissions {
    used: BTreeSet<String>,
    open: Option<Choice>,
}

struct Choice {
    rpc_id: Value,
    call_id: String,
    allow: String,
    reject: String,
}

impl Permissions {
    pub(super) fn request(&mut self, id: &Value, params: &Value, eligible: bool) -> Actions {
        if self.used.len() == 128 {
            return Err(Error::Limit);
        }
        if !self.used.insert(id.to_string()) {
            return Err(Error::Protocol);
        }
        let tool = &params["toolCall"];
        let call_id = tool["toolCallId"].as_str().filter(|v| valid_id(v));
        let name = tool["name"].as_str().filter(|v| valid_id(v));
        let Some((allow, reject)) = options(&params["options"]) else {
            return Ok(vec![cancelled(id)]);
        };
        let (Some(call_id), Some(name), true) = (
            call_id,
            name,
            eligible && self.open.is_none() && tool["rawInput"].is_object(),
        ) else {
            return Ok(vec![selected(id, reject)]);
        };
        self.open = Some(Choice {
            rpc_id: id.clone(),
            call_id: call_id.into(),
            allow: allow.into(),
            reject: reject.into(),
        });
        Ok(vec![Action::Approval {
            tool: name.into(),
            arguments: json!({"toolCallId":call_id,"rawInput":tool["rawInput"]}),
        }])
    }

    pub(super) fn pending(&self) -> bool {
        self.open.is_some()
    }

    pub(super) fn check_update(&self, update: &Value) -> Result<(), Error> {
        let id = update["toolCallId"].as_str().ok_or(Error::Protocol)?;
        if self
            .open
            .as_ref()
            .is_some_and(|choice| choice.call_id == id)
        {
            // An updated tool call cannot inherit a grant requested for an earlier snapshot.
            return Err(Error::Denied);
        }
        Ok(())
    }

    pub(super) fn answer(&mut self, grant: bool) -> Actions {
        let choice = self.open.take().ok_or(Error::Unsupported)?;
        let option = if grant { &choice.allow } else { &choice.reject };
        Ok(vec![selected(&choice.rpc_id, option)])
    }

    pub(super) fn cancel(&mut self) -> Option<Action> {
        self.open.take().map(|choice| cancelled(&choice.rpc_id))
    }
}

fn options(value: &Value) -> Option<(&str, &str)> {
    let mut allow = None;
    let mut reject = None;
    let mut seen = BTreeSet::new();
    for option in value.as_array()? {
        let id = option["optionId"].as_str().filter(|id| valid_id(id))?;
        if !seen.insert(id) {
            return None;
        }
        // ACP kind is only a hint. Refuse ambiguous, conflicting or unrecognized scopes.
        let name = option["name"].as_str()?.to_ascii_lowercase();
        match (option["kind"].as_str()?, name.as_str()) {
            ("allow_once", "allow" | "allow once") if allow.is_none() => allow = Some(id),
            ("reject_once", "reject" | "reject once" | "deny" | "deny once")
                if reject.is_none() =>
            {
                reject = Some(id)
            }
            ("allow_once" | "reject_once", _) => return None,
            _ => {}
        }
    }
    Some((allow?, reject?))
}

fn selected(id: &Value, option: &str) -> Action {
    Action::Write(json!({"jsonrpc":"2.0","id":id,
        "result":{"outcome":{"outcome":"selected","optionId":option}}}))
}

pub(super) fn cancelled(id: &Value) -> Action {
    Action::Write(json!({"jsonrpc":"2.0","id":id,"result":{"outcome":{"outcome":"cancelled"}}}))
}
