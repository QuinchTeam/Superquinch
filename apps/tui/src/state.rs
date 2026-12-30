//! UI transitions only. Permission flags come from the shared dashboard and
//! every emitted action is checked again by the dashboard and the daemon.
use std::time::Duration;

use ratatui::crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};
use superquinch_dashboard::{Action, Approval, Detail, Patch, Session, Snapshot, Workspace};
use tokio::time::Instant;

pub(super) const MIN_SIZE: (u16, u16) = (36, 10);
const STALE: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(super) enum Link {
    #[default]
    Connecting,
    Loading,
    Live(Instant),
    Offline(String),
}

#[derive(Default)]
pub(super) enum Screen {
    #[default]
    Browse,
    Help,
    Draft {
        task: String,
        text: String,
    },
    Review(Box<Review>),
    Diff(Box<Patch>),
}

/// The reviewed values are immutable. A new challenge with the same tool
/// but a different identity, workspace or argument invalidates the review.
#[derive(PartialEq, Eq)]
pub(super) struct Review {
    key: char,
    pub action: Action,
    pub approval: Option<Approval>,
    pub affected: Vec<String>,
}

#[derive(Clone, Copy)]
pub(super) enum Busy {
    Submit,
    Diff,
}

pub(super) enum Effect {
    None,
    Quit,
    Refresh,
    Submit(Action),
    Diff { session: String, task: String },
}

#[derive(Default)]
pub(super) struct Scroll {
    pub offset: usize,
    height: usize,
    total: usize,
    through: usize,
}

impl Scroll {
    /// Only count contiguous rows actually presented on a completed page.
    pub(super) fn displayed(&mut self, height: usize, total: usize) {
        self.height = height;
        self.total = total;
        self.offset = self.offset.min(self.end());
        if self.offset <= self.through {
            self.through = self.through.max(self.offset + height);
        }
    }

    pub(super) fn reviewed(&self) -> bool {
        self.total != 0 && self.through >= self.total
    }

    fn end(&self) -> usize {
        self.total.saturating_sub(self.height)
    }

    fn navigate(&mut self, code: KeyCode, review: bool) -> bool {
        let page = self.height.saturating_sub(1).max(1);
        self.offset = match code {
            KeyCode::PageDown => self.offset.saturating_add(page),
            KeyCode::PageUp => self.offset.saturating_sub(page),
            KeyCode::Home => 0,
            KeyCode::End => self.end(),
            _ => return false,
        }
        .min(self.end());
        if review {
            self.offset = self.offset.min(self.through);
        }
        true
    }
}

#[derive(Default)]
pub(super) struct App {
    pub data: Snapshot,
    pub link: Link,
    pub target: Option<String>,
    pub tab: usize,
    pub workspace: usize,
    pub screen: Screen,
    pub scroll: Scroll,
    pub busy: Option<Busy>,
    pub message: String,
    pub size: (u16, u16),
}

impl App {
    pub(super) fn active(&self) -> bool {
        matches!(self.link, Link::Live(_)) && self.busy.is_none()
    }

    pub(super) fn current(&self) -> Option<(&Session, &Detail)> {
        let detail = self.data.selected.as_ref()?;
        if self.target.as_deref()? != detail.id {
            return None;
        }
        Some((
            self.data.sessions.iter().find(|s| s.id == detail.id)?,
            detail,
        ))
    }

    pub(super) fn tree(&self) -> Option<&Workspace> {
        self.current()?.1.workspaces.get(self.workspace)
    }

    pub(super) fn ttl(&self, now: Instant) -> u32 {
        let Link::Live(start) = self.link else {
            return 0;
        };
        let remaining = self
            .current()
            .and_then(|(_, d)| d.approval.as_ref())
            .map_or(0, |a| a.remaining_ms);
        let elapsed =
            u32::try_from(now.saturating_duration_since(start).as_millis()).unwrap_or(u32::MAX);
        remaining.saturating_sub(elapsed)
    }

    pub(super) fn snapshot(
        &mut self,
        result: Result<Snapshot, String>,
        start: Instant,
        now: Instant,
    ) {
        match result {
            Ok(data) => {
                let target = data.selected.as_ref().map(|d| d.id.clone());
                if self.target != target
                    || self.data.pid != data.pid
                    || data.cursor < self.data.cursor
                {
                    self.change_screen(Screen::Browse);
                    self.workspace = 0;
                }
                let prior_tree = self.tree().map(|w| w.task.clone());
                self.target = target;
                self.data = data;
                self.link = Link::Live(start);
                self.workspace = self
                    .current()
                    .and_then(|(_, d)| {
                        d.workspaces
                            .iter()
                            .position(|w| Some(&w.task) == prior_tree.as_ref())
                    })
                    .unwrap_or(0);
                self.tick(now);
            }
            Err(reason) => self.disconnect(reason),
        }
    }

    fn disconnect(&mut self, reason: String) {
        self.link = Link::Offline(reason);
        if let Some(detail) = &mut self.data.selected {
            detail.approval = None;
            detail.armed = false;
        }
        self.change_screen(Screen::Browse);
    }

    /// A refresh can invalidate a draft or action without any keyboard event.
    pub(super) fn tick(&mut self, now: Instant) -> bool {
        if let Link::Live(start) = self.link
            && now.saturating_duration_since(start) >= STALE
        {
            self.disconnect("Stale snapshot. Waiting for daemon".into());
            return true;
        }
        let valid = match &self.screen {
            Screen::Review(review) => {
                let text = match &review.action {
                    Action::Steer { text, .. } => text.as_str(),
                    _ => "",
                };
                self.proposal(review.key, text, now).as_ref() == Some(review)
            }
            Screen::Draft { task, .. } => self
                .current()
                .is_some_and(|(s, d)| d.can_steer && s.running && s.task.as_ref() == Some(task)),
            Screen::Diff(patch) => self.tree().is_some_and(|tree| {
                tree.can_diff
                    && tree.task == patch.task
                    && self.target.as_ref() == Some(&patch.session)
            }),
            _ => true,
        };
        if !valid {
            self.change_screen(Screen::Browse);
            self.message = "Target changed or expired. Nothing sent.".into();
        }
        !valid
    }

    pub(super) fn action_result(&mut self, result: Result<String, String>) {
        self.busy = None;
        self.link = Link::Loading;
        self.message = match result {
            Ok(summary) => format!("Last result: {summary}"),
            Err(reason) => format!("No retry. Check status. {reason}"),
        };
    }

    pub(super) fn diff_result(&mut self, task: &str, result: Result<Patch, String>) {
        self.busy = None;
        match result {
            Ok(patch)
                if self.active()
                    && self.target.as_ref() == Some(&patch.session)
                    && patch.task == task
                    && self
                        .tree()
                        .is_some_and(|tree| tree.can_diff && tree.task == task) =>
            {
                self.change_screen(Screen::Diff(Box::new(patch)));
            }
            Ok(_) => self.message = "Diff target changed. Refresh and inspect again.".into(),
            Err(reason) => self.message = reason,
        }
    }

    pub(super) fn resize(&mut self, width: u16, height: u16) {
        if (width, height) != self.size {
            self.size = (width, height);
            self.scroll = Scroll::default();
        }
    }

    fn change_screen(&mut self, screen: Screen) {
        self.screen = screen;
        self.scroll = Scroll::default();
    }

    fn select(&mut self, forward: bool) -> Effect {
        let Some(i) = self
            .data
            .sessions
            .iter()
            .position(|s| Some(&s.id) == self.target.as_ref())
        else {
            return Effect::None;
        };
        let index = if forward { i + 1 } else { i.saturating_sub(1) };
        if index != i
            && let Some(s) = self.data.sessions.get(index)
        {
            self.target = Some(s.id.clone());
            self.link = Link::Loading;
            self.workspace = 0;
            self.data.selected = None;
            self.data.events.clear();
            self.change_screen(Screen::Browse);
            return Effect::Refresh;
        }
        Effect::None
    }

    // Both key handling and the help strip use this one capability check.
    pub(super) fn enabled(&self, key: char, now: Instant) -> bool {
        if !self.active() {
            return false;
        }
        let Some((s, d)) = self.current() else {
            return false;
        };
        match key {
            'p' | 'u' => d.plan.as_ref().is_some_and(|plan| {
                plan.can_change && plan.paused == (key == 'u') && plan.affected.contains(&s.id)
            }),
            'i' => d.can_interrupt && s.running && s.task.is_some(),
            's' => d.can_steer && s.running && s.task.is_some(),
            'c' => d.can_cancel && !s.running,
            'a' => d.can_arm && !d.armed && d.approval.is_none(),
            'v' => {
                s.running
                    && s.pending
                    && self.ttl(now) > 0
                    && d.approval
                        .as_ref()
                        .is_some_and(|approval| Some(&approval.task) == s.task.as_ref())
            }
            'd' => self.tree().is_some_and(|tree| tree.can_diff),
            _ => false,
        }
    }

    fn proposal(&self, key: char, text: &str, now: Instant) -> Option<Review> {
        if !self.enabled(key, now) {
            return None;
        }
        let (s, d) = self.current()?;
        let session = s.id.clone();
        let mut approval = None;
        let mut affected = Vec::new();
        let action = match key {
            'p' | 'u' => {
                let plan = d.plan.as_ref()?;
                affected.clone_from(&plan.affected);
                Action::ControlPlan {
                    session,
                    plan: plan.id.clone(),
                    cursor: self.data.cursor,
                    revision: plan.revision,
                    paused: key == 'p',
                }
            }
            'i' => Action::Interrupt {
                session,
                task: s.task.clone()?,
            },
            's' if !text.trim().is_empty() => Action::Steer {
                session,
                task: s.task.clone()?,
                text: text.to_owned(),
            },
            'c' => Action::Cancel {
                session,
                cursor: self.data.cursor,
            },
            'a' => Action::Arm { session },
            'v' => {
                let mut challenge = d.approval.clone()?;
                // Time remaining is checked independently on every tick.
                challenge.remaining_ms = 0;
                let action = Action::Decide {
                    session,
                    task: challenge.task.clone(),
                    id: challenge.id.clone(),
                    allow: true,
                };
                approval = Some(challenge);
                action
            }
            _ => return None,
        };
        Some(Review {
            key,
            action,
            approval,
            affected,
        })
    }

    fn review(&mut self, key: char, text: &str, now: Instant) {
        if let Some(proposal) = self.proposal(key, text, now) {
            self.message.clear();
            self.change_screen(Screen::Review(Box::new(proposal)));
        }
    }

    fn submit(&mut self, yes: bool) -> Effect {
        let Screen::Review(review) = &self.screen else {
            return Effect::None;
        };
        if self.scroll.total == 0 {
            return Effect::None;
        }
        if yes && !self.scroll.reviewed() {
            self.message = "Read all pages before confirming.".into();
            return Effect::None;
        }
        let mut action = review.action.clone();
        if !yes {
            let Action::Decide { allow, .. } = &mut action else {
                return Effect::None;
            };
            *allow = false;
        }
        self.change_screen(Screen::Browse);
        self.busy = Some(Busy::Submit);
        self.message.clear();
        Effect::Submit(action)
    }

    fn insert(&mut self, value: &str) {
        let Screen::Draft { text, .. } = &mut self.screen else {
            return;
        };
        if value.len() + text.len() > 4096 || value.chars().any(unsafe_char) {
            self.message = "Use one line, up to 4096 bytes, without controls.".into();
            return;
        }
        text.push_str(value);
        self.message.clear();
    }

    pub(super) fn input(&mut self, event: Event, now: Instant) -> Effect {
        self.tick(now);
        let key = match event {
            Event::Resize(width, height) => {
                self.resize(width, height);
                return Effect::None;
            }
            Event::Key(key) if key.kind == KeyEventKind::Press => key,
            Event::Paste(text) if self.busy.is_none() => {
                self.insert(&text);
                return Effect::None;
            }
            _ => return Effect::None,
        };
        let ctrl = key.modifiers == KeyModifiers::CONTROL;
        if (ctrl && key.code == KeyCode::Char('c'))
            || (key.code == KeyCode::Char('q')
                && key.modifiers.is_empty()
                && !matches!(self.screen, Screen::Draft { .. }))
        {
            return Effect::Quit;
        }
        if self.busy.is_some() || self.size.0 < MIN_SIZE.0 || self.size.1 < MIN_SIZE.1 {
            return Effect::None;
        }
        if ctrl && matches!(self.screen, Screen::Review(_)) {
            return match key.code {
                KeyCode::Char('y') => self.submit(true),
                KeyCode::Char('n') => self.submit(false),
                _ => Effect::None,
            };
        }
        if !key.modifiers.difference(KeyModifiers::SHIFT).is_empty() {
            return Effect::None;
        }
        if key.code == KeyCode::Esc {
            self.change_screen(Screen::Browse);
            self.message.clear();
            return Effect::None;
        }
        if let Screen::Draft { text, .. } = &mut self.screen {
            match key.code {
                KeyCode::Backspace => {
                    text.pop();
                }
                KeyCode::Enter => {
                    let copy = text.clone();
                    self.review('s', &copy, now);
                }
                KeyCode::Char(c) => self.insert(&c.to_string()),
                _ => (),
            }
            return Effect::None;
        }
        if self
            .scroll
            .navigate(key.code, matches!(self.screen, Screen::Review(_)))
            || !matches!(self.screen, Screen::Browse)
        {
            return Effect::None;
        }
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => return self.select(false),
            KeyCode::Down | KeyCode::Char('j') => return self.select(true),
            KeyCode::Left | KeyCode::BackTab => self.tab = (self.tab + 3) % 4,
            KeyCode::Right | KeyCode::Tab => self.tab = (self.tab + 1) % 4,
            KeyCode::Char(n @ '1'..='4') => self.tab = (n as u8 - b'1') as usize,
            KeyCode::Char('?') => self.change_screen(Screen::Help),
            KeyCode::Char('r') => return Effect::Refresh,
            KeyCode::Char(ch @ ('[' | ']')) if self.tab == 2 => {
                let count = self.current().map_or(0, |(_, d)| d.workspaces.len());
                if count != 0 {
                    self.workspace = if ch == ']' {
                        (self.workspace + 1) % count
                    } else {
                        (self.workspace + count - 1) % count
                    };
                }
            }
            KeyCode::Char(ch) if self.enabled(ch, now) => {
                if ch == 's' {
                    if let Some(task) = self.current().and_then(|(s, _)| s.task.clone()) {
                        self.change_screen(Screen::Draft {
                            task,
                            text: String::new(),
                        });
                        self.message.clear();
                    }
                } else if ch == 'd' && self.tab == 2 {
                    if let (Some(session), Some(task)) =
                        (self.target.clone(), self.tree().map(|w| w.task.clone()))
                    {
                        self.busy = Some(Busy::Diff);
                        self.message.clear();
                        return Effect::Diff { session, task };
                    }
                } else {
                    self.review(ch, "", now);
                }
            }
            _ => return Effect::None,
        }
        self.scroll = Scroll::default();
        Effect::None
    }
}

pub(super) fn unsafe_char(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
}
