//! Keyboard client for the local dashboard. Only a foreground owner polls
//! terminal events. A single scoped future owns the current dashboard request.
#![forbid(unsafe_code)]

mod content;
mod state;
#[cfg(test)]
mod tests;
mod view;

use std::{
    io::{self, IsTerminal, stdout},
    time::Duration,
};

use ratatui::{
    DefaultTerminal,
    crossterm::{
        cursor::Show,
        event::{self, DisableBracketedPaste, EnableBracketedPaste},
        execute,
    },
};
use superquinch_dashboard::{Action, Dashboard, Patch, Snapshot};
use tokio::time::{Instant, MissedTickBehavior, interval, sleep};

use state::{App, Busy, Effect};
use view::Palette;

/// Run a local dashboard until the user detaches or terminal I/O fails.
/// Requires stdin and stdout on the same interactive terminal. Use a
/// current-thread Tokio runtime so Crossterm always polls and reads together.
pub async fn run(dashboard: Dashboard) -> io::Result<()> {
    if !io::stdin().is_terminal()
        || !stdout().is_terminal()
        || std::env::var_os("TERM").is_some_and(|term| term == "dumb")
    {
        return Err(io::Error::other(
            "Interactive terminal required. Use tui --once.",
        ));
    }
    let mut restore = Restore(true);
    let mut terminal = ratatui::try_init()?;
    execute!(stdout(), EnableBracketedPaste)?;
    let result = serve(&mut terminal, &dashboard).await;
    result.and(restore.finish())
}

// Install before initialization, including for partial setup and future drop.
struct Restore(bool);

impl Restore {
    fn finish(&mut self) -> io::Result<()> {
        self.0 = false;
        let paste = execute!(stdout(), DisableBracketedPaste, Show);
        paste.and(ratatui::try_restore())
    }
}

impl Drop for Restore {
    fn drop(&mut self) {
        if self.0 {
            let _ = self.finish();
        }
    }
}

enum Job {
    Refresh(Option<String>, Duration),
    Act(Action),
    Diff(String, String),
}

enum Answer {
    Snapshot(Instant, Box<Result<Snapshot, String>>),
    Action(Result<String, String>),
    Diff(String, Result<Patch, String>),
}

async fn execute_job(dashboard: &Dashboard, job: Job) -> Answer {
    match job {
        Job::Refresh(selection, delay) => {
            sleep(delay).await;
            let start = Instant::now();
            // Dashboard owns the read deadline and clears stale listeners on failure.
            let result = dashboard.read(selection).await;
            Answer::Snapshot(start, Box::new(result))
        }
        Job::Act(action) => Answer::Action(dashboard.act(action).await),
        Job::Diff(session, task) => {
            let result = dashboard.diff(session, task.clone()).await;
            Answer::Diff(task, result)
        }
    }
}

async fn serve(terminal: &mut DefaultTerminal, dashboard: &Dashboard) -> io::Result<()> {
    let color = std::env::var_os("NO_COLOR").is_none_or(|value| value.is_empty());
    let palette = Palette::new(color);
    let mut app = App::default();
    let mut timer = interval(Duration::from_millis(40));
    timer.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut pending = std::pin::pin!(execute_job(dashboard, Job::Refresh(None, Duration::ZERO)));
    let mut redraw = true;
    loop {
        if redraw {
            terminal.draw(|f| view::draw(f, &mut app, palette, Instant::now()))?;
        }
        tokio::select! {
            answer = &mut pending => {
                let delay = match answer {
                    Answer::Snapshot(start,result) => {
                        app.snapshot(*result,start,Instant::now());
                        if app.active() {Duration::from_millis(750)} else {Duration::from_secs(2)}
                    }
                    Answer::Action(result) => {
                        app.action_result(result);
                        Duration::ZERO
                    }
                    Answer::Diff(task,result) => {
                        app.diff_result(&task,result);
                        Duration::ZERO
                    }
                };
                pending.set(execute_job(dashboard, Job::Refresh(app.target.clone(),delay)));
                redraw = true;
            }
            _ = timer.tick() => {
                redraw = app.tick(Instant::now());
                // Cap the burst to avoid starving IPC and redraws. A new
                // review has no visible pages until a draw has completed.
                for _ in 0..32 {
                    if !event::poll(Duration::ZERO)? {break;}
                    redraw = true;
                    let job = match app.input(event::read()?,Instant::now()) {
                        Effect::Quit if matches!(app.busy, Some(Busy::Submit)) => {
                            return Err(io::Error::other("Detached during submission. Inspect the outcome before retrying."));
                        }
                        Effect::Quit => return Ok(()),
                        Effect::None => continue,
                        Effect::Submit(action) => Job::Act(action),
                        Effect::Diff {session,task} => Job::Diff(session,task),
                        Effect::Refresh => Job::Refresh(app.target.clone(),Duration::ZERO),
                    };
                    // Only passive refreshes can be replaced by input. While
                    // a command is in flight, no second command is admitted.
                    pending.set(execute_job(dashboard, job));
                    break;
                }
            }
        }
    }
}
