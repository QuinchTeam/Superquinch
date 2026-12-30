//! A deliberately closed JSON Schema 2020-12 subset. Reject unsupported
//! assertions even when the affected field was omitted. Never fetch a $ref.

use std::collections::BTreeSet;

use serde_json::{Map, Value};
use superquinch_core::sensitive;

use crate::{Error, forbidden, hash, server_name};

const MAX_FIELDS: usize = 32;
const MAX_DEPTH: usize = 8;

/// SHA-256 of compact inputSchema JSON after recursively sorting object keys.
/// Returns an error for schemas outside the local gate's supported subset.
pub fn schema_digest(input: &Value) -> Result<String, Error> {
    if input.get("type").and_then(Value::as_str) != Some("object") {
        return Err(Error::Schema);
    }
    inspect(input, None, 0)?;
    let mut sorted = input.clone();
    sorted.sort_all_objects();
    let raw = serde_json::to_string(&sorted).map_err(|_| Error::Schema)?;
    if raw.len() > 16 * 1024 || sensitive(&raw) {
        return Err(Error::Schema);
    }
    hash(&sorted)
}

pub(super) fn verify(input: &Value, expected: &str, arguments: &Value) -> Result<(), Error> {
    if schema_digest(input)? != expected {
        return Err(Error::Schema);
    }
    inspect(input, Some(arguments), 0)
}

pub(super) fn arguments(value: &Value) -> Result<(), Error> {
    if !value.is_object() || !safe(value, 0) {
        return Err(Error::Arguments);
    }
    let raw = serde_json::to_string(value).map_err(|_| Error::Arguments)?;
    if raw.len() > 4096 || sensitive(&raw) {
        return Err(Error::Arguments);
    }
    Ok(())
}

fn safe(value: &Value, depth: usize) -> bool {
    if depth > MAX_DEPTH {
        return false;
    }
    match value {
        Value::Object(fields) => {
            fields.len() <= MAX_FIELDS
                && fields
                    .iter()
                    .all(|(key, v)| field(key) && safe(v, depth + 1))
        }
        Value::Array(a) => a.len() <= MAX_FIELDS && a.iter().all(|v| safe(v, depth + 1)),
        Value::String(s) => s.len() <= 4096 && !forbidden(s),
        Value::Number(n) => n.as_i64().is_some_and(|n| n.unsigned_abs() < (1 << 53)),
        Value::Bool(_) => true,
        Value::Null => false,
    }
}

fn field(key: &str) -> bool {
    server_name(key) && !crate::private_text(key)
}

fn inspect(schema: &Value, value: Option<&Value>, depth: usize) -> Result<(), Error> {
    if depth > MAX_DEPTH {
        return Err(Error::Schema);
    }
    let node = schema.as_object().ok_or(Error::Schema)?;
    let kind = node
        .get("type")
        .and_then(Value::as_str)
        .ok_or(Error::Schema)?;
    for (key, item) in node {
        match key.as_str() {
            "type" => {}
            "$schema" if depth == 0 && item == "https://json-schema.org/draft/2020-12/schema" => {}
            "title" | "description" if item.is_string() => {}
            "required" | "properties" if kind == "object" => {}
            "additionalProperties" if kind == "object" && item == false => {}
            "items" if kind == "array" => {}
            "enum" if matches!(kind, "integer" | "boolean" | "string") => {
                let items = item.as_array().ok_or(Error::Schema)?;
                if items.is_empty()
                    || items.len() > MAX_FIELDS
                    || items
                        .iter()
                        .enumerate()
                        .any(|(i, v)| !safe(v, depth) || !scalar(kind, v) || items[..i].contains(v))
                {
                    return Err(Error::Schema);
                }
                if value.is_some_and(|v| !items.contains(v)) {
                    return Err(Error::Arguments);
                }
            }
            _ => return Err(Error::Schema),
        }
    }
    match kind {
        "object" => object(node, value, depth),
        "array" => {
            let items = node.get("items").ok_or(Error::Schema)?;
            // Validate the element schema even for absent or empty arrays.
            if let Some(value) = value {
                let entries = value.as_array().ok_or(Error::Arguments)?;
                if !entries.is_empty() {
                    return entries
                        .iter()
                        .try_for_each(|entry| inspect(items, Some(entry), depth + 1));
                }
            }
            inspect(items, None, depth + 1)
        }
        "integer" | "boolean" | "string" => {
            if value.is_some_and(|v| !scalar(kind, v)) {
                return Err(Error::Arguments);
            }
            Ok(())
        }
        _ => Err(Error::Schema),
    }
}

fn scalar(kind: &str, value: &Value) -> bool {
    match kind {
        "integer" => value.is_i64() || value.is_u64(),
        "boolean" => value.is_boolean(),
        "string" => value.is_string(),
        _ => false,
    }
}

fn object(node: &Map<String, Value>, value: Option<&Value>, depth: usize) -> Result<(), Error> {
    let empty = Map::new();
    let fields = match node.get("properties") {
        Some(v) => v.as_object().ok_or(Error::Schema)?,
        None => &empty,
    };
    if fields.len() > MAX_FIELDS || fields.keys().any(|key| !field(key)) {
        return Err(Error::Schema);
    }
    let supplied = value
        .map(|v| v.as_object().ok_or(Error::Arguments))
        .transpose()?;
    if supplied.is_some_and(|props| props.keys().any(|key| !fields.contains_key(key))) {
        return Err(Error::Arguments);
    }
    if let Some(required) = node.get("required") {
        let mut seen = BTreeSet::new();
        for key in required.as_array().ok_or(Error::Schema)? {
            let name = key.as_str().ok_or(Error::Schema)?;
            if !fields.contains_key(name) || !seen.insert(name) {
                return Err(Error::Schema);
            }
            if supplied.is_some_and(|obj| !obj.contains_key(name)) {
                return Err(Error::Arguments);
            }
        }
    }
    for (key, child) in fields {
        inspect(child, supplied.and_then(|obj| obj.get(key)), depth + 1)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn enforce_nested_schema_even_when_properties_or_arrays_are_optional() {
        let schema = json!({
            "$schema":"https://json-schema.org/draft/2020-12/schema",
            "type":"object",
            "properties":{
              "items":{"type":"array","items":{"type":"object","properties":{
                          "key":{"type":"integer","enum":[1,2]},
                          "enabled":{"type":"boolean"}
                       },"required":["key"]}}
            },"required":["items"]
        });
        let digest = schema_digest(&schema).unwrap();
        for good in [
            json!({"items":[]}),
            json!({"items":[{"key":1},{"key":2,"enabled":false}]}),
        ] {
            assert!(verify(&schema, &digest, &good).is_ok());
        }
        for bad in [
            json!({}),
            json!({"items":[],"other":true}),
            json!({"items":true}),
            json!({"items":[{"key":true}]}),
            json!({"items":[{"key":3}]}),
            json!({"items":[{"enabled":true}]}),
            json!({"items":[{"key":1,"enabled":"no"}]}),
        ] {
            assert_eq!(verify(&schema, &digest, &bad), Err(Error::Arguments));
        }
        let mut unsupported = schema;
        unsupported["properties"]["items"]["items"]["properties"]["key"]["minimum"] = json!(0);
        assert_eq!(
            verify(&unsupported, &digest, &json!({"items":[]})),
            Err(Error::Schema)
        );
    }
}
