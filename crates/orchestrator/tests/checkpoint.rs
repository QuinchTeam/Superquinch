#![cfg(test)]
#![forbid(unsafe_code)]

use serde_json::{Value, json};
use superquinch_core::{MessageDelivery, ProfileId, SessionId, SessionState, TaskId, Text};
use superquinch_orchestrator::{Coordinator, Error};

fn assigned() -> (Coordinator, SessionId, SessionId, TaskId) {
    let mut state = Coordinator::default();
    let profile = ProfileId::new("one").unwrap();
    state
        .register(profile.clone(), MessageDelivery::NextTurn)
        .unwrap();
    let root = state.create(profile.clone(), None).unwrap();
    let child = state.create(profile, Some(root)).unwrap();
    state
        .send(root, child, Text::new("private").unwrap())
        .unwrap();
    let task = state.assign(child, Text::new("count").unwrap()).unwrap();
    (state, root, child, task)
}

#[test]
fn restored_inputs_must_obey_the_same_lifecycle_and_ownership_rules() {
    let (state, _, _, _) = assigned();
    let snapshot = serde_json::to_value(&state).unwrap();
    let mut restored: Coordinator = serde_json::from_value(snapshot.clone()).unwrap();
    assert_eq!(restored.sessions(), state.sessions());
    assert!(
        restored.take_events().is_empty(),
        "loading cannot republish old events"
    );
    for (pointer, invalid) in [
        ("/sessions/2/parent", json!(2)),
        ("/sessions/2/depth", json!(5)),
        ("/sessions/1/state", json!("cancelled")),
        ("/sessions/2/profile", json!("../../elsewhere")),
        ("/sessions/2/state", json!("idle")),
        ("/sessions/2/task/owner", json!(1)),
        ("/sessions/2/task/id", json!(0)),
        ("/sessions/2/task/instruction", json!(" ")),
        ("/sessions/2/inbox/0/to", json!(1)),
        ("/sessions/2/inbox/0/from", json!(2)),
        ("/sessions/2/inbox/0/body", json!("x".repeat(4097))),
        ("/profiles/one", json!("unsupported")),
        ("/messages_issued", json!(0)),
        ("/tasks_issued", json!(1025)),
    ] {
        let mut bad = snapshot.clone();
        *bad.pointer_mut(pointer).unwrap() = invalid;
        assert!(
            serde_json::from_value::<Coordinator>(bad).is_err(),
            "{pointer}"
        );
    }
    let mut duplicate = snapshot.clone();
    let message = snapshot.pointer("/sessions/2/inbox/0").unwrap();
    duplicate["sessions"]["2"]["inbox"] = Value::Array(vec![message.clone(), message.clone()]);
    assert!(serde_json::from_value::<Coordinator>(duplicate).is_err());
}

#[test]
fn running_turn_is_reserved_and_disconnect_cannot_be_reported_as_cancelled() {
    let (mut state, root, child, task) = assigned();
    let turn = state.begin(child, task).unwrap();
    assert_eq!(turn.inbox.len(), 1);
    assert_eq!(state.begin(child, task).unwrap_err(), Error::InFlight);
    let late = state.send(root, child, Text::new("late").unwrap()).unwrap();
    assert_ne!(turn.inbox[0].id, late);
    assert_eq!(state.queued_routes().count(), 2);
    assert_eq!(state.cancel(root), Err(Error::InFlight));
    assert_eq!(state.disconnect(root, task), Err(Error::NotAssigned(root)));
    state.disconnect(child, task).unwrap();
    assert_eq!(state.cancel(child), Err(Error::Closed(child)));
    assert_eq!(state.sessions()[1].state, SessionState::Disconnected);
    state.cancel(root).unwrap();
    assert_eq!(state.sessions()[1].state, SessionState::Disconnected);
}
