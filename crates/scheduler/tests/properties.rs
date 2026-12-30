#![cfg(test)]
#![forbid(unsafe_code)]

mod common;

use common::proposal;
use proptest::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use superquinch_scheduler::{Error, Meter, Outcome, Plan, State};

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 96,
        rng_seed: proptest::test_runner::RngSeed::Fixed(0x514e_4344),
        ..ProptestConfig::default()
    })]

    #[test]
    fn every_join_waits_for_all_predecessors_and_each_node_completes_once(
        nodes in prop::collection::vec((any::<u8>(), any::<u8>()), 1..=8)
    ) {
        let (mut spec, owners) = proposal(nodes.len());
        for (i, &(mask, priority)) in nodes.iter().enumerate() {
            spec.tasks[i].priority = priority;
            for dep in 0..i {
                if mask & (1 << dep) != 0 {
                    spec.tasks[i].depends_on.push(format!("n{dep}"));
                }
            }
        }
        spec.tasks.reverse();
        let mut plan = Plan::admit(spec, owners, 0).unwrap();
        let mut completed = BTreeSet::new();
        let mut jobs = Vec::new();
        while !plan.done() {
            while let Some(claim) = plan.claim(0, &[]) {
                let task = plan
                    .spec()
                    .tasks
                    .iter()
                    .find(|t| t.label == claim.label)
                    .unwrap();
                prop_assert!(task.depends_on.iter().all(|dep| completed.contains(dep)));
                jobs.push(claim);
            }
            let Some(next) = jobs.pop() else {
                return Err(TestCaseError::fail(
                    "unfinished graph has no active or ready task",
                ));
            };
            prop_assert!(completed.insert(next.label.clone()));
            plan.finish(&next.label, 1, Outcome::Completed, Meter::ZERO, 1)
                .unwrap();
            let checkpoint = plan.clone();
            prop_assert_eq!(
                plan.finish(&next.label, 1, Outcome::Completed, Meter::ZERO, 2),
                Err(Error::Stale)
            );
            prop_assert_eq!(&checkpoint, &plan);
        }
        prop_assert_eq!(completed.len(), nodes.len());
        prop_assert!(plan.validate().is_ok());
    }

    #[test]
    fn closing_any_dependency_chain_is_rejected(count in 1usize..=9, start in 0usize..9) {
        let (mut spec, owners) = proposal(count);
        for (i, task) in spec.tasks[1..].iter_mut().enumerate() {
            task.depends_on.push(format!("n{i}"));
        }
        prop_assert!(Plan::admit(spec.clone(), owners.clone(), 0).is_ok());
        spec.tasks[start % count]
            .depends_on
            .push(format!("n{}", count - 1));
        prop_assert_eq!(Plan::admit(spec, owners, 0), Err(Error::Cycle));
    }

    #[test]
    fn concurrent_claims_respect_every_permit_and_conservative_charge(
        inputs in prop::collection::vec((0u8..4, 0u8..5, 0u8..=10, 0u8..=5),1..=24),
        global in 1u8..=8, profile in 1u8..=8, workspace in 1u8..=8,
        tokens in 10u64..250, cost in 5u64..125
    ) {
        let (mut spec, mut owners) = proposal(inputs.len());
        spec.limits.parallel = global;
        spec.limits.per_profile = profile;
        spec.limits.per_workspace = workspace;
        spec.limits.tokens = Some(tokens);
        spec.limits.cost_micros = Some(cost);
        for (owner, &(p, w, _, _)) in owners.iter_mut().zip(&inputs) {
            owner.profile = superquinch_core::ProfileId::new(format!("p{p}")).unwrap();
            owner.workspace = format!("w{w}");
        }
        let mut plan = Plan::admit(spec, owners, 0).unwrap();
        let mut jobs = Vec::new();
        let mut completed = BTreeSet::new();
        while !plan.done() {
            while let Some(claim) = plan.claim(1, &[]) {
                jobs.push(claim);
            }
            let view = plan.view();
            prop_assert!(view.reserved.tokens.unwrap() + view.charged.tokens.unwrap() <= tokens);
            prop_assert!(
                view.reserved.cost_micros.unwrap() + view.charged.cost_micros.unwrap() <= cost
            );
            let mut by_profile = BTreeMap::new();
            let mut by_workspace = BTreeMap::new();
            for job in &jobs {
                let owner = plan
                    .owners()
                    .iter()
                    .find(|o| o.session == job.session)
                    .unwrap();
                *by_profile.entry(&owner.profile).or_insert(0u8) += 1;
                *by_workspace.entry(&owner.workspace).or_insert(0u8) += 1;
            }
            prop_assert!(jobs.len() <= usize::from(global));
            prop_assert!(by_profile.values().all(|&n| n <= profile));
            prop_assert!(by_workspace.values().all(|&n| n <= workspace));
            let Some(job) = jobs.pop() else {
                return Err(TestCaseError::fail("a blocked budget did not escalate"));
            };
            prop_assert!(completed.insert(job.label.clone()));
            let i = plan
                .spec()
                .tasks
                .iter()
                .position(|t| t.label == job.label)
                .unwrap();
            let (_, _, t, c) = inputs[i];
            let usage = Meter {
                tokens: Some(u64::from(t)),
                cost_micros: Some(u64::from(c)),
            };
            plan.finish(&job.label, 1, Outcome::Completed, usage, 1)
                .unwrap();
        }
        prop_assert_eq!(plan.view().reserved, Meter::ZERO);
        prop_assert!(plan.validate().is_ok());
    }

    #[test]
    fn arbitrary_controls_and_settlements_preserve_claim_boundaries(
        count in 1usize..=12, parallel in 1u8..=8,
        operations in prop::collection::vec(0u8..4, 1..=96)
    ) {
        let (mut spec, owners) = proposal(count);
        spec.limits.parallel = parallel;
        let mut plan = Plan::admit(spec, owners, 0).unwrap();
        let mut active = Vec::new();
        let mut history = Vec::new();
        let mut started = 0;
        let mut paused = false;
        let mut revision = 0;
        for (at, operation) in operations.into_iter().enumerate() {
            let now = at as u64;
            match operation {
                0 => {
                    let result = plan.set_paused(!paused, revision, now);
                    if started < count && history.len() < 64 {
                        revision += 1;
                        paused = !paused;
                        history.push((revision, paused, started));
                        prop_assert_eq!(result, Ok(plan.control()));
                    } else {
                        prop_assert_eq!(result, Err(Error::Stale));
                    }
                }
                1 => {
                    let claim = plan.claim(now, &[]);
                    let eligible = !paused && started < count && active.len() < usize::from(parallel);
                    prop_assert_eq!(claim.is_some(), eligible);
                    if let Some(work) = claim {
                        active.push(work.label);
                        started += 1;
                        revision += 1;
                    }
                }
                2 => {
                    if let Some(label) = active.pop() {
                        plan.finish(&label, 1, Outcome::Completed, Meter::ZERO, now).unwrap();
                        revision += 1;
                    }
                }
                _ => {
                    let before = plan.clone();
                    prop_assert_eq!(plan.set_paused(!paused, revision + 1, now), Err(Error::Stale));
                    prop_assert_eq!(&plan, &before);
                }
            }
            prop_assert_eq!(plan.control().revision, revision);
            prop_assert_eq!(plan.control().paused, paused);
            prop_assert_eq!(plan.view().reserved.tokens, Some(10 * active.len() as u64));
        }
        prop_assert_eq!(plan.control_history().collect::<Vec<_>>(), history);
        prop_assert!(plan.validate().is_ok());
    }

    #[test]
    fn cancellation_is_idempotent_and_lost_responses_are_never_replayed(
        count in 1usize..=16, cancel in 0usize..16, outcomes in any::<u16>()
    ) {
        let (mut spec, owners) = proposal(count);
        for task in &mut spec.tasks {
            task.max_attempts = 5;
        }
        let mut plan = Plan::admit(spec, owners, 0).unwrap();
        let mut active = Vec::new();
        while let Some(claim) = plan.claim(0, &[]) {
            active.push(claim);
        }
        for target in [Some(format!("n{}", cancel % count)), None] {
            plan.cancel(target.as_deref()).unwrap();
            let snapshot = plan.clone();
            prop_assert!(!plan.cancel(target.as_deref()).unwrap());
            prop_assert_eq!(&plan, &snapshot);
        }
        let encoded = serde_json::to_vec(&plan).unwrap();
        let mut plan: Plan = serde_json::from_slice(&encoded).unwrap();
        for (i, claim) in active.into_iter().enumerate() {
            let lost = outcomes & (1 << i) != 0;
            let outcome = if lost {
                Outcome::Uncertain
            } else {
                Outcome::Cancelled
            };
            plan.finish(&claim.label, 1, outcome, Meter::default(), 1)
                .unwrap();
            let status = plan
                .view()
                .tasks
                .into_iter()
                .find(|t| t.label == claim.label)
                .unwrap();
            prop_assert_eq!(
                status.state,
                if lost {
                    State::Uncertain
                } else {
                    State::Cancelled
                }
            );
            prop_assert!(plan.claim(2, &[]).is_none());
        }
        prop_assert!(plan.done());
        prop_assert_eq!(plan.view().reserved, Meter::ZERO);
        prop_assert!(plan.validate().is_ok());
    }
}
