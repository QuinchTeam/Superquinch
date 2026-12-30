use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};
use superquinch_dashboard::Action;
use tokio::time::Instant;

use crate::content::{CONTROLS, clean, lines};
use crate::state::{App, Busy, Link, MIN_SIZE, Screen};

#[derive(Clone, Copy)]
pub(super) struct Palette {
    pub accent: Style,
    pub strong: Style,
    pub focus: Style,
    pub good: Style,
    pub warning: Style,
}

impl Palette {
    pub(super) fn new(color: bool) -> Self {
        let strong = Style::default().add_modifier(Modifier::BOLD);
        let accent = if color {
            strong.fg(Color::Cyan)
        } else {
            strong
        };
        Self {
            accent,
            strong,
            focus: strong.add_modifier(Modifier::REVERSED),
            good: if color {
                strong.fg(Color::Green)
            } else {
                strong
            },
            warning: if color {
                strong.fg(Color::Yellow)
            } else {
                strong
            },
        }
    }
}

fn row(frame: &mut Frame<'_>, area: Rect, offset: u16, text: impl AsRef<str>, style: Style) {
    let rect = Rect::new(area.x, area.y + offset, area.width, 1);
    frame.render_widget(Line::styled(clean(text.as_ref()), style), rect);
}

fn header(frame: &mut Frame<'_>, app: &App, area: Rect, p: Palette) {
    let (status, style) = match app.link {
        Link::Connecting => ("CONNECTING", p.accent),
        Link::Loading => ("UPDATING", p.accent),
        Link::Live(_) => ("LIVE", p.good),
        Link::Offline(_) => ("OFFLINE", p.warning),
    };
    let mut spans = vec![
        Span::styled(format!(" {status} "), style),
        Span::styled(clean(&app.data.brand), p.strong),
    ];
    if app.data.pid != 0 {
        let data = &app.data;
        if !matches!(app.link, Link::Live(_)) {
            spans.push(Span::raw("   Last snapshot"));
        } else if area.width >= 65 {
            let live = data.sessions.iter().filter(|s| s.running).count();
            let pending = data.sessions.iter().filter(|s| s.pending).count();
            spans.push(Span::raw(format!(
                "   {} sessions   {live} running   {pending} pending",
                data.sessions.len()
            )));
        }
        if area.width >= 90 {
            spans.push(Span::raw(format!(
                "   PID {}   event #{}",
                data.pid, data.cursor
            )));
        }
    }
    frame.render_widget(Line::from(spans), Rect::new(area.x, area.y, area.width, 1));
}

fn title(frame: &mut Frame<'_>, app: &App, area: Rect, p: Palette, now: Instant) {
    let label = match &app.screen {
        Screen::Browse => {
            let pages = ["Session", "Timeline", "Work", "Profiles"];
            if area.width >= 54 {
                let tabs = pages
                    .iter()
                    .enumerate()
                    .map(|(i, name)| {
                        let style = if app.tab == i {
                            p.focus
                        } else {
                            Style::default()
                        };
                        Span::styled(format!(" {} {name}  ", i + 1), style)
                    })
                    .collect::<Vec<_>>();
                frame.render_widget(
                    Line::from(tabs),
                    Rect::new(area.x, area.y + 1, area.width, 1),
                );
                return;
            }
            format!("{} {}    Tab switches panels", app.tab + 1, pages[app.tab])
        }
        Screen::Review(review) => match &review.action {
            Action::Decide { .. } => {
                format!("Approval review   {}s left", app.ttl(now).div_ceil(1000))
            }
            Action::Cancel { .. } => "Confirm subtree cancellation".into(),
            Action::ControlPlan { paused: true, .. } => "Pause this plan?".into(),
            Action::ControlPlan { paused: false, .. } => "Resume this plan?".into(),
            Action::Steer { .. } => "Confirm redirect".into(),
            Action::Arm { .. } => "Confirm one-shot listener".into(),
            Action::Interrupt { .. } => "Confirm interruption".into(),
        },
        Screen::Help => "Keyboard help".into(),
        Screen::Draft { text, .. } => format!("Redirect   {} / 4096 bytes", text.len()),
        Screen::Diff(patch) if patch.truncated => "Diff snapshot   TRUNCATED".into(),
        Screen::Diff(_) => "Diff snapshot".into(),
    };
    row(frame, area, 1, label, p.focus);
}

fn sidebar(frame: &mut Frame<'_>, app: &App, area: Rect, selected: usize, p: Palette) {
    let sessions = &app.data.sessions;
    row(
        frame,
        area,
        0,
        format!("SESSIONS   {selected} / {}", sessions.len()),
        p.accent,
    );
    let count = usize::from((area.height - 1) / 2);
    let start = selected
        .saturating_sub(1 + count / 2)
        .min(sessions.len().saturating_sub(count));
    for (i, s) in sessions.iter().enumerate().skip(start).take(count) {
        let y = 1 + 2 * (i - start) as u16;
        let current = selected == i + 1;
        let indent = "  ".repeat(usize::from(s.depth.min(5)));
        let id: String = s.id.chars().take(8).collect();
        let prefix = if current { ">" } else { " " };
        row(
            frame,
            area,
            y,
            format!("{prefix} {indent}{id}  {}", s.profile),
            if current { p.focus } else { p.strong },
        );
        let mark = if !matches!(app.link, Link::Live(_)) {
            "LAST  "
        } else if s.pending {
            "APPROVAL  "
        } else if s.running {
            "LIVE  "
        } else {
            ""
        };
        row(
            frame,
            area,
            y + 1,
            format!("  {indent}{mark}{}", s.state),
            if s.pending {
                p.warning
            } else {
                Style::default()
            },
        );
    }
}

fn footer(frame: &mut Frame<'_>, app: &App, area: Rect, p: Palette, now: Instant) {
    let bottom = area.height - 1;
    let compact = area.width < 70;
    let mut help = if compact {
        "Up/Dn  Tab  PgUp/Dn  ? help  q quit"
    } else {
        "Up/Down session    Tab panel    PgUp/PgDn scroll    ? help    q quit"
    };
    let controls = match &app.screen {
        Screen::Browse => {
            let mut list = Vec::new();
            for (key, text) in CONTROLS {
                if app.enabled(key, now) && (key != 'd' || app.tab == 2) {
                    let label = if matches!(key, 'p' | 'u') {
                        text
                    } else {
                        text.split_whitespace().next().unwrap_or(text)
                    };
                    list.push(format!("{key} {label}"));
                }
            }
            if app.tab == 2 && app.tree().is_some() {
                list.push("[ ] workspace".to_string());
            }
            // Leave whole shortcuts visible. The help page lists every
            // available action even on the 36-column terminal.
            while list.join("  ").len() > usize::from(area.width) {
                list.pop();
            }
            if list.is_empty() {
                "r refresh".into()
            } else {
                list.join("  ")
            }
        }
        Screen::Help | Screen::Diff(_) => {
            help = "PgUp/PgDn scroll    Esc back";
            String::new()
        }
        Screen::Draft { .. } => {
            help = "Enter review    Esc discard";
            "Backspace deletes the last character".into()
        }
        Screen::Review(review) => {
            help = "PgUp/PgDn review    Esc back";
            match (review.approval.is_some(), app.scroll.reviewed()) {
                (true, true) => "Ctrl+Y allow once    Ctrl+N deny",
                (true, false) => "Read all pages    Ctrl+N deny",
                (false, true) => "Ctrl+Y confirm once",
                (false, false) => "Read all pages before confirming",
            }
            .into()
        }
    };
    let (message, style) = if let Some(busy) = app.busy {
        let label = match busy {
            Busy::Submit => "Submitting once",
            Busy::Diff => "Reading diff",
        };
        (label.to_owned(), p.accent)
    } else if let Link::Offline(reason) = &app.link {
        (format!("Stale. Retrying. {reason}"), p.warning)
    } else if let Screen::Review(review) = &app.screen
        && matches!(review.action, Action::ControlPlan { .. })
        && app.enabled('v', now)
    {
        (
            format!("Approval pending   {}s left", app.ttl(now).div_ceil(1000)),
            p.warning,
        )
    } else if !app.message.is_empty() {
        (app.message.clone(), p.warning)
    } else if app.enabled('v', now) && matches!(app.screen, Screen::Browse) {
        (
            format!("v review approval   {}s left", app.ttl(now).div_ceil(1000)),
            p.warning,
        )
    } else if app.current().is_some_and(|(_, d)| d.armed) {
        ("Listening for one approval".into(), p.accent)
    } else {
        (String::new(), Style::default())
    };
    row(frame, area, bottom - 2, message, style);
    row(frame, area, bottom - 1, controls, p.accent);
    row(frame, area, bottom, help, Style::default());
}

pub(super) fn draw(frame: &mut Frame<'_>, app: &mut App, p: Palette, now: Instant) {
    let area = frame.area();
    app.resize(area.width, area.height);
    if area.width < MIN_SIZE.0 || area.height < MIN_SIZE.1 {
        frame.render_widget(
            Paragraph::new("Resize to 36x10\nCtrl+C to leave\nPlain view: tui --once"),
            area,
        );
        return;
    }
    header(frame, app, area, p);
    title(frame, app, area, p, now);
    let selected = app
        .data
        .sessions
        .iter()
        .position(|s| Some(&s.id) == app.target.as_ref())
        .map_or(0, |i| i + 1);
    let mut panel = Rect::new(area.x + 1, area.y + 2, area.width - 2, area.height - 5);
    if matches!(app.screen, Screen::Browse) && area.width >= 92 {
        let width = (area.width / 3).min(42);
        sidebar(
            frame,
            app,
            Rect::new(panel.x, panel.y, width, panel.height),
            selected,
            p,
        );
        panel.x += width + 2;
        panel.width -= width + 2;
    }
    let body = Rect::new(panel.x, panel.y + 1, panel.width, panel.height - 1);
    let content = lines(app, body.width, p, now);
    let total = content.len();
    let height = usize::from(body.height);
    let draft = matches!(app.screen, Screen::Draft { .. });
    if draft {
        app.scroll.offset = total.saturating_sub(height);
    }
    app.scroll.displayed(height, total);
    let start = app.scroll.offset;
    let end = (start + height).min(total);
    let context = match &app.screen {
        Screen::Browse if app.tab != 3 => format!("Session {selected}/{}", app.data.sessions.len()),
        Screen::Browse => "Profiles".into(),
        Screen::Review(_) => "Review".into(),
        Screen::Help => "Help".into(),
        Screen::Diff(_) => "Read only".into(),
        Screen::Draft { .. } => "Draft".into(),
    };
    let first = (start + 1).min(total);
    row(
        frame,
        panel,
        0,
        format!("{context}   {first}-{end}/{total}"),
        p.accent,
    );
    for (row, line) in content.into_iter().skip(start).take(height).enumerate() {
        if draft && start + row + 1 == total {
            frame.set_cursor_position((
                body.x + line.width().saturating_sub(1) as u16,
                body.y + row as u16,
            ));
        }
        frame.render_widget(line, Rect::new(body.x, body.y + row as u16, body.width, 1));
    }
    footer(frame, app, area, p, now);
}
