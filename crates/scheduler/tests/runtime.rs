#![cfg(test)]
#![forbid(unsafe_code)]
mod common;

use common::proposal;
use superquinch_scheduler::{Error, Meter, Outcome, Plan, Reason, State};

fn finish(plan: &mut Plan, label: &str, outcome: Outcome, at: u64) {
    plan.finish(label, 1, outcome, Meter::ZERO, at).unwrap();
}

fn restore(plan: &Plan) -> Plan {
    plan.validate().unwrap();
    let restored: Plan = serde_json::from_slice(&serde_json::to_vec(plan).unwrap()).unwrap();
    assert_eq!(&restored, plan);
    restored
}

#[test]
fn parallel_roots_then_join_in_declared_order_with_explicit_forwarding() {
    let (mut spec, owners) = proposal(4);
    spec.tasks[0].depends_on = vec!["n3".into(), "n2".into()];
    spec.tasks[0].include_results = true;
    spec.tasks[1].depends_on = vec!["n0".into()];
    let mut plan = Plan::admit(spec, owners, 0).unwrap();
    assert_eq!(plan.claim(0, &[]).unwrap().label, "n2");
    assert_eq!(plan.claim(0, &[]).unwrap().label, "n3");
    assert!(plan.claim(0, &[]).is_none());
    finish(&mut plan, "n3", Outcome::Completed, 1);
    assert!(plan.claim(1, &[]).is_none());
    finish(&mut plan, "n2", Outcome::Completed, 2);
    let mut recovered = restore(&plan);
    let join = recovered.claim(2, &[]).unwrap();
    assert_eq!(join.label, "n0");
    assert_eq!(join.forward, ["n3", "n2"]);
    finish(&mut recovered, "n0", Outcome::Completed, 3);
    let tail = recovered.claim(3, &[]).unwrap();
    assert_eq!(tail.label, "n1");
    assert!(tail.forward.is_empty());
    finish(&mut recovered, "n1", Outcome::Completed, 4);
    assert!(recovered.done());
    assert_eq!(recovered.next_wake(), None);
    assert!(recovered.claim(5, &[]).is_none());
    assert_eq!(recovered.view().reserved, Meter::ZERO);
}

#[test]
fn unresolved_crash_blocks_transitive_dependents_and_never_retries() {
    let (mut spec, owners) = proposal(4);
    spec.tasks[0].max_attempts = 5;
    spec.tasks[1].depends_on = vec!["n0".into()];
    spec.tasks[2].depends_on = vec!["n1".into()];
    let mut plan = Plan::admit(spec, owners, 0).unwrap();
    plan.claim(1, &[]).unwrap();
    let mut recovered = restore(&plan);
    assert_eq!(recovered.view().tasks[0].state, State::Running);
    recovered
        .finish("n0", 1, Outcome::Uncertain, Meter::default(), 5)
        .unwrap();
    assert_eq!(
        recovered
            .view()
            .tasks
            .iter()
            .map(|t| t.state)
            .collect::<Vec<_>>(),
        [
            State::Uncertain,
            State::Blocked,
            State::Blocked,
            State::Ready
        ]
    );
    assert_eq!(recovered.claim(5, &[]).unwrap().label, "n3");
    finish(&mut recovered, "n3", Outcome::Completed, 6);
    assert_eq!(recovered.view().charged.tokens, Some(10));
    assert_eq!(recovered.view().spent.tokens, None);
    assert!(restore(&recovered).done());
}

#[test]
fn an_older_ready_task_can_outrank_a_fresh_high_priority_node() {
    let (mut spec, owners) = proposal(3);
    spec.limits.parallel = 1;
    spec.tasks[1].priority = 255;
    spec.tasks[1].depends_on = vec!["n0".into()];
    let mut plan = Plan::admit(spec, owners, 0).unwrap();
    assert_eq!(plan.claim(0, &[]).unwrap().label, "n0");
    finish(&mut plan, "n0", Outcome::Completed, 256_000);
    assert_eq!(plan.claim(256_000, &[]).unwrap().label, "n2");
    finish(&mut plan, "n2", Outcome::Completed, 256_001);
    assert_eq!(plan.claim(256_001, &[]).unwrap().label, "n1");
}

#[test]
fn earlier_busy_owner_does_not_block_eligible_work_or_lose_a_permit() {
    let (mut spec, mut owners) = proposal(5);
    spec.limits.parallel = 3;
    spec.limits.per_profile = 1;
    spec.tasks[0].priority = 42;
    owners[1].profile = owners[0].profile.clone();
    owners[2].workspace = owners[0].workspace.clone();
    let mut other = owners[0].clone();
    other.session = "external".into();
    let mut plan = Plan::admit(spec, owners, 1).unwrap();
    let busy = &[other];
    assert_eq!(plan.claim(1, busy).unwrap().label, "n3");
    assert_eq!(plan.claim(1, busy).unwrap().label, "n4");
    assert!(plan.claim(1, busy).is_none());
    let mut plan = restore(&plan);
    assert_eq!(plan.claim(2, &[]).unwrap().label, "n0");
    finish(&mut plan, "n3", Outcome::Completed, 3);
    finish(&mut plan, "n4", Outcome::Completed, 3);
    assert!(plan.claim(4, &[]).is_none());
    finish(&mut plan, "n0", Outcome::Completed, 4);
    assert_eq!(plan.claim(4, &[]).unwrap().label, "n1");
    assert_eq!(plan.claim(4, &[]).unwrap().label, "n2");
}

#[test]
fn same_session_and_ancestor_are_exclusive_but_siblings_can_overlap() {
    let (mut spec, mut owners) = proposal(4);
    owners.pop();
    for i in [1, 2] {
        owners[i].profile = owners[0].profile.clone();
        owners[i].ancestors = vec![owners[0].session.clone()];
    }
    spec.tasks[3].session = "s0".into();
    spec.limits.per_profile = 8;
    let mut plan = Plan::admit(spec, owners, 0).unwrap();
    assert_eq!(plan.claim(0, &[]).unwrap().label, "n0");
    assert!(plan.claim(0, &[]).is_none());
    finish(&mut plan, "n0", Outcome::Completed, 1);
    assert_eq!(plan.claim(1, &[]).unwrap().label, "n1");
    assert_eq!(plan.claim(1, &[]).unwrap().label, "n2");
    assert!(plan.claim(1, &[]).is_none());
    finish(&mut plan, "n1", Outcome::Completed, 2);
    assert!(plan.claim(2, &[]).is_none());
    finish(&mut plan, "n2", Outcome::Completed, 3);
    assert_eq!(plan.claim(3, &[]).unwrap().label, "n3");
}

#[test]
fn duplicate_cancel_retains_capacity_until_completion_and_never_reopens_a_join() {
    let (mut spec, owners) = proposal(4);
    spec.limits.parallel = 1;
    spec.tasks[1].depends_on = vec!["n0".into()];
    spec.tasks[2].depends_on = vec!["n1".into()];
    let mut plan = Plan::admit(spec, owners, 0).unwrap();
    plan.claim(0, &[]).unwrap();
    assert!(plan.cancel(Some("n0")).unwrap());
    let checkpoint = plan.clone();
    assert!(!plan.cancel(Some("n0")).unwrap());
    assert_eq!(plan, checkpoint);
    let view = plan.view();
    assert_eq!(view.tasks[0].state, State::Cancelling);
    assert!(view.tasks[0].requires_cancel);
    assert_eq!(view.tasks[1].state, State::Cancelled);
    assert_eq!(view.tasks[2].state, State::Cancelled);
    assert_eq!(view.tasks[3].state, State::Ready);
    assert_eq!(view.reserved.tokens, Some(10));
    assert!(plan.claim(0, &[]).is_none());
    // A response raced a cancellation request. A real completion stays a completion.
    finish(&mut plan, "n0", Outcome::Completed, 1);
    assert_eq!(plan.view().tasks[0].state, State::Completed);
    assert_eq!(plan.claim(1, &[]).unwrap().label, "n3");
    plan.cancel(None).unwrap();
    finish(&mut plan, "n3", Outcome::Cancelled, 2);
    assert!(restore(&plan).done());
    assert_eq!(plan.view().reserved, Meter::ZERO);
}

#[test]
fn deadlines_are_absolute_and_do_not_confuse_interruption_with_released_capacity() {
    let (mut spec, owners) = proposal(2);
    spec.limits.elapsed_ms = 100;
    spec.limits.parallel = 1;
    spec.tasks[0].timeout_ms = 20;
    let mut plan = Plan::admit(spec, owners, 100).unwrap();
    let first = plan.claim(105, &[]).unwrap();
    assert_eq!(first.deadline_ms, 125);
    assert_eq!(plan.next_wake(), Some(125));
    assert!(!plan.tick(124));
    assert!(plan.tick(125));
    assert!(!plan.tick(125));
    assert!(plan.claim(126, &[]).is_none());
    let mut plan = restore(&plan);
    assert_eq!(plan.view().tasks[0].reason, Some(Reason::Deadline));
    finish(&mut plan, "n0", Outcome::Cancelled, 127);
    assert_eq!(plan.view().tasks[0].state, State::Failed);
    assert_eq!(plan.claim(100, &[]).unwrap().deadline_ms, 200);
    assert!(plan.tick(200));
    assert_eq!(plan.next_wake(), None);
    finish(&mut plan, "n1", Outcome::Uncertain, 210);
    assert_eq!(plan.view().tasks[1].state, State::Uncertain);
    assert!(restore(&plan).done());
}

#[test]
fn retry_after_jitter_and_attempt_correlation_survive_replay() {
    let (mut spec, owners) = proposal(1);
    spec.tasks[0].max_attempts = 3;
    let mut plan = Plan::admit(spec, owners, 0).unwrap();
    plan.claim(1, &[]).unwrap();
    finish(
        &mut plan,
        "n0",
        Outcome::Retryable {
            retry_after_ms: 3000,
        },
        2,
    );
    let mut plan = restore(&plan);
    assert_eq!(plan.view().tasks[0].state, State::Retrying);
    assert_eq!(plan.next_wake(), Some(3002));
    assert!(plan.claim(3001, &[]).is_none());
    assert_eq!(plan.claim(3002, &[]).unwrap().attempt, 2);
    let checkpoint = plan.clone();
    assert_eq!(
        plan.finish("n0", 1, Outcome::Completed, Meter::ZERO, u64::MAX),
        Err(Error::Stale)
    );
    assert_eq!(plan, checkpoint);
    let retry = Outcome::Retryable { retry_after_ms: 0 };
    plan.finish("n0", 2, retry, Meter::ZERO, 3003).unwrap();
    let wake = plan.next_wake().unwrap();
    assert!((5003..=5503).contains(&wake));
    let mut plan = restore(&plan);
    assert_eq!(plan.claim(wake, &[]).unwrap().attempt, 3);
    plan.finish("n0", 3, retry, Meter::ZERO, wake).unwrap();
    assert_eq!(plan.view().tasks[0].reason, Some(Reason::AttemptLimit));
    assert!(restore(&plan).done());
}

#[test]
fn retry_holds_its_session_inbox_without_holding_process_or_budget_permits() {
    let (mut spec, mut owners) = proposal(3);
    spec.limits.parallel = 1;
    spec.tasks[0].max_attempts = 2;
    spec.tasks[1].session = "s0".into();
    owners.remove(1);
    let mut plan = Plan::admit(spec, owners, 0).unwrap();
    assert_eq!(plan.claim(0, &[]).unwrap().label, "n0");
    finish(
        &mut plan,
        "n0",
        Outcome::Retryable {
            retry_after_ms: 3000,
        },
        1,
    );
    assert_eq!(plan.view().reserved, Meter::ZERO);
    assert_eq!(plan.claim(1, &[]).unwrap().label, "n2");
    finish(&mut plan, "n2", Outcome::Completed, 2);
    assert!(plan.claim(2, &[]).is_none());
    let mut plan = restore(&plan);
    assert_eq!(plan.claim(3001, &[]).unwrap().label, "n0");
    plan.finish("n0", 2, Outcome::Completed, Meter::ZERO, 3002)
        .unwrap();
    assert_eq!(plan.claim(3002, &[]).unwrap().label, "n1");
}

#[test]
fn unsafe_retries_and_unreachable_retry_deadlines_fail_closed() {
    for (safe, delay, reason) in [
        (false, 0, Reason::UnsafeRetry),
        (true, u64::MAX, Reason::Deadline),
    ] {
        let (mut spec, mut owners) = proposal(1);
        spec.tasks[0].max_attempts = 5;
        owners[0].safe_retry = safe;
        let mut plan = Plan::admit(spec, owners, 0).unwrap();
        plan.claim(0, &[]).unwrap();
        finish(
            &mut plan,
            "n0",
            Outcome::Retryable {
                retry_after_ms: delay,
            },
            1,
        );
        assert_eq!(plan.view().tasks[0].reason, Some(reason));
        assert!(plan.done());
    }
}
