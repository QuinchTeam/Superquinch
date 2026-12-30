use std::collections::VecDeque;

use super::*;

#[derive(Default)]
struct Transcript {
    requests: Vec<Value>,
    replies: VecDeque<Vec<u8>>,
    silent: bool,
}

impl Transcript {
    fn queued(&mut self, value: Value) {
        self.replies.push_back(serde_json::to_vec(&value).unwrap());
    }

    fn result(&mut self, id: u32, value: Value) {
        self.queued(json!({"jsonrpc":"2.0", "id":id, "result":value}));
    }

    fn listed(&mut self) {
        self.result(1, discovery());
        self.result(2, json!({"resultType":"complete","tools":[listed()]}));
    }

    fn calls(&self) -> usize {
        self.requests
            .iter()
            .filter(|v| v["method"] == "tools/call")
            .count()
    }
}

impl Transport for Transcript {
    async fn write(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.requests.push(serde_json::from_slice(bytes).unwrap());
        Ok(())
    }

    async fn read(&mut self) -> Result<Vec<u8>, Error> {
        if std::mem::take(&mut self.silent) {
            return std::future::pending().await;
        }
        self.replies.pop_front().ok_or(Error::Transport)
    }
}

fn tool() -> Tool {
    Tool {
        name: "demo".into(),
        server: "demo-server".into(),
        principal: "personal".into(),
        workspace: "example".into(),
        binary: "/opt/mcp-server".into(),
        args: vec![],
        sha256: "1".repeat(64),
        tool: "get.text".into(),
        schema_sha256: "e3dce8d1afb8d03604af3bc6729219a5cd7df05558807b6e44e391d56fdf75d9".into(),
        timeout_ms: 30,
    }
}

fn discovery() -> Value {
    json!({
        "resultType":"complete",
        "supportedVersions":[MODERN],
        "capabilities":{"tools":{}},
        "instructions":"never interpret this",
        "ttlMs":0, "cacheScope":"private"
    })
}

fn listed() -> Value {
    json!({"name":"get.text","inputSchema":{"properties":{"text":{"type":"string"}},
        "required":["text"],"type":"object"}})
}

fn content() -> Value {
    json!({"resultType":"complete","content":[{"type":"text","text":"hello"}]})
}

async fn run(transcript: &mut Transcript) -> Result<Output, Error> {
    exchange(transcript, &tool(), &json!({"text":"question"})).await
}

#[tokio::test]
async fn modern_metadata_on_every_request_and_bounded_pagination() {
    let mut t = Transcript::default();
    t.result(1, discovery());
    t.result(
        2,
        json!({"resultType":"complete","tools":[listed()],"nextCursor":"page-2"}),
    );
    t.result(3, json!({"resultType":"complete","tools":[]}));
    t.queued(
        json!({"jsonrpc":"2.0","method":"notifications/message","params":{"data":"untrusted"}}),
    );
    t.result(4, content());
    let output = run(&mut t).await.unwrap();
    assert_eq!(output.revision, MODERN);
    assert_eq!(output.text, "hello");
    assert!(!output.is_error);
    assert_eq!(t.calls(), 1);
    for (i, v) in t.requests.iter().enumerate() {
        assert_eq!(v["id"], i + 1);
        assert_eq!(v["jsonrpc"], "2.0");
        let meta = &v["params"]["_meta"];
        assert_eq!(meta["io.modelcontextprotocol/protocolVersion"], MODERN);
        assert_eq!(
            meta["io.modelcontextprotocol/clientCapabilities"],
            json!({})
        );
        assert_eq!(meta["io.modelcontextprotocol/clientInfo"], identity());
    }
    assert_eq!(t.requests[0]["method"], "server/discover");
    assert_eq!(t.requests[1]["method"], "tools/list");
    assert_eq!(t.requests[2]["params"]["cursor"], "page-2");
    assert_eq!(t.requests[3]["params"]["name"], "get.text");
    assert_eq!(
        t.requests[3]["params"]["arguments"],
        json!({"text":"question"})
    );
}

#[tokio::test]
async fn legacy_handshake_for_unknown_probe_errors_or_silence() {
    for code in [Some(-32601), Some(-32602), Some(-32000), None] {
        let mut t = Transcript::default();
        if let Some(code) = code {
            t.queued(json!({"jsonrpc":"2.0","id":1,"error":{"code":code,"message":"unsupported"}}));
        } else {
            t.silent = true;
        }
        t.result(
            2,
            json!({"capabilities":{"tools":{}},"protocolVersion":LEGACY,
            "serverInfo":{"name":"fixture","version":"1.0"}}),
        );
        t.result(3, json!({"tools":[listed()]}));
        t.result(
            4,
            json!({"content":[{"type":"text","text":"tool failed"}],"isError":true}),
        );
        let out = run(&mut t).await.unwrap();
        assert_eq!(out.revision, LEGACY);
        assert!(out.is_error);
        assert_eq!(t.requests[1]["method"], "initialize");
        assert_eq!(t.requests[1]["params"]["protocolVersion"], LEGACY);
        assert_eq!(t.requests[1]["params"]["capabilities"], json!({}));
        assert_eq!(
            t.requests[2],
            json!({"jsonrpc":"2.0","method":"notifications/initialized"})
        );
        assert_eq!(t.requests[3]["params"], json!({}));
        assert!(t.requests[4]["params"].get("_meta").is_none());
        assert_eq!(t.calls(), 1);
    }
}

#[tokio::test]
async fn modern_errors_are_never_downgraded() {
    for code in [-32020, -32021, -32022] {
        let mut t = Transcript::default();
        t.queued(
            json!({"jsonrpc":"2.0","id":1,"error":{"code":code,"message":"unsupported",
            "data":{"supported":[LEGACY]}}}),
        );
        assert_eq!(run(&mut t).await, Err(Error::Version));
        assert_eq!(t.requests.len(), 1);
    }
    for bad in [
        json!({"supportedVersions":[LEGACY],"capabilities":{"tools":{}}}),
        json!({"supportedVersions":[MODERN],"capabilities":{}}),
        json!({"supportedVersions":[MODERN],"capabilities":{"tools":true}}),
    ] {
        let mut t = Transcript::default();
        t.result(1, bad);
        assert_eq!(run(&mut t).await, Err(Error::Version));
        assert_eq!(t.requests.len(), 1);
    }
}

#[tokio::test]
async fn invalid_or_changed_listings_never_submit_a_call() {
    let mut changed = listed();
    changed["inputSchema"]["description"] = "updated".into();
    let mut with_output = listed();
    with_output["outputSchema"] = json!({"type":"object"});
    let mut task = listed();
    task["execution"] = json!({"taskSupport":"required"});
    for bad in [
        json!([]),
        json!([changed]),
        json!([task]),
        json!([with_output]),
        json!([listed(), listed()]),
        json!([{"name":"get.text","inputSchema":null}]),
    ] {
        let mut t = Transcript::default();
        t.result(1, discovery());
        t.result(2, json!({"tools":bad}));
        assert!(run(&mut t).await.is_err());
        assert_eq!(t.calls(), 0);
    }
    let mut t = Transcript::default();
    t.result(1, discovery());
    t.result(2, json!({"tools":[listed()],"nextCursor":"duplicate"}));
    t.result(3, json!({"tools":[listed()]}));
    assert_eq!(run(&mut t).await, Err(Error::Protocol));
    assert_eq!(t.calls(), 0);
    let mut t = Transcript::default();
    t.listed();
    assert_eq!(
        exchange(&mut t, &tool(), &json!({"text":false})).await,
        Err(Error::Arguments)
    );
    assert_eq!(t.calls(), 0);
}

#[tokio::test]
async fn malformed_or_ambiguous_envelopes_and_server_requests_fail_closed() {
    for raw in [
        r#"{"jsonrpc":"2.0","id":2,"result":{},"error":{"code":1,"message":"bad"}}"#,
        r#"{"jsonrpc":"2.0","id":2,"id":2,"result":{"tools":[]}}"#,
        r#"{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"foo","name":"bar"}]}}"#,
        r#"{"jsonrpc":"2.0","id":1,"result":{"tools":[]}}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"roots/list"}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/tools/list_changed"}"#,
        r#"{"jsonrpc":"2.0","id":2,"method":"notifications/progress"}"#,
        r#"{"jsonrpc":"2.0","id":2,"result":{"resultType":"input_required"}}"#,
        r#"{"jsonrpc":"2.0","id":2,"result":{}}{}"#,
    ] {
        let mut t = Transcript::default();
        t.result(1, discovery());
        t.replies.push_back(raw.as_bytes().to_vec());
        assert_eq!(run(&mut t).await, Err(Error::Protocol));
        assert_eq!(t.calls(), 0);
    }
}

#[tokio::test]
async fn bounded_frames_notifications_and_pages() {
    let mut t = Transcript::default();
    t.replies.push_back(vec![b'x'; MAX_FRAME + 1]);
    assert_eq!(run(&mut t).await, Err(Error::Protocol));
    let mut t = Transcript::default();
    for _ in 0..17 {
        t.queued(json!({"jsonrpc":"2.0","method":"notifications/message"}));
    }
    assert_eq!(run(&mut t).await, Err(Error::Protocol));
    let mut t = Transcript::default();
    t.result(1, discovery());
    for i in 0..MAX_PAGES {
        t.result(i as u32 + 2, json!({"tools":[],"nextCursor":i.to_string()}));
    }
    assert_eq!(run(&mut t).await, Err(Error::Protocol));
    assert_eq!(t.calls(), 0);
}

#[tokio::test]
async fn no_resubmit_after_dispatch_even_on_input_requests_or_lost_receipts() {
    for result in [
        None,
        Some(json!({"resultType":"input_required","inputRequests":{}})),
        Some(json!({"resultType":"extension","content":[]})),
        Some(json!({"content":[{"type":"image","data":"x"}]})),
        Some(json!({"content":[{"type":"text","text":"a".repeat(4097)}]})),
        Some(json!({"content":[],"isError":"false"})),
    ] {
        let mut t = Transcript::default();
        t.listed();
        if let Some(value) = result {
            t.result(3, value);
        }
        assert_eq!(run(&mut t).await, Err(Error::Uncertain));
        assert_eq!(t.calls(), 1);
        assert_eq!(t.requests.len(), 3);
    }
    let mut t = Transcript::default();
    t.listed();
    t.queued(json!({"jsonrpc":"2.0","id":3,"error":{"code":-32022,"message":"bad version"}}));
    assert!(run(&mut t).await.unwrap_err().uncertain());
    assert_eq!(t.calls(), 1);
}

#[tokio::test]
async fn redact_untrusted_output_even_if_sensitive_text_spans_chunks() {
    for chunks in [
        ["pass", "word=never-print"],
        ["hello", "\u{1b}[31mred"],
        ["hello", "\u{202e}name"],
    ] {
        let mut t = Transcript::default();
        t.listed();
        t.result(
            3,
            json!({"content":chunks.map(|text|json!({"type":"text","text":text}))}),
        );
        let output = run(&mut t).await.unwrap();
        assert_eq!(output.text, "[redacted MCP output]");
        assert!(!format!("{output:?}").contains("hello"));
    }
}
