//! Shared, subscription-free acceptance contract. Supply a local protocol fixture for
//! each future adapter, with a request that its fixture deterministically satisfies.
#![cfg(test)]

use superquinch_core::{MessageDelivery, ProfileId, Provider, SessionState, Text};
use superquinch_fake::{COUNT, FakeProvider};
use superquinch_orchestrator::{Error, EventKind, Runtime};

async fn contract(provider: impl Provider + 'static, instruction: &str, expected: &str) {
    let capabilities = provider.capabilities();
    assert!(!capabilities.provider.is_empty());
    let runtime = Runtime::start();
    let client = runtime.client();
    let profile = ProfileId::new("contract").unwrap();
    assert_eq!(
        client.register(profile.clone(), provider).await.unwrap(),
        capabilities
    );
    let parent = client.create(profile.clone(), None).await.unwrap();
    let child = client.create(profile, Some(parent)).await.unwrap();
    assert_ne!(parent, child);
    let enqueue = client
        .send(parent, child, Text::new("one two").unwrap())
        .await;
    let receipt = match capabilities.messages {
        MessageDelivery::NextTurn => Some(enqueue.unwrap()),
        MessageDelivery::Unsupported => {
            assert_eq!(enqueue, Err(Error::UnsupportedMessages));
            None
        }
    };
    let task = client
        .assign(child, Text::new(instruction).unwrap())
        .await
        .unwrap();
    let before = client.snapshot().await.unwrap();
    assert_eq!(before.sessions[1].task, Some(task));
    assert_eq!(before.sessions[1].state, SessionState::Assigned);
    assert_eq!(before.sessions[1].queued, usize::from(receipt.is_some()));
    assert!(
        !before
            .events
            .iter()
            .any(|e| matches!(e.kind, EventKind::MessageAcknowledged { .. }))
    );

    let result = client.execute(child, task).await.unwrap();
    assert_eq!(result.acknowledged_through, receipt);
    assert_eq!(result.output.as_str(), expected);
    assert_eq!(
        client.execute(child, task).await.unwrap_err(),
        Error::NotAssigned(child)
    );
    let after = client.snapshot().await.unwrap();
    assert!(after.events.starts_with(&before.events));
    assert_eq!(after.sessions[1].state, SessionState::Idle);
    assert_eq!(after.sessions[1].queued, 0);
    let shutdown = runtime.shutdown().await.unwrap();
    assert!(shutdown.events.starts_with(&after.events));
    assert!(
        shutdown
            .sessions
            .iter()
            .all(|s| s.state == SessionState::Completed)
    );
    assert_eq!(shutdown.events.last().unwrap().kind, EventKind::Stopped);
    assert_eq!(client.snapshot().await, Err(Error::Stopped));
}

#[tokio::test]
async fn fake_provider_contract() {
    contract(FakeProvider, COUNT, "words=2 lines=1 bytes=7").await;
}
