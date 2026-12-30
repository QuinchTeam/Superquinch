//! Regression seeds and deterministic mutations for bounded local JSON-RPC.
use superquinch_protocol::{Incoming, MAX_FRAME, Response, decode, strict_json};

const REQUEST: &str = include_str!("fixtures/request.json");
const RESPONSE: &str = include_str!("fixtures/response.json");

#[test]
fn every_dispatched_single_byte_mutation_has_one_stable_interpretation() {
    // Include a durable mutation, an ephemeral decision and a notification.
    // Sweep every byte so each ID, delimiter and multibyte boundary is tested.
    let approval = r#"{"jsonrpc":"2.0","id":"Δ","method":"v1/approval.decide","params":{"session":"22222222-2222-4222-8222-222222222222","id":"11111111-1111-4111-8111-111111111111","digest":"abc","allow":false}}"#;
    for seed in [
        REQUEST,
        approval,
        include_str!("fixtures/notification.json"),
    ] {
        let mut bytes = seed.trim_end().as_bytes().to_owned();
        let original = decode(&bytes);
        assert!(!matches!(original, Incoming::Rejected(_)));
        for index in 0..bytes.len() {
            let saved = bytes[index];
            for byte in [0, 0xff, b'\n', b'"', b'\\', b'0', b']', b'}'] {
                bytes[index] = byte;
                if let Incoming::Request(request) = decode(&bytes) {
                    assert!(matches!(original, Incoming::Request(_)));
                    let value = strict_json(&bytes).unwrap();
                    assert!(value["params"].is_object());
                    assert_eq!(value["id"], serde_json::to_value(&request.id).unwrap());
                    let canonical = serde_json::to_vec(&request).unwrap();
                    assert_eq!(decode(&canonical), Incoming::Request(request));
                }
            }
            bytes[index] = saved;
        }
    }
}

#[test]
fn versions_are_strings_and_response_envelopes_are_objects() {
    // Serde enum variants can also be represented as externally tagged objects.
    let invalid = r#"{"2.0":null}"#;
    let request = REQUEST.replace(r#""2.0""#, invalid);
    for response in [
        r#"["2.0",7,{"type":"stopping"}]"#.into(),
        r#"["2.0",7,{"code":-32602,"message":"Invalid params"}]"#.into(),
        RESPONSE.replace(r#""2.0""#, invalid),
    ] {
        assert!(
            serde_json::from_str::<Response>(&response).is_err(),
            "{response}"
        );
    }
    assert!(matches!(decode(request.as_bytes()), Incoming::Rejected(_)));
}

#[test]
fn strict_json_counts_empty_containers_toward_depth() {
    for (open, close) in [("[", "]"), (r#"{"key":"#, "}")] {
        for (leaf, depth) in [("null", 32), ("[]", 31), ("{}", 31)] {
            let input = |n| format!("{}{}{}", open.repeat(n), leaf, close.repeat(n));
            assert!(strict_json(input(depth).as_bytes()).is_ok());
            assert!(strict_json(input(depth + 1).as_bytes()).is_err(), "{leaf}");
        }
    }
}

#[test]
fn oversized_but_otherwise_valid_requests_do_not_dispatch() {
    let mut bytes = REQUEST.trim().as_bytes().to_owned();
    bytes.resize(MAX_FRAME, b' ');
    assert!(matches!(decode(&bytes), Incoming::Request(_)));
    bytes.push(b' ');
    assert!(matches!(decode(&bytes), Incoming::Rejected(_)));
}

#[test]
fn authorization_selectors_are_scalar_strings() {
    use serde_json::json;
    let key = "11111111-1111-4111-8111-111111111111";
    let remember = json!({"key":key, "session":key, "scope":"session",
        "kind":"decision","source":"operator","body":"use local fixtures","ttl_secs":60});
    let feedback = json!({"key":key, "task":key, "check":"review", "revision":"abc",
        "feedback":{"source":"human","constraint":"test","remediation":"fix"}});
    for (method, params, selector) in [
        ("v1/memory.add", remember.clone(), "/scope"),
        ("v1/memory.add", remember, "/kind"),
        ("v1/workspace.feedback", feedback, "/feedback/source"),
    ] {
        let mut request = json!({"jsonrpc":"2.0","id":1,"method":method,"params":params});
        let parse = |input: &serde_json::Value| decode(input.to_string().as_bytes());
        assert!(matches!(parse(&request), Incoming::Request(_)));
        let field = request["params"].pointer_mut(selector).unwrap();
        let label = field.take().as_str().unwrap().to_owned();
        *field = json!({label: null});
        assert!(
            matches!(parse(&request), Incoming::Rejected(_)),
            "{request}"
        );
    }
}
