#![cfg(test)]
#![forbid(unsafe_code)]

mod common;

use common::proposal;
use superquinch_scheduler::{Error, Meter, Outcome, Plan, Reason, State};

fn usage(tokens: u64, cost_micros: u64) -> Meter {
    Meter {
        tokens: Some(tokens),
        cost_micros: Some(cost_micros),
    }
}

#[test]
fn unknown_maxima_cannot_satisfy_hard_limits_even_for_an_empty_allowance() {
    let (mut spec, mut owners) = proposal(2);
    owners[1].max_tokens = None;
    owners[1].max_cost_micros = None;
    assert!(Plan::admit(spec.clone(), owners.clone(), 0).is_ok());
    spec.limits.tokens = Some(100);
    assert_eq!(
        Plan::admit(spec.clone(), owners.clone(), 0).unwrap_err(),
        Error::Unbounded
    );
    spec.limits.tokens = None;
    spec.limits.cost_micros = Some(5);
    assert_eq!(
        Plan::admit(spec.clone(), owners.clone(), 0).unwrap_err(),
        Error::Unbounded
    );
    for owner in &mut owners {
        owner.max_tokens = Some(0);
        owner.max_cost_micros = Some(0);
    }
    spec.limits.tokens = Some(0);
    spec.limits.cost_micros = Some(0);
    assert!(Plan::admit(spec, owners, 0).is_ok());
}

#[test]
fn temporary_holds_wait_while_settled_exhaustion_fails_and_blocks_the_join() {
    let (mut spec, owners) = proposal(4);
    spec.limits.tokens = Some(16);
    spec.limits.cost_micros = Some(8);
    spec.tasks[3].depends_on = vec!["n2".into()];
    let mut plan = Plan::admit(spec, owners, 0).unwrap();
    plan.claim(1, &[]).unwrap();
    assert_eq!(plan.view().reserved, usage(10, 5));
    assert!(plan.claim(1, &[]).is_none());
    assert_eq!(plan.view().tasks[1].state, State::Ready);
    plan.finish("n0", 1, Outcome::Completed, usage(4, 3), 3)
        .unwrap();
    assert_eq!(plan.view().charged, usage(4, 3));
    assert_eq!(plan.claim(3, &[]).unwrap().label, "n1");
    plan.finish("n1", 1, Outcome::Completed, usage(1, 1), 4)
        .unwrap();
    let view = plan.view();
    assert_eq!(view.tasks[2].reason, Some(Reason::Budget));
    assert_eq!(view.tasks[3].state, State::Blocked);
    assert_eq!(view.reserved, Meter::ZERO);
    assert_eq!(view.spent, usage(5, 4));
    assert!(view.done);
}

#[test]
fn partial_measurements_consume_the_trusted_maximum_without_claiming_usage() {
    let (mut spec, owners) = proposal(2);
    spec.limits.tokens = Some(15);
    let mut plan = Plan::admit(spec, owners, 0).unwrap();
    plan.claim(0, &[]).unwrap();
    let partial = Meter {
        tokens: None,
        cost_micros: Some(1),
    };
    plan.finish("n0", 1, Outcome::Completed, partial, 1)
        .unwrap();
    let view = plan.view();
    assert_eq!(view.charged, usage(10, 1));
    assert_eq!(view.spent, partial);
    assert_eq!(view.tasks[1].reason, Some(Reason::Budget));
    assert!(plan.done());
    plan.validate().unwrap();
}

#[test]
fn an_invalid_host_ceiling_stops_new_work_and_requests_active_cleanup() {
    let (mut spec, owners) = proposal(3);
    spec.limits.tokens = Some(30);
    let mut plan = Plan::admit(spec, owners, 0).unwrap();
    plan.claim(0, &[]).unwrap();
    plan.claim(0, &[]).unwrap();
    plan.finish("n0", 1, Outcome::Completed, usage(11, 2), 1)
        .unwrap();
    let view = plan.view();
    assert_eq!(view.tasks[0].reason, Some(Reason::MeterExceeded));
    assert!(view.tasks[1].requires_cancel);
    assert_eq!(view.tasks[2].reason, Some(Reason::MeterExceeded));
    assert!(plan.claim(1, &[]).is_none());
    assert_eq!(view.reserved, usage(10, 5));
    plan.finish("n1", 1, Outcome::Uncertain, Meter::default(), 2)
        .unwrap();
    assert_eq!(plan.view().spent, Meter::default());
    assert_eq!(plan.view().charged, usage(21, 7));
    assert!(plan.done());
    plan.validate().unwrap();
}

#[test]
fn arithmetic_overflow_never_creates_free_capacity_or_false_telemetry() {
    let (mut spec, mut owners) = proposal(2);
    spec.limits.tokens = Some(u64::MAX);
    owners[0].max_tokens = Some(u64::MAX);
    let mut plan = Plan::admit(spec, owners, 0).unwrap();
    plan.claim(1, &[]).unwrap();
    assert!(plan.claim(1, &[]).is_none());
    plan.finish("n0", 1, Outcome::Completed, usage(u64::MAX, 0), 2)
        .unwrap();
    assert_eq!(plan.view().tasks[1].reason, Some(Reason::Budget));
    assert_eq!(
        Meter::from_counters(Some(u64::MAX), Some(1), None).tokens,
        None
    );
}

#[test]
fn normalize_incremental_and_cumulative_usage_without_hiding_counter_resets() {
    assert_eq!(Meter::from_counters(Some(2), Some(3), Some(7)), usage(5, 7));
    assert_eq!(
        Meter::cumulative_delta(Some(30), Some(12), Some(23), Some(8), Some(4)),
        usage(11, 4)
    );
    // The combined total increased, yet the individual input counter reset.
    assert_eq!(
        Meter::cumulative_delta(Some(2), Some(40), Some(20), Some(8), None).tokens,
        None
    );
    assert_eq!(
        Meter::cumulative_delta(Some(8), Some(4), None, Some(1), None),
        Meter::default()
    );
    assert_eq!(usage(22, 12).delta_since(usage(20, 10)), usage(2, 2));
    assert_eq!(usage(2, 2).delta_since(usage(20, 10)), Meter::default());
}
