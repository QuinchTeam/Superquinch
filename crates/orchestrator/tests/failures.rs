#![cfg(test)]

use std::num::NonZeroU32;

use superquinch_core::{
    Capabilities, Message, MessageDelivery, ProfileId, Provider, ProviderError, ProviderSession,
    SessionId, SessionState, Task, Text, TurnResult,
};
use superquinch_orchestrator::{
    Client, Error, EventKind, Operation, Runtime, ShutdownError, TaskOutcome,
};

#[derive(Clone, Copy)]
enum Scenario {
    Unavailable,
    NoMessages,
    PartialReceipts,
    InvalidReceipt,
    TurnFailure(ProviderError),
    CloseFailure,
}

impl Provider for Scenario {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            provider: "fixture",
            messages: if matches!(self, Self::NoMessages) {
                MessageDelivery::Unsupported
            } else {
                MessageDelivery::NextTurn
            },
        }
    }

    fn open(&self, _: SessionId) -> Result<Box<dyn ProviderSession>, ProviderError> {
        if matches!(self, Self::Unavailable) {
            return Err(ProviderError::Unavailable);
        }
        Ok(Box::new(*self))
    }
}

impl ProviderSession for Scenario {
    fn turn(&mut self, task: &Task, inbox: &[Message]) -> Result<TurnResult, ProviderError> {
        let acknowledged_through = match self {
            Self::InvalidReceipt => Some(NonZeroU32::MAX.into()),
            Self::TurnFailure(error) => return Err(*error),
            Self::PartialReceipts if task.instruction.as_str() == "accept one" => {
                inbox.first().map(|m| m.id)
            }
            _ => None,
        };
        Ok(TurnResult {
            output: Text::new(format!("offered {}", inbox.len())).unwrap(),
            acknowledged_through,
        })
    }

    fn close(self: Box<Self>) -> Result<(), ProviderError> {
        if matches!(*self, Self::CloseFailure) {
            return Err(ProviderError::Unavailable);
        }
        Ok(())
    }
}

fn text(body: &str) -> Text {
    Text::new(body).unwrap()
}

async fn pair(scenario: Scenario) -> (Runtime, Client, SessionId, SessionId) {
    let runtime = Runtime::start();
    let client = runtime.client();
    let profile = ProfileId::new("fixture").unwrap();
    client.register(profile.clone(), scenario).await.unwrap();
    let root = client.create(profile.clone(), None).await.unwrap();
    let child = client.create(profile, Some(root)).await.unwrap();
    (runtime, client, root, child)
}

#[tokio::test]
async fn close_failures_preserve_the_final_timeline_and_every_failure() {
    let (runtime, _, parent, child) = pair(Scenario::CloseFailure).await;
    let ShutdownError::Cleanup { cause, snapshot } = runtime.shutdown().await.unwrap_err() else {
        panic!("owner failed before reporting cleanup");
    };
    assert_eq!(
        cause,
        Error::Provider {
            session: child,
            source: ProviderError::Unavailable
        }
    );
    let failures: Vec<_> = snapshot
        .events
        .iter()
        .filter_map(|event| match event.kind {
            EventKind::ProviderFailed {
                session,
                operation: Operation::Close,
                ..
            } => Some(session),
            _ => None,
        })
        .collect();
    assert_eq!(failures, [child, parent]);
    assert!(
        snapshot
            .sessions
            .iter()
            .all(|s| s.state == SessionState::Failed)
    );
    assert_eq!(snapshot.events.last().unwrap().kind, EventKind::Stopped);
}

#[tokio::test]
async fn failure_to_open_is_observable_and_has_no_live_handle() {
    let runtime = Runtime::start();
    let client = runtime.client();
    let profile = ProfileId::new("offline").unwrap();
    client
        .register(profile.clone(), Scenario::Unavailable)
        .await
        .unwrap();
    let error = client.create(profile, None).await.unwrap_err();
    let snapshot = runtime.shutdown().await.unwrap();
    let session = &snapshot.sessions[0];
    assert_eq!(session.state, SessionState::Failed);
    assert_eq!(
        error,
        Error::Provider {
            session: session.id,
            source: ProviderError::Unavailable
        }
    );
    assert!(snapshot.events.iter().any(|e| matches!(
        e.kind,
        EventKind::ProviderFailed {
            operation: Operation::Open,
            ..
        }
    )));
}

#[tokio::test]
async fn unsupported_message_capability_rejects_before_enqueue() {
    let (runtime, client, parent, child) = pair(Scenario::NoMessages).await;
    let before = client.snapshot().await.unwrap();
    assert_eq!(
        client.send(parent, child, text("no")).await,
        Err(Error::UnsupportedMessages)
    );
    assert_eq!(client.snapshot().await.unwrap(), before);
    runtime.shutdown().await.unwrap();
}

#[tokio::test]
async fn absent_and_partial_receipts_keep_the_remaining_fifo_messages() {
    let (runtime, client, parent, child) = pair(Scenario::PartialReceipts).await;
    let first = client.send(parent, child, text("first")).await.unwrap();
    let second = client.send(parent, child, text("second")).await.unwrap();
    for (instruction, expected_receipt, count) in [
        ("observe", None, 2),
        ("accept one", Some(first), 2),
        ("accept one", Some(second), 1),
    ] {
        let task = client.assign(child, text(instruction)).await.unwrap();
        let turn = client.execute(child, task).await.unwrap();
        assert_eq!(turn.output.as_str(), format!("offered {count}"));
        assert_eq!(turn.acknowledged_through, expected_receipt);
    }
    let snapshot = runtime.shutdown().await.unwrap();
    assert_eq!(snapshot.sessions[1].queued, 0);
    let acknowledged: Vec<_> = snapshot
        .events
        .iter()
        .filter_map(|e| match e.kind {
            EventKind::MessageAcknowledged { message, .. } => Some(message),
            _ => None,
        })
        .collect();
    assert_eq!(acknowledged, [first, second]);
}

#[tokio::test]
async fn malformed_receipt_disconnect_or_rate_limit_never_confirms_delivery_or_auto_retries() {
    for (scenario, source) in [
        (Scenario::InvalidReceipt, ProviderError::InvalidResponse),
        (
            Scenario::TurnFailure(ProviderError::RateLimited),
            ProviderError::RateLimited,
        ),
        (
            Scenario::TurnFailure(ProviderError::Unavailable),
            ProviderError::Unavailable,
        ),
    ] {
        let (runtime, client, parent, child) = pair(scenario).await;
        let message = client.send(child, parent, text("report")).await.unwrap();
        let task = client.assign(parent, text("read")).await.unwrap();
        assert_eq!(
            client.execute(parent, task).await.unwrap_err(),
            Error::Provider {
                session: parent,
                source
            }
        );
        let snapshot = runtime.shutdown().await.unwrap();
        assert_eq!(snapshot.sessions[0].state, SessionState::Failed);
        assert_eq!(snapshot.sessions[1].state, SessionState::Cancelled);
        assert!(
            snapshot
                .events
                .iter()
                .any(|e| e.kind == EventKind::MessageUnconfirmed { message })
        );
        assert!(
            !snapshot
                .events
                .iter()
                .any(|e| matches!(e.kind, EventKind::MessageAcknowledged { .. }))
        );
        assert_eq!(
            snapshot
                .events
                .iter()
                .filter(|e| matches!(
                    e.kind,
                    EventKind::TaskFinished {
                        outcome: TaskOutcome::Failed,
                        ..
                    }
                ))
                .count(),
            1
        );
    }
}
