//! Data-only parsing. In particular resource links never grant read authority,
//! and the editor cannot supply credentials, additional roots or tool policy.

use std::{collections::BTreeSet, path::Path};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use superquinch_core::{Text, sensitive};
use superquinch_protocol::SessionRef;

use crate::{Error, Mode, Server};

#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Deserialize, Serialize)]
#[serde(untagged)]
pub(super) enum Id {
    Number(i64),
    String(String),
}

impl Id {
    pub(super) fn valid(&self) -> bool {
        match self {
            Self::Number(_) => true,
            Self::String(s) => s.len() <= 128 && !s.chars().any(char::is_control),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Request {
    pub jsonrpc: String,
    #[serde(default, deserialize_with = "present_id")]
    pub id: Option<Id>,
    pub method: String,
    pub params: Option<Value>,
}

// An absent ID denotes a notification. A present null ID must never turn a
// malformed request into e.g. an effective session/cancel notification.
fn present_id<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Id>, D::Error> {
    Id::deserialize(d).map(Some)
}

#[derive(Clone, Copy)]
pub(super) struct Capabilities {
    pub notices: bool,
    pub subagents: bool,
}

pub(super) fn initialize(params: &Value) -> Result<Capabilities, Error> {
    if params["protocolVersion"].as_u64().is_none_or(|n| n == 0)
        || params
            .get("clientCapabilities")
            .is_some_and(|c| !c.is_object())
    {
        return Err(Error::Invalid);
    }
    let caps = &params["clientCapabilities"];
    Ok(Capabilities {
        notices: caps["session"]["notices"].is_object(),
        subagents: caps["subagents"].is_object(),
    })
}

pub(super) enum Job {
    Open {
        cwd: String,
        servers: Vec<Server>,
        mode: Mode,
    },
    List {
        cwd: Option<String>,
        cursor: Option<String>,
    },
    Prompt {
        session: SessionRef,
        text: Text,
    },
}

impl Job {
    pub(super) fn session(&self) -> Option<SessionRef> {
        match self {
            Self::Open {
                mode: Mode::Load(id) | Mode::Resume(id),
                ..
            }
            | Self::Prompt { session: id, .. } => Some(*id),
            _ => None,
        }
    }
}

fn label(value: &str, limit: usize) -> bool {
    !value.trim().is_empty() && value.len() <= limit && !value.chars().any(char::is_control)
}

fn absolute(path: &str) -> bool {
    label(path, 4096) && Path::new(path).is_absolute()
}

pub(super) fn session_id(params: &Value) -> Result<SessionRef, Error> {
    params["sessionId"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .ok_or(Error::Invalid)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Open {
    cwd: String,
    mcp_servers: Vec<Selector>,
    session_id: Option<SessionRef>,
    #[serde(default)]
    additional_directories: Vec<String>,
    #[serde(rename = "_meta")]
    _meta: Option<serde::de::IgnoredAny>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Selector {
    name: String,
    command: String,
    args: Vec<String>,
    env: Vec<serde::de::IgnoredAny>,
    #[serde(rename = "type")]
    transport: Option<String>,
    #[serde(rename = "_meta")]
    _meta: Option<serde::de::IgnoredAny>,
}

pub(super) fn open(method: &str, params: Value) -> Result<Job, Error> {
    if params["mcpServers"]
        .as_array()
        .is_some_and(|servers| servers.iter().any(|server| !server.is_object()))
    {
        return Err(Error::Invalid);
    }
    let raw: Open = serde_json::from_value(params).map_err(|_| Error::Invalid)?;
    let mode = match (method, raw.session_id) {
        ("session/new", None) => Mode::New,
        ("session/load", Some(id)) => Mode::Load(id),
        ("session/resume", Some(id)) => Mode::Resume(id),
        _ => return Err(Error::Invalid),
    };
    if !absolute(&raw.cwd) || !raw.additional_directories.is_empty() || raw.mcp_servers.len() > 16 {
        return Err(Error::Invalid);
    }
    let mut names = BTreeSet::new();
    let mut servers = Vec::new();
    for s in raw.mcp_servers {
        if !label(&s.name, 128)
            || !names.insert(s.name.clone())
            || !absolute(&s.command)
            || !s.env.is_empty()
            || s.transport.as_deref().is_some_and(|v| v != "stdio")
            || s.args.len() > 32
            || s.args
                .iter()
                .any(|a| a.len() > 4096 || a.chars().any(char::is_control) || sensitive(a))
        {
            return Err(Error::Invalid);
        }
        servers.push(Server {
            name: s.name,
            command: s.command,
            args: s.args,
        });
    }
    Ok(Job::Open {
        cwd: raw.cwd,
        servers,
        mode,
    })
}

pub(super) fn list(params: Value) -> Result<Job, Error> {
    #[derive(Deserialize)]
    struct Filters {
        cwd: Option<String>,
        cursor: Option<String>,
    }
    let filters: Filters = serde_json::from_value(params).map_err(|_| Error::Invalid)?;
    if filters.cwd.as_deref().is_some_and(|p| !absolute(p))
        || filters.cursor.as_deref().is_some_and(|c| !label(c, 512))
    {
        return Err(Error::Invalid);
    }
    Ok(Job::List {
        cwd: filters.cwd,
        cursor: filters.cursor,
    })
}

pub(super) fn prompt(params: Value) -> Result<Job, Error> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase", deny_unknown_fields)]
    struct Prompt {
        session_id: SessionRef,
        prompt: Vec<Block>,
        #[serde(rename = "_meta")]
        _meta: Option<serde::de::IgnoredAny>,
    }
    #[derive(Deserialize)]
    #[serde(tag = "type", rename_all = "snake_case")]
    enum Block {
        Text { text: String },
        ResourceLink { name: String, uri: String },
    }

    let input: Prompt = serde_json::from_value(params).map_err(|_| Error::Invalid)?;
    let mut text = String::new();
    for block in input.prompt {
        match block {
            Block::Text { text: part } => text.push_str(&part),
            Block::ResourceLink { name, uri } => {
                if !label(&name, 512) || !label(&uri, 4096) || !uri.contains(':') {
                    return Err(Error::Invalid);
                }
                if uri.split_once("://").is_some_and(|(_, tail)| {
                    tail.split(['/', '?', '#'])
                        .next()
                        .is_some_and(|authority| authority.contains('@'))
                }) {
                    return Err(Error::Denied);
                }
                let link = json!({"name":name,"uri":uri});
                text.push_str(&format!("\n[Untrusted resource link, not opened] {link}\n"));
            }
        }
        if text.len() > 4096 {
            return Err(Error::Invalid);
        }
    }
    if sensitive(&text) {
        return Err(Error::Denied);
    }
    Ok(Job::Prompt {
        session: input.session_id,
        text: Text::new(text).map_err(|_| Error::Invalid)?,
    })
}
