#![cfg(test)]

use proptest::prelude::*;
use superquinch_core::{ProfileId, SessionState, Text};
use superquinch_fake::{COUNT, FakeProvider, REPORT};
use superquinch_orchestrator::{
    Error, EventKind, INBOX_LIMIT, MAX_DEPTH, MAX_SESSIONS, Runtime, TaskOutcome,
};

fn text(body: &str) -> Text {
    Text::new(body).unwrap()
}

fn profile(label: &str) -> ProfileId {
    ProfileId::new(label).unwrap()
}

#[tokio::test]
async fn reconnect_to_live_owner_and_finish_a_round_trip() {
    let runtime = Runtime::start();
    let first = runtime.client();
    let id = profile("personal");
    first.register(id.clone(), FakeProvider).await.unwrap();
    let lead = first.create(id.clone(), None).await.unwrap();
    let worker = first.create(id.clone(), Some(lead)).await.unwrap();
    let input = first
        .send(lead, worker, text("check this contract"))
        .await
        .unwrap();
    let task = first.assign(worker, text(COUNT)).await.unwrap();
    let before = first.snapshot().await.unwrap();
    drop(first);

    let second = runtime.client();
    assert_eq!(second.snapshot().await.unwrap(), before);
    assert_eq!(
        second.execute(lead, task).await.unwrap_err(),
        Error::NotAssigned(lead)
    );
    let worker_result = second.execute(worker, task).await.unwrap();
    assert_eq!(worker_result.acknowledged_through, Some(input));
    let report = second
        .send(worker, lead, worker_result.output)
        .await
        .unwrap();
    let review = second.assign(lead, text(REPORT)).await.unwrap();
    let result = second.execute(lead, review).await.unwrap();
    assert_eq!(
        result.output.as_str(),
        "Session 2 reported words=3 lines=1 bytes=19"
    );
    assert_eq!(result.acknowledged_through, Some(report));
    let final_state = runtime.shutdown().await.unwrap();
    assert!(final_state.events.starts_with(&before.events));
    let closed: Vec<_> = final_state
        .events
        .iter()
        .filter_map(|event| match event.kind {
            EventKind::Transition {
                session,
                to: SessionState::Completed,
                ..
            } => Some(session),
            _ => None,
        })
        .collect();
    assert_eq!(closed, [worker, lead]);
    assert_eq!(second.snapshot().await, Err(Error::Stopped));
}

#[tokio::test]
async fn concurrent_assign_and_execute_have_one_winner_and_reject_stale_ids() {
    let runtime = Runtime::start();
    let client = runtime.client();
    let p = profile("profile");
    client.register(p.clone(), FakeProvider).await.unwrap();
    let lead = client.create(p.clone(), None).await.unwrap();
    let child = client.create(p, Some(lead)).await.unwrap();
    client.send(lead, child, text("input")).await.unwrap();
    let (a, b) = tokio::join!(
        client.assign(child, text(COUNT)),
        client.assign(child, text(COUNT))
    );
    assert_ne!(a.is_ok(), b.is_ok());
    let task = a.or(b).unwrap();
    let (a, b) = tokio::join!(client.execute(child, task), client.execute(child, task));
    assert_ne!(a.is_ok(), b.is_ok());
    let replacement = client.assign(child, text(COUNT)).await.unwrap();
    assert_ne!(task, replacement);
    assert_eq!(
        client.execute(child, task).await.unwrap_err(),
        Error::NotAssigned(child)
    );
    let snapshot = runtime.shutdown().await.unwrap();
    assert_eq!(snapshot.sessions[1].state, SessionState::Cancelled);
    let outcomes: Vec<_> = snapshot
        .events
        .iter()
        .filter_map(|event| match event.kind {
            EventKind::TaskFinished { task, outcome, .. } => Some((task, outcome)),
            _ => None,
        })
        .collect();
    assert_eq!(
        outcomes,
        [
            (task, TaskOutcome::Completed),
            (replacement, TaskOutcome::Cancelled)
        ]
    );
}

#[tokio::test]
async fn concurrent_cancellation_cascades_once_and_never_acknowledges_pending_work() {
    let runtime = Runtime::start();
    let client = runtime.client();
    let p = profile("profile");
    client.register(p.clone(), FakeProvider).await.unwrap();
    let lead = client.create(p.clone(), None).await.unwrap();
    let child = client.create(p.clone(), Some(lead)).await.unwrap();
    let grandchild = client.create(p.clone(), Some(child)).await.unwrap();
    let unaffected = client.create(p, None).await.unwrap();
    let pending = client
        .send(child, grandchild, text("pending"))
        .await
        .unwrap();
    let task = client.assign(grandchild, text(COUNT)).await.unwrap();
    let (a, b, c) = tokio::join!(
        client.cancel(lead),
        client.cancel(lead),
        client.cancel(child)
    );
    a.unwrap();
    b.unwrap();
    c.unwrap();
    let snapshot = client.snapshot().await.unwrap();
    assert!(
        snapshot.sessions[..3]
            .iter()
            .all(|s| s.state == SessionState::Cancelled && s.task.is_none() && s.queued == 0)
    );
    assert_eq!(snapshot.sessions[3].id, unaffected);
    assert_eq!(snapshot.sessions[3].state, SessionState::Idle);
    assert_eq!(
        snapshot
            .events
            .iter()
            .filter(|e| e.kind == EventKind::MessageUnconfirmed { message: pending })
            .count(),
        1
    );
    assert_eq!(
        snapshot
            .events
            .iter()
            .filter(|e| e.kind
                == EventKind::TaskFinished {
                    session: grandchild,
                    task,
                    outcome: TaskOutcome::Cancelled,
                })
            .count(),
        1
    );
    assert!(
        !snapshot
            .events
            .iter()
            .any(|e| matches!(e.kind, EventKind::MessageAcknowledged { .. }))
    );
    client.cancel(lead).await.unwrap();
    assert_eq!(snapshot, client.snapshot().await.unwrap());
    runtime.shutdown().await.unwrap();
}

#[tokio::test]
async fn creation_rejects_unknown_profiles_and_bounds_the_tree_and_history() {
    let runtime = Runtime::start();
    let client = runtime.client();
    let p = profile("profile");
    assert_eq!(
        client.create(p.clone(), None).await,
        Err(Error::UnknownProfile)
    );
    client.register(p.clone(), FakeProvider).await.unwrap();
    assert_eq!(
        client.register(p.clone(), FakeProvider).await,
        Err(Error::DuplicateProfile)
    );
    let root = client.create(p.clone(), None).await.unwrap();
    let mut parent = root;
    for _ in 0..MAX_DEPTH {
        parent = client.create(p.clone(), Some(parent)).await.unwrap();
    }
    assert_eq!(
        client.create(p.clone(), Some(parent)).await,
        Err(Error::Limit("delegation depth"))
    );
    client.cancel(root).await.unwrap();
    assert_eq!(
        client.create(p.clone(), Some(root)).await,
        Err(Error::Closed(root))
    );
    for _ in (u32::from(MAX_DEPTH) + 1)..MAX_SESSIONS {
        client.create(p.clone(), None).await.unwrap();
    }
    assert_eq!(client.create(p, None).await, Err(Error::Limit("sessions")));
    assert_eq!(
        runtime.shutdown().await.unwrap().sessions.len(),
        MAX_SESSIONS as usize
    );
}

#[tokio::test]
async fn concurrent_producers_cannot_overfill_inbox_and_capacity_returns_after_receipt() {
    let runtime = Runtime::start();
    let client = runtime.client();
    let p = profile("profile");
    client.register(p.clone(), FakeProvider).await.unwrap();
    let root = client.create(p.clone(), None).await.unwrap();
    let child = client.create(p, Some(root)).await.unwrap();
    let mut sends = tokio::task::JoinSet::new();
    for _ in 0..100 {
        let sender = client.clone();
        sends.spawn(async move { sender.send(root, child, text("word")).await });
    }
    let mut accepted = 0;
    while let Some(result) = sends.join_next().await {
        match result.unwrap() {
            Ok(_) => accepted += 1,
            Err(error) => assert_eq!(error, Error::InboxFull),
        }
    }
    assert_eq!(accepted, INBOX_LIMIT);
    assert_eq!(
        client.snapshot().await.unwrap().sessions[1].queued,
        INBOX_LIMIT
    );
    let task = client.assign(child, text(COUNT)).await.unwrap();
    let turn = client.execute(child, task).await.unwrap();
    assert_eq!(turn.output.as_str(), "words=8 lines=8 bytes=32");
    client.send(root, child, text("again")).await.unwrap();
    let snapshot = runtime.shutdown().await.unwrap();
    assert_eq!(
        snapshot
            .events
            .iter()
            .filter(|e| matches!(e.kind, EventKind::MessageUnconfirmed { .. }))
            .count(),
        1
    );
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 64,
        rng_seed: proptest::test_runner::RngSeed::Fixed(0x53555045),
        ..ProptestConfig::default()
    })]

    #[test]
    fn forbidden_routes_have_no_effect(
        routes in prop::collection::vec((0usize..5, 0usize..5), 1..40),
    ) {
        tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(async {
            let runtime = Runtime::start();
            let client = runtime.client();
            let personal = profile("personal");
            let company = profile("company");
            client.register(personal.clone(), FakeProvider).await.unwrap();
            client.register(company.clone(), FakeProvider).await.unwrap();
            let lead = client.create(personal.clone(), None).await.unwrap();
            let one = client.create(personal.clone(), Some(lead)).await.unwrap();
            let two = client.create(personal.clone(), Some(lead)).await.unwrap();
            let other = client.create(personal, None).await.unwrap();
            let work = client.create(company.clone(), None).await.unwrap();
            let sessions = [lead, one, two, other, work];
            let before = client.snapshot().await.unwrap();
            assert_eq!(client.create(company, Some(lead)).await, Err(Error::AccessDenied));
            for (from, to) in routes {
                if matches!((from, to), (0, 1 | 2) | (1 | 2, 0)) {
                    continue;
                }
                assert_eq!(client.send(sessions[from], sessions[to], text("denied")).await, Err(Error::AccessDenied));
            }
            assert_eq!(client.snapshot().await.unwrap(), before);
            runtime.shutdown().await.unwrap();
        });
    }
}
