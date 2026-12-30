//! Offline state maintenance never connects to or starts a daemon.

use std::{
    io::{self, Write},
    path::PathBuf,
    process::ExitCode,
};

use anyhow::Result;
use clap::Subcommand;
use superquinch_daemon::recovery;
use superquinch_protocol::Fault;

use crate::local;

#[derive(Subcommand)]
pub(super) enum Command {
    /// Snapshot a stopped store from --data-dir (or the default directory).
    Backup {
        /// New absolute archive path under an existing trusted parent.
        #[arg(long)]
        to: PathBuf,
    },
    /// Verify the archive and rehearse upgrading a disposable private copy.
    Verify {
        /// Existing absolute archive path. Omit --data-dir.
        #[arg(long)]
        from: PathBuf,
    },
    /// Upgrade an archive into an explicit, new --data-dir. Leave it stopped.
    Restore {
        /// Existing absolute archive path.
        #[arg(long)]
        from: PathBuf,
        /// Cancel unfinished plans in the restored copy before it can be started.
        #[arg(long)]
        cancel_plans: bool,
    },
}

pub(super) async fn run(
    command: Command,
    directory: Option<PathBuf>,
    json: bool,
) -> Result<ExitCode> {
    let result = match command {
        Command::Backup { to } => match directory.or_else(superquinch_client::default_directory) {
            Some(source) => recovery::backup(&source, &to).await,
            None => Err(Fault::new(-32093, "Specify an existing --data-dir")),
        },
        Command::Verify { from } if directory.is_none() => recovery::verify(&from).await,
        Command::Verify { .. } => Err(Fault::new(-32602, "Omit --data-dir for store verify")),
        Command::Restore { from, cancel_plans } => match directory {
            Some(to) => recovery::restore(&from, &to, cancel_plans).await,
            None => Err(Fault::new(
                -32602,
                "Restore requires an explicit new --data-dir",
            )),
        },
    };
    let report = match result {
        Ok(report) => report,
        Err(fault) => return local::failure(json, fault),
    };
    let mut stdout = io::stdout().lock();
    if json {
        serde_json::to_writer(&mut stdout, &report)?;
    } else {
        serde_json::to_writer_pretty(&mut stdout, &report)?;
    }
    writeln!(stdout)?;
    Ok(ExitCode::SUCCESS)
}
