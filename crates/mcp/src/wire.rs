//! Reject duplicate JSON keys, ambiguous envelopes and unsolicited requests.
//! Server text and errors never appear in a local error message.

use crate::Error;
use serde_json::Value;

pub(super) enum Reply {
    Result(Value),
    Error(i64),
    Notification,
}

pub(super) fn parse(bytes: &[u8], expected: u32) -> Result<Reply, Error> {
    let mut envelope = superquinch_protocol::strict_json(bytes).map_err(|_| Error::Protocol)?;
    let object = envelope.as_object_mut().ok_or(Error::Protocol)?;
    if object.remove("jsonrpc").as_ref().and_then(Value::as_str) != Some("2.0") {
        return Err(Error::Protocol);
    }
    if let Some(method) = object.remove("method") {
        if matches!(
            method.as_str(),
            Some("notifications/message" | "notifications/progress")
        ) && object.remove("params").is_none_or(|v| v.is_object())
            && object.is_empty()
        {
            return Ok(Reply::Notification);
        }
        return Err(Error::Protocol);
    }
    if object.remove("id").and_then(|id| id.as_u64()) != Some(u64::from(expected))
        || object.len() != 1
    {
        return Err(Error::Protocol);
    }
    if let Some(result) = object.remove("result")
        && result.is_object()
        && result
            .get("resultType")
            .is_none_or(|kind| kind == "complete")
    {
        return Ok(Reply::Result(result));
    }
    if let Some(error) = object.get("error")
        && error.get("message").is_some_and(Value::is_string)
        && let Some(code) = error.get("code").and_then(Value::as_i64)
    {
        return Ok(Reply::Error(code));
    }
    Err(Error::Protocol)
}
