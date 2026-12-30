#![cfg(test)]
#![forbid(unsafe_code)]

use serde_json::{Value, json};
use superquinch_mcp::{Error, Tool, schema_digest};

fn policy() -> Tool {
    Tool {
        name: "queue".into(),
        server: "my.server".into(),
        principal: "department".into(),
        workspace: "work".into(),
        binary: if cfg!(windows) {
            r"C:\tools\server.exe"
        } else {
            "/opt/tools/server"
        }
        .into(),
        args: vec!["--mode".into(), "stdio".into()],
        sha256: "a".repeat(64),
        tool: "find.resource".into(),
        schema_sha256: schema_digest(&json!({"type":"object"})).unwrap(),
        timeout_ms: 5000,
    }
}

#[test]
fn acp_match_requires_private_exact_argv_empty_env_and_owner() {
    let tool = policy();
    let command = tool.binary.to_str().unwrap();
    let allowed = |principal, workspace, name, command, args: &[String], empty| {
        tool.matches_server(principal, workspace, name, command, args, empty)
    };
    assert!(allowed(
        "department",
        "work",
        "my.server",
        command,
        &tool.args,
        true
    ));
    assert!(!allowed(
        "other",
        "work",
        "my.server",
        command,
        &tool.args,
        true
    ));
    assert!(!allowed(
        "department",
        "other",
        "my.server",
        command,
        &tool.args,
        true
    ));
    assert!(!allowed(
        "department",
        "work",
        "other",
        command,
        &tool.args,
        true
    ));
    assert!(!allowed(
        "department",
        "work",
        "my.server",
        "server",
        &tool.args,
        true
    ));
    assert!(!allowed(
        "department",
        "work",
        "my.server",
        command,
        &[],
        true
    ));
    assert!(!allowed(
        "department",
        "work",
        "my.server",
        command,
        &tool.args,
        false
    ));
    let mut args = tool.args.clone();
    args.reverse();
    assert!(!allowed(
        "department",
        "work",
        "my.server",
        command,
        &args,
        true
    ));
}

#[test]
fn authorization_binds_every_policy_field_and_sorted_arguments() {
    let tool = policy();
    let args = json!({"mode":"plain","query":"hello"});
    let stamp = tool.authorize("department", "work", &args).unwrap();
    let reordered: Value = serde_json::from_str(r#"{"query":"hello","mode":"plain"}"#).unwrap();
    assert_eq!(
        tool.authorize("department", "work", &reordered).unwrap(),
        stamp
    );
    assert_ne!(
        tool.authorize("department", "work", &json!({})).unwrap(),
        stamp
    );
    assert_eq!(
        tool.authorize("personal", "work", &args),
        Err(Error::Policy)
    );
    assert_eq!(
        tool.authorize("department", "other", &args),
        Err(Error::Policy)
    );
    let mut change = serde_json::to_value(&tool).unwrap();
    for key in [
        "name",
        "principal",
        "workspace",
        "server",
        "binary",
        "args",
        "sha256",
        "tool",
        "schema_sha256",
        "timeout_ms",
    ] {
        let old = change[key].take();
        change[key] = match key {
            "binary" => json!(tool.binary.with_file_name("changed.exe")),
            "args" => json!([]),
            "sha256" | "schema_sha256" => json!("b".repeat(64)),
            "timeout_ms" => json!(1000),
            _ => json!("other"),
        };
        let altered: Tool = serde_json::from_value(change.clone()).unwrap();
        assert_ne!(altered.digest().unwrap(), tool.digest().unwrap(), "{key}");
        change[key] = old;
    }
    change["env"] = json!([]);
    assert!(serde_json::from_value::<Tool>(change).is_err());
}

#[test]
fn malformed_sensitive_and_unbounded_inputs_are_denied() {
    let mut bad = policy();
    bad.binary = "server".into();
    assert_eq!(bad.digest(), Err(Error::Policy));
    let mut bad = policy();
    bad.sha256 = "A".repeat(64);
    assert_eq!(bad.digest(), Err(Error::Policy));
    for arg in [
        "abc\n".to_owned(),
        "a".repeat(2049),
        "--token".into(),
        "--api-key".into(),
        "Bearer private".into(),
    ] {
        let mut bad = policy();
        bad.args = vec![arg];
        assert_eq!(bad.digest(), Err(Error::Policy));
    }
    let tool = policy();
    for args in [
        json!(false),
        json!([]),
        json!({"payload":"é".repeat(2048)}),
        json!({"query":"line\nbreak"}),
        json!({"user":{"accessToken":"do not pass"}}),
        json!({"name":["x",null]}),
        json!({"text":"Bearer private"}),
        json!({"number":1.1}),
        json!({"number":9007199254740992_u64}),
        json!({"array":vec![0;33]}),
    ] {
        assert_eq!(
            tool.authorize("department", "work", &args),
            Err(Error::Arguments)
        );
    }
    assert!(!format!("{tool:?}").contains("stdio"));
}

#[test]
fn schemas_pin_exact_declarations_and_never_follow_references() {
    assert_eq!(
        schema_digest(&json!({"type":"object"})).unwrap(),
        "a2c799262a3ce3c19ef5cdd983bf3d12b43ab3c426227091b909dcb7054738c0"
    );
    for bad in [
        json!({"type":"array"}),
        json!({"type":"object","properties":{"p":{"$ref":"https://invalid.example/file"}}}),
        json!({"type":"object","properties":{"p":{"type":"string","pattern":"[ab]"}}}),
        json!({"type":"object","required":["unknown"]}),
        json!({"type":"object","additionalProperties":true}),
        json!({"type":"object","$schema":"http://json-schema.org/draft-07/schema#"}),
        json!({"type":"object","properties":{"a":{"type":"integer","enum":[1,1]}}}),
        json!({"type":"object","properties":{"a":{"type":"array"}}}),
        json!({"type":"object","properties":{"a":{"type":"integer"}},"required":["a","a"]}),
    ] {
        assert_eq!(schema_digest(&bad), Err(Error::Schema));
    }
}
