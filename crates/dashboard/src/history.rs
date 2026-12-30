//! Incremental metadata-only timeline. Network and render cost are bounded
//! even after a long absence. The daemon retains the complete cursor history.
use super::*;
use std::collections::VecDeque;
use superquinch_protocol::{Change, PAGE_LIMIT, TaskOutcome};

const SCAN: u64 = 1024;
const KEEP: usize = 128;

#[derive(Default)]
pub(super) struct Window {
    cursor: u64,
    rows: VecDeque<Event>,
    earlier: bool,
}

impl Window {
    pub(super) fn cursor(&self) -> u64 {
        self.cursor
    }
    pub(super) fn events(&self) -> Vec<Event> {
        self.rows.iter().cloned().collect()
    }
    pub(super) fn earlier(&self) -> bool {
        self.earlier
    }

    pub(super) async fn update(
        &mut self,
        data: &DataDir,
        session: Option<SessionRef>,
        head: u64,
    ) -> Result<(), String> {
        if head.saturating_sub(self.cursor) > SCAN {
            self.rows.clear();
            self.earlier = true;
            self.cursor = head - SCAN;
        }
        let mut pages = 0;
        while self.cursor < head {
            pages += 1;
            if pages > SCAN / u64::from(PAGE_LIMIT) + 1 {
                return Err(INVALID.into());
            }
            let Reply::History {
                events,
                next,
                head: seen,
            } = call(
                data,
                Call::History {
                    session,
                    after: self.cursor,
                    limit: PAGE_LIMIT,
                },
            )
            .await?
            else {
                return Err(INVALID.into());
            };
            if seen < head || next > seen {
                return Err(STALE.into());
            }
            self.advance(events, session, next, head)?;
        }
        Ok(())
    }

    fn advance(
        &mut self,
        events: Vec<superquinch_protocol::Event>,
        session: Option<SessionRef>,
        next: u64,
        head: u64,
    ) -> Result<(), String> {
        if next <= self.cursor || events.len() > PAGE_LIMIT as usize {
            return Err(INVALID.into());
        }
        let mut prior = self.cursor;
        for event in &events {
            if event.cursor <= prior
                || event.cursor > next
                || session.is_some_and(|id| !event.involves(id))
            {
                return Err(INVALID.into());
            }
            prior = event.cursor;
        }
        // The snapshot fixes a high-water mark. Concurrent commits will be
        // fetched from that cursor on the next successful refresh.
        for event in events.into_iter().take_while(|e| e.cursor <= head) {
            if self.rows.len() == KEEP {
                self.rows.pop_front();
                self.earlier = true;
            }
            self.rows.push_back(describe(event));
        }
        self.cursor = next.min(head);
        Ok(())
    }
}

fn describe(row: superquinch_protocol::Event) -> Event {
    use Change::*;
    use project::{safe, short};
    let (kind, title, detail) = match row.change {
        ChatPosted { lead, offset } => (
            "message",
            "Chat updated",
            format!("{} · post {}", short(lead), offset + 1),
        ),
        ChatDispatched {
            session, offset, ..
        } => (
            "message",
            "Chat turn dispatched",
            format!("{} · post {}", short(session), offset + 1),
        ),
        ChatWithdrawn {
            session, offset, ..
        } => (
            "message",
            "Queued turn removed",
            format!("{} · post {}", short(session), offset + 1),
        ),
        ProfileRegistered { profile } => ("profile", "Profile registered", profile.to_string()),
        SessionCreated {
            session,
            profile,
            parent,
        } => (
            "session",
            "Session created",
            format!(
                "{} · {}{}",
                profile,
                short(session),
                parent
                    .map(|p| format!(" · child of {}", short(p)))
                    .unwrap_or_default()
            ),
        ),
        Transition { from, to, .. } => ("session", "Session state", format!("{from:?} to {to:?}")),
        TaskAssigned { task, .. } => ("task", "Task assigned", short(task)),
        TaskFinished {
            task,
            outcome: TaskOutcome::Failed,
            ..
        } => (
            "error",
            "Task finished",
            format!("Failed · superquinch task result {task}"),
        ),
        TaskFinished { task, outcome, .. } => (
            match outcome {
                TaskOutcome::Disconnected => "error",
                _ => "task",
            },
            "Task finished",
            format!("{} · {outcome:?}", short(task)),
        ),
        // Older and current stores group policy refusals and launch failures
        // together. The task receipt carries the more specific error.
        ProviderFailed {
            error: superquinch_core::ProviderError::Unavailable,
            ..
        } => (
            "error",
            "Provider failed",
            "Check the task result for details".into(),
        ),
        ProviderFailed { error, .. } => ("error", "Provider failed", error.to_string()),
        MessageQueued { from, to, message } => {
            ("message", "Message queued", route(from, to, message))
        }
        MessageUnconfirmed { from, to, message } => {
            ("message", "Delivery unconfirmed", route(from, to, message))
        }
        MessageEvicted {
            from,
            to,
            message,
            reason,
        } => (
            "message",
            "Message removed",
            format!("{} · {reason:?}", route(from, to, message)),
        ),
        MessageAcknowledged {
            from,
            to,
            message,
            task,
        } => (
            "message",
            "Message acknowledged",
            format!("{} · task {}", route(from, to, message), short(task)),
        ),
        RouteChanged {
            from,
            to,
            expires_at,
        } => (
            "message",
            if expires_at.is_some() {
                "Route granted"
            } else {
                "Route revoked"
            },
            format!("{} to {}", short(from), short(to)),
        ),
        PlanSubmitted { plan, tasks } => (
            "plan",
            "Plan submitted",
            format!("{} · {tasks} tasks", short(plan)),
        ),
        PlanPrepared { plan, tasks } => (
            "plan",
            "Plan created paused",
            format!("{} · {tasks} tasks", short(plan)),
        ),
        PlanControlled {
            plan,
            paused,
            revision,
            ..
        } => (
            "plan",
            if paused {
                "Scheduling paused"
            } else {
                "Scheduling resumed"
            },
            format!("{} · revision {revision}", short(plan)),
        ),
        PlanUpdated { plan, done } => (
            "plan",
            if done { "Plan ended" } else { "Plan updated" },
            short(plan),
        ),
        PlanAttempt {
            label,
            task,
            attempt,
            ..
        } => (
            "plan",
            "Plan attempt",
            format!("{label} · attempt {attempt} · {}", short(task)),
        ),
        PlanRejectedStep { label, code, .. } => {
            ("error", "Step rejected", format!("{label} · RPC {code}"))
        }
        Memory { action, .. } => ("memory", "Memory activity", format!("{action:?}")),
        MemoryIndexRebuilt { facts } => ("memory", "Index rebuilt", format!("{facts} facts")),
        NativeBound { task, .. } => ("session", "Provider session bound", short(task)),
        NativeObserved { task, .. } => ("task", "Provider observation", short(task)),
        NativeChild { id, status, .. } => ("task", "Native child", format!("{id} · {status}")),
        ToolFinished {
            task, name, failed, ..
        } => (
            if failed { "error" } else { "tool" },
            if failed {
                "Tool failed"
            } else {
                "Tool completed"
            },
            format!("{name} · {}", short(task)),
        ),
        PermissionResolved { allowed, task, .. } => (
            "approval",
            if allowed {
                "Permission granted"
            } else {
                "Permission denied"
            },
            short(task),
        ),
        WorkspaceChanged { state, task, .. } => (
            "workspace",
            "Workspace changed",
            format!("{} · {state:?}", short(task)),
        ),
        WorkspaceInterrupted { code, task, .. } => (
            "error",
            "Workspace operation interrupted",
            format!("{} · RPC {code}", short(task)),
        ),
        CheckFinished {
            task,
            check,
            passed,
            ..
        } => (
            if passed { "check" } else { "error" },
            if passed {
                "Check passed"
            } else {
                "Check failed"
            },
            format!("{check} · {}", short(task)),
        ),
    };
    Event {
        cursor: row.cursor,
        kind: kind.into(),
        title: title.into(),
        detail: safe(&detail),
    }
}

fn route(from: SessionRef, to: SessionRef, message: superquinch_protocol::MessageRef) -> String {
    format!(
        "{} to {} · {}",
        project::short(from),
        project::short(to),
        project::short(message)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row(id: SessionRef, cursor: u64) -> superquinch_protocol::Event {
        superquinch_protocol::Event {
            cursor,
            plan_member: None,
            change: Change::NativeBound {
                session: id,
                task: superquinch_protocol::TaskRef::generate(),
                native_id: "hidden-id".into(),
            },
        }
    }

    #[test]
    fn generic_provider_failure_points_to_the_recorded_error_without_diagnosing_an_outage() {
        let session = SessionRef::generate();
        let task = superquinch_protocol::TaskRef::generate();
        let mut finished = row(session, 1);
        finished.change = Change::TaskFinished {
            session,
            task,
            outcome: TaskOutcome::Failed,
        };
        let event = describe(finished);
        assert_eq!(event.kind, "error");
        assert!(event.detail.contains(&format!("task result {task}")));
        let mut failed = row(session, 2);
        failed.change = Change::ProviderFailed {
            session,
            error: superquinch_core::ProviderError::Unavailable,
        };
        let detail = describe(failed).detail;
        assert!(detail.contains("task result"));
        assert!(!detail.contains("unavailable"));
    }

    #[test]
    fn a_member_annotation_cannot_move_a_private_event_into_another_timeline() {
        let id = SessionRef::generate();
        let mut event = row(SessionRef::generate(), 1);
        event.plan_member = Some(id);
        assert!(
            Window::default()
                .advance(vec![event], Some(id), 1, 1)
                .is_err()
        );
    }

    #[test]
    fn sparse_pages_advance_without_losing_concurrent_commits() {
        let id = SessionRef::generate();
        let mut window = Window::default();
        window.advance(vec![], Some(id), 10, 12).unwrap();
        window
            .advance(vec![row(id, 12), row(id, 14)], Some(id), 17, 12)
            .unwrap();
        assert_eq!(window.cursor, 12);
        window.advance(vec![row(id, 14)], Some(id), 17, 17).unwrap();
        assert_eq!(
            window.rows.iter().map(|e| e.cursor).collect::<Vec<_>>(),
            [12, 14]
        );
        assert!(!format!("{:?}", window.rows).contains("hidden-id"));
    }

    #[test]
    fn reject_foreign_out_of_order_or_nonadvancing_pages_atomically() {
        let id = SessionRef::generate();
        let mut window = Window::default();
        assert!(
            window
                .advance(
                    vec![row(id, 1), row(SessionRef::generate(), 2)],
                    Some(id),
                    2,
                    2
                )
                .is_err()
        );
        assert!(
            window
                .advance(vec![row(id, 2), row(id, 2)], Some(id), 2, 2)
                .is_err()
        );
        assert!(window.advance(vec![], None, 0, 1).is_err());
        assert_eq!(window.cursor, 0);
        assert!(window.rows.is_empty());
        for cursor in 1..=240 {
            window
                .advance(vec![row(id, cursor)], Some(id), cursor, cursor)
                .unwrap();
        }
        assert_eq!(window.rows.len(), KEEP);
        assert!(window.earlier());
    }
}
