use std::io::{self, Read, Write};

use anyhow::{Result, anyhow, ensure};
use superquinch_core::{Provider, ProviderError, TurnResult};
use superquinch_fake::FakeProvider;
use superquinch_orchestrator::{INBOX_LIMIT, Turn};
use superquinch_supervisor::run_worker;

/// Run exactly one bounded fake turn on standard input and output. The supervisor
/// chooses this entry point. Neither provider input nor the repository selects a command.
pub fn worker() -> Result<()> {
    exchange(io::stdin().lock(), io::stdout().lock())
}

fn exchange(input: impl Read, mut output: impl Write) -> Result<()> {
    const LIMIT: u64 = 256 * 1024;
    let mut bytes = Vec::new();
    input.take(LIMIT + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= LIMIT as usize, "worker input too large");
    let turn: Turn = serde_json::from_slice(&bytes).map_err(|_| anyhow!("invalid worker input"))?;
    ensure!(turn.inbox.len() <= INBOX_LIMIT, "worker inbox too large");
    let mut session = FakeProvider.open(turn.task.owner)?;
    let result = session.turn(&turn.task, &turn.inbox);
    session.close()?;
    serde_json::to_writer(&mut output, &result)?;
    output.flush()?;
    Ok(())
}

pub(super) async fn dispatch(turn: &Turn) -> Result<TurnResult, ProviderError> {
    let bytes = serde_json::to_vec(turn).map_err(|_| ProviderError::InvalidInput)?;
    let response = run_worker(&bytes).await.map_err(|error| {
        tracing::warn!(%error, "fake worker failed");
        ProviderError::Unavailable
    })?;
    serde_json::from_slice(&response).map_err(|_| ProviderError::InvalidResponse)?
}
