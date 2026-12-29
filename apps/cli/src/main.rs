//! Composition root for the local, credential-free vertical slice.
mod console;

use std::io::{self, Write};

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use serde::Serialize;
use superquinch_core::{ProfileId, Provider, SessionState, Text};
use superquinch_fake::{COUNT, FakeProvider, REPORT};
use superquinch_orchestrator::{Client, EventKind, INBOX_LIMIT, Runtime, Snapshot};

const BRAND: &str = match option_env!("SUPERQUINCH_BRAND") {
    Some(brand) => brand,
    None => "Superquinch",
};

#[derive(Parser)]
#[command(name = "superquinch", display_name = BRAND, version, about)]
struct Cli {
    /// Write machine-readable output to stdout.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run a supervisor and one fake worker per input, then close all sessions.
    Demo {
        /// Text for a worker. Repeat for more workers (up to eight).
        #[arg(short, long = "text", value_name = "TEXT")]
        inputs: Vec<String>,
    },
    /// List compiled adapters and their message capabilities.
    Providers,
    /// Control a temporary fake runtime with one JSON command per stdin line.
    ///
    /// Supports register, create, list, send, assign, execute, cancel, snapshot and stop.
    /// Each command has an "op" field. See examples/console.jsonl for a complete run.
    /// EOF closes the runtime. Output is always JSON Lines.
    Console,
}

#[derive(Serialize)]
struct Demo {
    result: String,
    snapshot: Snapshot,
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let mut stdout = io::stdout().lock();
    match cli.command {
        Command::Console => console::run(io::stdin().lock(), &mut stdout).await?,
        Command::Providers => {
            let adapter = FakeProvider.capabilities();
            if cli.json {
                serde_json::to_writer(&mut stdout, &[adapter])?;
                writeln!(stdout)?;
            } else {
                writeln!(stdout, "{BRAND} adapters")?;
                writeln!(
                    stdout,
                    "{} (message delivery: {:?})",
                    adapter.provider, adapter.messages
                )?;
            }
        }
        Command::Demo { inputs } => {
            let demo = demo(inputs).await?;
            if cli.json {
                serde_json::to_writer(&mut stdout, &demo)?;
                writeln!(stdout)?;
            } else {
                render(&mut stdout, &demo)?;
            }
        }
    }
    Ok(())
}

async fn demo(mut inputs: Vec<String>) -> Result<Demo> {
    if inputs.is_empty() {
        inputs = vec![
            "Review the session lifecycle.".into(),
            "Verify message delivery.".into(),
        ];
    }
    ensure!(
        inputs.len() <= INBOX_LIMIT,
        "at most {INBOX_LIMIT} workers per demo"
    );
    let inputs = inputs
        .into_iter()
        .map(Text::new)
        .collect::<Result<Vec<_>, _>>()?;
    let runtime = Runtime::start();
    let result = coordinate(runtime.client(), inputs).await;
    // Always join the owner, including when assignment or delivery failed.
    let snapshot = runtime
        .shutdown()
        .await
        .context("failed to shut down the demo")?;
    let result = result.context("demo failed")?;
    ensure!(
        snapshot
            .sessions
            .iter()
            .all(|s| s.state == SessionState::Completed && s.queued == 0),
        "a session did not finish cleanly"
    );
    Ok(Demo { result, snapshot })
}

async fn coordinate(client: Client, inputs: Vec<Text>) -> Result<String> {
    let profile = ProfileId::new("demo")?;
    client.register(profile.clone(), FakeProvider).await?;
    let lead = client.create(profile.clone(), None).await?;
    let mut workers = Vec::new();
    for input in inputs {
        let worker = client.create(profile.clone(), Some(lead)).await?;
        let message = client.send(lead, worker, input).await?;
        let task = client.assign(worker, Text::new(COUNT)?).await?;
        workers.push((worker, task, message));
    }

    let mut last_report = None;
    for (worker, task, message) in workers {
        let result = client.execute(worker, task).await?;
        ensure!(
            result.acknowledged_through == Some(message),
            "worker {worker} did not acknowledge input"
        );
        last_report = Some(client.send(worker, lead, result.output).await?);
    }
    let task = client.assign(lead, Text::new(REPORT)?).await?;
    let report = client.execute(lead, task).await?;
    ensure!(
        report.acknowledged_through == last_report,
        "supervisor did not acknowledge all reports"
    );
    Ok(report.output.as_str().to_owned())
}

fn render(out: &mut impl Write, demo: &Demo) -> io::Result<()> {
    writeln!(out, "{BRAND} · local fake provider")?;
    for session in &demo.snapshot.sessions {
        let role = match session.parent {
            Some(parent) => format!("worker of {parent}"),
            None => "supervisor".into(),
        };
        writeln!(out, "Session {} ({role})  {:?}", session.id, session.state)?;
    }
    writeln!(out, "{}", demo.result)?;
    let events = &demo.snapshot.events;
    let receipts = events
        .iter()
        .filter(|e| matches!(e.kind, EventKind::MessageAcknowledged { .. }))
        .count();
    writeln!(
        out,
        "{receipts} messages acknowledged · {} events · runtime stopped",
        events.len()
    )
}
