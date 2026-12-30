use std::io::ErrorKind;

use superquinch_protocol::{
    Call, Fault, Incoming, MAX_FRAME, Outcome, Request, Response, RpcId, decode, read_frame,
    write_frame,
};
use tokio::io::{AsyncWriteExt, BufReader, duplex};

const REQUEST: &str = include_str!("fixtures/request.json");
const RESPONSE: &str = include_str!("fixtures/response.json");
const NOTIFICATION: &str = include_str!("fixtures/notification.json");
const ERROR: &str = include_str!("fixtures/error.json");

#[test]
fn golden_messages_are_stable_and_round_trip() {
    let Incoming::Request(request) = decode(REQUEST.as_bytes()) else {
        panic!("request rejected")
    };
    assert_eq!(request.id, RpcId::Number(7));
    assert!(matches!(request.call, Call::Create { parent: None, .. }));
    assert_eq!(serde_json::to_string(&request).unwrap(), REQUEST.trim());
    assert_eq!(decode(NOTIFICATION.as_bytes()), Incoming::Notification);
    let response: Response = serde_json::from_str(RESPONSE).unwrap();
    assert!(matches!(response.outcome, Outcome::Result(_)));
    assert_eq!(serde_json::to_string(&response).unwrap(), RESPONSE.trim());
    let error = Response::error(Some(request.id), Fault::invalid_params());
    assert_eq!(serde_json::to_string(&error).unwrap(), ERROR.trim());
    assert_eq!(serde_json::from_str::<Response>(ERROR).unwrap(), error);
    let status = Request::new(RpcId::String("client".into()), Call::Status {});
    assert_eq!(
        decode(&serde_json::to_vec(&status).unwrap()),
        Incoming::Request(status)
    );
}

#[test]
fn conflicting_success_and_error_are_never_interpreted_as_success() {
    let both = RESPONSE.replace(
        "\"result\":",
        "\"error\":{\"code\":-32603,\"message\":\"Internal error\"},\"result\":",
    );
    let duplicate = RESPONSE.replace(
        "\"result\":",
        "\"result\":{\"type\":\"stopping\"},\"result\":",
    );
    for response in [both, duplicate] {
        assert!(
            serde_json::from_str::<Response>(&response).is_err(),
            "{response}"
        );
    }
}

#[test]
fn validation_distinguishes_malformed_unknown_and_invalid_without_echoing() {
    for (input, code) in [
        ("{".to_owned(), -32700),
        ("[]".to_owned(), -32600),
        (REQUEST.replace("2.0", "1.0"), -32600),
        (REQUEST.replace("\"id\":7", "\"id\":null"), -32600),
        (REQUEST.replace("\"id\":7", "\"id\":7,\"id\":8"), -32600),
        (REQUEST.replace("v1/", "v2/"), -32001),
        (REQUEST.replace("session.create", "other"), -32601),
        (REQUEST.replace("local", "../private"), -32602),
        (
            REQUEST.replace("\"profile\":", "\"extra\":1,\"profile\":"),
            -32602,
        ),
        (
            REQUEST.replace("\"profile\":", "\"profile\":\"other\",\"profile\":"),
            -32602,
        ),
        (REQUEST.replace("11111111-", "bad"), -32602),
    ] {
        let Incoming::Rejected(Response {
            outcome: Outcome::Error(error),
            ..
        }) = decode(input.as_bytes())
        else {
            panic!("expected rejection for {input}")
        };
        assert_eq!(error.code, code, "{input}");
        assert!(!error.message.contains("private"));
    }
    assert_eq!(
        decode(REQUEST.replace("\"id\":7,", "").as_bytes()),
        Incoming::Notification
    );
}

#[tokio::test]
async fn fragmented_and_coalesced_utf8_frames_observe_exact_boundaries() {
    let (mut tx, rx) = duplex(7);
    let sender = tokio::spawn(async move {
        for byte in "\"🐈\"\n{}\n".as_bytes() {
            tx.write_all(&[*byte]).await.unwrap();
        }
        write_frame(&mut tx, &"last").await.unwrap();
    });
    let mut reader = BufReader::new(rx);
    for expected in ["\"🐈\"", "{}", "\"last\""] {
        assert_eq!(
            read_frame(&mut reader).await.unwrap().unwrap(),
            expected.as_bytes()
        );
    }
    assert_eq!(read_frame(&mut reader).await.unwrap(), None);
    sender.await.unwrap();
    let mut coalesced = b"1\n2\n".as_slice();
    for byte in b"12" {
        assert_eq!(read_frame(&mut coalesced).await.unwrap(), Some(vec![*byte]));
    }
}

#[tokio::test]
async fn frame_limit_applies_before_parse_or_write() {
    let bytes = format!("{}\n", "x".repeat(MAX_FRAME));
    assert_eq!(
        read_frame(&mut bytes.as_bytes())
            .await
            .unwrap()
            .unwrap()
            .len(),
        MAX_FRAME
    );
    for (bytes, kind) in [
        (b"partial".to_vec(), ErrorKind::UnexpectedEof),
        (vec![0xff, b'\n'], ErrorKind::InvalidData),
        (vec![b'x'; MAX_FRAME + 1], ErrorKind::InvalidData),
    ] {
        assert_eq!(
            read_frame(&mut bytes.as_slice()).await.unwrap_err().kind(),
            kind
        );
    }
    let mut out = Vec::new();
    assert!(write_frame(&mut out, &"x".repeat(MAX_FRAME)).await.is_err());
    assert!(out.is_empty());
}

#[test]
fn graph_requests_require_named_records() {
    use serde_json::json;
    for spec in [
        json!([[]]),
        json!({"tasks":[],"limits":[]}),
        json!({"tasks":[["x","y","count"]]} ),
    ] {
        for method in ["v1/plan.submit", "v1/plan.prepare"] {
            let frame = json!({"jsonrpc":"2.0","id":9,"method": method,
          "params":{"key":"11111111-1111-4111-8111-111111111111","spec":spec}});
            assert_eq!(
                decode(frame.to_string().as_bytes()),
                Incoming::Rejected(Response::error(
                    Some(RpcId::Number(9)),
                    Fault::invalid_params()
                ))
            );
        }
    }
}

#[test]
fn local_profile_rejects_positional_mutations_and_approvals() {
    for frame in [
        r#"["2.0",1,"v1/daemon.stop",{}]"#,
        r#"{"jsonrpc":"2.0","id":1,"method":"v1/daemon.stop","params":[]}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"v1/approval.decide","params":["11111111-1111-4111-a111-111111111111","22222222-2222-4222-a222-222222222222","decision",true]}"#,
        r#"{"jsonrpc":"2.0","id":3,"method":"v1/editor.list","params":{"scope":["demo","work"]}}"#,
    ] {
        assert!(
            matches!(decode(frame.as_bytes()), Incoming::Rejected(_)),
            "{frame}"
        );
    }
}

#[test]
fn editor_scope_preserves_v1_receipts_and_team_reads_are_distinct() {
    use superquinch_protocol::{EditorScope, Reply};
    let solo = r#"{"repository":"demo","profile":"work"}"#;
    let scope: EditorScope = serde_json::from_str(solo).unwrap();
    assert!(scope.team.is_none());
    assert_eq!(serde_json::to_string(&scope).unwrap(), solo);

    let source = r#"{"jsonrpc":"2.0","id":1,"method":"v1/editor.history","params":{"scope":{"repository":"demo","profile":"work","team":"review"},"session":"11111111-1111-4111-8111-111111111111","offset":0}}"#;
    let Incoming::Request(request) = decode(source.as_bytes()) else {
        panic!()
    };
    assert_eq!(serde_json::to_string(&request).unwrap(), source);
    let Call::EditorHistory {
        session, offset, ..
    } = request.call
    else {
        panic!()
    };
    let entry: Reply = serde_json::from_value(serde_json::json!({
        "type":"editor_objective","session":session,"offset":offset,
        "text":"Input","plan":"22222222-2222-4222-8222-222222222222"
    }))
    .unwrap();
    assert!(entry.matches_call(&request.call));
    assert!(!entry.matches_call(&Call::EditorHistory {
        scope,
        session,
        offset
    }));
    for replacement in [
        r#""team":"../name""#,
        r#""team":"ok","team":"other""#,
        r#""roles":[]"#,
    ] {
        let bad = source.replace(r#""team":"review""#, replacement);
        let decoded = decode(bad.as_bytes());
        assert!(
            matches!(
                decoded,
                Incoming::Rejected(Response {
                    outcome: Outcome::Error(Fault { code: -32602, .. }),
                    ..
                })
            ),
            "{replacement} gave {decoded:?}"
        );
    }
}

#[test]
fn plan_controls_require_an_exact_reply_and_named_guard() {
    use serde_json::json;
    use superquinch_protocol::{PlanRef, Reply, RequestKey, SessionRef};
    let plan = PlanRef::generate();
    let session = SessionRef::generate();
    let mut frame = json!({"jsonrpc":"2.0","id":1,"method":"v1/plan.control","params":{
        "key":RequestKey::generate(), "plan":plan, "paused":true, "revision":9,
        "guard":{"session":session,"cursor":28}
    }});
    let Incoming::Request(call) = decode(frame.to_string().as_bytes()) else {
        panic!()
    };
    let matches = |plan, revision, paused| {
        Reply::PlanControlled {
            plan,
            revision,
            paused,
        }
        .matches_call(&call.call)
    };
    assert!(matches(plan, 10, true));
    assert!(!matches(plan, 9, true));
    assert!(!matches(plan, 10, false));
    assert!(!matches(PlanRef::generate(), 10, true));
    for bad in [
        json!([session, 28]),
        json!({"session": session}),
        json!({"session":session,"cursor":28,"override":true}),
    ] {
        frame["params"]["guard"] = bad;
        assert!(matches!(
            decode(frame.to_string().as_bytes()),
            Incoming::Rejected(_)
        ));
    }
}

#[test]
fn filtered_plan_decisions_fit_a_full_history_page() {
    use superquinch_protocol::{Change, Event, PAGE_LIMIT, PlanGuard, PlanRef, Reply, SessionRef};

    let member = SessionRef::generate();
    let mut event = Event {
        cursor: u64::MAX,
        plan_member: None,
        change: Change::PlanControlled {
            plan: PlanRef::generate(),
            revision: u16::MAX,
            paused: false,
            guard: Some(PlanGuard {
                session: SessionRef::generate(),
                cursor: u64::MAX,
            }),
        },
    };
    assert!(
        serde_json::to_value(&event)
            .unwrap()
            .get("plan_member")
            .is_none()
    );
    event.plan_member = Some(member);
    assert!(event.involves(member));
    assert!(!event.involves(SessionRef::generate()));
    let response = Response::new(
        RpcId::String("\\".repeat(64)),
        Outcome::Result(Reply::History {
            events: vec![event; PAGE_LIMIT as usize],
            next: u64::MAX,
            head: u64::MAX,
        }),
    );
    let frame = serde_json::to_vec(&response).unwrap();
    assert!(frame.len() <= MAX_FRAME);
    assert_eq!(
        serde_json::from_slice::<Response>(&frame).unwrap(),
        response
    );
}
