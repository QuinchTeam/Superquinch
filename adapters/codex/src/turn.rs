use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};
use superquinch_harness::{Action, Basis, Error, Input, MAX_TEXT, RuntimeSettings, Usage, setting};

use crate::approvals::{self, Approvals};
use crate::{Actions, PROMPT, failure, native, request};

const MAX_ITEMS: usize = 1024;

#[derive(Default)]
struct AgentLink {
    parent: Option<String>,
    observed: bool,
}

// An item ID alone cannot bind a completion to the original actor or tool.
// Retain only bounded identifiers, never the prompt or the tool arguments.
#[derive(PartialEq, Eq)]
enum Item {
    Other(String),
    Collaboration {
        sender: String,
        tool: Option<String>,
    },
    Activity {
        agent: String,
        kind: String,
    },
}

impl Item {
    fn identity(kind: &str, item: &Value) -> Result<Self, Error> {
        Ok(match kind {
            "collabAgentToolCall" => Self::Collaboration {
                sender: native(&item["senderThreadId"])?.into(),
                tool: item.get("tool").map(native).transpose()?.map(String::from),
            },
            "subAgentActivity" => Self::Activity {
                agent: native(&item["agentThreadId"])?.into(),
                kind: native(&item["kind"])?.into(),
            },
            _ => Self::Other(kind.into()),
        })
    }
}

pub(super) struct Turn {
    thread: String,
    id: Option<String>,
    accepted: bool,
    sequence: u64,
    steer: Option<u64>,
    interrupt: Option<u64>,
    cancelling: bool,
    approvals: Approvals,
    items: BTreeMap<String, Item>,
    seen: BTreeSet<String>,
    agents: BTreeMap<String, AgentLink>,
    streamed: usize,
    completed: usize,
    answer: Option<String>,
    routing: super::team::Routing,
}

impl Turn {
    pub(super) fn new(thread: &str, role: Option<superquinch_harness::Role>) -> Self {
        Self {
            thread: thread.into(),
            id: None,
            accepted: false,
            sequence: PROMPT,
            steer: None,
            interrupt: None,
            cancelling: false,
            approvals: Approvals::default(),
            items: BTreeMap::new(),
            seen: BTreeSet::new(),
            agents: BTreeMap::new(),
            streamed: 0,
            completed: 0,
            answer: None,
            routing: super::team::Routing::new(role),
        }
    }

    // The start notification and the response can arrive in either order.
    fn started(&mut self, turn: &Value) -> Result<(), Error> {
        let id = native(&turn["id"])?;
        if turn["status"] != "inProgress" || self.id.as_ref().is_some_and(|known| known != id) {
            return Err(Error::Protocol);
        }
        self.id = Some(id.into());
        Ok(())
    }

    fn matches(&self, id: &Value) -> bool {
        self.id.as_ref().is_some_and(|current| current == id)
    }

    pub(super) fn reply(&mut self, id: u64, result: &Value) -> Actions {
        if id == PROMPT && !self.accepted {
            self.started(&result["turn"])?;
            self.accepted = true;
        } else if self.steer == Some(id) && self.matches(&result["turnId"]) {
            self.steer = None;
            return Ok(vec![Action::Steered]);
        } else if self.interrupt == Some(id) {
            self.interrupt = None;
            // Only turn/completed can confirm interruption.
        } else {
            return Err(Error::Protocol);
        }
        Ok(Vec::new())
    }

    pub(super) fn control(&mut self, input: Input) -> Actions {
        let turn = self.id.as_deref().ok_or(Error::Unsupported)?;
        if self.cancelling || !self.accepted {
            return Err(Error::Unsupported);
        }
        let id = self.sequence.checked_add(1).ok_or(Error::Limit)?;
        let mut actions = Vec::new();
        match input {
            Input::Permit(allow) => return Ok(vec![self.approvals.permit(allow)?]),
            Input::Steer(text)
                if self.steer.is_none() && !text.trim().is_empty() && text.len() <= MAX_TEXT =>
            {
                self.steer = Some(id);
                actions.push(request(id, "turn/steer", json!({
                    "threadId":self.thread, "expectedTurnId":turn, "input":[{"type":"text","text":text}]
                })));
            }
            Input::Cancel => {
                if self.approvals.unresolved() {
                    actions.push(self.approvals.permit(false)?);
                }
                self.interrupt = Some(id);
                self.cancelling = true;
                actions.push(request(
                    id,
                    "turn/interrupt",
                    json!({"threadId":self.thread,"turnId":turn}),
                ));
            }
            _ => return Err(Error::Unsupported),
        }
        self.sequence = id;
        Ok(actions)
    }

    pub(super) fn request(
        &mut self,
        method: &str,
        id: &Value,
        params: &Value,
        cwd: &str,
    ) -> Actions {
        if self.cancelling
            || !self.accepted
            || params["threadId"] != self.thread
            || !self.matches(&params["turnId"])
        {
            return approvals::refuse(method, id);
        }
        if self.routing.coordinator() {
            return self.routing.request(method, id, params);
        }
        self.approvals.request(method, id, params, cwd)
    }

    pub(super) fn notify(&mut self, method: &str, params: &Value, cwd: &str) -> Actions {
        if method == "thread/started" && self.accepted {
            return Ok(self.link(&params["thread"], cwd).into_iter().collect());
        }
        // A connection can receive status and item notifications for other threads.
        if params["threadId"] != self.thread {
            return Ok(Vec::new());
        }
        match method {
            "turn/started" => self.started(&params["turn"])?,
            "serverRequest/resolved" => self.approvals.resolved(&params["requestId"])?,
            "turn/completed" => return self.finish(&params["turn"]),
            "thread/closed" => return Err(Error::Failed),
            "thread/settings/updated" => {
                let settings = &params["threadSettings"];
                if !crate::permitted(settings, &settings["sandboxPolicy"], cwd) {
                    return Err(Error::Denied);
                }
                return Ok(vec![Action::Settings(crate::thread_settings(
                    settings, "effort",
                ))]);
            }
            "thread/environment/connected" if params["environmentId"] != "local" => {
                return Err(Error::Denied);
            }
            _ if !self.matches(&params["turnId"]) => {}
            // A routed model need not share the original model's effort or service tier.
            "model/rerouted" => {
                return Ok(vec![Action::Settings(RuntimeSettings {
                    model: setting(&params["toModel"]),
                    ..RuntimeSettings::default()
                })]);
            }
            "item/started" => return self.item(&params["item"], false, cwd),
            "item/completed" => return self.item(&params["item"], true, cwd),
            "item/agentMessage/delta" => {
                let item = params["itemId"].as_str().ok_or(Error::Protocol)?;
                if !matches!(self.items.get(item), Some(Item::Other(kind)) if kind == "agentMessage")
                {
                    return Err(Error::Protocol);
                }
                let text = bounded_text(&params["delta"], &mut self.streamed)?;
                if !self.routing.hide_preview() {
                    return Ok(vec![Action::Delta(text.into())]);
                }
            }
            "thread/tokenUsage/updated" => {
                let total = &params["tokenUsage"]["total"];
                let input = total["inputTokens"].as_u64();
                let output = total["outputTokens"].as_u64();
                if input.is_none() && output.is_none() {
                    return Err(Error::Protocol);
                }
                return Ok(vec![Action::Usage(Usage {
                    basis: Basis::Cumulative,
                    input,
                    output,
                })]);
            }
            // Unknown notifications, private reasoning, raw tool content and transient
            // errors are deliberately suppressed. Final failure comes from turn/completed.
            _ => {}
        }
        Ok(Vec::new())
    }

    // thread/started can precede or follow an item. It supplies a parent link,
    // never evidence that the child ran in this turn. Both IDs must agree with
    // the spawn source and the parent must already belong to this tree.
    fn link(&mut self, thread: &Value, cwd: &str) -> Option<Action> {
        let id = native(&thread["id"]).ok()?;
        let parent = native(&thread["parentThreadId"]).ok()?;
        if id == self.thread
            || id == parent
            || !crate::scoped_thread(thread, cwd)
            || thread["source"]["subAgent"]["thread_spawn"]["parent_thread_id"] != parent
            || (parent != self.thread
                && !self
                    .agents
                    .get(parent)
                    .is_some_and(|agent| agent.observed && agent.parent.is_some()))
        {
            return None;
        }
        let agent = self.agent(id)?;
        if agent.parent.is_some() {
            return None;
        }
        agent.parent = Some(parent.to_owned());
        agent.observed.then(|| Action::Child {
            id: id.into(),
            spawned: false,
            parent_id: agent.parent.clone(),
            status: None,
            settings: None,
        })
    }

    fn agent(&mut self, id: &str) -> Option<&mut AgentLink> {
        if self.agents.len() == 64 && !self.agents.contains_key(id) {
            return None;
        }
        Some(self.agents.entry(id.to_owned()).or_default())
    }

    fn observed_parent(&mut self, id: &str, spawned: bool) -> Option<String> {
        let root = spawned.then(|| self.thread.clone());
        let agent = self.agent(id)?;
        agent.observed = true;
        if agent.parent.is_none() {
            agent.parent = root;
        }
        agent.parent.clone()
    }

    fn finish(&mut self, turn: &Value) -> Actions {
        if !self.matches(&turn["id"]) || !self.accepted {
            return Err(Error::Protocol);
        }
        match turn["status"].as_str() {
            Some("interrupted") => Ok(vec![Action::Interrupted]),
            Some("failed") => Err(failure(&turn["error"])),
            Some("completed")
                if self.items.is_empty()
                    && !self.approvals.unresolved()
                    && turn["error"].is_null() =>
            {
                self.routing.finish(self.answer.take())
            }
            _ => Err(Error::Protocol),
        }
    }

    fn item(&mut self, item: &Value, done: bool, cwd: &str) -> Actions {
        let kind = item["type"].as_str().ok_or(Error::Protocol)?;
        if !matches!(
            kind,
            "agentMessage"
                | "commandExecution"
                | "fileChange"
                | "mcpToolCall"
                | "dynamicToolCall"
                | "webSearch"
                | "imageView"
                | "imageGeneration"
                | "collabAgentToolCall"
                | "subAgentActivity"
        ) {
            return Ok(Vec::new());
        }
        let id = item["id"]
            .as_str()
            .filter(|s| (1..=256).contains(&s.len()))
            .ok_or(Error::Protocol)?;
        let identity = Item::identity(kind, item)?;
        if done {
            if self.items.remove(id) != Some(identity) {
                return Err(Error::Protocol);
            }
        } else {
            if self.seen.len() >= MAX_ITEMS {
                return Err(Error::Limit);
            }
            if !self.seen.insert(id.into()) {
                return Err(Error::Protocol);
            }
            self.items.insert(id.into(), identity);
        }
        self.routing.item(kind, item, done)?;
        match kind {
            "agentMessage" => {
                if done {
                    let text = bounded_text(&item["text"], &mut self.completed)?;
                    // A provider may revise streamed output. Only the final item is authoritative.
                    if item["phase"].is_null() || item["phase"] == "final_answer" {
                        self.answer = Some(text.into());
                    }
                }
                return Ok(Vec::new());
            }
            "commandExecution" if done => self.approvals.completed(id)?,
            "commandExecution" => self.approvals.started(id, item, cwd)?,
            "subAgentActivity" => {
                let status = match item["kind"].as_str() {
                    Some(s @ ("started" | "interacted" | "interrupted" | "completed")) => s,
                    _ => return Ok(Vec::new()),
                };
                let child = native(&item["agentThreadId"])?;
                if child == self.thread || !done {
                    return Ok(Vec::new());
                }
                return Ok(vec![Action::Child {
                    id: child.into(),
                    spawned: status == "started",
                    parent_id: self.observed_parent(child, false),
                    status: Some(status.into()),
                    // Only the creation activity reports resolved settings. Do not copy
                    // agentPath or the requested overrides in a collaboration call.
                    settings: (status == "started").then(|| RuntimeSettings {
                        model: setting(&item["model"]),
                        reasoning_effort: setting(&item["reasoningEffort"]),
                        ..RuntimeSettings::default()
                    }),
                }]);
            }
            _ => {}
        }
        let status = match item["status"].as_str() {
            Some(s @ ("inProgress" | "completed" | "failed" | "declined" | "interrupted")) => s,
            _ if done => "finished",
            _ => "started",
        };
        let mut actions = vec![Action::Tool {
            name: kind.into(),
            status: status.into(),
        }];
        if kind == "collabAgentToolCall" && item["senderThreadId"] == self.thread {
            let receivers = item["receiverThreadIds"]
                .as_array()
                .ok_or(Error::Protocol)?;
            if receivers.len() > 64 {
                return Err(Error::Limit);
            }
            for receiver in receivers {
                let id = native(receiver)?;
                if id != self.thread
                    && let Some(
                        status @ ("pendingInit" | "running" | "interrupted" | "completed"
                        | "errored" | "shutdown" | "notFound"),
                    ) = item["agentsStates"][id]["status"].as_str()
                {
                    // An initial snapshot or an unsuccessful call cannot
                    // attest to a completed result for this turn.
                    if status == "completed" && (!done || item["status"] != "completed") {
                        continue;
                    }
                    let spawned = done
                        && item["tool"] == "spawnAgent"
                        && item["status"] == "completed"
                        && receivers.len() == 1
                        && matches!(status, "pendingInit" | "running" | "completed");
                    actions.push(Action::Child {
                        id: id.into(),
                        spawned,
                        parent_id: self.observed_parent(id, spawned),
                        status: Some(status.into()),
                        settings: None,
                    });
                }
            }
        }
        Ok(actions)
    }
}

fn bounded_text<'a>(value: &'a Value, total: &mut usize) -> Result<&'a str, Error> {
    let text = value.as_str().ok_or(Error::Protocol)?;
    *total = total
        .checked_add(text.len())
        .filter(|&n| n <= MAX_TEXT)
        .ok_or(Error::Limit)?;
    Ok(text)
}
