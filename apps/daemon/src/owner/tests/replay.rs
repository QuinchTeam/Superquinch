use super::*;
use serde_json::json;

fn another_input(owner: &Owner, key: RequestKey, to: SessionRef) -> Call {
    let Reply::Sessions { sessions } = owner.state.sessions() else {
        unreachable!()
    };
    Call::Send {
        key,
        from: sessions.iter().find_map(|row| row.parent).unwrap(),
        to,
        body: Text::new("second input").unwrap(),
    }
}

#[tokio::test]
async fn replay_binds_acknowledgements_to_the_actual_offers() {
    let (_dir, db) = database();
    let mut owner = Owner::open(&db).await.unwrap();
    let (session, task) = setup(&mut owner).await;
    let Admission::Run(work) = owner
        .admit(Call::Execute {
            key: RequestKey::generate(),
            session,
            task,
        })
        .await
        .unwrap()
    else {
        unreachable!()
    };
    // A simultaneous pending lease and later, unoffered input must survive replay.
    let late = another_input(&owner, RequestKey::generate(), session);
    ok(&mut owner, late).await;
    owner
        .state
        .replay(&owner.store, owner.cursor)
        .await
        .unwrap();
    let result = TurnResult {
        output: Text::new("done").unwrap(),
        acknowledged_through: Some(work.turn.inbox[0].id),
    };
    owner
        .finish(*work, Finished::Fake(Ok(result)))
        .await
        .unwrap();
    let Reply::Assigned { task: other } = ok(
        &mut owner,
        Call::Assign {
            key: RequestKey::generate(),
            session,
            instruction: Text::new("count").unwrap(),
        },
    )
    .await
    else {
        unreachable!()
    };
    owner.audit(&BTreeMap::new()).await.unwrap();
    let original = serde_json::to_value(&owner.state).unwrap();
    for (task, attempts) in [(Some(other), 1), (Some(task), 2), (None, 0)] {
        let mut snapshot = original.clone();
        let envelope = &mut snapshot["messages"]["1"];
        envelope["task"] = json!(task);
        envelope["attempts"] = json!(attempts);
        owner.state = serde_json::from_value(snapshot).unwrap();
        owner.state.validate().unwrap();
        assert!(owner.audit(&BTreeMap::new()).await.is_err());
    }
    // Legacy envelopes had no delivery evidence or per-offer counter.
    let mut legacy = original;
    let envelope = legacy["messages"]["1"].as_object_mut().unwrap();
    envelope.retain(|key, _| matches!(key.as_str(), "public" | "from" | "to"));
    owner.state = serde_json::from_value(legacy).unwrap();
    owner.state.validate().unwrap();
    owner.audit(&BTreeMap::new()).await.unwrap();
    owner.close().await;
}

#[tokio::test]
async fn replay_rejects_receipts_for_messages_queued_after_running() {
    let (_dir, db) = database();
    let mut owner = Owner::open(&db).await.unwrap();
    let (session, task) = setup(&mut owner).await;
    let key = RequestKey::generate();
    let call = Call::Execute { key, session, task };
    let mut next = owner.state.clone();
    next.apply(another_input(&owner, key, session)).unwrap();
    let Action::Start(turn) = next.apply(call.clone()).unwrap() else {
        unreachable!()
    };
    let result = next.resolve(
        &turn,
        Ok(TurnResult {
            output: Text::new("done").unwrap(),
            acknowledged_through: Some(turn.inbox[1].id),
        }),
    );
    let mut changes = next.take_changes().unwrap();
    assert!(matches!(changes[0], Change::MessageQueued { .. }));
    assert!(matches!(
        changes[1],
        Change::Transition {
            to: SessionState::Running,
            ..
        }
    ));
    // Preserve the final queue, task, prefix order and receipt. Only the
    // relative position of the second enqueue and dispatch has changed.
    changes.swap(0, 1);
    let events = changes
        .iter()
        .map(encode)
        .collect::<Result<Vec<_>>>()
        .unwrap();
    owner
        .store
        .commit(Commit {
            expected_revision: owner.revision,
            key: &key.to_string(),
            fingerprint: &fingerprint(&call).unwrap(),
            projection: &encode(&next).unwrap(),
            events: &events,
            outcome: Record::Complete(&encode(&result).unwrap()),
        })
        .await
        .unwrap();
    owner.close().await;
    assert!(Owner::open(&db).await.is_err());
}
