//! Convert observations to bounded, operator-readable labels. No transcript,
//! assignment instructions, provider preview, approval digest or process handle.
use super::*;
use std::{collections::BTreeSet, fmt::Display};
use superquinch_core::sensitive;
use superquinch_protocol::{Activity, PlanRef, PlanView};

pub(super) fn safe(value: &str) -> String {
    clean(value, false)
}
pub(super) fn patch(value: &str) -> String {
    clean(value, true)
}

fn clean(value: &str, multiline: bool) -> String {
    if sensitive(value) {
        return "[content withheld]".into();
    }
    let mut out = String::new();
    for c in value.chars() {
        if (c.is_control() && !(multiline && c == '\n'))
            || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
        {
            out.extend(c.escape_unicode());
        } else {
            out.push(c);
        }
    }
    out
}

pub(super) fn short(id: impl Display) -> String {
    id.to_string().chars().take(8).collect()
}

fn number(value: Option<u64>) -> String {
    value.map_or_else(|| "Unknown".to_owned(), |n| n.to_string())
}

fn metric(label: &str, value: impl Display) -> Metric {
    Metric {
        label: label.to_owned(),
        value: safe(&value.to_string()),
    }
}

pub(super) fn tree(raw: &Frame) -> Result<Vec<Session>, String> {
    let mut result = Vec::new();
    let mut visited = BTreeSet::new();
    let mut stack: Vec<_> = raw
        .sessions
        .iter()
        .rev()
        .filter(|row| row.session.parent.is_none())
        .map(|row| (row, 0u8))
        .collect();
    while let Some((status, depth)) = stack.pop() {
        let row = &status.session;
        let id = row.id;
        if !visited.insert(id) || usize::from(depth) > raw.sessions.len() {
            return Err(INVALID.into());
        }
        stack.extend(
            raw.sessions
                .iter()
                .rev()
                .filter(|s| s.session.parent == Some(id))
                .map(|s| (s, depth.saturating_add(1))),
        );
        let state = serde_json::to_value(row.state).map_err(|_| INVALID)?;
        result.push(Session {
            id: id.to_string(),
            parent: row.parent.map(|p| p.to_string()),
            profile: safe(&row.profile.to_string()),
            provider: safe(raw.profiles.get(&row.profile).ok_or(INVALID)?),
            depth,
            state: state.as_str().ok_or(INVALID)?.to_owned(),
            task: row.task.map(|t| t.to_string()),
            queued: u32::try_from(row.queued).map_err(|_| INVALID)?,
            pending: status.remaining_ms.is_some(),
            running: status.running,
            editor: status.editor,
        });
    }
    if result.len() != raw.sessions.len() {
        return Err(INVALID.into());
    }
    Ok(result)
}

#[derive(Default)]
pub(super) struct Facts {
    pub revision: u64,
    pub plan: Option<PlanControl>,
    pub workspaces: Vec<Workspace>,
    pub checks: Vec<String>,
    pub assignments: Vec<String>,
    metrics: Vec<Metric>,
}

async fn read_plan(data: &DataDir, id: PlanRef) -> Result<Box<PlanView>, String> {
    match call(data, Call::Plan { plan: id }).await? {
        Reply::Plan { plan, view, .. } if plan == id => Ok(view),
        _ => Err(INVALID.into()),
    }
}

pub(super) async fn live_control(
    data: &DataDir,
    plan: PlanRef,
) -> Result<Option<PlanControl>, String> {
    let view = read_plan(data, plan).await?;
    plan_control(plan, &view)
}

impl Facts {
    // A retry can cease to fit before the next durable revision. Refresh
    // only the selected active plan. If it advanced during this read, disable
    // changes until the next frame brings the assignments up to date.
    pub(super) async fn refresh_control(&mut self, data: &DataDir) -> Result<(), String> {
        if let Some(shown) = &mut self.plan {
            let id = shown.id.parse().map_err(|_| INVALID)?;
            update_eligibility(shown, live_control(data, id).await?);
        }
        Ok(())
    }
}

fn update_eligibility(shown: &mut PlanControl, current: Option<PlanControl>) {
    shown.can_change = current.is_some_and(|live| {
        live.can_change
            && live.id == shown.id
            && live.revision == shown.revision
            && live.paused == shown.paused
            && live.affected == shown.affected
    });
}

pub(super) async fn facts(
    data: &DataDir,
    session: SessionRef,
    revision: u64,
) -> Result<Facts, String> {
    let mut facts = Facts {
        revision,
        ..Facts::default()
    };
    let Reply::Workspaces { workspaces } = call(data, Call::Workspaces {}).await? else {
        return Err(INVALID.into());
    };
    for workspace in workspaces.into_iter().filter(|w| w.session == session) {
        let task = workspace.task;
        facts.workspaces.push(Workspace {
            task: task.to_string(),
            repository: safe(&workspace.repository.to_string()),
            branch: safe(&workspace.branch),
            state: format!("{:?}", workspace.state).to_ascii_lowercase(),
            can_diff: !workspace.busy && workspace.state == WorktreeState::Ready,
        });
        let Reply::Evidence { checks, .. } = call(data, Call::Evidence { task }).await? else {
            return Err(INVALID.into());
        };
        for c in checks {
            let outcome = if c.passed { "Passed" } else { "Failed" };
            let finding = c
                .finding
                .map(|f| format!(" · {} · {}", f.constraint, f.remediation))
                .unwrap_or_default();
            facts.checks.push(safe(&format!(
                "{outcome} · {} · {} · {}{finding}",
                c.check,
                short(task),
                short(c.revision)
            )));
        }
    }
    // An owner has at most one active plan. Prefer it even if two plans
    // started during the same millisecond. Otherwise show the latest history.
    let Reply::Plans { mut plans } = call(data, Call::Plans {}).await? else {
        return Err(INVALID.into());
    };
    plans.sort_by_key(|p| !p.done);
    for item in plans.into_iter().rev() {
        let plan = item.plan;
        let view = read_plan(data, plan).await?;
        if add_plan(&mut facts, session, &view) {
            facts.plan = plan_control(plan, &view)?;
            let status = match &facts.plan {
                Some(control) if control.paused => "Paused",
                Some(_) => "Enabled",
                None if view.done => "Finished",
                None => "Unavailable",
            };
            facts.metrics.insert(0, metric("Plan scheduling", status));
            facts.metrics.insert(
                0,
                metric(
                    if view.done {
                        "Latest plan"
                    } else {
                        "Active plan"
                    },
                    short(plan),
                ),
            );
            break;
        }
    }
    Ok(facts)
}

fn plan_control(plan: PlanRef, view: &PlanView) -> Result<Option<PlanControl>, String> {
    let Some(control) = view.control.filter(|_| !view.done) else {
        return Ok(None);
    };
    let affected = view
        .tasks
        .iter()
        .map(|t| control::session(&t.session).map(|id| id.to_string()))
        .collect::<Result<BTreeSet<_>, _>>()?;
    Ok(Some(PlanControl {
        id: plan.to_string(),
        paused: control.paused,
        revision: control.revision,
        can_change: control.can_change,
        affected: affected.into_iter().collect(),
    }))
}

fn add_plan(facts: &mut Facts, session: SessionRef, view: &PlanView) -> bool {
    let id = session.to_string();
    for task in view.tasks.iter().filter(|t| t.session == id) {
        facts.assignments.push(safe(&format!(
            "{} · {:?} · attempts {}/{}",
            task.label, task.state, task.attempts, task.max_attempts
        )));
    }
    if facts.assignments.is_empty() {
        return false;
    }
    let limit = |n: Option<u64>| n.map_or_else(|| "No plan limit".to_owned(), |n| n.to_string());
    facts.metrics.extend([
        metric("Plan concurrency", view.limits.parallel),
        metric("Time limit (ms)", view.limits.elapsed_ms),
        metric("Plan tokens", number(view.spent.tokens)),
        metric("Token budget", limit(view.limits.tokens)),
        metric("Cost (micros)", number(view.spent.cost_micros)),
        metric("Budget (micros)", limit(view.limits.cost_micros)),
    ]);
    true
}

pub(super) fn activity(item: &Activity) -> String {
    safe(&match item {
        Activity::Child { id, status } => format!("Child {id} · {status}"),
        Activity::Tool { name, status } => format!("Tool {name} · {status}"),
        Activity::Permission { allowed } => {
            format!("Permission {}", if *allowed { "granted" } else { "denied" })
        }
        Activity::SteeringAccepted => "Steering accepted".into(),
    })
}

pub(super) async fn detail(
    data: &DataDir,
    row: &SessionStatus,
    facts: &Facts,
) -> Result<Detail, String> {
    let session = row.session.id;
    let Reply::Inspection {
        running,
        task,
        observed,
        ..
    } = call(data, Call::Inspect { session }).await?
    else {
        return Err(INVALID.into());
    };
    // If a task changed between reads, never attach its controls to the old ID.
    let same = row.running == running && (!running || task == row.session.task);
    let u = observed.usage;
    let mut metrics = vec![
        metric("Input tokens", number(u.and_then(|x| x.input))),
        metric("Output tokens", number(u.and_then(|x| x.output))),
        metric(
            "Usage basis",
            u.map_or_else(|| "Unknown".into(), |u| format!("{:?}", u.basis)),
        ),
        metric(
            "Context used",
            observed
                .context
                .map_or_else(|| "Unknown".into(), |c| format!("{} / {}", c.used, c.size)),
        ),
    ];
    metrics.extend(facts.metrics.iter().cloned());
    let mut assignments = facts.assignments.clone();
    if let Some(task) = row.session.task {
        assignments.insert(0, format!("Current task · {task}"));
    }
    let mut activity = Vec::new();
    if observed.omitted > 0 {
        activity.push(format!("{} earlier observations omitted", observed.omitted));
    }
    activity.extend(observed.activity.iter().map(self::activity));
    Ok(Detail {
        id: session.to_string(),
        plan: facts.plan.clone(),
        can_steer: same && row.can_steer,
        can_interrupt: same && row.can_interrupt,
        can_cancel: same && row.can_cancel,
        metrics,
        activity,
        assignments,
        checks: facts.checks.clone(),
        workspaces: facts.workspaces.clone(),
        ..Detail::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use superquinch_core::SessionState;
    use superquinch_protocol::{MAX_FRAME, TaskRef};

    #[test]
    fn scheduling_controls_require_current_evidence_and_distinct_valid_owners() {
        let plan = PlanRef::generate();
        let a = SessionRef::generate().to_string();
        let b = SessionRef::generate().to_string();
        let task = |label: &str, session: &str| {
            serde_json::json!({
                "label":label, "session":session, "depends_on":[], "include_results":false,
                "priority":0, "state":"ready", "attempts":0, "max_attempts":1, "requires_cancel":false
            })
        };
        let mut view: PlanView = serde_json::from_value(serde_json::json!({
            "tasks":[task("first",&a),task("second",&b),task("third",&a)],
            "limits":{}, "started_ms":1, "deadline_ms":100, "done":false,
            "spent":{}, "reserved":{}, "charged":{}
        }))
        .unwrap();
        assert!(plan_control(plan, &view).unwrap().is_none());
        view.control = Some(superquinch_protocol::PlanControl {
            paused: true,
            revision: 7,
            can_change: false,
        });
        let shown = plan_control(plan, &view).unwrap().unwrap();
        assert!(shown.paused && !shown.can_change);
        assert_eq!(shown.id, plan.to_string());
        assert_eq!(shown.revision, 7);
        assert_eq!(shown.affected.len(), 2);
        assert!(shown.affected.contains(&a) && shown.affected.contains(&b));
        view.done = true;
        assert!(plan_control(plan, &view).unwrap().is_none());
        view.done = false;
        view.tasks[1].session = "invalid".into();
        assert!(plan_control(plan, &view).is_err());
    }

    #[test]
    fn refresh_can_only_enable_the_exact_plan_already_shown() {
        let mut shown = PlanControl {
            id: PlanRef::generate().to_string(),
            paused: false,
            revision: 4,
            can_change: true,
            affected: vec![SessionRef::generate().to_string()],
        };
        let original = shown.clone();
        let mut expired = original.clone();
        expired.can_change = false;
        update_eligibility(&mut shown, Some(expired.clone()));
        assert_eq!(shown, expired);
        update_eligibility(&mut shown, Some(original.clone()));
        assert_eq!(shown, original);
        let mut advanced = original.clone();
        advanced.revision += 1;
        update_eligibility(&mut shown, Some(advanced));
        assert_eq!(shown, expired);
        let mut different = original.clone();
        different.affected.clear();
        update_eligibility(&mut shown, Some(different));
        assert_eq!(shown, expired);
        update_eligibility(&mut shown, None);
        assert_eq!(shown, expired);
    }

    #[test]
    fn legacy_labels_are_screened_and_full_monitor_fits_one_frame() {
        let label = format!("sk-{}", "x".repeat(61));
        let mut frame = Frame {
            pid: u32::MAX,
            revision: u64::MAX,
            cursor: u64::MAX,
            profiles: BTreeMap::new(),
            sessions: vec![],
        };
        for index in 0..16 {
            let profile = ProfileId::new(if index == 0 {
                label.clone()
            } else {
                format!("{index:064}")
            })
            .unwrap();
            frame.profiles.insert(profile.clone(), "antigravity".into());
            let mut parent = None;
            for _ in 0..4 {
                let id = SessionRef::generate();
                frame.sessions.push(SessionStatus {
                    session: superquinch_protocol::Session {
                        id,
                        parent,
                        profile: profile.clone(),
                        state: SessionState::Disconnected,
                        task: Some(TaskRef::generate()),
                        queued: 64,
                    },
                    editor: false,
                    running: false,
                    can_interrupt: false,
                    can_steer: false,
                    can_arm: false,
                    can_cancel: false,
                    remaining_ms: Some(30000),
                });
                parent = Some(id);
            }
        }
        let sessions = tree(&frame).unwrap();
        assert_eq!(sessions.len(), 64);
        let json = serde_json::to_string(&sessions).unwrap();
        assert!(json.contains("[content withheld]") && !json.contains(&label));
        let reply = Reply::Monitor {
            pid: frame.pid,
            revision: frame.revision,
            cursor: frame.cursor,
            profiles: frame.profiles,
            sessions: frame.sessions,
        };
        // Reserve the response envelope and longest allowed transport ID.
        assert!(serde_json::to_vec(&reply).unwrap().len() + 512 < MAX_FRAME);
    }
}
