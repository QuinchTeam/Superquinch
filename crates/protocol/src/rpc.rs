use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, de::IgnoredAny};

use crate::{Call, Reply};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(try_from = "String")]
enum Version {
    #[serde(rename = "2.0")]
    V2,
}

// A derived enum also accepts {"2.0":null}. Only a string is a version.
impl TryFrom<String> for Version {
    type Error = &'static str;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        (text == "2.0")
            .then_some(Self::V2)
            .ok_or("invalid JSON-RPC version")
    }
}

/// Transport correlation only. Never persisted as an idempotency key.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum RpcId {
    Number(u64),
    String(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Request {
    jsonrpc: Version,
    pub id: RpcId,
    #[serde(flatten)]
    pub call: Call,
}

impl Request {
    pub fn new(id: RpcId, call: Call) -> Self {
        Self {
            jsonrpc: Version::V2,
            id,
            call,
        }
    }
}

/// Only fixed descriptions and sanitized domain categories may cross this boundary.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Fault {
    pub code: i32,
    pub message: String,
}

impl Fault {
    pub fn new(code: i32, message: &'static str) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn invalid_params() -> Self {
        Self::new(-32602, "Invalid params")
    }

    pub fn internal() -> Self {
        Self::new(-32603, "Internal error")
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "RPC error {}: {}",
            self.code,
            self.message.escape_default()
        )
    }
}

impl std::error::Error for Fault {}

/// The durable portion of the response excludes the transport ID.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Result(Reply),
    Error(Fault),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(from = "WireResponse")]
pub struct Response {
    jsonrpc: Version,
    pub id: Option<RpcId>,
    #[serde(flatten)]
    pub outcome: Outcome,
}

// A flattened enum alone accepts an object containing both success and failure.
// Decode each complete envelope strictly before exposing any outcome to a client.
#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum WireResponse {
    Success {
        jsonrpc: Version,
        id: RpcId,
        result: Reply,
    },
    Failure {
        jsonrpc: Version,
        id: Option<RpcId>,
        error: Fault,
    },
}

impl From<WireResponse> for Response {
    fn from(value: WireResponse) -> Self {
        match value {
            WireResponse::Success {
                jsonrpc,
                id,
                result,
            } => Self {
                jsonrpc,
                id: Some(id),
                outcome: Outcome::Result(result),
            },
            WireResponse::Failure { jsonrpc, id, error } => Self {
                jsonrpc,
                id,
                outcome: Outcome::Error(error),
            },
        }
    }
}

impl Response {
    pub fn new(id: RpcId, outcome: Outcome) -> Self {
        Self {
            jsonrpc: Version::V2,
            id: Some(id),
            outcome,
        }
    }

    pub fn error(id: Option<RpcId>, fault: Fault) -> Self {
        Self {
            jsonrpc: Version::V2,
            id,
            outcome: Outcome::Error(fault),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    #[serde(rename = "jsonrpc")]
    _version: Version,
    #[serde(default, deserialize_with = "present_id")]
    id: Option<RpcId>,
    method: String,
    #[serde(default)]
    params: serde_json::Value,
}

fn present_id<'de, D: Deserializer<'de>>(d: D) -> Result<Option<RpcId>, D::Error> {
    RpcId::deserialize(d).map(Some)
}

/// Notifications are never dispatched as commands or answered.
#[derive(Debug, PartialEq, Eq)]
pub enum Incoming {
    Request(Request),
    Notification,
    Rejected(Response),
}

// Serde accepts many nested structs as positional arrays. This profile only
// allows named records. Decode the original bytes again below to retain
// duplicate-field and type checks that a Value round trip would lose.
fn named_params(method: &str, params: &serde_json::Value) -> bool {
    if !params.is_object() {
        return false;
    }
    match method {
        "v1/plan.submit" | "v1/plan.prepare" => super::named_plan(&params["spec"]),
        "v1/plan.control" => params
            .get("guard")
            .is_none_or(|v| v.is_null() || v.is_object()),
        "v1/editor.run" => params["prompt"]["scope"].is_object(),
        m if m.starts_with("v1/editor.") => {
            params["scope"].is_object()
                && params.get("servers").is_none_or(|list| {
                    list.as_array()
                        .is_some_and(|items| items.iter().all(serde_json::Value::is_object))
                })
        }
        // Unit enums also accept an externally tagged object by default.
        "v1/workspace.feedback" => params["feedback"]["source"].is_string(),
        "v1/memory.add" => params["scope"].is_string() && params["kind"].is_string(),
        "v1/memory.bind" => params["space"].is_object(),
        "v1/memory.attach" | "v1/memory.search" => params["budget"].is_object(),
        _ => true,
    }
}

/// Decode the bounded local JSON-RPC profile. Never echo invalid input or serde diagnostics.
pub fn decode(frame: &[u8]) -> Incoming {
    let reject = |id, fault| Incoming::Rejected(Response::error(id, fault));
    if frame.len() > crate::MAX_FRAME {
        return reject(None, Fault::new(-32600, "Invalid Request"));
    }
    let header = match serde_json::from_slice::<Header>(frame) {
        Ok(header) => header,
        Err(_) if serde_json::from_slice::<IgnoredAny>(frame).is_err() => {
            return reject(None, Fault::new(-32700, "Parse error"));
        }
        Err(_) => return reject(None, Fault::new(-32600, "Invalid Request")),
    };
    if !frame.trim_ascii_start().starts_with(b"{") {
        return reject(None, Fault::new(-32600, "Invalid Request"));
    }
    let Some(id) = header.id else {
        return Incoming::Notification;
    };
    if let RpcId::String(text) = &id
        && (text.len() > 64 || text.is_empty() || text.chars().any(char::is_control))
    {
        return reject(None, Fault::new(-32600, "Invalid Request"));
    }
    if !header.method.starts_with("v1/") {
        return reject(
            Some(id),
            Fault::new(-32001, "Unsupported local protocol version"),
        );
    }
    if !Call::known(&header.method) {
        return reject(Some(id), Fault::new(-32601, "Method not found"));
    }
    if !named_params(&header.method, &header.params) {
        return reject(Some(id), Fault::invalid_params());
    }
    match serde_json::from_slice(frame) {
        Ok(request) => Incoming::Request(request),
        Err(_) => reject(Some(id), Fault::invalid_params()),
    }
}
