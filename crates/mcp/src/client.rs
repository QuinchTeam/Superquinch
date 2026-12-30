use std::{collections::BTreeSet, time::Duration};

use serde_json::{Value, json};

use superquinch_supervisor::LineProcess;
use tokio::time::timeout;

use crate::{
    Error, Output, Tool, directional, schema, server_name,
    wire::{self, Reply},
};

const MODERN: &str = "2026-07-28";
const LEGACY: &str = "2025-11-25";
const MAX_PAGES: usize = 8;
const MAX_TOOLS: usize = 256;
const MAX_FRAME: usize = 64 * 1024;
const MAX_RESPONSE: usize = 256 * 1024;

pub(super) trait Transport {
    async fn write(&mut self, bytes: &[u8]) -> Result<(), Error>;
    async fn read(&mut self) -> Result<Vec<u8>, Error>;
}

impl Transport for LineProcess {
    async fn write(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.send(bytes).await.map_err(|_| Error::Transport)
    }
    async fn read(&mut self) -> Result<Vec<u8>, Error> {
        self.recv()
            .await
            .map_err(|_| Error::Transport)?
            .ok_or(Error::Transport)
    }
}

struct Client<'a, T> {
    transport: &'a mut T,
    id: u32,
    notifications: usize,
    bytes: usize,
}

pub(super) async fn exchange(
    transport: &mut impl Transport,
    tool: &Tool,
    arguments: &Value,
) -> Result<Output, Error> {
    let mut client = Client {
        transport,
        id: 0,
        notifications: 0,
        bytes: 0,
    };
    let probe = Duration::from_millis((tool.timeout_ms / 3).clamp(1, 2000));
    let revision = client.negotiate(probe).await?;
    client.check_listing(revision, tool, arguments).await?;
    // From the first attempted write onwards, even a timeout or broken pipe
    // can represent an executed tool. No re-negotiation, reconnect or retry.
    let params = json!({"name": tool.tool, "arguments": arguments});
    let result = client
        .request(revision, "tools/call", params)
        .await
        .map_err(|_| Error::Uncertain)?;
    output(revision, result).ok_or(Error::Uncertain)
}

fn identity() -> Value {
    json!({"name": env!("CARGO_PKG_NAME"), "version": env!("CARGO_PKG_VERSION")})
}

impl<T: Transport> Client<'_, T> {
    async fn send(&mut self, revision: &str, method: &str, mut params: Value) -> Result<(), Error> {
        self.id += 1;
        if revision == MODERN {
            params["_meta"] = json!({
                "io.modelcontextprotocol/protocolVersion": MODERN,
                "io.modelcontextprotocol/clientCapabilities": {},
                "io.modelcontextprotocol/clientInfo": identity(),
            });
        }
        let request = json!({"jsonrpc":"2.0","id":self.id,"method":method,"params":params});
        let raw = serde_json::to_vec(&request).map_err(|_| Error::Protocol)?;
        self.transport.write(&raw).await
    }

    async fn receive(&mut self) -> Result<Reply, Error> {
        loop {
            let bytes = self.transport.read().await?;
            if bytes.len() > MAX_FRAME || bytes.iter().any(|b| matches!(b, b'\n' | b'\r')) {
                return Err(Error::Protocol);
            }
            self.bytes += bytes.len();
            if self.bytes > MAX_RESPONSE {
                return Err(Error::Protocol);
            }
            match wire::parse(&bytes, self.id)? {
                Reply::Notification if self.notifications < 16 => self.notifications += 1,
                Reply::Notification => return Err(Error::Protocol),
                response => return Ok(response),
            }
        }
    }

    async fn request(
        &mut self,
        revision: &str,
        method: &str,
        params: Value,
    ) -> Result<Value, Error> {
        self.send(revision, method, params).await?;
        match self.receive().await? {
            Reply::Result(result) => Ok(result),
            _ => Err(Error::Protocol),
        }
    }

    async fn negotiate(&mut self, probe: Duration) -> Result<&'static str, Error> {
        self.send(MODERN, "server/discover", json!({})).await?;
        match timeout(probe, self.receive()).await {
            Ok(Ok(Reply::Result(result))) => {
                let versions = result.get("supportedVersions").and_then(Value::as_array);
                if !versions.is_some_and(|items| {
                    items.iter().all(Value::is_string) && items.iter().any(|v| v == MODERN)
                }) || !tools(&result)
                {
                    return Err(Error::Version);
                }
                return Ok(MODERN);
            }
            // A recognized modern error identifies a modern peer. We support
            // exactly one modern revision, so there is no alternate to retry.
            Ok(Ok(Reply::Error(-32022..=-32020))) => return Err(Error::Version),
            Ok(Err(e)) => return Err(e),
            Ok(Ok(Reply::Notification)) => return Err(Error::Protocol),
            Ok(Ok(Reply::Error(_))) | Err(_) => {}
        }

        let result = self
            .request(
                LEGACY,
                "initialize",
                json!({
                    "protocolVersion": LEGACY, "capabilities": {}, "clientInfo": identity()
                }),
            )
            .await?;
        if result.get("protocolVersion").is_none_or(|v| v != LEGACY)
            || !tools(&result)
            || !["name", "version"].iter().all(|key| {
                result
                    .get("serverInfo")
                    .and_then(|info| info.get(*key))
                    .is_some_and(Value::is_string)
            })
        {
            return Err(Error::Version);
        }
        self.transport
            .write(br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#)
            .await?;
        Ok(LEGACY)
    }

    async fn check_listing(
        &mut self,
        revision: &str,
        tool: &Tool,
        arguments: &Value,
    ) -> Result<(), Error> {
        let mut names = BTreeSet::new();
        let mut cursors = BTreeSet::new();
        let mut params = json!({});
        for _ in 0..MAX_PAGES {
            let page = self.request(revision, "tools/list", params).await?;
            let tools = page
                .get("tools")
                .and_then(Value::as_array)
                .ok_or(Error::Protocol)?;
            for item in tools {
                let name = item
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or(Error::Protocol)?;
                if !server_name(name) || !names.insert(name.to_owned()) || names.len() > MAX_TOOLS {
                    return Err(Error::Protocol);
                }
                if name == tool.tool {
                    if item.get("outputSchema").is_some()
                        || item.get("execution").is_some_and(|v| {
                            !v.is_object()
                                || v.get("taskSupport").is_some_and(|s| {
                                    !matches!(s.as_str(), Some("optional" | "forbidden"))
                                })
                        })
                    {
                        return Err(Error::Schema);
                    }
                    schema::verify(
                        item.get("inputSchema").ok_or(Error::Schema)?,
                        &tool.schema_sha256,
                        arguments,
                    )?;
                }
            }
            let Some(cursor) = page.get("nextCursor") else {
                return names
                    .contains(&tool.tool)
                    .then_some(())
                    .ok_or(Error::Schema);
            };
            let cursor = cursor.as_str().ok_or(Error::Protocol)?;
            if cursor.is_empty() || cursor.len() > 1024 || !cursors.insert(cursor.to_owned()) {
                return Err(Error::Protocol);
            }
            params = json!({"cursor":cursor});
        }
        Err(Error::Protocol)
    }
}

fn tools(result: &Value) -> bool {
    result
        .get("capabilities")
        .and_then(|v| v.get("tools"))
        .is_some_and(Value::is_object)
}

fn output(revision: &str, result: Value) -> Option<Output> {
    let is_error = match result.get("isError") {
        None => false,
        Some(v) => v.as_bool()?,
    };
    if result.get("structuredContent").is_some() {
        return None;
    }
    let blocks = result.get("content")?.as_array()?;
    if blocks.is_empty() || blocks.len() > 16 {
        return None;
    }
    let mut chunks = Vec::new();
    let mut size = blocks.len() - 1;
    for item in blocks {
        if item.get("type")? != "text" {
            return None;
        }
        let chunk = item.get("text")?.as_str()?;
        size += chunk.len();
        if size > 4096 {
            return None;
        }
        chunks.push(chunk);
    }
    let mut text = chunks.join("\n");
    if text.trim().is_empty() {
        return None;
    }
    if crate::private_text(&text)
        || crate::private_text(&chunks.concat())
        || text
            .chars()
            .any(|c| directional(c) || c.is_control() && !matches!(c, '\n' | '\t'))
    {
        text = "[redacted MCP output]".into();
    }
    Some(Output {
        revision: revision.to_owned(),
        text,
        is_error,
    })
}

#[cfg(test)]
mod tests;
