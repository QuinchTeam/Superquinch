//! Every untrusted string passes through the same display boundary. Wrapping
//! uses the same graphemes as Ratatui, including for long unbroken arguments.
use ratatui::{
    style::Style,
    text::{Line, Span},
};
use superquinch_dashboard::{Action, Patch};
use tokio::time::Instant;

use crate::state::{App, Review, Screen, unsafe_char};
use crate::view::Palette;

pub(super) fn clean(value: &str) -> String {
    let mut text = String::with_capacity(value.len());
    for c in value.chars() {
        if unsafe_char(c) {
            text.extend(c.escape_default());
        } else {
            text.push(c);
        }
    }
    text
}

struct Rows {
    width: usize,
    colors: Palette,
    lines: Vec<Line<'static>>,
}

impl Rows {
    fn push(&mut self, value: impl AsRef<str>) {
        self.row(value, Style::default());
    }

    fn heading(&mut self, value: impl AsRef<str>) {
        self.row(value, self.colors.accent);
    }

    fn row(&mut self, value: impl AsRef<str>, style: Style) {
        let text = clean(value.as_ref());
        if text.len() <= self.width {
            self.lines.push(Line::styled(text, style));
            return;
        }
        let span = Span::raw(text);
        let mut part = String::new();
        let mut used = 0;
        for cell in span.styled_graphemes(Style::default()) {
            let width = Span::raw(cell.symbol).width();
            if used + width > self.width {
                self.lines
                    .push(Line::styled(std::mem::take(&mut part), style));
                used = 0;
            }
            used += width;
            part.push_str(cell.symbol);
        }
        self.lines.push(Line::styled(part, style));
    }

    fn section(&mut self, title: &str, items: &[String]) {
        self.heading(format!("{title} ({})", items.len()));
        for item in items {
            self.push(format!("- {item}"));
        }
    }

    fn detail(&mut self, app: &App) {
        let Some((session, detail)) = app.current() else {
            return;
        };
        self.heading(format!("{} / {}", session.profile, session.provider));
        self.push(format!("Session   {}", session.id));
        self.push(format!(
            "State     {}   Process observed running: {}",
            session.state, session.running
        ));
        if let Some(parent) = &session.parent {
            self.push(format!("Parent    {parent}"));
        }
        self.push(format!(
            "Task      {}",
            session.task.as_deref().unwrap_or("none")
        ));
        self.push(format!(
            "Queued    {}   Editor session: {}",
            session.queued, session.editor
        ));
        if session.pending {
            self.row(
                if detail.approval.is_some() {
                    "Approval pending on this client"
                } else {
                    "Approval pending. No details on this client."
                },
                self.colors.warning,
            );
        } else if detail.armed {
            self.row("Listening for one approval", self.colors.warning);
        }
        self.push("");
        self.heading("Usage and budgets");
        if detail.metrics.is_empty() {
            self.push("Unavailable");
        }
        for metric in &detail.metrics {
            self.push(format!("{:<16} {}", metric.label, metric.value));
        }
        self.push("");
        self.section("Activity", &detail.activity);
    }

    fn browse(&mut self, app: &App) {
        if app.data.pid == 0 {
            self.push("Waiting for the first daemon snapshot.");
            return;
        }
        if app.tab == 3 {
            self.heading(format!("Registered profiles ({})", app.data.profiles.len()));
            for p in &app.data.profiles {
                self.push(format!("{} / {}", p.name, p.provider));
            }
            return;
        }
        let Some((_, detail)) = app.current() else {
            self.push(if app.data.sessions.is_empty() {
                "No sessions. Register a profile and create a session with the CLI."
            } else {
                "Waiting for session details."
            });
            return;
        };
        match app.tab {
            1 => {
                self.heading("Session timeline, newest first");
                if app.data.events.is_empty() {
                    self.push("No recent events.");
                }
                for event in app.data.events.iter().rev() {
                    self.row(
                        format!("#{}  {}  {}", event.cursor, event.kind, event.title),
                        if event.kind == "error" {
                            self.colors.warning
                        } else {
                            self.colors.strong
                        },
                    );
                    if !event.detail.is_empty() {
                        self.push(format!("  {}", event.detail));
                    }
                }
                if app.data.earlier {
                    self.push("Earlier events available in session history.");
                }
            }
            2 => {
                if let Some(plan) = &detail.plan {
                    self.heading(format!("Plan {}", plan.id));
                    if plan.paused {
                        self.row(
                            "Scheduling paused. Running tasks and deadlines continue.",
                            self.colors.warning,
                        );
                    } else {
                        self.push("Scheduling enabled");
                    }
                    if !plan.can_change {
                        self.push("Plan controls unavailable");
                    }
                    self.push("");
                }
                self.heading(format!("Workspaces ({})", detail.workspaces.len()));
                for (i, tree) in detail.workspaces.iter().enumerate() {
                    let selected = i == app.workspace;
                    let mark = if selected { ">" } else { " " };
                    self.row(
                        format!(
                            "{mark} {} / {} ({})",
                            tree.repository, tree.branch, tree.state
                        ),
                        if selected {
                            self.colors.focus
                        } else {
                            Style::default()
                        },
                    );
                    self.push(format!("  Task {}", tree.task));
                }
                self.push("");
                self.section("Assignments", &detail.assignments);
                self.push("");
                self.section("Verification", &detail.checks);
            }
            _ => self.detail(app),
        }
    }

    fn review(&mut self, app: &App, review: &Review) {
        let Some((s, _)) = app.current() else { return };
        self.heading(format!("{} / {}", s.profile, s.provider));
        self.push(format!("Session {}", s.id));
        match &review.action {
            Action::ControlPlan { plan, paused, .. } => {
                self.heading(format!("Plan {plan}"));
                self.row(
                    if *paused {
                        "Pause new work for the whole plan. Running tasks and deadlines continue."
                    } else {
                        "Resume scheduling for the whole plan. Queued work may start immediately."
                    },
                    self.colors.warning,
                );
                self.heading(format!("Sessions in this plan ({})", review.affected.len()));
                for id in &review.affected {
                    let profile = app
                        .data
                        .sessions
                        .iter()
                        .find(|s| s.id == *id)
                        .map_or("Unknown", |s| s.profile.as_str());
                    self.push(format!("{profile}  {id}"));
                }
            }
            Action::Cancel { cursor, .. } => {
                self.row(
                    format!("Cancel this session and every descendant at event #{cursor}."),
                    self.colors.warning,
                );
                let children = app
                    .data
                    .sessions
                    .iter()
                    .skip_while(|item| item.id != s.id)
                    .skip(1)
                    .take_while(|child| child.depth > s.depth);
                for child in children {
                    self.push(format!("  {}  {}", child.profile, child.id));
                }
            }
            Action::Interrupt { task, .. } => {
                self.push(format!("Task {task}"));
                self.push(
                    "Request interruption of this turn. Verify its actual outcome afterward.",
                );
            }
            Action::Steer { task, text, .. } => {
                self.push(format!("Task {task}"));
                self.heading("Send to this active task");
                self.push(text);
            }
            Action::Arm { .. } => {
                self.push("Listen for one permission request on this session. Only one client can listen. Switching sessions withdraws this listener.");
            }
            Action::Decide { .. } => {
                if let Some(a) = &review.approval {
                    self.push(format!("Task {}", a.task));
                    self.push(format!("Challenge {}", a.id));
                    self.heading("Requested tool");
                    self.push(&a.tool);
                    self.heading("Workspace");
                    self.push(&a.workspace);
                    self.heading("Arguments");
                    for line in a.arguments.split('\n') {
                        self.push(line);
                    }
                    self.row(
                        "Only allow this exact request if you trust its effects.",
                        self.colors.warning,
                    );
                }
            }
        }
    }

    fn diff(&mut self, patch: &Patch) {
        self.push(format!("Session {}", patch.session));
        self.push(format!("Task {}", patch.task));
        for (section, content) in [
            ("Staged", &patch.staged),
            ("Unstaged", &patch.unstaged),
            ("Committed", &patch.committed),
        ] {
            self.heading(section);
            if content.is_empty() {
                self.push("No diff reported.");
            }
            for line in content.split_terminator('\n') {
                let style = if line.starts_with('+') {
                    self.colors.good
                } else if line.starts_with('-') {
                    self.colors.warning
                } else {
                    Style::default()
                };
                self.row(line, style);
            }
        }
    }

    fn help(&mut self, app: &App, now: Instant) {
        if !app.message.is_empty() {
            self.heading("Last notice");
            self.push(&app.message);
        }
        if let crate::state::Link::Offline(reason) = &app.link {
            self.heading("Connection");
            self.push(reason);
        }
        self.heading("Navigate");
        for key in [
            "Up / Down or k / j   Select a session",
            "Tab / Shift+Tab or Left / Right   Switch panel",
            "1 Session   2 Timeline   3 Work   4 Profiles",
            "[ / ]   Select a workspace in Work",
            "PgUp / PgDn   Scroll   Home / End   First / last page",
            "r   Refresh   Esc   Back or clear notice",
            "q / Ctrl+C   Detach without stopping the daemon",
        ] {
            self.push(key);
        }
        self.heading("Available on the current session");
        let mut available = false;
        for (key, text) in CONTROLS {
            if app.enabled(key, now) {
                self.push(format!("{key}   {text}"));
                available = true;
            }
        }
        if !available {
            self.push("No controls available.");
        }
        self.heading("Review");
        self.push("Read every page before Ctrl+Y confirms. Esc returns without sending. Resizing restarts review. Snapshots are refreshed automatically.");
        self.push("For plain output use the CLI with tui --once.");
    }
}

pub(super) const CONTROLS: [(char, &str); 8] = [
    ('v', "Review approval"),
    ('p', "Pause plan"),
    ('u', "Resume plan"),
    ('s', "Redirect"),
    ('i', "Interrupt"),
    ('c', "Cancel subtree"),
    ('a', "Arm listener"),
    ('d', "Diff in Work"),
];

pub(super) fn lines(app: &App, width: u16, colors: Palette, now: Instant) -> Vec<Line<'static>> {
    let mut rows = Rows {
        width: usize::from(width),
        colors,
        lines: Vec::new(),
    };
    match &app.screen {
        Screen::Browse => rows.browse(app),
        Screen::Help => rows.help(app, now),
        Screen::Draft { task, text } => {
            rows.heading("Redirect the running task");
            rows.push(format!("Task {task}"));
            rows.push("Enter one line. The task sees it only after review.");
            rows.push("");
            rows.push(format!("> {text} "));
        }
        Screen::Review(review) => rows.review(app, review),
        Screen::Diff(patch) => rows.diff(patch),
    }
    rows.lines
}
