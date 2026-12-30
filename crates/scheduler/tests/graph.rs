#![cfg(test)]
#![forbid(unsafe_code)]

mod common;

use common::proposal;
use serde_json::{Value, json};
use superquinch_core::Text;
use superquinch_scheduler::{Error, Plan, Spec, State, View};

#[test]
fn minimal_proposal_defaults_and_redacted_view_are_stable() {
    let (spec, owners) = proposal(1);
    let input =
        json!({"tasks":[{"label":"n0","session":"s0","instruction":"private instructions"}]});
    let parsed: Spec = serde_json::from_value(input).unwrap();
    assert_eq!(parsed, spec);
    let plan = Plan::admit(parsed, owners, 3).unwrap();
    let view = plan.view();
    assert_eq!(view.tasks[0].state, State::Ready);
    assert_eq!(view.deadline_ms, 900_003);
    let encoded = serde_json::to_string(&view).unwrap();
    assert_eq!(serde_json::from_str::<View>(&encoded).unwrap(), view);
    assert!(!encoded.contains("instruction"));
    assert!(!encoded.contains(r#""workspace""#));
    assert!(!encoded.contains(&plan.owners()[0].workspace));
    assert!(!format!("{plan:?}").contains("private instructions"));
}

#[test]
fn proposal_cannot_supply_authority_or_smuggle_secrets() {
    let (mut spec, owners) = proposal(1);
    for pointer in ["", "/tasks/0", "/limits"] {
        let mut encoded = serde_json::to_value(&spec).unwrap();
        encoded.pointer_mut(pointer).unwrap()["safe_retry"] = json!(true);
        assert!(serde_json::from_value::<Spec>(encoded).is_err());
    }
    spec.tasks[0].instruction = Text::new(["password", "=", "private"].concat()).unwrap();
    let error = Plan::admit(spec, owners, 0).unwrap_err();
    assert_eq!(error, Error::InvalidTask);
    assert!(!error.to_string().contains("private"));
}

#[test]
fn reject_duplicate_unknown_self_dangling_and_invalid_joins_before_admission() {
    let (spec, owners) = proposal(2);
    for (patch, error) in [
        (json!({"label":"n0"}), Error::InvalidTask),
        (json!({"label":"../outside"}), Error::InvalidTask),
        (json!({"session":"missing"}), Error::Owner),
        (json!({"depends_on":["n1"]}), Error::Cycle),
        (json!({"depends_on":["no_node"]}), Error::Dependency),
        (json!({"depends_on":["n0","n0"]}), Error::Dependency),
        (json!({"include_results":true}), Error::Dependency),
        (json!({"timeout_ms":0}), Error::Limits),
        (json!({"max_attempts":6}), Error::Limits),
        (json!({"backoff_ms":0}), Error::Limits),
    ] {
        let mut encoded = serde_json::to_value(&spec).unwrap();
        for (k, v) in patch.as_object().unwrap() {
            encoded["tasks"][1][k] = v.clone();
        }
        let invalid: Spec = serde_json::from_value(encoded).unwrap();
        assert_eq!(
            Plan::admit(invalid, owners.clone(), 0).unwrap_err(),
            error,
            "{patch}"
        );
    }
    let (mut cycle, owners) = proposal(4);
    for (index, task) in cycle.tasks.iter_mut().enumerate() {
        task.depends_on.push(format!("n{}", (index + 1) % 4));
    }
    assert_eq!(Plan::admit(cycle, owners, 0).unwrap_err(), Error::Cycle);
}

#[test]
fn graph_and_owner_limits_apply_before_any_claim() {
    for count in [0, 33] {
        let (spec, owners) = proposal(count);
        assert_eq!(Plan::admit(spec, owners, 0).unwrap_err(), Error::Limits);
    }
    let (mut chain, owners) = proposal(10);
    for (i, task) in chain.tasks[1..].iter_mut().enumerate() {
        task.depends_on.push(format!("n{i}"));
    }
    assert_eq!(
        Plan::admit(chain, owners, 0).unwrap_err(),
        Error::Dependency
    );
    let (mut fan, owners) = proposal(10);
    for task in &mut fan.tasks[1..] {
        task.depends_on.push("n0".into());
    }
    assert_eq!(Plan::admit(fan, owners, 0).unwrap_err(), Error::Dependency);
    let (mut spec, owners) = proposal(1);
    spec.limits.parallel = 9;
    assert_eq!(
        Plan::admit(spec.clone(), owners.clone(), 0).unwrap_err(),
        Error::Limits
    );
    spec.limits.parallel = 1;
    assert_eq!(
        Plan::admit(spec, owners, u64::MAX).unwrap_err(),
        Error::Limits
    );
}

#[test]
fn shared_ancestors_must_agree_even_if_the_parent_has_no_task() {
    let (spec, mut owners) = proposal(2);
    owners[1].ancestors = vec!["s0".into()];
    assert_eq!(
        Plan::admit(spec.clone(), owners.clone(), 0).unwrap_err(),
        Error::Owner
    );
    owners[1].profile = owners[0].profile.clone();
    assert!(Plan::admit(spec.clone(), owners.clone(), 0).is_ok());
    owners[0].ancestors = vec!["root".into(), "common".into()];
    owners[1].ancestors = vec!["common".into()];
    assert_eq!(
        Plan::admit(spec.clone(), owners.clone(), 0).unwrap_err(),
        Error::Owner
    );
    owners[1].ancestors = vec!["s1".into()];
    assert_eq!(
        Plan::admit(spec.clone(), owners.clone(), 0).unwrap_err(),
        Error::Owner
    );
    owners[1].ancestors = (0..5).map(|i| format!("root{i}")).collect();
    assert_eq!(
        Plan::admit(spec.clone(), owners.clone(), 0).unwrap_err(),
        Error::Owner
    );
    owners[1].ancestors.clear();
    owners.push(owners[0].clone());
    assert_eq!(Plan::admit(spec, owners, 0).unwrap_err(), Error::Owner);
}

#[test]
fn replay_refuses_invented_outcomes_lost_owners_invalid_attempts_and_clock_reversal() {
    let (spec, owners) = proposal(2);
    let mut plan = Plan::admit(spec, owners, 10).unwrap();
    let work = plan.claim(12, &[]).unwrap();
    plan.finish(
        &work.label,
        work.attempt,
        superquinch_scheduler::Outcome::Completed,
        superquinch_scheduler::Meter::ZERO,
        15,
    )
    .unwrap();
    let record = serde_json::to_value(&plan).unwrap();
    for (path, value) in [
        ("/started_ms", json!(20)),
        ("/steps/0/index", json!(1)),
        ("/steps/0/excluded", json!(1u32 << 31)),
        ("/steps/1/attempt", json!(2)),
        ("/steps/1/at", json!(11)),
        ("/steps/1/index", json!(9823)),
        ("/steps/1/outcome", json!("invented")),
        ("/owners/0/session", json!("renamed")),
        ("/spec/tasks/0/depends_on", json!(["n1"])),
        ("/steps", json!([record["steps"][1]])),
        (
            "/steps",
            json!([record["steps"][0], record["steps"][1], record["steps"][1]]),
        ),
        (
            "/steps",
            Value::Array(vec![record["steps"][0].clone(); 514]),
        ),
    ] {
        let mut changed = record.clone();
        *changed.pointer_mut(path).unwrap() = value;
        assert!(serde_json::from_value::<Plan>(changed).is_err(), "{path}");
    }
    assert_eq!(serde_json::from_value::<Plan>(record).unwrap(), plan);
}
