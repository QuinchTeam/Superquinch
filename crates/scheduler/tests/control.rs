#![cfg(test)]
#![forbid(unsafe_code)]

mod common;

use common::proposal;
use serde_json::json;
use superquinch_scheduler::{Control, Error, Meter, Outcome, Plan, Reason, State, View};

fn restored(plan: &Plan) -> Plan {
    let copy: Plan = serde_json::from_slice(&serde_json::to_vec(plan).unwrap()).unwrap();
    assert_eq!(&copy, plan);
    copy
}

fn stale(plan: &mut Plan, paused: bool, revision: u16, now: u64) {
    let before = plan.clone();
    assert_eq!(plan.set_paused(paused, revision, now), Err(Error::Stale));
    assert_eq!(*plan, before);
}

#[test]
fn a_resume_cannot_release_a_newer_pause_even_after_recovery() {
    let (spec, owners) = proposal(1);
    let mut plan = Plan::admit(spec, owners, 100).unwrap();
    let start = Control {
        paused: false,
        revision: 0,
        can_change: true,
    };
    assert_eq!(plan.view().control, Some(start));
    stale(&mut plan, false, 0, 100);
    stale(&mut plan, true, 0, 99);
    let first = plan.set_paused(true, 0, 101).unwrap();
    assert_eq!(
        first,
        Control {
            paused: true,
            revision: 1,
            ..start
        }
    );
    stale(&mut plan, true, 1, 102);
    stale(&mut plan, false, 1, 100);
    assert_eq!(plan.set_paused(false, 1, 102).unwrap().revision, 2);
    plan.set_paused(true, 2, 102).unwrap();
    let mut copy = restored(&plan);
    stale(&mut copy, false, first.revision, 103);
    for time in 103..1000 {
        assert!(copy.claim(time, &[]).is_none());
    }
    assert_eq!(copy, plan);
    copy.set_paused(false, 3, 1000).unwrap();
    copy.claim(1000, &[]).unwrap();
    assert!(!copy.control().can_change);
    stale(&mut copy, true, 5, 1000);
}

#[test]
fn running_work_settles_normally_and_a_newly_ready_join_waits() {
    let (mut spec, owners) = proposal(2);
    spec.tasks[1].depends_on = vec!["n0".into()];
    spec.tasks[1].include_results = true;
    let mut plan = Plan::admit(spec, owners, 0).unwrap();
    let first = plan.claim(0, &[]).unwrap();
    let before = plan.view();
    let paused = plan.set_paused(true, 1, 1).unwrap();
    assert_eq!(plan.view().reserved, before.reserved);
    assert_eq!(plan.view().tasks, before.tasks);
    assert_eq!(plan.next_wake(), Some(first.deadline_ms));
    let mut plan = restored(&plan);
    plan.finish("n0", 1, Outcome::Completed, Meter::ZERO, 2)
        .unwrap();
    assert_eq!(plan.view().reserved, Meter::ZERO);
    assert_eq!(plan.view().tasks[1].state, State::Ready);
    assert!(plan.claim(3, &[]).is_none());
    stale(&mut plan, false, paused.revision, 3);
    plan.set_paused(false, 3, 3).unwrap();
    assert_eq!(plan.claim(3, &[]).unwrap().forward, ["n0"]);
    assert_eq!(
        restored(&plan).control_history().collect::<Vec<_>>(),
        [(2, true, 1), (4, false, 1)]
    );
}

#[test]
fn retry_wakes_keep_time_without_redispatching() {
    let (mut spec, owners) = proposal(1);
    spec.tasks[0].max_attempts = 2;
    let mut plan = Plan::admit(spec, owners, 0).unwrap();
    plan.claim(0, &[]).unwrap();
    assert!(plan.control().can_change);
    plan.set_paused(true, 1, 1).unwrap();
    plan.finish(
        "n0",
        1,
        Outcome::Retryable {
            retry_after_ms: 2000,
        },
        Meter::ZERO,
        2,
    )
    .unwrap();
    let mut plan = restored(&plan);
    assert_eq!(plan.next_wake(), Some(2002));
    stale(&mut plan, false, 3, 2002);
    assert!(plan.claim(2002, &[]).is_none());
    assert_eq!(plan.view().tasks[0].state, State::Ready);
    plan.set_paused(false, 4, 2003).unwrap();
    assert_eq!(plan.claim(2003, &[]).unwrap().attempt, 2);
    assert!(!plan.control().can_change);
    let recovered = restored(&plan);
    let owner = recovered.spec().tasks[0].session.as_str();
    assert_eq!(
        recovered.claim_history().collect::<Vec<_>>(),
        [("n0", owner, 1), ("n0", owner, 2)]
    );
}

#[test]
fn a_read_reports_expired_controls_before_another_journal_entry() {
    let (mut spec, owners) = proposal(1);
    spec.limits.elapsed_ms = 3000;
    spec.tasks[0].max_attempts = 2;
    let mut plan = Plan::admit(spec, owners, 0).unwrap();
    let initial = plan.view_at(0);
    assert!(
        !plan
            .view_at(initial.deadline_ms)
            .control
            .unwrap()
            .can_change
    );
    assert_eq!(plan.view(), initial);

    plan.claim(0, &[]).unwrap();
    let live = plan.view_at(0).control.unwrap();
    assert!(live.can_change);
    // The running attempt still owns its permit, but even the minimum
    // 1,000 ms retry delay would now exceed the overall time budget.
    let late = plan.view_at(2100).control.unwrap();
    assert_eq!(
        late,
        Control {
            can_change: false,
            ..live
        }
    );
    stale(&mut plan, true, late.revision, 2100);
    assert_eq!(plan.control(), live);
}

#[test]
fn a_sole_running_attempt_cannot_be_held_if_retry_is_impossible() {
    for (safe, duration) in [(false, 60_000), (true, 1000)] {
        let (mut spec, mut owners) = proposal(1);
        spec.tasks[0].max_attempts = 2;
        spec.limits.elapsed_ms = duration;
        owners[0].safe_retry = safe;
        let mut plan = Plan::admit(spec, owners, 0).unwrap();
        plan.claim(0, &[]).unwrap();
        assert!(!plan.control().can_change);
        stale(&mut plan, true, 1, 0);
    }
}

#[test]
fn deadlines_and_explicit_cancellation_still_apply_while_paused() {
    for cancel in [false, true] {
        let (mut spec, owners) = proposal(2);
        spec.limits.elapsed_ms = 50;
        spec.tasks[0].timeout_ms = 10;
        let mut plan = Plan::admit(spec, owners, 0).unwrap();
        plan.claim(1, &[]).unwrap();
        plan.set_paused(true, 1, 2).unwrap();
        assert!(!plan.view().tasks[0].requires_cancel);
        assert_eq!(plan.next_wake(), Some(11));
        if cancel {
            assert!(plan.cancel(None).unwrap());
        } else {
            stale(&mut plan, false, 2, 11);
            assert!(plan.tick(11));
            assert_eq!(plan.next_wake(), Some(50));
            stale(&mut plan, false, 3, 50);
            assert!(plan.tick(50));
        }
        assert!(plan.view().tasks[0].requires_cancel);
        assert_eq!(plan.view().reserved.tokens, Some(10));
        assert!(!plan.control().can_change);
        let mut plan = restored(&plan);
        plan.finish("n0", 1, Outcome::Cancelled, Meter::ZERO, 51)
            .unwrap();
        assert!(plan.done());
        assert!(!plan.control().paused);
        assert!(!plan.control().can_change);
        assert_eq!(plan.view().reserved, Meter::ZERO);
        let reason = if cancel {
            Reason::Requested
        } else {
            Reason::Deadline
        };
        assert!(plan.view().tasks.iter().all(|t| t.reason == Some(reason)));
        let revision = plan.control().revision;
        stale(&mut plan, false, revision, 52);
        restored(&plan);
    }
}

#[test]
fn legacy_journals_and_views_remain_readable_and_replay_rejects_claims_on_hold() {
    let (spec, owners) = proposal(2);
    let old = json!({"spec":spec, "owners":owners, "started_ms":5,
                     "steps":[{"op":"claim","at":6,"index":0,"excluded":0}]});
    let mut plan: Plan = serde_json::from_value(old.clone()).unwrap();
    assert_eq!(serde_json::to_value(&plan).unwrap(), old);
    assert_eq!(
        plan.control(),
        Control {
            paused: false,
            revision: 1,
            can_change: true
        }
    );
    let mut view = serde_json::to_value(plan.view()).unwrap();
    view.as_object_mut().unwrap().remove("control");
    assert_eq!(serde_json::from_value::<View>(view).unwrap().control, None);

    plan.set_paused(true, 1, 7).unwrap();
    let record = serde_json::to_value(&plan).unwrap();
    for invalid in [
        json!({"op":"claim","at":8,"index":1,"excluded":0}),
        json!({"op":"control","at":8,"paused":true,"revision":2}),
        json!({"op":"control","at":8,"paused":false,"revision":1}),
        json!({"op":"control","at":6,"paused":false,"revision":2}),
        json!({"op":"control","at":900005,"paused":false,"revision":2}),
    ] {
        let mut bad = record.clone();
        bad["steps"].as_array_mut().unwrap().push(invalid);
        assert!(serde_json::from_value::<Plan>(bad).is_err());
    }
}

#[test]
fn the_control_cap_preserves_resume_and_all_existing_attempt_capacity() {
    let (mut spec, owners) = proposal(32);
    for task in &mut spec.tasks {
        task.max_attempts = 5;
        task.timeout_ms = 1;
        task.backoff_ms = 1;
    }
    let mut plan = Plan::admit(spec, owners, 0).unwrap();
    for revision in 0..64 {
        assert!(plan.control().can_change);
        plan.set_paused(revision % 2 == 0, revision, 0).unwrap();
    }
    assert!(!plan.control().paused);
    assert!(!plan.control().can_change);
    stale(&mut plan, true, 64, 0);
    let mut bad = serde_json::to_value(&plan).unwrap();
    bad["steps"]
        .as_array_mut()
        .unwrap()
        .push(json!({"op":"control","at":0,"paused":true,"revision":64}));
    assert!(serde_json::from_value::<Plan>(bad).is_err());

    // Four retry wakes and a final deadline per node exercise the full graph
    // beyond the historical journal limit, without increasing attempt quotas.
    let mut now = 0;
    while !plan.done() {
        let claim = plan.claim(now, &[]).unwrap();
        let outcome = if claim.attempt == 5 {
            now += 1;
            Outcome::Cancelled
        } else {
            Outcome::Retryable { retry_after_ms: 0 }
        };
        plan.finish(&claim.label, claim.attempt, outcome, Meter::ZERO, now)
            .unwrap();
        if claim.attempt != 5 {
            now = plan.next_wake().unwrap();
            assert!(plan.tick(now));
        }
    }
    assert_eq!(plan.control().revision, 64 + 32 * 15);
    assert_eq!(restored(&plan).control_history().count(), 64);
}
