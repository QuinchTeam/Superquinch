//! Codex App Server v2, one connection per attempt. See docs/providers/codex.md.
//! Only the supervisor owns processes, deadlines and trusted profile directories.
#![forbid(unsafe_code)]

mod approvals;
pub mod models;
mod team;
mod turn;

use std::collections::BTreeSet;

use serde_json::{Value, json};
use superquinch_harness::{
    Action, Adapter, Capabilities, Error, Input, Operation, RuntimeSettings, Start, setting,
    valid_id,
};
use turn::Turn;

const LIST_LIMIT: usize = 16;
const INITIALIZE: u64 = 1;
const THREAD: u64 = 2;
const RESUME: u64 = 3;
const PROMPT: u64 = 4;
const FEATURES: Capabilities = Capabilities {
    list: true,
    resume: true,
    steer: true,
    interrupt: true,
    approvals: true,
    usage: true,
    children: true,
};

type Actions = Result<Vec<Action>, Error>;

/// The pinned server may announce disabled remote control during initialization.
/// Match only notifications that cannot answer a request or change account state.
pub fn passive_setup_notice(frame: &Value) -> bool {
    if ["id", "result", "error"]
        .iter()
        .any(|key| frame.get(key).is_some())
    {
        return false;
    }
    match frame["method"].as_str() {
        Some("account/rateLimits/updated") => true,
        Some("remoteControl/status/changed") => frame["params"]["status"] == "disabled",
        _ => false,
    }
}

enum Phase {
    Ready,
    Initializing,
    Listing,
    Inspecting,
    Starting,
    Resuming { expect_environments: bool },
    Active(Box<Turn>),
    Finished,
}

/// Incrementally translates native frames into host actions. No network, file or credential I/O.
pub struct Codex {
    start: Start,
    phase: Phase,
    server_requests: BTreeSet<String>,
    team: Option<superquinch_harness::TeamTurn>,
}

impl Codex {
    /// The host must validate the workspace, executable version and native ID ownership.
    pub fn new(start: Start) -> Self {
        Self {
            start,
            phase: Phase::Ready,
            server_requests: BTreeSet::new(),
            team: None,
        }
    }

    fn validate(&self) -> Result<(), Error> {
        self.validate_team()?;
        if self.start.cwd.trim().is_empty() || self.start.cwd.contains('\0') {
            return Err(Error::Denied);
        }
        if let Operation::Prompt { text, resume } = &self.start.operation
            && (resume.as_deref().is_some_and(|id| !valid_id(id)) || text.trim().is_empty())
        {
            return Err(Error::Protocol);
        }
        Ok(())
    }

    fn launch(&mut self) -> Actions {
        self.validate()?;
        self.phase = Phase::Initializing;
        Ok(vec![request(
            INITIALIZE,
            "initialize",
            json!({
                "clientInfo":{"name":"superquinch","version":env!("CARGO_PKG_VERSION")},
                "capabilities":{"experimentalApi":self.installs_tool(),"explicitGatewayOauth":true}
            }),
        )])
    }

    fn initialized(&mut self, result: &Value) -> Actions {
        if result["userAgent"]
            .as_str()
            .is_none_or(|s| s.trim().is_empty())
        {
            return Err(Error::Protocol);
        }
        let cwd = &self.start.cwd;
        let next = match &self.start.operation {
            Operation::List => {
                self.phase = Phase::Listing;
                request(
                    THREAD,
                    "thread/list",
                    json!({
                        "cwd":cwd, "currentAccountOnly":true, "archived":false, "limit":LIST_LIMIT,
                        "sourceKinds":["cli","vscode","exec","appServer"]
                    }),
                )
            }
            Operation::Prompt {
                resume: Some(id), ..
            } => {
                // Checking first prevents a cwd override on resume from masking a different root.
                self.phase = Phase::Inspecting;
                request(
                    THREAD,
                    "thread/read",
                    json!({"threadId":id,"includeTurns":false}),
                )
            }
            Operation::Prompt { resume: None, .. } => {
                self.phase = Phase::Starting;
                self.open(None)
            }
        };
        Ok(vec![
            Action::Write(json!({"method":"initialized","params":{}})),
            Action::Negotiated(FEATURES),
            next,
        ])
    }

    fn open(&self, resume: Option<&str>) -> Action {
        let mut params = json!({
            "cwd":self.start.cwd, "approvalPolicy":"on-request",
            "approvalsReviewer":"user", "sandbox":"read-only"
        });
        self.team_open(&mut params, resume.is_none());
        if let Some(id) = resume {
            params["threadId"] = json!(id);
            params["excludeTurns"] = json!(true);
            request(RESUME, "thread/resume", params)
        } else {
            request(THREAD, "thread/start", params)
        }
    }

    fn listed(&self, result: &Value) -> Actions {
        let data = result["data"].as_array().ok_or(Error::Protocol)?;
        if data.len() > LIST_LIMIT {
            return Err(Error::Limit);
        }
        let mut ids = Vec::new();
        for thread in data {
            if !within_workspace(thread, &self.start.cwd) {
                continue;
            }
            let id = native(&thread["id"])?;
            if !ids.iter().any(|known| known == id) {
                ids.push(id.to_owned());
            }
        }
        Ok(vec![Action::Listed(ids)])
    }

    fn opened(&mut self, result: &Value) -> Actions {
        let Operation::Prompt { text, resume } = &self.start.operation else {
            return Err(Error::Protocol);
        };
        let thread = &result["thread"];
        let id = native(&thread["id"])?;
        // If read exposed the extension, resume must resolve it to a local
        // environment. An omitted field cannot confirm a previously null one.
        let missing_environment = matches!(
            self.phase,
            Phase::Resuming {
                expect_environments: true
            }
        ) && thread.get("environments").is_none();
        if missing_environment
            || resume.as_deref().is_some_and(|expected| expected != id)
            || !permitted(result, &result["sandbox"], &self.start.cwd)
            || !within_workspace(thread, &self.start.cwd)
            || thread["status"]["type"] != "idle"
            || thread["ephemeral"] != false
        {
            return Err(if resume.is_some() {
                Error::ResumeDenied
            } else {
                Error::Denied
            });
        }
        self.phase = Phase::Active(Box::new(Turn::new(
            id,
            self.team.as_ref().map(|team| team.role.clone()),
        )));
        let mut actions = vec![Action::Bound(id.to_owned())];
        let settings = thread_settings(result, "reasoningEffort");
        if !settings.is_empty() {
            actions.push(Action::Settings(settings));
        }
        let mut params = json!({
            "threadId":id, "cwd":self.start.cwd, "input":[{"type":"text","text":text}],
            "approvalPolicy":"on-request", "approvalsReviewer":"user",
            "sandboxPolicy":{"type":"readOnly","networkAccess":false}
        });
        self.team_start(&mut params);
        actions.push(request(PROMPT, "turn/start", params));
        Ok(actions)
    }

    fn reply(&mut self, id: u64, result: &Value) -> Actions {
        if !result.is_object() {
            return Err(Error::Protocol);
        }
        match &mut self.phase {
            Phase::Initializing if id == INITIALIZE => self.initialized(result),
            Phase::Listing if id == THREAD => self.listed(result),
            Phase::Inspecting if id == THREAD => {
                let Operation::Prompt {
                    resume: Some(expected),
                    ..
                } = &self.start.operation
                else {
                    return Err(Error::Protocol);
                };
                let thread = &result["thread"];
                let id = native(&thread["id"])?;
                if expected != id
                    || !within_workspace(thread, &self.start.cwd)
                    || thread["ephemeral"] != false
                    || !matches!(
                        thread["status"]["type"].as_str(),
                        Some("idle" | "notLoaded")
                    )
                {
                    return Err(Error::ResumeDenied);
                }
                self.phase = Phase::Resuming {
                    expect_environments: thread.get("environments").is_some(),
                };
                Ok(vec![self.open(Some(id))])
            }
            Phase::Starting if id == THREAD => self.opened(result),
            Phase::Resuming { .. } if id == RESUME => self.opened(result),
            Phase::Active(turn) => turn.reply(id, result),
            _ => Err(Error::Protocol),
        }
    }

    fn frame(&mut self, frame: Value) -> Actions {
        if let Some(method) = frame.get("method") {
            if frame.get("result").is_some() || frame.get("error").is_some() {
                return Err(Error::Protocol);
            }
            let method = method.as_str().ok_or(Error::Protocol)?;
            let params = &frame["params"];
            if let Some(id) = frame.get("id") {
                approvals::record(&mut self.server_requests, id)?;
            }
            // A warning can indicate that the platform sandbox failed to initialize.
            // Human-readable diagnostics have no stable semantics to distinguish causes.
            if matches!(method, "configWarning" | "windows/worldWritableWarning")
                && matches!(self.start.operation, Operation::Prompt { .. })
            {
                return Err(Error::Denied);
            }
            return match (&mut self.phase, frame.get("id")) {
                (Phase::Active(turn), Some(id)) => {
                    turn.request(method, id, params, &self.start.cwd)
                }
                (Phase::Active(turn), None) => turn.notify(method, params, &self.start.cwd),
                // No approval authority exists while opening a thread.
                (_, Some(id)) => approvals::refuse(method, id),
                (_, None) => Ok(Vec::new()),
            };
        }
        let id = frame["id"].as_u64().ok_or(Error::Protocol)?;
        match (frame.get("result"), frame.get("error")) {
            (Some(result), None) => self.reply(id, result),
            (None, Some(error)) if error.is_object() => Err(failure(&error["data"])),
            _ => Err(Error::Protocol),
        }
    }
}

impl Adapter for Codex {
    fn args(&self) -> Result<Vec<String>, Error> {
        self.validate()?;
        // Use a dedicated profile with no extra MCP servers. An empty config override
        // merges tables in this version and cannot reliably disable existing entries.
        let mut args = vec![
            "app-server".into(),
            "--stdio".into(),
            "--strict-config".into(),
        ];
        for setting in [
            r#"cli_auth_credentials_store="file""#,
            r#"sandbox_mode="read-only""#,
            r#"approval_policy="on-request""#,
            r#"approvals_reviewer="user""#,
            r#"web_search="disabled""#,
            "analytics.enabled=false",
            "features.hooks=false",
            "features.apps=false",
            "features.plugins=false",
            "features.skill_mcp_dependency_install=false",
        ] {
            args.extend(["-c".into(), setting.into()]);
        }
        self.team_args(&mut args);
        Ok(args)
    }

    fn step(&mut self, input: Input) -> Actions {
        let actions = match (&mut self.phase, input) {
            (Phase::Finished, _) => Err(Error::Protocol),
            (Phase::Ready, Input::Launch) => self.launch(),
            (Phase::Ready, _) | (_, Input::Launch | Input::Eof) => Err(Error::Protocol),
            (_, Input::Frame(frame)) => self.frame(frame),
            (Phase::Active(turn), control) => turn.control(control),
            _ => Err(Error::Unsupported),
        };
        if match &actions {
            Ok(output) => output.iter().any(|a| {
                matches!(
                    a,
                    Action::Listed(_)
                        | Action::Complete(_)
                        | Action::Delegate(_)
                        | Action::Interrupted
                )
            }),
            Err(error) => *error != Error::Unsupported,
        } {
            self.phase = Phase::Finished;
        }
        actions
    }
}

fn request(id: u64, method: &str, params: Value) -> Action {
    Action::Write(json!({"id":id,"method":method,"params":params}))
}

fn native(id: &Value) -> Result<&str, Error> {
    id.as_str().filter(|v| valid_id(v)).ok_or(Error::Protocol)
}

// 0.169.0 names the field reasoningEffort in start/resume replies and effort in updates.
fn thread_settings(source: &Value, effort: &str) -> RuntimeSettings {
    RuntimeSettings {
        model: setting(&source["model"]),
        reasoning_effort: setting(&source[effort]),
        service_tier: setting(&source["serviceTier"]),
        // The pinned ServiceTier maps Fast to "priority" and accepts "fast".
        // Only an explicit tier is evidence. Never infer price or availability.
        fast_mode: match source["serviceTier"].as_str() {
            Some("priority" | "fast") => Some("on".into()),
            Some("flex" | "default") => Some("off".into()),
            _ => None,
        },
    }
}

// Some builds report extra environments alongside cwd. A matching primary
// directory alone must never authorize work on additional roots.
fn single_root(value: &Value, cwd: &str) -> bool {
    value.get("runtimeWorkspaceRoots").is_none_or(|roots| {
        roots
            .as_array()
            .is_some_and(|values| values.len() == 1 && values[0] == cwd)
    })
}

fn permitted(settings: &Value, sandbox: &Value, cwd: &str) -> bool {
    settings["cwd"] == cwd
        && single_root(settings, cwd)
        && settings["approvalPolicy"] == "on-request"
        && settings["approvalsReviewer"] == "user"
        && sandbox["type"] == "readOnly"
        && sandbox.get("networkAccess").is_none_or(|v| v == false)
}

fn within_workspace(thread: &Value, cwd: &str) -> bool {
    thread["parentThreadId"].is_null() && scoped_thread(thread, cwd)
}

fn scoped_thread(thread: &Value, cwd: &str) -> bool {
    thread["cwd"] == cwd
        && thread["attachedToThreadId"].is_null()
        && thread.get("ephemeral").is_none_or(|flag| flag == false)
        && single_root(thread, cwd)
        && match thread.get("environments") {
            // The stable schema can omit this extension. Codex 0.169 reports
            // null on disk. Only list/read can use that metadata. Opening a
            // turn requires an idle thread and checks its live scope again.
            None => true,
            Some(Value::Null) => {
                thread["status"]["type"] == "notLoaded" && thread["ephemeral"] == false
            }
            Some(Value::Array(envs)) => matches!(envs.as_slice(), [env]
                if env["environmentId"] == "local" && env["cwd"] == cwd && single_root(env, cwd)),
            Some(_) => false,
        }
}

fn failure(error: &Value) -> Error {
    match error["codexErrorInfo"].as_str() {
        Some("rateLimitExceeded" | "usageLimitExceeded") => Error::RateLimited,
        Some("unauthorized") => Error::Authentication,
        Some("inferenceHookDenied" | "sandboxError" | "tooManyDenials") => Error::Denied,
        _ => Error::Failed,
    }
}

#[cfg(test)]
mod tests;
