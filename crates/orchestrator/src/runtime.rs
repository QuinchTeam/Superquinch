use superquinch_core::{
    Capabilities, MessageId, ProfileId, Provider, SessionId, TaskId, Text, TurnResult,
};
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use crate::{Error, ShutdownError, Snapshot, engine::Engine};

const MAILBOX_CAPACITY: usize = 32;

// Only the typed methods in this module can construct a command. In particular, callers
// cannot hand an arbitrary state mutation to the actor through the public API.
type Command = Box<dyn FnOnce(&mut Engine) + Send>;

/// Sole owner of the runtime task. Clients do not prolong its lifetime.
#[must_use = "await Runtime::shutdown to observe cleanup and the final timeline"]
pub struct Runtime {
    client: Client,
    stop: oneshot::Sender<()>,
    owner: JoinHandle<Result<Snapshot, ShutdownError>>,
}

/// A trusted, in-process control handle. Each operation awaits bounded mailbox space.
#[derive(Clone)]
pub struct Client(mpsc::Sender<Command>);

impl Runtime {
    /// Start an empty runtime inside a Tokio executor.
    pub fn start() -> Self {
        let (tx, mut rx) = mpsc::channel::<Command>(MAILBOX_CAPACITY);
        let (stop, mut stopped) = oneshot::channel();
        let owner = tokio::spawn(async move {
            let mut engine = Engine::default();
            loop {
                tokio::select! {
                    biased;
                    _ = &mut stopped => break,
                    item = rx.recv() => match item {
                        Some(command) => command(&mut engine),
                        None => break,
                    }
                }
            }
            rx.close();
            while let Some(command) = rx.recv().await {
                command(&mut engine);
            }
            engine.shutdown()
        });
        Self {
            client: Client(tx),
            stop,
            owner,
        }
    }

    /// Obtain an independent command sender.
    pub fn client(&self) -> Client {
        self.client.clone()
    }

    /// Stop accepting requests, drain accepted commands and close sessions child first.
    pub async fn shutdown(self) -> Result<Snapshot, ShutdownError> {
        let _ = self.stop.send(());
        self.owner.await.map_err(|_| ShutdownError::RuntimeFailed)?
    }
}

impl Client {
    /// Register one adapter instance for a unique local profile.
    pub async fn register(
        &self,
        profile: ProfileId,
        provider: impl Provider + 'static,
    ) -> Result<Capabilities, Error> {
        self.call(move |engine| engine.register(profile, Box::new(provider)))
            .await
    }

    /// Create a root or delegate to a new child within the same profile.
    pub async fn create(
        &self,
        profile: ProfileId,
        parent: Option<SessionId>,
    ) -> Result<SessionId, Error> {
        self.call(move |engine| engine.create(profile, parent))
            .await
    }

    /// Reserve one task on an idle session.
    pub async fn assign(&self, session: SessionId, instruction: Text) -> Result<TaskId, Error> {
        self.call(move |engine| engine.coordinator.assign(session, instruction))
            .await
    }

    /// Offer a message for a future turn. The returned ID confirms enqueue only.
    pub async fn send(
        &self,
        from: SessionId,
        to: SessionId,
        body: Text,
    ) -> Result<MessageId, Error> {
        self.call(move |engine| engine.coordinator.send(from, to, body))
            .await
    }

    /// Run the exact pending assignment once.
    pub async fn execute(&self, session: SessionId, task: TaskId) -> Result<TurnResult, Error> {
        self.call(move |engine| engine.execute(session, task)).await
    }

    /// Cancel this session and its descendants between turns. Repeated calls are safe.
    pub async fn cancel(&self, session: SessionId) -> Result<(), Error> {
        self.call(move |engine| engine.cancel(session)).await
    }

    /// List profiles, sessions and the complete runtime event timeline atomically.
    pub async fn snapshot(&self) -> Result<Snapshot, Error> {
        self.call(|engine| Ok(engine.snapshot())).await
    }

    async fn call<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&mut Engine) -> Result<T, Error> + Send + 'static,
    ) -> Result<T, Error> {
        let (tx, rx) = oneshot::channel();
        self.0
            .send(Box::new(move |engine| {
                // Losing a caller after acceptance must not roll back or repeat a command.
                let _ = tx.send(operation(engine));
            }))
            .await
            .map_err(|_| Error::Stopped)?;
        rx.await.map_err(|_| Error::Stopped)?
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use superquinch_fake::FakeProvider;

    #[tokio::test]
    async fn shutdown_drains_exactly_the_commands_accepted_before_backpressure() {
        // This current-thread executor cannot poll the owner until the first await.
        let runtime = Runtime::start();
        let client = runtime.client();
        let count = Arc::new(AtomicUsize::new(0));
        for _ in 0..MAILBOX_CAPACITY {
            let observed = count.clone();
            client
                .0
                .try_send(Box::new(move |_| {
                    observed.fetch_add(1, Ordering::Relaxed);
                }))
                .unwrap();
        }
        assert!(matches!(
            client.0.try_send(Box::new(|_| {})),
            Err(mpsc::error::TrySendError::Full(_))
        ));
        runtime.shutdown().await.unwrap();
        assert_eq!(count.load(Ordering::Relaxed), MAILBOX_CAPACITY);
        assert_eq!(client.snapshot().await, Err(Error::Stopped));
    }

    #[tokio::test]
    async fn losing_the_response_future_does_not_cancel_an_accepted_command() {
        let runtime = Runtime::start();
        let client = runtime.client();
        let profile = ProfileId::new("detached").unwrap();
        tokio::select! {
            biased;
            _ = client.register(profile.clone(), FakeProvider) => panic!("owner has not run yet"),
            _ = std::future::ready(()) => {}
        }
        assert!(
            runtime
                .shutdown()
                .await
                .unwrap()
                .profiles
                .contains_key(&profile)
        );
    }
}
