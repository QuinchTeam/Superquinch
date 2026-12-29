//! Line-oriented local CLI input. This is a trusted, single-user development console.
//! It does not listen on a socket or accept arbitrary commands to execute.
use std::io::{BufRead, Read, Write};
use std::num::NonZeroU32;

use anyhow::{Context, Result, anyhow, ensure};
use serde::Deserialize;
use serde_json::{Value, json};
use superquinch_core::{ProfileId, Text};
use superquinch_fake::FakeProvider;
use superquinch_orchestrator::{Client, Runtime};

const LINE_LIMIT: u64 = 8192;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum Command {
    Register {
        profile: String,
    },
    Create {
        profile: String,
        parent: Option<NonZeroU32>,
    },
    List {},
    Send {
        from: NonZeroU32,
        to: NonZeroU32,
        body: String,
    },
    Assign {
        session: NonZeroU32,
        instruction: String,
    },
    Execute {
        session: NonZeroU32,
        task: NonZeroU32,
    },
    Cancel {
        session: NonZeroU32,
    },
    Snapshot {},
    Stop {},
}

pub(super) async fn run(input: impl BufRead, out: &mut impl Write) -> Result<()> {
    let runtime = Runtime::start();
    let result = read_commands(input, out, &runtime.client()).await;
    let snapshot = runtime.shutdown().await?;
    result?;
    write_line(out, &json!({ "stopped": true, "snapshot": snapshot }))
}

async fn read_commands(
    mut input: impl BufRead,
    out: &mut impl Write,
    client: &Client,
) -> Result<()> {
    let mut line = String::new();
    for number in 1u64.. {
        line.clear();
        // The console is the sole producer. Wait for input only between completed turns.
        let bytes = input
            .by_ref()
            .take(LINE_LIMIT + 1)
            .read_line(&mut line)
            .with_context(|| format!("cannot read console line {number} as UTF-8"))?;
        if bytes == 0 {
            break;
        }
        ensure!(
            bytes as u64 <= LINE_LIMIT,
            "console line {number} exceeds {LINE_LIMIT} bytes"
        );
        let command = serde_json::from_str(&line).map_err(|e| match e.column() {
            0 => anyhow!("invalid console command at line {number}"),
            column => anyhow!("invalid console command at line {number}, column {column}"),
        })?;
        let Some(response) = apply(client, command)
            .await
            .with_context(|| format!("console line {number}"))?
        else {
            break;
        };
        write_line(out, &response)?;
    }
    Ok(())
}

async fn apply(client: &Client, command: Command) -> Result<Option<Value>> {
    let response = match command {
        Command::Register { profile } => {
            let capabilities = client
                .register(ProfileId::new(profile)?, FakeProvider)
                .await?;
            json!({ "capabilities": capabilities })
        }
        Command::Create { profile, parent } => {
            let id = client
                .create(ProfileId::new(profile)?, parent.map(Into::into))
                .await?;
            json!({ "session": id })
        }
        Command::List {} => json!({ "sessions": client.snapshot().await?.sessions }),
        Command::Send { from, to, body } => {
            let message = client
                .send(from.into(), to.into(), Text::new(body)?)
                .await?;
            json!({ "queued": message })
        }
        Command::Assign {
            session,
            instruction,
        } => {
            let task = client
                .assign(session.into(), Text::new(instruction)?)
                .await?;
            json!({ "task": task })
        }
        Command::Execute { session, task } => {
            let turn = client.execute(session.into(), task.into()).await?;
            json!({ "output": turn.output.as_str(), "acknowledged_through": turn.acknowledged_through })
        }
        Command::Cancel { session } => {
            client.cancel(session.into()).await?;
            json!({ "session": session, "cancellation_requested": true })
        }
        Command::Snapshot {} => json!({ "snapshot": client.snapshot().await? }),
        Command::Stop {} => return Ok(None),
    };
    Ok(Some(response))
}

fn write_line(out: &mut impl Write, response: &Value) -> Result<()> {
    serde_json::to_writer(&mut *out, response)?;
    writeln!(out)?;
    out.flush()?;
    Ok(())
}
