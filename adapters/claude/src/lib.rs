//! Claude Code print mode. One prompt on stdin, one result, then EOF.
//! The host supplies an explicitly authorized API-key environment and checks exit status.
#![forbid(unsafe_code)]

use serde_json::Value;
use superquinch_harness::{
    Action, Adapter, Basis, Capabilities, Error, Input, MAX_TEXT, Operation, Start, Usage, valid_id,
};

/// The CLI also accepts arbitrary names and transcript paths. Only resume a UUID.
fn session_id(value: &str) -> Result<&str, Error> {
    if value.len() == 36
        && value.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
    {
        Ok(value)
    } else {
        Err(Error::Protocol)
    }
}

enum Stage {
    Ready,
    Initializing,
    Streaming { session: String, bytes: usize },
    Draining { session: String, output: String },
    Finished,
}

/// Parser for a single structured, tool-free invocation. No authentication state.
pub struct Claude {
    start: Start,
    stage: Stage,
}

impl Claude {
    pub fn new(start: Start) -> Self {
        Self {
            start,
            stage: Stage::Ready,
        }
    }

    fn request(&self) -> Result<(&str, Option<&str>), Error> {
        match &self.start.operation {
            Operation::List => Err(Error::Unsupported),
            Operation::Prompt { text, resume } => {
                Ok((text, resume.as_deref().map(session_id).transpose()?))
            }
        }
    }

    fn initialize(&mut self, frame: &Value) -> Result<Vec<Action>, Error> {
        if frame["type"] != "system" || frame["subtype"] != "init" {
            return Err(Error::Protocol);
        }
        let session = session_id(frame["session_id"].as_str().ok_or(Error::Protocol)?)?;
        if frame["apiKeySource"] != "ANTHROPIC_API_KEY" {
            return Err(Error::Authentication);
        }
        if self
            .request()?
            .1
            .is_some_and(|expected| expected != session)
            || frame["cwd"] != self.start.cwd
            || !matches!(frame["permissionMode"].as_str(), Some("default" | "manual"))
            || ["tools", "plugins", "mcp_servers"]
                .iter()
                .any(|field| !frame[field].as_array().is_some_and(Vec::is_empty))
        {
            return Err(Error::Denied);
        }

        self.stage = Stage::Streaming {
            session: session.into(),
            bytes: 0,
        };
        Ok(vec![
            Action::Negotiated(Capabilities {
                resume: true,
                usage: true,
                // Parent tool-use IDs are observations, not authority to spawn a child.
                children: true,
                ..Default::default()
            }),
            Action::Bound(session.into()),
        ])
    }

    fn frame(&mut self, frame: Value) -> Result<Vec<Action>, Error> {
        let kind = frame["type"].as_str().ok_or(Error::Protocol)?;
        match (kind, frame["subtype"].as_str()) {
            ("control_request" | "tool_progress", _)
            | (
                "system",
                Some(
                    "permission_denied" | "hook_response" | "hook_started" | "hook_progress"
                    | "plugin_install",
                ),
            ) => {
                // No hook or tool host is authorized by this integration.
                return Err(Error::Denied);
            }
            ("result", _) => check_result(&frame)?,
            _ => {}
        }

        let (session, bytes) = match &mut self.stage {
            Stage::Initializing => return self.initialize(&frame),
            Stage::Streaming { session, bytes } => (session, bytes),
            Stage::Draining { session, .. }
                if frame["session_id"] == *session
                    && kind == "system"
                    && frame["subtype"] != "init" =>
            {
                // A task notification may follow a result. Never start another turn.
                return Ok(Vec::new());
            }
            _ => return Err(Error::Protocol),
        };
        if frame["session_id"] != *session || (kind == "system" && frame["subtype"] == "init") {
            return Err(Error::Protocol);
        }
        if !frame["parent_tool_use_id"].is_null() {
            if !matches!(kind, "assistant" | "user" | "stream_event") {
                return Err(Error::Protocol);
            }
            let id = frame["parent_tool_use_id"]
                .as_str()
                .filter(|id| valid_id(id))
                .ok_or(Error::Protocol)?;
            return Ok(vec![Action::Child {
                id: id.into(),
                status: "observed".into(),
            }]);
        }

        match kind {
            "stream_event" => delta(&frame["event"], bytes),
            "result" => {
                let output = frame["result"]
                    .as_str()
                    .filter(|s| !s.trim().is_empty())
                    .ok_or(Error::Protocol)?;
                if output.len() > MAX_TEXT {
                    return Err(Error::Limit);
                }
                let actions = usage(&frame["usage"])?;
                self.stage = Stage::Draining {
                    session: session.clone(),
                    output: output.into(),
                };
                Ok(actions)
            }
            "assistant"
                if frame["message"]["content"]
                    .as_array()
                    .is_some_and(|content| {
                        content.iter().any(|block| block["type"] == "tool_use")
                    }) =>
            {
                Err(Error::Denied)
            }
            // Non-streamed assistant text duplicates deltas. The result is authoritative.
            _ => Ok(Vec::new()),
        }
    }
}

impl Adapter for Claude {
    fn args(&self) -> Result<Vec<String>, Error> {
        let (_, resume) = self.request()?;
        let mut args: Vec<String> = [
            "--print",
            "--bare",
            "--restricted",
            "--setting-sources",
            "",
            "--tools",
            "",
            "--disallowedTools",
            "mcp__*",
            "--strict-mcp-config",
            "--disable-slash-commands",
            "--permission-mode",
            "manual",
            "--permission-prompts",
            "none",
            "--max-turns",
            "1",
            "--input-format",
            "text",
            "--output-format",
            "stream-json",
            "--verbose",
            "--include-partial-messages",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        if let Some(session) = resume {
            args.extend(["--resume".into(), session.into()]);
        }
        Ok(args)
    }

    fn step(&mut self, input: Input) -> Result<Vec<Action>, Error> {
        let result = match input {
            Input::Launch if matches!(self.stage, Stage::Ready) => {
                let prompt = self.request()?.0.to_owned();
                self.stage = Stage::Initializing;
                Ok(vec![Action::Prompt(prompt)])
            }
            Input::Frame(frame) => self.frame(frame),
            Input::Eof => match std::mem::replace(&mut self.stage, Stage::Finished) {
                Stage::Draining { output, .. } => Ok(vec![Action::Complete(output)]),
                _ => Err(Error::Protocol),
            },
            // Print mode has no documented per-turn interrupt confirmation on this interface.
            Input::Cancel | Input::Steer(_) | Input::Permit(_) => return Err(Error::Unsupported),
            Input::Launch => Err(Error::Protocol),
        };
        if result.is_err() {
            self.stage = Stage::Finished;
        }
        result
    }
}

fn delta(event: &Value, bytes: &mut usize) -> Result<Vec<Action>, Error> {
    match event["type"].as_str().ok_or(Error::Protocol)? {
        "content_block_start" if event["content_block"]["type"] == "tool_use" => Err(Error::Denied),
        "content_block_delta" if event["delta"]["type"] == "text_delta" => {
            let text = event["delta"]["text"].as_str().ok_or(Error::Protocol)?;
            *bytes += text.len();
            if *bytes > MAX_TEXT {
                return Err(Error::Limit);
            }
            Ok(vec![Action::Delta(text.into())])
        }
        _ => Ok(Vec::new()),
    }
}

fn check_result(frame: &Value) -> Result<(), Error> {
    match frame["api_error_status"].as_u64() {
        Some(401) => return Err(Error::Authentication),
        Some(403) => return Err(Error::Denied),
        Some(429) => return Err(Error::RateLimited),
        Some(400..) => return Err(Error::Failed),
        _ => {}
    }
    if frame["subtype"] != "success" || frame["is_error"] != false {
        return Err(Error::Failed);
    }
    // A hook or local command may return text even though no model turn ran.
    if frame["num_turns"] != 1
        || !frame["local_command"].is_null()
        || !frame["deferred_tool_use"].is_null()
        || frame["origin"]["kind"] == "task-notification"
        || !frame["permission_denials"]
            .as_array()
            .is_some_and(Vec::is_empty)
    {
        return Err(Error::Denied);
    }
    match frame["stop_reason"].as_str() {
        Some("end_turn" | "stop_sequence") => Ok(()),
        Some("refusal") => Err(Error::Denied),
        _ => Err(Error::Failed),
    }
}

fn usage(value: &Value) -> Result<Vec<Action>, Error> {
    if value.is_null() {
        return Ok(Vec::new());
    }
    let fields = value.as_object().ok_or(Error::Protocol)?;
    let count = |key: &str| {
        fields
            .get(key)
            .map(|v| v.as_u64().ok_or(Error::Protocol))
            .transpose()
    };
    let usage = Usage {
        basis: Basis::Turn,
        input: count("input_tokens")?,
        output: count("output_tokens")?,
    };
    Ok(vec![Action::Usage(usage)])
}
