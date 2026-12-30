//! Exercise both dashboard clients' shared state through the real daemon.
use super::*;
use superquinch_dashboard::{Action, Dashboard};

#[tokio::test]
async fn passive_view_omits_bodies_and_cannot_cancel_new_or_replaced_work() {
    let h = Harness::new();
    let ui = Dashboard::new(Some(h.dir.clone()));
    assert!(ui.read(None).await.is_err());
    h.ok(&["daemon", "start"]);
    assert!(ui.read(None).await.unwrap().sessions.is_empty());
    h.ok(&["profile", "register", "dev"]);
    let root = field(&h.ok(&["session", "create", "dev"]), "session");
    let cursor = ui.read(None).await.unwrap().cursor;
    let child = field(
        &h.ok(&["session", "create", "dev", "--parent", &root]),
        "session",
    );
    h.ok(&["message", "send", &root, &child, "private message contents"]);
    let cancel = |cursor| Action::Cancel {
        session: root.clone(),
        cursor,
    };
    assert!(ui.act(cancel(cursor)).await.is_err());

    let view = ui.read(Some(child.clone())).await.unwrap();
    assert_eq!(view.sessions.len(), 2);
    assert_eq!(view.sessions[0].id, root);
    assert_eq!(view.sessions[1].parent.as_ref(), Some(&root));
    assert_eq!(view.sessions[1].depth, 1);
    assert_eq!(view.sessions[1].queued, 1);
    assert!(!view.sessions[1].running);
    assert!(view.events.iter().any(|e| e.title == "Message queued"));
    assert!(
        !serde_json::to_string(&view)
            .unwrap()
            .contains("private message contents")
    );
    let detail = view.selected.unwrap();
    assert!(detail.can_cancel);
    assert!(!detail.can_arm && !detail.can_interrupt && !detail.can_steer);
    assert!(
        detail
            .metrics
            .iter()
            .any(|m| m.label == "Input tokens" && m.value == "Unknown")
    );
    assert!(ui.act(cancel(view.cursor)).await.is_err());
    assert!(
        ui.act(Action::Arm {
            session: child.clone()
        })
        .await
        .is_err()
    );
    let task = field(&h.ok(&["task", "assign", &child, "count"]), "task");
    h.ok(&["task", "execute", &child, &task]);
    let view = ui.read(Some(child.clone())).await.unwrap();
    assert!(
        view.events
            .iter()
            .any(|e| e.title == "Message acknowledged")
    );
    assert!(
        view.events
            .windows(2)
            .all(|pair| pair[0].cursor < pair[1].cursor)
    );
    assert_eq!(ui.read(Some(child.clone())).await.unwrap(), view);
    let selected = ui.read(None).await.unwrap();
    h.ok(&["daemon", "stop"]);
    assert!(ui.read(None).await.is_err());
    h.ok(&["daemon", "start"]);
    assert!(ui.act(cancel(selected.cursor)).await.is_err());
    let restored = ui.read(None).await.unwrap();
    assert_eq!(restored.events, selected.events);
    ui.act(cancel(restored.cursor)).await.unwrap();
    let end = ui.read(None).await.unwrap();
    assert!(end.sessions.iter().all(|s| s.state == "cancelled"));
    assert!(!end.selected.unwrap().can_cancel);
    assert!(ui.act(cancel(restored.cursor)).await.is_err());
}

#[test]
fn action_shapes_exclude_arbitrary_commands_and_approval_overrides() {
    for value in [
        serde_json::json!({"kind":"stop"}),
        serde_json::json!({"kind":"steer","session":"a","task":"b","text":"test","command":"other"}),
        serde_json::json!({"kind":"decide","session":"a","task":"b","id":"id","allow":true,"digest":"override"}),
        serde_json::json!({"kind":"cancel","session":"a"}),
        serde_json::json!({"kind":"arm","session":"a","workspace":"/tmp"}),
    ] {
        assert!(serde_json::from_value::<Action>(value).is_err())
    }
}

#[cfg(unix)]
#[tokio::test]
async fn review_one_exact_operation_then_interrupt_the_next_live_attempt() {
    use std::process::Stdio;
    use superquinch_dashboard::Detail;
    let (h, id) = providers::ready();
    let ui = Dashboard::new(Some(h.dir.clone()));
    let inspect = async |predicate: fn(&Detail) -> bool| {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                let view = ui.read(Some(id.clone())).await.unwrap();
                let detail = view.selected.unwrap();
                if predicate(&detail) {
                    break detail;
                }
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap()
    };
    let launch = |input: &str| {
        let task = field(&h.ok(&["task", "assign", &id, input]), "task");
        let child = h
            .command(&["task", "execute", &id, &task])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        (task, child)
    };
    assert!(ui.read(None).await.unwrap().selected.unwrap().can_arm);
    assert_eq!(h.ok(&["session", "inspect", &id])["listening"], false);
    ui.act(Action::Arm {
        session: id.clone(),
    })
    .await
    .unwrap();
    assert!(ui.read(None).await.unwrap().selected.unwrap().armed);
    let (task, child) = launch("approval");
    let detail = inspect(|d| d.approval.is_some()).await;
    let approval = detail.approval.unwrap();
    assert_eq!(approval.task, task);
    assert!(approval.arguments.contains("echo data"));
    assert!((1..=30000).contains(&approval.remaining_ms));
    assert!(!serde_json::to_string(&approval).unwrap().contains("digest"));
    let decide = |request: String| Action::Decide {
        session: id.clone(),
        task: task.clone(),
        id: request,
        allow: true,
    };
    assert!(
        ui.act(decide(RequestKey::generate().to_string()))
            .await
            .is_err()
    );
    ui.act(decide(approval.id.clone())).await.unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap()["output"],
        "allowed"
    );
    assert!(ui.act(decide(approval.id)).await.is_err());
    let (current, redirected) = launch("hold");
    inspect(|d| d.can_steer).await;
    let steer = |text: String| Action::Steer {
        session: id.clone(),
        task: current.clone(),
        text,
    };
    for invalid in [
        "\u{202e}hidden".to_owned(),
        "a".repeat(4097),
        format!("sk-{}", "x".repeat(20)),
    ] {
        assert!(ui.act(steer(invalid)).await.is_err());
    }
    ui.act(steer("redirect".into())).await.unwrap();
    let result = redirected.wait_with_output().unwrap();
    assert!(result.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&result.stdout).unwrap()["output"],
        "holdsteered"
    );
    let (active, held) = launch("hold");
    let detail = inspect(|d| d.can_interrupt).await;
    assert!(!detail.can_cancel);
    assert!(
        ui.act(Action::Interrupt {
            session: id.clone(),
            task
        })
        .await
        .is_err()
    );
    ui.act(Action::Interrupt {
        session: id.clone(),
        task: active,
    })
    .await
    .unwrap();
    let output = held.wait_with_output().unwrap();
    assert!(!output.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stderr).unwrap()["code"],
        -32014
    );
}

#[tokio::test]
async fn stalled_peer_admits_only_one_refresh() {
    use superquinch_ipc::Listener;
    let h = Harness::new();
    let data = DataDir::open(&h.dir).unwrap();
    let mut listener = Listener::bind(&data).unwrap();
    let ui = Dashboard::new(Some(h.dir.clone()));
    let stalled = ui.read(None);
    tokio::pin!(stalled);
    let _peer = tokio::select! {
        result = &mut stalled => panic!("unexpected dashboard response {result:?}"),
        connection = listener.accept() => connection.unwrap(),
    };
    for _ in 0..8 {
        assert_eq!(
            ui.read(None).await.unwrap_err(),
            "Refresh already in progress"
        );
    }
}

#[tokio::test]
async fn daemon_guards_cursor_and_replays_original_cancellation() {
    use superquinch_protocol::Call;
    let h = Harness::new();
    h.ok(&["daemon", "start"]);
    h.ok(&["profile", "register", "unit"]);
    let data = DataDir::open(&h.dir).unwrap();
    let id = field(&h.ok(&["session", "create", "unit"]), "session");
    let ui = Dashboard::new(Some(h.dir.clone()));
    let view = ui.read(None).await.unwrap();
    let cancel = |cursor| Call::CancelAt {
        key: RequestKey::generate(),
        session: id.parse().unwrap(),
        cursor,
    };
    let stale = superquinch_client::request(&data, cancel(view.cursor - 1))
        .await
        .err()
        .unwrap();
    assert_eq!(stale.fault.code, -32009);
    assert_eq!(view, ui.read(None).await.unwrap());
    let exact = cancel(view.cursor);
    let first = superquinch_client::request(&data, exact.clone())
        .await
        .ok()
        .unwrap();
    let cancelled = ui.read(None).await.unwrap();
    assert!(cancelled.cursor > view.cursor);
    assert_eq!(
        superquinch_client::request(&data, exact)
            .await
            .ok()
            .unwrap(),
        first
    );
    assert_eq!(cancelled, ui.read(None).await.unwrap());
}

#[cfg(unix)]
#[tokio::test]
async fn only_one_of_two_clients_can_confirm_its_listener() {
    let (h, id) = providers::ready();
    let a = Dashboard::new(Some(h.dir.clone()));
    let b = Dashboard::new(Some(h.dir.clone()));
    for ui in [&a, &b] {
        assert!(ui.read(None).await.unwrap().selected.unwrap().can_arm);
    }
    let arm = || Action::Arm {
        session: id.clone(),
    };
    let (one, two) = tokio::join!(a.act(arm()), b.act(arm()));
    assert_ne!(one.is_ok(), two.is_ok());
    for (ui, won) in [(&a, one.is_ok()), (&b, two.is_ok())] {
        let view = ui.read(None).await.unwrap().selected.unwrap();
        assert_eq!(view.armed, won);
        assert!(!view.can_arm);
    }
}

#[test]
fn credential_shaped_profiles_never_reach_the_durable_dashboard() {
    let h = Harness::new();
    h.ok(&["daemon", "start"]);
    let name = format!("sk-{}", "x".repeat(20));
    h.rejected(&["profile", "register", &name], -32005);
    let view = h.ok(&["tui", "--once"]);
    assert_eq!(view["cursor"], 0);
    assert!(view["profiles"].as_array().unwrap().is_empty());
    assert!(!view.to_string().contains(&name));
}

#[cfg(unix)]
#[tokio::test]
async fn pausing_dispatch_preserves_pending_approval_and_does_not_approve_it() {
    let (h, session) = providers::ready();
    let ui = Dashboard::new(Some(h.dir.clone()));
    assert!(ui.read(None).await.unwrap().selected.unwrap().can_arm);
    ui.act(Action::Arm {
        session: session.clone(),
    })
    .await
    .unwrap();

    let proposal = h._root.path().join("review.json");
    let spec = serde_json::json!({"tasks":[
        {"label":"one","instruction":"approval","session":session},
        {"label":"two","instruction":"next","session":session,"depends_on":["one"]}
    ]});
    std::fs::write(&proposal, spec.to_string()).unwrap();
    let id = field(
        &h.ok(&["plan", "submit", proposal.to_str().unwrap()]),
        "plan",
    );
    let review = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            let data = ui.read(None).await.unwrap();
            if data.selected.as_ref().unwrap().approval.is_some() {
                break data;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    let detail = review.selected.unwrap();
    let plan = detail.plan.unwrap();
    let challenge = detail.approval.unwrap();
    assert_eq!(plan.id, id);
    assert_eq!(plan.affected, std::slice::from_ref(&session));
    ui.act(Action::ControlPlan {
        plan: id.clone(),
        session: session.clone(),
        paused: true,
        cursor: review.cursor,
        revision: plan.revision,
    })
    .await
    .unwrap();
    let held = ui.read(None).await.unwrap().selected.unwrap();
    assert!(held.plan.unwrap().paused);
    assert_eq!(held.approval.unwrap().id, challenge.id);
    let deny = Action::Decide {
        session: session.clone(),
        task: challenge.task.clone(),
        id: challenge.id,
        allow: false,
    };
    ui.act(deny.clone()).await.unwrap();
    assert!(ui.act(deny).await.is_err());
    providers::wait(&h, &session, |row| row["running"] == false);
    assert_eq!(
        h.ok(&["task", "result", &challenge.task])["output"],
        "denied"
    );
    let held = h.ok(&["plan", "show", &id]);
    assert_eq!(held["view"]["control"]["paused"], true);
    assert_eq!(held["view"]["tasks"][1]["state"], "ready");
    assert_eq!(held["attempts"].as_array().unwrap().len(), 1);
    h.ok(&["plan", "cancel", &id]);
}
