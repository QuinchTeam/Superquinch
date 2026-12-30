//! The plain snapshot works in screen readers, CI and redirected output.
use anyhow::Result;
use std::{
    io::{self, Write},
    path::PathBuf,
    process::ExitCode,
};
use superquinch_dashboard::{Dashboard, Snapshot};
use superquinch_protocol::Fault;

pub(super) async fn run(
    path: Option<PathBuf>,
    json: bool,
    once: bool,
    selected: Option<String>,
) -> Result<ExitCode> {
    let dashboard = Dashboard::new(path);
    if !json && !once {
        superquinch_tui::run(dashboard).await?;
        return Ok(ExitCode::SUCCESS);
    }
    let snapshot = match dashboard.read(selected.clone()).await {
        Ok(s)
            if selected
                .as_ref()
                .is_some_and(|id| s.selected.as_ref().is_none_or(|d| &d.id != id)) =>
        {
            return crate::local::failure(json, Fault::new(-32002, "Unknown session"));
        }
        Ok(s) => s,
        Err(e) => {
            return crate::local::failure(
                json,
                Fault {
                    code: -32090,
                    message: e,
                },
            );
        }
    };
    let mut out = io::stdout().lock();
    if json {
        serde_json::to_writer(&mut out, &snapshot)?;
        writeln!(out)?;
    } else {
        plain(&mut out, &snapshot)?;
    }
    out.flush()?;
    Ok(ExitCode::SUCCESS)
}

fn plain(out: &mut impl Write, view: &Snapshot) -> io::Result<()> {
    writeln!(
        out,
        "{} · daemon {} · cursor {}",
        view.brand, view.pid, view.cursor
    )?;
    for profile in &view.profiles {
        writeln!(out, "Profile {} ({})", profile.name, profile.provider)?;
    }
    if view.sessions.is_empty() {
        writeln!(out, "No sessions")?;
    }
    for session in &view.sessions {
        writeln!(
            out,
            "{}{}  {}  {}  queued={}{}{}",
            "  ".repeat(session.depth.into()),
            session.id,
            session.profile,
            session.state,
            session.queued,
            if session.running { "  live" } else { "" },
            if session.pending {
                "  approval pending"
            } else {
                ""
            }
        )?;
    }
    if let Some(d) = &view.selected {
        writeln!(out, "Selected {}", d.id)?;
        for m in &d.metrics {
            writeln!(out, "  {}  {}", m.label, m.value)?;
        }
        for label in d.activity.iter().chain(&d.assignments).chain(&d.checks) {
            writeln!(out, "  {label}")?;
        }
        for w in &d.workspaces {
            writeln!(
                out,
                "  {}  {}  {}  {}",
                w.repository, w.branch, w.task, w.state
            )?;
        }
    }
    if view.earlier {
        writeln!(out, "Earlier entries available in session history")?;
    }
    for e in &view.events {
        writeln!(out, "#{}  {}  {}", e.cursor, e.title, e.detail)?;
    }
    Ok(())
}
