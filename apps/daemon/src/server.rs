use std::io;
use std::time::Duration;

use anyhow::{Result, anyhow};
use superquinch_ipc::{DataDir, Listener, Stream};
use superquinch_protocol::{
    Call, Fault, Incoming, Outcome, Reply, Response, decode, read_frame, write_frame,
};
use tokio::io::BufReader;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinSet;
use tokio::time::timeout;
use tracing::Level;
use tracing_subscriber::{filter::Targets, layer::SubscriberExt};

use crate::owner::Owner;

const CLIENTS: usize = 32;
const FRAME_TIMEOUT: Duration = Duration::from_secs(5);
type Submission = (Call, oneshot::Sender<Outcome>);

/// Serve the authenticated endpoint until a stop command or OS shutdown signal.
/// One admitted turn finishes before the owner drains and closes its store.
pub async fn run(dir: &DataDir) -> Result<()> {
    let subscriber = tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                .without_time()
                .with_target(false)
                .with_writer(io::stderr),
        )
        .with(Targets::new().with_target("superquinch_daemon", Level::INFO));
    let _scope = tracing::subscriber::set_default(subscriber);
    let mut listener = Listener::bind(dir)?;
    #[cfg(windows)]
    for file in [
        "state.sqlite3",
        "state.sqlite3-wal",
        "state.sqlite3-shm",
        "state.sqlite3-journal",
    ] {
        dir.validate_file(file)?;
    }
    let mut owner = Owner::open(&dir.path().join("state.sqlite3")).await?;
    let (tx, rx) = mpsc::channel::<Submission>(CLIENTS);
    let mut clients = JoinSet::new();
    let mut stops = Vec::new();
    tracing::info!("daemon ready");
    // Accept and authenticate clients even while the single writer awaits a worker.
    // Keep the listener and its exclusive ownership through the last database close.
    let (transport, service) = tokio::join!(
        accept(&mut listener, &mut clients, tx),
        serve(&mut owner, rx, &mut stops),
    );
    let mut result = service.and(transport);
    owner.close().await;
    drop(listener);
    for reply in stops {
        let _ = reply.send(if result.is_ok() {
            Outcome::Result(Reply::Stopping {})
        } else {
            Outcome::Error(Fault::internal())
        });
    }
    while let Some(done) = clients.join_next().await {
        if done.is_err() && result.is_ok() {
            result = Err(anyhow!("connection task failed during shutdown"));
        }
    }
    tracing::info!("daemon stopped");
    result
}

async fn accept(
    listener: &mut Listener,
    clients: &mut JoinSet<()>,
    tx: mpsc::Sender<Submission>,
) -> Result<()> {
    loop {
        tokio::select! {
            biased;
            _ = tx.closed() => return Ok(()),
            Some(done) = clients.join_next() => {
                if done.is_err() { return Err(anyhow!("connection task failed")); }
            }
            accepted = listener.accept(), if clients.len() < CLIENTS => {
                match accepted {
                    Ok(stream) => { clients.spawn(connection(stream, tx.clone())); }
                    Err(error) if matches!(error.kind(), io::ErrorKind::PermissionDenied
                        | io::ErrorKind::ConnectionAborted | io::ErrorKind::ConnectionReset
                        | io::ErrorKind::Interrupted) => tracing::warn!("rejected local connection"),
                    Err(error) => return Err(error.into()),
                }
            }
        }
    }
}

async fn serve(
    owner: &mut Owner,
    mut rx: mpsc::Receiver<Submission>,
    stops: &mut Vec<oneshot::Sender<Outcome>>,
) -> Result<()> {
    let signal = shutdown_signal();
    tokio::pin!(signal);
    let mut result = loop {
        tokio::select! {
            signal = &mut signal => break signal.map_err(Into::into),
            submission = rx.recv() => {
                let Some((call, reply)) = submission else { break Ok(()); };
                if matches!(call, Call::Stop {}) {
                    stops.push(reply);
                    break Ok(());
                }
                if let Err(error) = respond(owner, call, reply).await {
                    break Err(error);
                }
            }
        }
    };
    // The send into the bounded queue is the admission point. A disconnected
    // caller may lose its response but cannot undo or repeat admitted work.
    rx.close();
    while let Some((call, reply)) = rx.recv().await {
        if result.is_err() {
            let _ = reply.send(Outcome::Error(Fault::internal()));
        } else if matches!(call, Call::Stop {}) {
            stops.push(reply);
        } else {
            result = respond(owner, call, reply).await;
        }
    }
    result
}

async fn respond(owner: &mut Owner, call: Call, reply: oneshot::Sender<Outcome>) -> Result<()> {
    match owner.handle(call).await {
        Ok(outcome) => {
            let _ = reply.send(outcome);
            Ok(())
        }
        Err(error) => {
            let _ = reply.send(Outcome::Error(Fault::internal()));
            Err(error)
        }
    }
}

// A fresh authenticated stream per command avoids a slow reader retaining
// access to the owner. No client-supplied value appears in daemon diagnostics.
async fn connection(stream: Stream, tx: mpsc::Sender<Submission>) {
    let mut reader = BufReader::new(stream);
    let bytes = tokio::select! {
        _ = tx.closed() => return,
        read = timeout(FRAME_TIMEOUT, read_frame(&mut reader)) => match read {
            Ok(Ok(Some(bytes))) => bytes,
            _ => return,
        }
    };
    let response = match decode(&bytes) {
        Incoming::Notification => return,
        Incoming::Rejected(response) => response,
        Incoming::Request(request) => {
            let (reply, answer) = oneshot::channel();
            if tx.send((request.call, reply)).await.is_err() {
                return;
            }
            let outcome = answer
                .await
                .unwrap_or_else(|_| Outcome::Error(Fault::internal()));
            Response::new(request.id, outcome)
        }
    };
    let _ = timeout(FRAME_TIMEOUT, write_frame(reader.get_mut(), &response)).await;
    #[cfg(windows)]
    {
        // Tokio pipe flush returns before the peer has read pending bytes. Keep the
        // reactor alive through the client's close, even for the final stop response.
        use tokio::io::AsyncReadExt;
        let _ = timeout(FRAME_TIMEOUT, reader.read_u8()).await;
    }
}

#[cfg(unix)]
async fn shutdown_signal() -> io::Result<()> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    tokio::select! {
        _ = terminate.recv() => Ok(()),
        _ = interrupt.recv() => Ok(()),
    }
}

#[cfg(windows)]
async fn shutdown_signal() -> io::Result<()> {
    tokio::signal::ctrl_c().await
}
