#![cfg(test)]

use std::io::Write;
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};

#[path = "cli/installed.rs"]
mod installed;

#[expect(
    clippy::disallowed_methods,
    reason = "Smoke tests launch only Cargo's compiled CLI"
)]
fn binary() -> Command {
    Command::new(env!("CARGO_BIN_EXE_superquinch"))
}

fn run(args: &[&str]) -> Output {
    binary().args(args).output().unwrap()
}

fn console(input: &str) -> Output {
    let mut child = binary()
        .arg("console")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn success(args: &[&str]) -> String {
    let output = run(args);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn reports_only_compiled_providers() {
    let providers: Value = serde_json::from_str(&success(&["providers", "--json"])).unwrap();
    assert_eq!(
        providers,
        json!([
            {"provider":"fake","messages":"next_turn"},
            {"provider":"codex","messages":"next_turn"},
            {"provider":"claude","messages":"next_turn"},
            {"provider":"antigravity","messages":"next_turn"}
        ])
    );
}

#[test]
fn demo_is_deterministic_and_records_real_receipts_without_raw_inputs() {
    let args = [
        "demo",
        "--json",
        "--text",
        "a private phrase",
        "--text",
        "a\nb",
    ];
    let output = success(&args);
    assert_eq!(output, success(&args));
    assert!(!output.contains("private"));
    let demo: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(
        demo["result"],
        "Session 2 reported words=3 lines=1 bytes=16\nSession 3 reported words=2 lines=2 bytes=3"
    );
    let sessions = demo["snapshot"]["sessions"].as_array().unwrap();
    assert_eq!(sessions.len(), 3);
    assert!(sessions[0]["parent"].is_null());
    assert!(sessions[1..].iter().all(|s| s["parent"] == 1));
    assert!(
        sessions
            .iter()
            .all(|s| s["state"] == "completed" && s["queued"] == 0)
    );
    let events = demo["snapshot"]["events"].as_array().unwrap();
    let mut queued = Vec::new();
    let mut acknowledged = 0;
    let mut completed = 0;
    for (index, event) in events.iter().enumerate() {
        assert_eq!(event["sequence"], index + 1);
        match event["type"].as_str().unwrap() {
            "message_queued" => queued.push(&event["message"]),
            "message_acknowledged" => {
                let position = queued
                    .iter()
                    .position(|id| **id == event["message"])
                    .unwrap();
                queued.remove(position);
                acknowledged += 1;
            }
            "task_finished" => {
                assert_eq!(event["outcome"], "completed");
                completed += 1;
            }
            _ => {}
        }
    }
    assert_eq!((queued.len(), acknowledged, completed), (0, 4, 3));
    assert_eq!(events.last().unwrap()["type"], "stopped");
}

#[test]
fn default_demo_closes_all_sessions() {
    let output = success(&["demo"]);
    assert!(output.contains("Session 1 (supervisor)"));
    assert!(output.contains("4 messages acknowledged"));
    assert!(output.contains("runtime stopped"));
}

#[test]
fn invalid_or_excessive_input_exits_unsuccessfully() {
    for args in [
        vec!["demo", "--text", "  "],
        vec!["demo", "--text", &"x".repeat(4097)],
        vec!["demo", "--unknown"],
        std::iter::once("demo")
            .chain(["--text", "x"].into_iter().cycle().take(18))
            .collect(),
    ] {
        let output = run(&args);
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(!output.stderr.is_empty());
    }
}

#[test]
fn console_example_controls_sessions_and_eof_also_closes_them() {
    let example = include_str!("../../../examples/console.jsonl");
    let output = console(example);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let eof = console(example.split(r#"{"op":"stop"}"#).next().unwrap());
    assert!(eof.status.success());
    assert_eq!(output.stdout, eof.stdout);
    let rows: Vec<Value> = std::str::from_utf8(&output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(rows[3]["queued"], 1);
    assert_eq!(rows[5]["sessions"][1]["state"], "assigned");
    assert_eq!(rows[6]["output"], "words=3 lines=1 bytes=18");
    assert_eq!(rows[6]["acknowledged_through"], 1);
    assert_eq!(rows[8]["snapshot"]["sessions"][1]["state"], "cancelled");
    assert_eq!(rows[9]["stopped"], true);
    assert_eq!(rows[9]["snapshot"]["sessions"][0]["state"], "completed");
}

#[test]
fn console_rejects_unknown_fields_invalid_ids_and_long_lines_without_echoing_inputs() {
    for input in [
        r#"{"op":"register","profile":"demo","key":"private"}"#,
        r#"{"op":"list","private":1}"#,
        r#"{"op":"cancel","session":0}"#,
        r#"{"op":"private"}"#,
        &"x".repeat(8193),
    ] {
        let output = console(input);
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        let diagnostic = String::from_utf8(output.stderr).unwrap();
        assert!(diagnostic.contains("line 1"));
        assert!(!diagnostic.contains("private"));
        assert!(!diagnostic.contains("column 0"));
    }
}

#[test]
fn console_denies_cross_profile_delivery_and_stops_at_the_error() {
    let output = console(concat!(
        "{\"op\":\"register\",\"profile\":\"personal\"}\n",
        "{\"op\":\"register\",\"profile\":\"company\"}\n",
        "{\"op\":\"create\",\"profile\":\"personal\"}\n",
        "{\"op\":\"create\",\"profile\":\"company\"}\n",
        "{\"op\":\"send\",\"from\":1,\"to\":2,\"body\":\"private\"}\n",
        "{\"op\":\"snapshot\"}\n",
    ));
    assert!(!output.status.success());
    assert_eq!(String::from_utf8(output.stdout).unwrap().lines().count(), 4);
    let error = String::from_utf8(output.stderr).unwrap();
    assert!(error.contains("console line 5"));
    assert!(!error.contains("private"));
}
