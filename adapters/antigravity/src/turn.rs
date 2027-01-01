use std::collections::BTreeMap;

use serde_json::{Value, json};
use superquinch_harness::{Action, Error, Input, MAX_TEXT, valid_id};

use crate::{Actions, FIRST_DYNAMIC, mode, native, permission::Permissions, request};

pub(super) struct Turn {
    pub(super) id: String,
    pub(super) cancelling: bool,
    pub(super) steer: Option<u64>,
    next: u64,
    output: String,
    children: BTreeMap<String, String>,
    permissions: Permissions,
}

impl Turn {
    pub(super) fn new(id: &str) -> Self {
        Self {
            id: id.to_owned(),
            cancelling: false,
            steer: None,
            next: FIRST_DYNAMIC,
            output: String::new(),
            children: BTreeMap::new(),
            permissions: Permissions::default(),
        }
    }

    pub(super) fn request_id(&mut self) -> Result<u64, Error> {
        let id = self.next;
        self.next = id.checked_add(1).ok_or(Error::Limit)?;
        Ok(id)
    }

    pub(super) fn prompt(&self, id: u64, text: &str) -> Action {
        request(
            id,
            "session/prompt",
            json!({
                "sessionId":self.id, "prompt":[{"type":"text","text":text}]
            }),
        )
    }

    pub(super) fn permission(&mut self, id: &Value, params: &Value) -> Actions {
        if self.cancelling {
            return Ok(vec![crate::permission::cancelled(id)]);
        }
        self.permissions
            .request(id, params, params["sessionId"] == self.id)
    }

    pub(super) fn control(&mut self, control: Input) -> Actions {
        match control {
            Input::Cancel if self.cancelling => Ok(Vec::new()),
            Input::Cancel => {
                self.cancelling = true;
                let mut actions = vec![Action::Write(json!({
                    "jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":self.id}
                }))];
                actions.extend(self.permissions.cancel());
                Ok(actions)
            }
            Input::Permit(grant) => self.permissions.answer(grant),
            Input::Steer(text)
                if !self.cancelling
                    && self.steer.is_none()
                    && !self.permissions.pending()
                    && text.len() <= MAX_TEXT =>
            {
                crate::plain_text(&text)?;
                let id = self.request_id()?;
                self.steer = Some(id);
                Ok(vec![self.prompt(id, &text)])
            }
            _ => Err(Error::Unsupported),
        }
    }

    pub(super) fn update(&mut self, params: &Value) -> Actions {
        let source = params["sessionId"].as_str().ok_or(Error::Protocol)?;
        if source != self.id && !self.children.contains_key(source) {
            return Err(Error::Protocol);
        }
        let update = &params["update"];
        let kind = update["sessionUpdate"].as_str().ok_or(Error::Protocol)?;
        if kind == "subagent_update" {
            return self.child(source, update);
        }
        if (kind == "current_mode_update" && update["currentModeId"] != "default")
            || (kind == "config_option_update" && mode(update)?.is_some_and(|m| m != "default"))
        {
            return Err(Error::Denied);
        }
        if kind == "config_option_update" && update["configOptions"].is_array() {
            let settings = crate::settings(update);
            if source == self.id {
                return Ok(vec![Action::Settings(settings)]);
            }
            return Ok(vec![Action::Child {
                id: source.into(),
                spawned: false,
                parent_id: self.children.get(source).cloned(),
                status: None,
                settings: Some(settings),
            }]);
        }
        if source != self.id {
            // Never splice a child's text or usage into its parent's result.
            return Ok(Vec::new());
        }
        match kind {
            "agent_message_chunk" => {
                if update["content"]["type"] != "text" {
                    return Err(Error::Protocol);
                }
                let text = update["content"]["text"].as_str().ok_or(Error::Protocol)?;
                if text.len() > MAX_TEXT - self.output.len() {
                    return Err(Error::Limit);
                }
                self.output.push_str(text);
                Ok(vec![Action::Delta(text.to_owned())])
            }
            "usage_update" => Ok(vec![Action::ContextUsage {
                used: update["used"].as_u64().ok_or(Error::Protocol)?,
                size: update["size"].as_u64().ok_or(Error::Protocol)?,
            }]),
            "tool_call" | "tool_call_update" => {
                self.permissions.check_update(update)?;
                let name = update["name"]
                    .as_str()
                    .or(update["kind"].as_str())
                    .filter(|n| valid_id(n))
                    .unwrap_or("unknown");
                let status = update["status"]
                    .as_str()
                    .filter(|s| {
                        matches!(
                            *s,
                            "pending" | "in_progress" | "completed" | "failed" | "cancelled"
                        )
                    })
                    .unwrap_or("unknown");
                Ok(vec![Action::Tool {
                    name: name.into(),
                    status: status.into(),
                }])
            }
            _ => Ok(Vec::new()),
        }
    }

    fn child(&mut self, source: &str, update: &Value) -> Actions {
        let id = native(update["sessionId"].as_str().ok_or(Error::Protocol)?)?;
        if id == self.id || self.children.get(id).is_some_and(|parent| parent != source) {
            return Err(Error::Protocol);
        }
        let first = !self.children.contains_key(id);
        if first {
            if self.children.len() == 64 {
                return Err(Error::Limit);
            }
            self.children.insert(id.to_owned(), source.to_owned());
        }
        if !first && update.get("state").is_none() {
            return Ok(Vec::new());
        }
        let state = update["state"]["state"]
            .as_str()
            .filter(|s| matches!(*s, "running" | "requires_action" | "idle"))
            .unwrap_or("unknown");
        Ok(vec![Action::Child {
            id: id.into(),
            spawned: false,
            parent_id: Some(source.into()),
            status: Some(state.into()),
            settings: None,
        }])
    }

    pub(super) fn stop(&mut self, result: &Value) -> Result<Action, Error> {
        if self.permissions.pending() {
            return Err(Error::Protocol);
        }
        match result["stopReason"].as_str() {
            Some("cancelled") => Ok(Action::Interrupted),
            Some("end_turn") if !self.output.trim().is_empty() => {
                Ok(Action::Complete(std::mem::take(&mut self.output)))
            }
            Some("refusal") => Err(Error::Denied),
            Some("max_tokens" | "max_turn_requests") => Err(Error::Failed),
            _ => Err(Error::Protocol),
        }
    }
}
