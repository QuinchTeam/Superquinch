//! Plan controls are durable decisions about new claims. A hold cannot pause
//! a provider process, stop the clock, or consume a queued message.
use super::*;

fn restart(h: &Harness) {
    h.ok(&["daemon", "stop"]);
    h.ok(&["daemon", "start"]);
}

fn worker(h: &Harness, lead: &str) -> (String, String) {
    let session = field(
        &h.ok(&["session", "create", "work", "--parent", lead]),
        "session",
    );
    let message = field(
        &h.ok(&["message", "send", lead, &session, "two words"]),
        "message",
    );
    (session, message)
}

fn count(session: &str) -> Value {
    json!({"tasks":[{"label":"worker","session":session,"instruction":"count"}]})
}

fn revision(show: &Value) -> u64 {
    show["view"]["control"]["revision"].as_u64().unwrap()
}

fn assert_terminal(h: &Harness, done: &Value) {
    let plan = field(done, "plan");
    let current = revision(done).to_string();
    assert_eq!(done["view"]["done"], true);
    assert_eq!(done["view"]["control"]["can_change"], false);
    assert_eq!(done["view"]["control"]["paused"], false);
    for op in ["pause", "resume"] {
        h.rejected(&["plan", op, &plan, "--revision", &current], -32009);
    }
    assert_eq!(h.ok(&["plan", "show", &plan]), *done);
}

#[test]
fn held_submission_reserves_without_dispatch_and_replays_after_completion() {
    let (h, lead) = ready();
    let (held, message) = worker(&h, &lead);
    let (sibling, other_message) = worker(&h, &lead);
    let sessions = h.ok(&["session", "list"]);
    let queued = delivery(&h, &message);
    assert_eq!(queued["state"], "queued");
    assert_eq!(queued["attempts"], 0);

    let file = h._root.path().join("proposal.json");
    fs::write(&file, count(&held).to_string()).unwrap();
    let file = file.to_str().unwrap();
    let key = RequestKey::generate().to_string();
    let prepare = ["--key", &key, "plan", "submit", "--paused", file];
    let submitted = h.ok(&prepare);
    let plan = field(&submitted, "plan");
    assert_eq!(submitted, json!({"type":"submitted","plan":plan}));
    let before = h.ok(&["plan", "show", &plan]);
    assert_eq!(
        before["view"]["control"],
        json!({"paused":true,"revision":1,"can_change":true})
    );
    assert_eq!(before["attempts"], json!([]));
    assert_eq!(before["view"]["tasks"][0]["state"], "ready");
    assert_eq!(h.ok(&["plan", "list"])["plans"][0]["paused"], true);
    assert_eq!(h.ok(&["session", "list"]), sessions);
    for id in [&held, &sibling, &lead] {
        let page = h.ok(&["session", "history", id]);
        let entry = page["events"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["type"] == "plan_prepared");
        if id == &held {
            assert_eq!(entry.unwrap()["plan_member"], held);
        } else {
            assert!(entry.is_none());
        }
    }
    let history = h.ok(&["session", "history"]);
    assert_eq!(
        history["events"].as_array().unwrap().last().unwrap()["type"],
        "plan_prepared"
    );

    // Changing the submission mode changes the mutation even for an identical graph.
    h.rejected(&["--key", &key, "plan", "submit", file], -32010);
    h.rejected(&["plan", "pause", &plan, "--revision", "1"], -32009);
    h.rejected(&["plan", "resume", &plan, "--revision", "0"], -32009);
    h.rejected(&["task", "assign", &held, "bypass"], -32009);
    h.rejected(&["session", "cancel", &lead], -32009);
    assert_eq!(h.ok(&["session", "history"]), history);

    // A sibling plan finishing is an observable scheduling boundary. No sleeps
    // or assumptions about which scheduling pass saw the held task are needed.
    let other = submit(&h, &RequestKey::generate().to_string(), &count(&sibling));
    let other = field(&other, "plan");
    h.ok(&["plan", "wait", &other, "--timeout", "15"]);
    assert_eq!(delivery(&h, &other_message)["state"], "acknowledged");
    restart(&h);
    assert_eq!(h.ok(&prepare), submitted);
    assert_eq!(h.ok(&["plan", "show", &plan]), before);
    assert_eq!(delivery(&h, &message), queued);

    let resume_key = RequestKey::generate().to_string();
    let resume = [
        "--key",
        &resume_key,
        "plan",
        "resume",
        &plan,
        "--revision",
        "1",
    ];
    let receipt = h.ok(&resume);
    assert_eq!(
        receipt,
        json!({"type":"plan_controlled","plan":plan,"paused":false,"revision":2})
    );
    let done = h.ok(&["plan", "wait", &plan, "--timeout", "15"]);
    assert_terminal(&h, &done);
    assert_eq!(done["view"]["deadline_ms"], before["view"]["deadline_ms"]);
    assert_eq!(done["attempts"].as_array().unwrap().len(), 1);
    let delivered = delivery(&h, &message);
    assert_eq!(delivered["state"], "acknowledged");
    assert_eq!(delivered["attempts"], 1);
    assert_eq!(delivered["task"], task_id(&done, "worker"));

    let history = h.ok(&["session", "history"]);
    restart(&h);
    assert_eq!(h.ok(&resume), receipt);
    assert_eq!(h.ok(&prepare), submitted);
    h.rejected(
        &[
            "--key",
            &resume_key,
            "plan",
            "resume",
            &plan,
            "--revision",
            "2",
        ],
        -32010,
    );
    h.rejected(
        &[
            "--key",
            &resume_key,
            "plan",
            "pause",
            &plan,
            "--revision",
            "1",
        ],
        -32010,
    );
    assert_eq!(h.ok(&["plan", "show", &plan]), done);
    assert_eq!(h.ok(&["session", "history"]), history);
}

#[test]
fn deadline_and_explicit_cancellation_end_a_hold_without_consuming_input() {
    let (h, lead) = ready();
    let (session, message) = worker(&h, &lead);
    let queued = delivery(&h, &message);
    let source = h._root.path().join("held.json");
    let prepare = |spec: &Value| {
        fs::write(&source, spec.to_string()).unwrap();
        field(
            &h.ok(&["plan", "submit", "--paused", source.to_str().unwrap()]),
            "plan",
        )
    };
    let mut spec = count(&session);
    spec["limits"] = json!({"elapsed_ms": 1});
    // No action needs to beat the deadline. Wait for its terminal evidence.
    let expired = prepare(&spec);
    let failed = incomplete(&h, &expired);
    assert_terminal(&h, &failed);
    assert_eq!(failed["attempts"], json!([]));
    assert_eq!(failed["view"]["tasks"][0]["state"], "failed");
    assert_eq!(failed["view"]["tasks"][0]["reason"], "deadline");
    assert_eq!(delivery(&h, &message), queued);

    // Expiry releases the reservation, so the same owner can be held again.
    let held = prepare(&count(&session));
    let key = RequestKey::generate().to_string();
    let cancel = ["--key", &key, "plan", "cancel", &held];
    let receipt = h.ok(&cancel);
    let cancelled = incomplete(&h, &held);
    assert_terminal(&h, &cancelled);
    assert_eq!(cancelled["attempts"], json!([]));
    assert_eq!(cancelled["view"]["tasks"][0]["state"], "cancelled");
    restart(&h);
    assert_eq!(h.ok(&cancel), receipt);
    assert_eq!(h.ok(&["plan", "show", &held]), cancelled);
    assert_eq!(delivery(&h, &message), queued);
    h.ok(&["task", "assign", &session, "count"]);
}

#[cfg(unix)]
#[test]
fn pause_allows_active_turn_to_finish_but_holds_the_successor_across_restart() {
    let (h, session) = providers::ready();
    let spec = json!({"tasks":[
        {"label":"first","session":session,"instruction":"hold"},
        {"label":"next","session":session,"instruction":"next","depends_on":["first"]}
    ]});
    let plan = field(
        &submit(&h, &RequestKey::generate().to_string(), &spec),
        "plan",
    );
    providers::wait(&h, &session, |state| state["preview"] == "hold");
    let running = h.ok(&["plan", "show", &plan]);
    let active = task_id(&running, "first");
    assert_eq!(running["view"]["control"]["can_change"], true);
    let current = revision(&running).to_string();
    let key = RequestKey::generate().to_string();
    let pause = [
        "--key",
        &key,
        "plan",
        "pause",
        &plan,
        "--revision",
        &current,
    ];
    let receipt = h.ok(&pause);
    let paused = h.ok(&["plan", "show", &plan]);
    assert_eq!(
        receipt,
        json!({"type":"plan_controlled","plan":plan,"paused":true,
        "revision":revision(&running) + 1})
    );
    assert_eq!(revision(&paused), revision(&running) + 1);
    assert_eq!(paused["view"]["control"]["paused"], true);
    assert_eq!(paused["view"]["tasks"], running["view"]["tasks"]);
    assert_eq!(h.ok(&["session", "inspect", &session])["running"], true);

    // Release the scripted provider through the normal live steering path.
    h.ok(&["session", "steer", &session, &active, "redirect"]);
    let deadline = Instant::now() + Duration::from_secs(15);
    let settled = loop {
        let view = h.ok(&["plan", "show", &plan]);
        if view["view"]["tasks"][0]["state"] != "running" {
            break view;
        }
        assert!(Instant::now() < deadline, "turn did not settle: {view}");
        std::thread::yield_now();
    };
    assert_eq!(h.ok(&["task", "result", &active])["output"], "holdsteered");
    assert_eq!(settled["view"]["tasks"][0]["state"], "completed");
    assert_eq!(settled["view"]["tasks"][1]["state"], "ready");
    assert_eq!(settled["view"]["tasks"][1]["attempts"], 0);
    assert_eq!(settled["attempts"].as_array().unwrap().len(), 1);
    assert!(revision(&settled) > revision(&paused));
    assert_eq!(settled["view"]["control"]["paused"], true);
    h.rejected(
        &[
            "plan",
            "resume",
            &plan,
            "--revision",
            &revision(&paused).to_string(),
        ],
        -32009,
    );
    restart(&h);
    assert_eq!(h.ok(&pause), receipt);
    assert_eq!(h.ok(&["plan", "show", &plan]), settled);
    h.ok(&[
        "plan",
        "resume",
        &plan,
        "--revision",
        &revision(&settled).to_string(),
    ]);
    let done = h.ok(&["plan", "wait", &plan, "--timeout", "15"]);
    assert_terminal(&h, &done);
    assert_eq!(done["attempts"].as_array().unwrap().len(), 2);
    assert_eq!(
        h.ok(&["task", "result", &task_id(&done, "next")])["output"],
        "resumed"
    );
    assert_eq!(h.ok(&pause), receipt);
    assert_eq!(h.ok(&["plan", "show", &plan]), done);
}

#[cfg(unix)]
#[test]
fn a_running_last_attempt_cannot_be_presented_as_paused() {
    let (h, session) = providers::ready();
    let spec = json!({"tasks":[{"label":"only","session":session,"instruction":"hold"}]});
    let plan = field(
        &submit(&h, &RequestKey::generate().to_string(), &spec),
        "plan",
    );
    providers::wait(&h, &session, |state| state["preview"] == "hold");
    let running = h.ok(&["plan", "show", &plan]);
    assert_eq!(running["view"]["control"]["paused"], false);
    assert_eq!(running["view"]["control"]["can_change"], false);
    let current = revision(&running).to_string();
    h.rejected(&["plan", "pause", &plan, "--revision", &current], -32009);
    assert_eq!(h.ok(&["plan", "show", &plan]), running);
    h.ok(&[
        "session",
        "steer",
        &session,
        &task_id(&running, "only"),
        "redirect",
    ]);
    let done = h.ok(&["plan", "wait", &plan, "--timeout", "15"]);
    assert_eq!(done["view"]["tasks"][0]["state"], "completed");
}
