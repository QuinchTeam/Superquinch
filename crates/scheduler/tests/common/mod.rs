use superquinch_core::{ProfileId, Text};
use superquinch_scheduler::{Limits, Owner, Spec, Task};

pub(super) fn proposal(count: usize) -> (Spec, Vec<Owner>) {
    let owners = (0..count)
        .map(|i| Owner {
            session: format!("s{i}"),
            profile: ProfileId::new(format!("p{i}")).unwrap(),
            workspace: format!("w{i}"),
            ancestors: Vec::new(),
            max_tokens: Some(10),
            max_cost_micros: Some(5),
            safe_retry: true,
        })
        .collect::<Vec<_>>();
    let tasks = owners
        .iter()
        .enumerate()
        .map(|(i, owner)| Task {
            label: format!("n{i}"),
            session: owner.session.clone(),
            instruction: Text::new("private instructions").unwrap(),
            depends_on: Vec::new(),
            include_results: false,
            priority: 0,
            max_attempts: 1,
            timeout_ms: 300_000,
            backoff_ms: 1_000,
        })
        .collect();
    (
        Spec {
            tasks,
            limits: Limits::default(),
        },
        owners,
    )
}
