//! Match editor declarations against independent local authority. Prompts can
//! request a tool, never choose the executable or confer launch authority.
use super::*;
use serde_json::Value;
use sha2::{Digest, Sha256};
use superquinch_ipc::DataDir;
use superquinch_mcp::{self as mcp, Tool};
use superquinch_protocol::Challenge;
use superquinch_workspace::Repository;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Inventory {
    tools: Vec<Tool>,
}

fn inventory(data: &Path, scope: &EditorScope) -> Result<Vec<Tool>, Fault> {
    let bytes = DataDir::open(data)
        .and_then(|d| d.read_policy("mcp.json"))
        .map_err(|_| denied())?;
    let list: Inventory = serde_json::from_slice(&bytes).map_err(|_| denied())?;
    let mut labels = BTreeSet::new();
    let mut servers = BTreeMap::new();
    if list.tools.len() > 64
        || list.tools.iter().any(|t| {
            let launch = (&t.binary, &t.sha256, &t.args);
            servers
                .insert((&t.workspace, &t.principal, &t.server), launch)
                .is_some_and(|prior| prior != launch)
        })
        || list
            .tools
            .iter()
            .any(|t| t.digest().is_err() || !labels.insert((&t.workspace, &t.principal, &t.name)))
    {
        return Err(denied());
    }
    Ok(list
        .tools
        .into_iter()
        .filter(|t| {
            t.workspace == scope.repository.to_string() && t.principal == scope.profile.to_string()
        })
        .collect())
}

pub(super) fn select(
    data: &Path,
    scope: &EditorScope,
    servers: &[ServerSpec],
) -> Result<BTreeMap<String, String>, Fault> {
    if servers.is_empty() {
        return Ok(BTreeMap::new());
    }
    if servers.len() > 8 {
        return Err(denied());
    }
    let tools = inventory(data, scope)?;
    let mut names = BTreeSet::new();
    let mut approved = BTreeMap::new();
    for s in servers {
        if !names.insert(&s.name) {
            return Err(denied());
        }
        let mut matched = false;
        for tool in &tools {
            if tool.matches_server(
                &scope.profile.to_string(),
                &scope.repository.to_string(),
                &s.name,
                &s.command,
                &s.args,
                true,
            ) {
                approved.insert(tool.name.clone(), tool.digest().map_err(|_| denied())?);
                matched = true;
            }
        }
        if !matched || approved.len() > 16 {
            return Err(denied());
        }
    }
    Ok(approved)
}

pub(super) fn recheck(
    data: &Path,
    scope: &EditorScope,
    tools: &BTreeMap<String, String>,
) -> Result<(), Fault> {
    if tools.is_empty() {
        return Ok(());
    }
    let active = inventory(data, scope)?;
    if tools.iter().all(|(name, digest)| {
        active
            .iter()
            .any(|t| &t.name == name && t.digest().as_ref() == Ok(digest))
    }) {
        Ok(())
    } else {
        Err(denied())
    }
}

pub(crate) struct Invocation {
    pub(crate) name: String,
    arguments: Value,
    approved: String,
}

pub(super) fn prepare(
    data: &Path,
    thread: &Thread,
    text: &Text,
) -> Result<Option<Invocation>, Fault> {
    let Some(command) = text.as_str().strip_prefix("/mcp ") else {
        return Ok(None);
    };
    let (name, json) = command.split_once(' ').ok_or_else(Fault::invalid_params)?;
    let arguments: Value =
        superquinch_protocol::strict_json(json.as_bytes()).map_err(|_| Fault::invalid_params())?;
    let tool = inventory(data, &thread.scope)?
        .into_iter()
        .find(|t| t.name == name)
        .ok_or_else(denied)?;
    if thread.tools.get(name) != Some(&tool.digest().map_err(|_| denied())?) {
        return Err(denied());
    }
    let approved = tool
        .authorize(
            &thread.scope.profile.to_string(),
            &thread.scope.repository.to_string(),
            &arguments,
        )
        .map_err(|_| denied())?;
    Ok(Some(Invocation {
        name: name.to_owned(),
        arguments,
        approved,
    }))
}

impl Invocation {
    fn current(&self, permit: &Permit) -> Result<Tool, Fault> {
        let tool = inventory(&permit.data, &permit.scope)?
            .into_iter()
            .find(|t| t.name == self.name)
            .ok_or_else(denied)?;
        let digest = tool
            .authorize(
                &permit.scope.profile.to_string(),
                &permit.scope.repository.to_string(),
                &self.arguments,
            )
            .map_err(|_| denied())?;
        if digest != self.approved {
            return Err(denied());
        }
        Ok(tool)
    }

    pub(crate) fn challenge(
        &self,
        permit: &Permit,
        session: SessionRef,
        task: TaskRef,
        attempt: RequestKey,
    ) -> Result<Challenge, Fault> {
        let tool = self.current(permit)?;
        let id = RequestKey::generate();
        let workspace = permit
            .policy()?
            .root
            .to_str()
            .ok_or_else(denied)?
            .to_owned();
        let data = serde_json::to_vec(&(session, task, attempt, id, permit.policy, &self.approved))
            .map_err(|_| denied())?;
        Ok(Challenge {
            id,
            session,
            task,
            workspace,
            profile: permit.scope.profile.clone(),
            tool: format!("MCP {} / {} ({})", tool.server, tool.tool, tool.name),
            arguments: self.arguments.clone(),
            digest: policy::hex(&Sha256::digest(data)),
        })
    }

    pub(crate) async fn invoke(&self, permit: &Permit) -> Result<mcp::Output, Fault> {
        let policy = permit.policy()?;
        Repository::open(&policy.root, &policy.managed_root)
            .await
            .map_err(|_| denied())?;
        let tool = self.current(permit)?;
        permit.recheck()?;
        let mut excluded = policy.excluded;
        excluded.extend(policy::Profile::tool_exclusions(
            &permit.data,
            &policy.root,
        )?);
        let scope = mcp::Scope {
            principal: &permit.scope.profile.to_string(),
            workspace: &permit.scope.repository.to_string(),
            checkout: &policy.root,
            excluded: &excluded,
        };
        let lost = || {
            Fault::new(
                -32011,
                "MCP call may have executed. Inspect external effects",
            )
        };
        let out = mcp::invoke(&tool, &self.approved, scope, &self.arguments)
            .await
            .map_err(|e| {
                if e.uncertain() {
                    lost()
                } else {
                    Fault::new(-32008, "MCP launch, negotiation or tool description failed")
                }
            })?;
        permit
            .recheck()
            .and_then(|_| self.current(permit))
            .map_err(|_| lost())?;
        Ok(out)
    }
}

impl Projection {
    pub(crate) fn finish_tool(
        &mut self,
        turn: &Turn,
        name: String,
        result: Result<mcp::Output, Fault>,
    ) -> Result<Outcome> {
        let session = self.sessions[&turn.task.owner];
        let task = self.tasks[&turn.task.id].public;
        match result {
            Ok(output) => {
                self.metadata.push(Change::ToolFinished {
                    session,
                    task,
                    name,
                    revision: output.revision,
                    failed: output.is_error,
                });
                if output.is_error {
                    self.model.fail_external(turn)?;
                    return Ok(Outcome::Error(Fault::new(
                        -32008,
                        "MCP tool reported an error",
                    )));
                }
                self.model.finish_external(turn, false)?;
                Ok(Outcome::Result(Reply::ProviderCompleted {
                    task,
                    subagents: None,
                    output: output.text,
                }))
            }
            Err(error) => {
                if error.code == -32011 {
                    self.model.disconnect(turn.task.owner, turn.task.id)?;
                } else if matches!(error.code, -32014 | -32005) {
                    self.model.finish_external(turn, true)?;
                } else {
                    self.model.fail_external(turn)?;
                }
                Ok(Outcome::Error(error))
            }
        }
    }
}
