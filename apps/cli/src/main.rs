//! Manage a local orchestration daemon or run a temporary, credential-free demo.
#![forbid(unsafe_code)]

mod bridge;
mod client;
mod console;
mod dashboard;
mod inventory;
mod local;
mod store;

use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};
use serde::Serialize;
use superquinch_core::{ProfileId, Provider, SessionState, Text};
use superquinch_fake::{COUNT, FakeProvider, REPORT};
use superquinch_orchestrator::{Client, EventKind, INBOX_LIMIT, Runtime, Snapshot};
use superquinch_protocol::{Fault, RequestKey};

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
    /// Absolute, private directory for daemon state and IPC.
    #[arg(long, global = true, value_name = "ABSOLUTE_PATH")]
    data_dir: Option<PathBuf>,
    /// Reuse a UUID when retrying the same mutation after an uncertain result.
    #[arg(long, global = true, value_name = "UUID")]
    key: Option<RequestKey>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Back up, verify or restore stopped local state without running agents.
    #[command(subcommand)]
    Store(store::Command),
    /// Observe the daemon and review supported controls. JSON implies --once.
    Tui {
        /// Print one non-interactive snapshot.
        #[arg(long)]
        once: bool,
        /// Select one session for a non-interactive snapshot.
        #[arg(long)]
        session: Option<String>,
    },
    /// Speak Agent Client Protocol v1 over standard input and output.
    Acp {
        /// Registered profile eligible for this repository.
        #[arg(long)]
        profile: String,
        /// Repository label from the private workspaces.json file.
        #[arg(long)]
        repository: String,
        /// Optional owner-approved team in teams.json. One plan per prompt.
        #[arg(long)]
        team: Option<String>,
    },
    #[command(flatten)]
    Local(local::Command),
    /// Run a supervisor and one fake worker per input, then close all sessions.
    Demo {
        /// Text for a worker. Repeat for more workers (up to eight).
        #[arg(short, long = "text", value_name = "TEXT")]
        inputs: Vec<String>,
    },
    /// List compiled adapters and their message capabilities.
    Providers {
        /// List unverified PATH candidates without executing them or contacting the daemon.
        #[arg(long)]
        installed: bool,
    },
    /// Control a temporary fake runtime with one JSON command per stdin line.
    ///
    /// Supports register, create, list, send, assign, execute, cancel, snapshot and stop.
    /// Each command has an "op" field. See examples/console.jsonl for a complete run.
    /// EOF closes the runtime. Output is always JSON Lines.
    Console,
    #[command(name = "__worker", hide = true)]
    Worker,
}

#[derive(Serialize)]
struct Demo {
    result: String,
    snapshot: Snapshot,
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<ExitCode> {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) if !error.use_stderr() => error.exit(),
        Err(_) => {
            // Clap diagnostics can quote arbitrarily long or sensitive user input.
            let json = std::env::args_os().skip(1).any(|arg| arg == "--json");
            return local::failure(
                json,
                Fault::new(-32602, "Invalid arguments. See superquinch --help"),
            );
        }
    };
    match cli.command {
        Command::Store(command) if cli.key.is_none() => {
            return store::run(command, cli.data_dir, cli.json).await;
        }
        Command::Store(_) => {
            return local::failure(
                cli.json,
                Fault::new(-32602, "Offline recovery does not use --key"),
            );
        }
        Command::Tui { once, session } => {
            if cli.key.is_some() || (session.is_some() && !once && !cli.json) {
                return local::failure(cli.json, Fault::invalid_params());
            }
            return dashboard::run(cli.data_dir, cli.json, once, session).await;
        }
        Command::Acp {
            profile,
            repository,
            team,
        } => {
            ensure!(
                !cli.json && cli.key.is_none(),
                "ACP controls framing and idempotency"
            );
            bridge::serve(cli.data_dir, profile, repository, team).await?;
            return Ok(ExitCode::SUCCESS);
        }
        Command::Local(command) => {
            return local::run(command, cli.data_dir, cli.key, cli.json).await;
        }
        _ if cli.key.is_some() || cli.data_dir.is_some() => {
            return local::failure(
                cli.json,
                Fault::new(-32602, "This command does not use --key or --data-dir"),
            );
        }
        Command::Worker if cli.json => return local::failure(true, Fault::invalid_params()),
        Command::Worker => superquinch_daemon::worker()?,
        Command::Console => console::run(io::stdin().lock(), &mut io::stdout().lock()).await?,
        Command::Providers { installed: true } => inventory::show(io::stdout().lock(), cli.json)?,
        Command::Providers { installed: false } => {
            let mut stdout = io::stdout().lock();
            let mut adapters = vec![FakeProvider.capabilities()];
            adapters.extend(superquinch_protocol::Harness::ALL.map(|h| {
                superquinch_core::Capabilities {
                    provider: h.name(),
                    messages: superquinch_core::MessageDelivery::NextTurn,
                }
            }));
            if cli.json {
                serde_json::to_writer(&mut stdout, &adapters)?;
                writeln!(stdout)?;
            } else {
                writeln!(stdout, "{BRAND} adapters")?;
                for adapter in adapters {
                    let status = if adapter.provider == "fake" {
                        "built in"
                    } else {
                        "experimental, trusted profile required"
                    };
                    writeln!(
                        stdout,
                        "{} ({status}, message delivery: {:?})",
                        adapter.provider, adapter.messages
                    )?;
                }
            }
        }
        Command::Demo { inputs } => {
            let demo = demo(inputs).await?;
            let mut stdout = io::stdout().lock();
            if cli.json {
                serde_json::to_writer(&mut stdout, &demo)?;
                writeln!(stdout)?;
            } else {
                render(&mut stdout, &demo)?;
            }
        }
    }
    Ok(ExitCode::SUCCESS)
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
