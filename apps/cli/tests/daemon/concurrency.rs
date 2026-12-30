//! Release independent IPC clients together. Assert the daemon's committed order,
//! never the order in which the runtime schedules or wakes the clients.
use std::{collections::BTreeMap, sync::Arc};

use superquinch_client::request;
use superquinch_core::{SessionState, Text};
use superquinch_orchestrator::INBOX_LIMIT;
use superquinch_protocol::{
    Call, Change, Delivery, DeliveryState, Event, MessageRef, PAGE_LIMIT, Reply, SessionRef,
    TaskOutcome, TaskRef,
};
use tokio::{sync::Barrier, task::JoinSet};

use super::{DataDir, Harness, RequestKey, field};

fn pair(related: bool) -> (Harness, DataDir, SessionRef, SessionRef) {
    let h = Harness::new();
    h.ok(&["daemon", "start"]);
    h.ok(&["profile", "register", "team"]);
    let first = field(&h.ok(&["session", "create", "team"]), "session");
    let mut args = vec!["session", "create", "team"];
    if related {
        args.extend(["--parent", &first]);
    }
    let second = field(&h.ok(&args), "session");
    let data = DataDir::open(&h.dir).unwrap();
    (h, data, first.parse().unwrap(), second.parse().unwrap())
}

async fn restart(h: &Harness) {
    // The single-threaded reactor must keep polling cancelled Windows pipe
    // reads. Blocking it here would hold the previous endpoint across startup.
    for operation in ["stop", "start"] {
        let mut command = h.command(&["daemon", operation]);
        let output = tokio::task::spawn_blocking(move || command.output())
            .await
            .unwrap()
            .unwrap();
        assert!(output.status.success(), "daemon {operation}: {output:?}");
        assert!(output.stderr.is_empty());
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap();
    }
}

async fn race(data: &DataDir, calls: &[Call]) -> Vec<(Call, Result<Reply, i32>)> {
    let gate = Arc::new(Barrier::new(calls.len()));
    let mut clients = JoinSet::new();
    for call in calls {
        let (call, data, gate) = (call.clone(), data.clone(), gate.clone());
        clients.spawn(async move {
            gate.wait().await;
            let outcome = request(&data, call.clone()).await.map_err(|e| e.fault.code);
            (call, outcome)
        });
    }
    clients.join_all().await
}

async fn ok(data: &DataDir, call: Call) -> Reply {
    request(data, call).await.map_err(|e| e.fault).unwrap()
}

async fn history(data: &DataDir) -> Vec<Event> {
    let call = Call::History {
        session: None,
        after: 0,
        limit: PAGE_LIMIT,
    };
    let Reply::History { events, next, head } = ok(data, call).await else {
        panic!("missing history")
    };
    assert_eq!(head, next);
    assert_eq!(head, events.len() as u64);
    for (cursor, event) in (1..).zip(&events) {
        assert_eq!(event.cursor, cursor);
    }
    events
}

fn send(from: SessionRef, to: SessionRef, body: &str) -> Call {
    Call::Send {
        key: RequestKey::generate(),
        from,
        to,
        body: Text::new(body).unwrap(),
    }
}

async fn delivery(data: &DataDir, message: MessageRef) -> Delivery {
    let Reply::Delivery { delivery } = ok(data, Call::MessageStatus { message }).await else {
        panic!("missing delivery")
    };
    delivery
}

async fn assign(data: &DataDir, session: SessionRef) -> TaskRef {
    let call = Call::Assign {
        key: RequestKey::generate(),
        session,
        instruction: Text::new(superquinch_fake::REPORT).unwrap(),
    };
    let Reply::Assigned { task } = ok(data, call).await else {
        panic!("missing assignment")
    };
    task
}

// Two callers race with different bodies and retry the same key. Either body
// may win, but both copies of a given request must see the same outcome.
async fn contested_key(
    data: &DataDir,
    from: SessionRef,
    to: SessionRef,
) -> (MessageRef, Call, Call) {
    let key = RequestKey::generate();
    let candidate = |body| Call::Send {
        key,
        from,
        to,
        body: Text::new(body).unwrap(),
    };
    let calls = [
        candidate("alpha"),
        candidate("beta"),
        candidate("beta"),
        candidate("alpha"),
    ];
    let replies = race(data, &calls).await;
    let (winner, message) = replies
        .iter()
        .find_map(|(call, result)| match result {
            Ok(Reply::Sent { message }) => Some((call, *message)),
            _ => None,
        })
        .unwrap();
    let loser = calls.iter().find(|call| *call != winner).unwrap();
    for (call, result) in &replies {
        if call == winner {
            assert_eq!(result, &Ok(Reply::Sent { message }));
        } else {
            assert_eq!(result, &Err(-32010));
        }
    }
    (message, winner.clone(), loser.clone())
}

#[tokio::test]
async fn competing_senders_share_one_receipt_per_key_and_preserve_fifo_across_restarts() {
    let (h, data, from, to) = pair(true);
    let (first, winner, loser) = contested_key(&data, from, to).await;
    let mut sent = BTreeMap::from([(first, winner)]);
    let calls: Vec<_> = (0..INBOX_LIMIT)
        .map(|i| send(from, to, &format!("note-{i}")))
        .collect();
    let mut full = 0;
    // The final wave contends for fewer slots than there are fresh requests.
    for wave in calls.chunks(4) {
        let free = INBOX_LIMIT - sent.len();
        for (call, outcome) in race(&data, wave).await {
            match outcome {
                Ok(Reply::Sent { message }) => assert!(sent.insert(message, call).is_none()),
                Err(-32006) if free < wave.len() => full += 1,
                other => panic!("unexpected send outcome {other:?}"),
            }
        }
    }
    assert_eq!(sent.len(), INBOX_LIMIT);
    assert_eq!(full, 1);
    let before = history(&data).await;
    restart(&h).await;
    assert_eq!(history(&data).await, before);
    let conflict = request(&data, loser).await.err().unwrap();
    assert_eq!(conflict.fault.code, -32010);

    let mut order = Vec::new();
    let mut expected = Vec::new();
    for event in before {
        if let Change::MessageQueued { message, .. } = event.change {
            let call = sent.remove(&message).unwrap();
            let status = delivery(&data, message).await;
            assert_eq!(status.correlation, call.key());
            assert_eq!(status.state, DeliveryState::Queued);
            assert_eq!(status.attempts, 0);
            order.push(message);
            assert_eq!(status.sequence as usize, order.len());
            // Replaying a committed request must work even with no spare capacity.
            assert_eq!(ok(&data, call.clone()).await, Reply::Sent { message });
            let Call::Send { body, .. } = call else {
                unreachable!()
            };
            expected.push(body.as_str().to_owned());
        }
    }
    assert!(sent.is_empty());
    let task = assign(&data, to).await;
    let execute = Call::Execute {
        key: RequestKey::generate(),
        session: to,
        task,
    };
    let result = ok(&data, execute.clone()).await;
    let Reply::Completed {
        ref output,
        acknowledged_through,
        ..
    } = result
    else {
        panic!("missing report")
    };
    assert_eq!(acknowledged_through, order.last().copied());
    let actual: Vec<_> = output
        .as_str()
        .lines()
        .map(|line| line.split_once(" reported ").unwrap().1)
        .collect();
    assert_eq!(actual, expected);
    let settled = history(&data).await;
    let confirmed: Vec<_> = settled
        .iter()
        .filter_map(|e| match e.change {
            Change::MessageAcknowledged { message, .. } => Some(message),
            _ => None,
        })
        .collect();
    assert_eq!(confirmed, order);
    restart(&h).await;
    assert_eq!(ok(&data, execute).await, result);
    assert_eq!(ok(&data, Call::Result { task }).await, result);
    for message in order {
        let status = delivery(&data, message).await;
        assert_eq!(status.state, DeliveryState::Acknowledged);
        assert_eq!(status.attempts, 1);
        assert_eq!(status.task, Some(task));
    }
    assert_eq!(history(&data).await, settled);
}

#[tokio::test]
async fn cancellation_of_overlapping_subtrees_finishes_each_task_once() {
    let (h, data, root, child) = pair(true);
    let first = assign(&data, root).await;
    let second = assign(&data, child).await;
    let calls = [root, child, root, child].map(|session| Call::Cancel {
        key: RequestKey::generate(),
        session,
    });
    for (call, result) in race(&data, &calls).await {
        let Call::Cancel { session, .. } = call else {
            unreachable!()
        };
        assert_eq!(result, Ok(Reply::Cancelled { session }));
    }
    let settled = history(&data).await;
    let mut closed = Vec::new();
    let mut finished = Vec::new();
    for event in &settled {
        match event.change {
            Change::Transition {
                session,
                to: SessionState::Cancelled,
                ..
            } => closed.push(session),
            Change::TaskFinished {
                session,
                task,
                outcome,
            } => {
                assert_eq!(outcome, TaskOutcome::Cancelled);
                finished.push((session, task));
            }
            _ => {}
        }
    }
    assert_eq!(closed, [child, root]);
    assert_eq!(finished, [(child, second), (root, first)]);
    restart(&h).await;
    for call in calls {
        ok(&data, call).await;
    }
    let Reply::Sessions { sessions } = ok(&data, Call::Sessions {}).await else {
        panic!("missing sessions")
    };
    assert_eq!(sessions.len(), 2);
    assert!(
        sessions
            .iter()
            .all(|s| s.state == SessionState::Cancelled && s.task.is_none())
    );
    assert_eq!(history(&data).await, settled);
}

#[tokio::test]
async fn revocation_evicts_only_accepted_messages_and_blocks_new_sends_after_restart() {
    let (h, data, from, to) = pair(false);
    ok(
        &data,
        Call::Grant {
            key: RequestKey::generate(),
            from,
            to,
            cross_profile: false,
            ttl_secs: 3600,
        },
    )
    .await;
    let Reply::Sent { message } = ok(&data, send(from, to, "before")).await else {
        panic!("missing queued message")
    };
    let mut accepted = vec![message];
    let revoke = Call::Revoke {
        key: RequestKey::generate(),
        from,
        to,
    };
    let calls = [
        send(from, to, "one"),
        revoke.clone(),
        send(from, to, "two"),
        revoke,
    ];
    for (call, outcome) in race(&data, &calls).await {
        match (call, outcome) {
            (Call::Revoke { .. }, outcome) => assert_eq!(outcome, Ok(Reply::Revoked { from, to })),
            (Call::Send { .. }, Ok(Reply::Sent { message })) => accepted.push(message),
            (Call::Send { .. }, Err(-32005)) => {}
            other => panic!("unexpected revocation outcome {other:?}"),
        }
    }
    let settled = history(&data).await;
    let mut revoked = false;
    let mut queued = Vec::new();
    let mut evicted = Vec::new();
    for event in &settled {
        match event.change {
            Change::MessageQueued { message, .. } => {
                assert!(!revoked);
                queued.push(message);
            }
            Change::RouteChanged {
                expires_at: None, ..
            } => {
                assert!(!revoked, "duplicate revocation");
                revoked = true;
            }
            Change::MessageEvicted {
                message, reason, ..
            } => {
                assert!(revoked);
                assert_eq!(reason, DeliveryState::Revoked);
                evicted.push(message);
            }
            _ => {}
        }
    }
    assert!(revoked);
    accepted.sort();
    queued.sort();
    evicted.sort();
    assert_eq!(queued, accepted);
    assert_eq!(evicted, accepted);
    restart(&h).await;
    for message in accepted {
        let status = delivery(&data, message).await;
        assert_eq!(status.state, DeliveryState::Revoked);
        assert_eq!(status.attempts, 0);
    }
    let denied = request(&data, send(from, to, "after")).await.err().unwrap();
    assert_eq!(denied.fault.code, -32005);
    assert_eq!(history(&data).await, settled);
}
