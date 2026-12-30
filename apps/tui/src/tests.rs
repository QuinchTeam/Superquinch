use std::time::Duration;

use ratatui::{
    Terminal,
    backend::TestBackend,
    crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers},
    style::Color,
};
use superquinch_dashboard::{
    Action, Approval, Detail, Event as Change, Metric, Patch, PlanControl, Profile, Session,
    Snapshot, Workspace,
};
use tokio::time::Instant;

use crate::state::{App, Effect, Link, Screen};
use crate::view::{Palette, draw};

fn snapshot() -> Snapshot {
    Snapshot {
        brand: "Fixture".into(),
        pid: 123,
        cursor: 21,
        profiles: vec![Profile {
            name: "local".into(),
            provider: "fake".into(),
        }],
        sessions: vec![
            Session {
                id: "parent".into(),
                profile: "local".into(),
                provider: "fake".into(),
                state: "idle".into(),
                queued: 2,
                ..Session::default()
            },
            Session {
                id: "worker".into(),
                profile: "team".into(),
                parent: Some("parent".into()),
                depth: 1,
                state: "running".into(),
                running: true,
                ..Session::default()
            },
        ],
        selected: Some(Detail {
            id: "parent".into(),
            can_cancel: true,
            can_arm: true,
            metrics: vec![Metric {
                label: "Budget".into(),
                value: "Unknown".into(),
            }],
            activity: vec!["Observed worker".into()],
            assignments: vec!["task-one".into()],
            checks: vec!["compiler passed".into()],
            workspaces: vec![Workspace {
                repository: "project".into(),
                branch: "change".into(),
                task: "task-one".into(),
                state: "ready".into(),
                can_diff: true,
            }],
            ..Detail::default()
        }),
        events: vec![Change {
            cursor: 21,
            kind: "message".into(),
            title: "Delivered".into(),
            detail: "worker to parent".into(),
        }],
        earlier: true,
    }
}

fn live() -> Snapshot {
    let mut data = snapshot();
    let s = &mut data.sessions[0];
    s.task = Some("turn".into());
    s.running = true;
    s.state = "running".into();
    let d = data.selected.as_mut().unwrap();
    d.can_cancel = false;
    d.can_arm = false;
    d.can_steer = true;
    d.can_interrupt = true;
    data
}

fn approval() -> Snapshot {
    let mut data = live();
    data.sessions[0].pending = true;
    data.selected.as_mut().unwrap().approval = Some(Approval {
        id: "challenge-a".into(),
        task: "turn".into(),
        tool: "inspect".into(),
        workspace: "/demo".into(),
        arguments: format!("BEGIN {} END", "xyz".repeat(150)),
        remaining_ms: 4000,
    });
    data
}

fn planned() -> Snapshot {
    let mut data = approval();
    data.selected.as_mut().unwrap().plan = Some(PlanControl {
        id: "plan-a".into(),
        paused: false,
        revision: 5,
        can_change: true,
        affected: vec!["parent".into(), "worker".into()],
    });
    data
}

fn frame(app: &mut App, now: Instant, cols: u16, rows: u16) -> String {
    let mut term = Terminal::new(TestBackend::new(cols, rows)).unwrap();
    term.draw(|f| draw(f, app, Palette::new(false), now))
        .unwrap();
    let buffer = term.backend().buffer();
    let mut lines = Vec::new();
    for row in buffer
        .content
        .iter()
        .collect::<Vec<_>>()
        .chunks(cols.into())
    {
        let mut text = String::new();
        for cell in row {
            assert_eq!(cell.fg, Color::Reset);
            assert_eq!(cell.bg, Color::Reset);
            text.push_str(cell.symbol());
        }
        lines.push(text.trim_end().to_owned());
    }
    lines.join("\n")
}

fn setup(data: Snapshot, now: Instant) -> App {
    let mut app = App::default();
    app.snapshot(Ok(data), now, now);
    app.resize(96, 30);
    app
}

fn press(code: KeyCode) -> Event {
    Event::Key(KeyEvent::new(code, KeyModifiers::NONE))
}

fn key(ch: char) -> Event {
    press(KeyCode::Char(ch))
}

fn ctrl(ch: char) -> Event {
    Event::Key(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL))
}

#[test]
fn wide_compact_and_tiny_layouts_preserve_accessible_session_navigation() {
    let now = Instant::now();
    let mut app = setup(snapshot(), now);
    let wide = frame(&mut app, now, 120, 30);
    assert_eq!(
        wide.lines().next(),
        Some(" LIVE Fixture   2 sessions   1 running   0 pending   PID 123   event #21")
    );
    for part in [
        "> parent",
        "worker",
        "LIVE  running",
        "Budget",
        "Unknown",
        "Observed worker",
        "c Cancel",
    ] {
        assert!(wide.contains(part), "{part} missing\n{wide}");
    }
    assert!(!wide.contains("Interrupt"));
    let narrow = frame(&mut app, now, 42, 18);
    assert!(narrow.contains("Session 1/2") && narrow.contains("Session   parent"));
    assert!(frame(&mut app, now, 16, 4).contains("Resize"));
    assert!(matches!(app.input(key('c'), now), Effect::None));
    assert!(matches!(app.screen, Screen::Browse));
    assert!(matches!(app.input(ctrl('c'), now), Effect::Quit));
    frame(&mut app, now, 90, 22);
    app.input(press(KeyCode::Tab), now);
    assert!(frame(&mut app, now, 90, 22).contains("worker to parent"));
    app.input(key('3'), now);
    assert!(frame(&mut app, now, 90, 22).contains("compiler passed"));
    app.input(key('4'), now);
    assert!(frame(&mut app, now, 90, 22).contains("Registered profiles (1)"));
    app.input(key('?'), now);
    let help = frame(&mut app, now, 90, 25);
    assert!(help.contains("Arm listener"));
    assert!(!help.contains("Interrupt"));
    app.input(press(KeyCode::Esc), now);
    assert!(matches!(
        app.input(press(KeyCode::Down), now),
        Effect::Refresh
    ));
    assert_eq!(app.target.as_deref(), Some("worker"));
    assert!(app.current().is_none());
    assert!(!app.enabled('c', now));
}

#[test]
fn compact_plan_review_covers_every_owner_and_keeps_the_approval_available() {
    let now = Instant::now();
    let mut data = planned();
    let mut app = setup(data.clone(), now);
    let narrow = frame(&mut app, now, 36, 10);
    assert!(narrow.contains("v Review") && narrow.contains("p Pause plan"));
    assert!(!app.enabled('u', now));
    app.input(key('p'), now);
    let mut pages = frame(&mut app, now, 36, 10);
    assert!(pages.contains("Pause this plan?"));
    assert!(pages.contains("Approval pending   4s left"));
    assert!(matches!(app.input(ctrl('y'), now), Effect::None));
    for _ in 0..12 {
        if app.scroll.reviewed() {
            break;
        }
        app.input(press(KeyCode::PageDown), now);
        pages.push_str(&frame(&mut app, now, 36, 10));
    }
    for prompt in ["Plan plan-a", "Sessions in this plan (2)", "team  worker"] {
        assert!(pages.contains(prompt), "{pages}");
    }
    assert!(matches!(
        app.input(ctrl('y'), now),
        Effect::Submit(Action::ControlPlan { session, plan, cursor: 21, revision: 5, paused: true })
            if session == "parent" && plan == "plan-a"
    ));
    assert!(matches!(app.input(ctrl('y'), now), Effect::None));
    app.action_result(Ok("Scheduling paused".into()));
    data.cursor += 1;
    let plan = data.selected.as_mut().unwrap().plan.as_mut().unwrap();
    plan.paused = true;
    plan.revision += 1;
    app.snapshot(Ok(data), now, now);
    assert!(app.enabled('v', now) && app.enabled('u', now) && !app.enabled('p', now));
    app.input(key('u'), now);
    let review = frame(&mut app, now, 100, 22);
    assert!(review.contains("Resume this plan?") && review.contains("immediately"));
    assert!(review.contains("Approval pending   4s left"));
    assert!(matches!(
        app.input(ctrl('y'), now),
        Effect::Submit(Action::ControlPlan {
            cursor: 22,
            revision: 6,
            paused: false,
            ..
        })
    ));
}

#[test]
fn plan_review_expires_on_cursor_revision_membership_or_authority_changes() {
    let now = Instant::now();
    for change in 0..6 {
        let mut data = planned();
        let mut app = setup(data.clone(), now);
        app.input(key('p'), now);
        frame(&mut app, now, 100, 22);
        assert!(app.scroll.reviewed());
        let detail = data.selected.as_mut().unwrap();
        let plan = detail.plan.as_mut().unwrap();
        match change {
            0 => data.cursor += 1,
            1 => plan.revision += 1,
            2 => plan.affected.truncate(1),
            3 => plan.id = "another-plan".into(),
            4 => plan.can_change = false,
            _ => detail.plan = None,
        }
        app.snapshot(Ok(data), now, now);
        assert!(matches!(app.screen, Screen::Browse));
        assert!(matches!(app.input(ctrl('y'), now), Effect::None));
        if change >= 4 {
            assert!(!app.enabled('u', now) && !app.enabled('p', now));
        }
    }
}

#[test]
fn stale_cancellation_and_lost_receipt_never_resubmit_a_command() {
    let now = Instant::now();
    let mut data = snapshot();
    let mut app = setup(data.clone(), now);
    app.input(key('c'), now);
    let review = frame(&mut app, now, 80, 22);
    assert!(review.contains("descendant") && review.contains("worker"));
    data.cursor += 1;
    app.snapshot(Ok(data.clone()), now, now);
    assert!(matches!(app.input(ctrl('y'), now), Effect::None));
    app.input(key('c'), now);
    assert!(matches!(app.input(ctrl('y'), now), Effect::None));
    frame(&mut app, now, 80, 22);
    assert!(matches!(app.input(ctrl('y'),now),
        Effect::Submit(Action::Cancel{session,cursor:22}) if session=="parent"));
    assert!(matches!(app.input(ctrl('y'), now), Effect::None));
    app.action_result(Err("Lost response".into()));
    assert!(!app.enabled('c', now));
    app.snapshot(Err("Socket unavailable".into()), now, now);
    let offline = frame(&mut app, now, 80, 22);
    assert!(offline.contains("OFFLINE") && offline.contains("Retrying"));
    assert!(!offline.contains("c Cancel"));
    app.snapshot(Ok(data), now, now);
    assert!(matches!(app.input(ctrl('y'), now), Effect::None));
    assert!(frame(&mut app, now, 80, 22).contains("No retry"));
    app.input(key('a'), now);
    frame(&mut app, now, 80, 22);
    assert!(
        matches!(app.input(ctrl('y'),now),Effect::Submit(Action::Arm{session}) if session=="parent")
    );
}

#[test]
fn approval_pages_cannot_be_skipped_by_end_resize_or_a_pasted_shortcut() {
    let now = Instant::now();
    let mut app = setup(approval(), now);
    let pasted = Event::Paste("v\u{19}".into());
    app.input(pasted.clone(), now);
    assert!(matches!(app.screen, Screen::Browse));
    app.input(key('v'), now);
    assert!(matches!(app.input(ctrl('n'), now), Effect::None));
    assert!(frame(&mut app, now, 42, 12).contains("challenge-a"));
    app.input(press(KeyCode::End), now);
    frame(&mut app, now, 42, 12);
    assert!(matches!(app.input(ctrl('y'), now), Effect::None));
    let mut visible = String::new();
    for _ in 0..12 {
        app.input(press(KeyCode::PageDown), now);
        visible.push_str(&frame(&mut app, now, 42, 12));
        if app.scroll.reviewed() {
            break;
        }
    }
    assert!(app.scroll.reviewed() && visible.contains("END"));
    app.input(Event::Resize(46, 12), now);
    assert!(matches!(app.input(ctrl('y'), now), Effect::None));
    assert!(frame(&mut app, now, 46, 12).contains("challenge-a"));
    frame(&mut app, now, 92, 36);
    assert!(matches!(app.input(pasted, now), Effect::None));
    assert!(
        matches!(app.input(ctrl('y'),now),Effect::Submit(Action::Decide{session,task,id,allow:true})
        if session=="parent" && task=="turn" && id=="challenge-a")
    );
}

#[test]
fn approval_shows_pretty_json_and_keeps_position_as_the_deadline_ticks() {
    let now = Instant::now();
    let mut data = approval();
    let review = data.selected.as_mut().unwrap().approval.as_mut().unwrap();
    review.arguments = "{\n  \"path\": \"src/main.rs\",\n  \"command\": \"check\"\n}".into();
    let mut app = setup(data.clone(), now);
    app.input(key('v'), now);
    let body = frame(&mut app, now, 80, 30);
    assert!(body.contains("  \"path\": \"src/main.rs\","));
    assert!(!body.contains("\\n"));
    frame(&mut app, now, 40, 12);
    app.input(press(KeyCode::PageDown), now);
    frame(&mut app, now, 40, 12);
    let first = app.scroll.offset;
    assert!(first > 0);
    let later = now + Duration::from_secs(1);
    data.selected
        .as_mut()
        .unwrap()
        .approval
        .as_mut()
        .unwrap()
        .remaining_ms = 3000;
    app.snapshot(Ok(data), later, later);
    assert!(frame(&mut app, later, 40, 12).contains("3s left"));
    assert_eq!(app.scroll.offset, first);
}

#[test]
fn no_live_process_claims_before_a_snapshot_or_after_disconnect() {
    let now = Instant::now();
    let mut app = App::default();
    let initial = frame(&mut app, now, 98, 22);
    assert!(initial.contains("CONNECTING") && !initial.contains("No sessions"));
    app.snapshot(Ok(live()), now, now);
    app.snapshot(Err("Connection lost".into()), now, now);
    let stale = frame(&mut app, now, 98, 22);
    assert!(stale.contains("Last snapshot") && !stale.contains("LIVE"));
    assert!(!stale.contains("i Interrupt"));
}

#[test]
fn challenge_confirmation_is_revoked_on_expiry_disconnect_or_content_change() {
    let now = Instant::now();
    for case in 0..5 {
        let mut data = approval();
        let mut app = setup(data.clone(), now);
        app.input(key('v'), now);
        frame(&mut app, now, 96, 36);
        let mut later = now;
        let approval = data.selected.as_mut().unwrap().approval.as_mut().unwrap();
        match case {
            0 => approval.id = "challenge-b".into(),
            1 => approval.arguments = "replaced".into(),
            2 => approval.workspace = "/other".into(),
            3 => later += Duration::from_secs(4),
            _ => app.snapshot(Err("Disconnected".into()), now, now),
        }
        if case < 3 {
            app.snapshot(Ok(data), now, now);
        }
        assert!(matches!(app.input(ctrl('y'), later), Effect::None));
        assert!(matches!(app.screen, Screen::Browse));
    }
    let mut app = setup(approval(), now);
    app.input(key('v'), now);
    frame(&mut app, now, 40, 12);
    assert!(matches!(
        app.input(ctrl('n'), now),
        Effect::Submit(Action::Decide { allow: false, .. })
    ));
}

#[test]
fn running_controls_use_exact_task_ignore_key_releases_and_bound_drafts() {
    let now = Instant::now();
    let mut app = setup(live(), now);
    for kind in [KeyEventKind::Repeat, KeyEventKind::Release] {
        app.input(
            Event::Key(KeyEvent::new_with_kind(
                KeyCode::Char('i'),
                KeyModifiers::NONE,
                kind,
            )),
            now,
        );
    }
    assert!(matches!(app.screen, Screen::Browse));
    app.input(key('i'), now);
    frame(&mut app, now, 80, 22);
    let mut other = live();
    other.sessions[0].task = Some("new-task".into());
    app.snapshot(Ok(other), now, now);
    assert!(matches!(app.input(ctrl('y'), now), Effect::None));
    app.input(key('s'), now);
    app.input(Event::Paste("first\nsecond".into()), now);
    app.input(Event::Paste("é".repeat(2049)), now);
    app.input(Event::Paste("move ".into()), now);
    app.input(key('q'), now);
    app.input(press(KeyCode::Enter), now);
    assert!(frame(&mut app, now, 80, 22).contains("move q"));
    assert!(
        matches!(app.input(ctrl('y'),now),Effect::Submit(Action::Steer{task,text,..})
        if task=="new-task" && text=="move q")
    );
    let mut app = setup(live(), now);
    app.input(key('i'), now);
    frame(&mut app, now, 80, 22);
    let stale = now + Duration::from_secs(5);
    assert!(matches!(app.input(ctrl('y'), stale), Effect::None));
    assert!(matches!(app.link, Link::Offline(_)));
}

#[test]
fn diff_is_scoped_read_only_and_display_text_cannot_control_the_terminal() {
    let now = Instant::now();
    let mut data = snapshot();
    data.brand = "Unsafe\x1b[2J\u{202e}".into();
    let mut app = setup(data, now);
    app.input(key('3'), now);
    let patch = Patch {
        session: "parent".into(),
        task: "task-one".into(),
        truncated: true,
        staged: "+draft\n+second line\u{9b}hide\u{2066}".into(),
        ..Patch::default()
    };
    assert!(matches!(app.input(key('d'),now),Effect::Diff{session,task}
        if session=="parent" && task=="task-one"));
    app.diff_result("stale-task", Ok(patch.clone()));
    assert!(matches!(app.screen, Screen::Browse));
    app.input(key('d'), now);
    app.diff_result("task-one", Ok(patch));
    let view = frame(&mut app, now, 80, 22);
    assert!(view.contains("TRUNCATED") && view.contains("+second line"));
    assert!(!view.contains(['\x1b', '\u{202e}', '\u{9b}', '\u{2066}']));
    app.input(key('c'), now);
    assert!(matches!(app.screen, Screen::Diff(_)));
}
