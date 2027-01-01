mod control;

use super::*;
use serde_json::json;
use superquinch_core::ProviderError;
use superquinch_protocol::{DeliveryState, PlanRef, TaskState};

async fn graph(owner: &mut Owner) -> (PlanRef, SessionRef, SessionRef) {
    let profile = ProfileId::new("dev").unwrap();
    ok(
        owner,
        Call::Register {
            key: RequestKey::generate(),
            provider: "fake".into(),
            profile: profile.clone(),
        },
    )
    .await;
    let create = || Call::Create {
        key: RequestKey::generate(),
        profile: profile.clone(),
        parent: None,
    };
    let Reply::Created { session: source } = ok(owner, create()).await else {
        panic!()
    };
    let Reply::Created { session: target } = ok(owner, create()).await else {
        panic!()
    };
    ok(
        owner,
        Call::Grant {
            key: RequestKey::generate(),
            from: source,
            to: target,
            cross_profile: false,
            ttl_secs: 3600,
        },
    )
    .await;
    let spec=serde_json::from_value(json!({"tasks":[
        {"label":"source","session":source,"instruction":"count"},
        {"label":"join","session":target,"instruction":"report","depends_on":["source"],"include_results":true,"max_attempts":2,"backoff_ms":30000}
    ]})).unwrap();
    let Reply::Submitted { plan } = ok(
        owner,
        Call::Submit {
            key: RequestKey::generate(),
            spec,
        },
    )
    .await
    else {
        panic!()
    };
    (plan, source, target)
}

async fn source_complete(owner: &mut Owner) -> Work {
    let first = owner.schedule().await.unwrap().unwrap();
    assert!(owner.schedule().await.unwrap().is_none());
    let reply = TurnResult {
        output: Text::new("source output").unwrap(),
        acknowledged_through: None,
    };
    owner
        .finish(*first, Finished::Fake(Ok(reply)))
        .await
        .unwrap();
    let join = owner.schedule().await.unwrap().unwrap();
    assert_eq!(join.turn.inbox.len(), 1);
    assert_eq!(join.turn.inbox[0].body.as_str(), "source output");
    *join
}

#[tokio::test]
async fn restoring_unfinished_plans_requires_explicit_cancellation_on_the_copy() {
    for paused in [false, true] {
        restore_unfinished(paused).await;
    }
}

async fn restore_unfinished(paused: bool) {
    use crate::recovery;
    use superquinch_ipc::DataDir;

    let (_temp, db) = database();
    let root = db.parent().unwrap();
    let source = DataDir::create_new(&root.join("input")).unwrap();
    let archive = root.join("archive");
    let restored = root.join("restored");
    let state = source.path().join("state.sqlite3");
    let mut owner = Owner::open(&state).await.unwrap();
    let (plan, _, _) = graph(&mut owner).await;
    if paused {
        ok(
            &mut owner,
            Call::ControlPlan {
                plan,
                key: RequestKey::generate(),
                revision: 0,
                paused: true,
                guard: None,
            },
        )
        .await;
    }
    owner.close().await;

    recovery::backup(source.path(), &archive).await.unwrap();
    assert!(recovery::restore(&archive, &restored, false).await.is_err());
    assert!(!restored.exists());
    recovery::restore(&archive, &restored, true).await.unwrap();
    let mut copy = Owner::open(&restored.join("state.sqlite3")).await.unwrap();
    assert!(copy.schedule().await.unwrap().is_none());
    let Reply::Plan { view, attempts, .. } = ok(&mut copy, Call::Plan { plan }).await else {
        panic!()
    };
    assert!(view.done);
    assert!(attempts.is_empty());
    assert!(view.tasks.iter().all(|t| t.state == TaskState::Cancelled));
    copy.close().await;

    let mut original = Owner::open(&state).await.unwrap();
    let Reply::Plan { view, attempts, .. } = ok(&mut original, Call::Plan { plan }).await else {
        panic!()
    };
    assert!(!view.done);
    assert_eq!(view.control.unwrap().paused, paused);
    assert!(attempts.is_empty());
    original.close().await;
}

#[tokio::test]
async fn offline_rehearsal_reconciles_an_unresolved_dispatch_without_retrying_it() {
    use crate::recovery;
    use superquinch_ipc::DataDir;

    let (_temp, db) = database();
    let root = db.parent().unwrap();
    let source = DataDir::create_new(&root.join("input")).unwrap();
    let archive = root.join("archive");
    let restored = root.join("restored");
    let state = source.path().join("state.sqlite3");
    let mut owner = Owner::open(&state).await.unwrap();
    let (plan, _, _) = graph(&mut owner).await;
    let task = owner.schedule().await.unwrap().unwrap().task;
    owner.close().await;
    let original = std::fs::read(&state).unwrap();

    let report = recovery::backup(source.path(), &archive).await.unwrap();
    let report = serde_json::to_value(report).unwrap();
    assert_eq!(
        report["revision"].as_u64().unwrap(),
        report["source_revision"].as_u64().unwrap() + 1
    );
    recovery::verify(&archive).await.unwrap();
    recovery::restore(&archive, &restored, false).await.unwrap();
    let mut copy = Owner::open(&restored.join("state.sqlite3")).await.unwrap();
    assert!(copy.schedule().await.unwrap().is_none());
    let Reply::Plan { view, attempts, .. } = ok(&mut copy, Call::Plan { plan }).await else {
        panic!()
    };
    assert!(view.done);
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].task, task);
    assert_eq!(view.tasks[0].state, TaskState::Uncertain);
    assert!(matches!(
        copy.handle(Call::Result { task }).await.unwrap(),
        Outcome::Error(Fault { code: -32011, .. })
    ));
    copy.close().await;
    assert_eq!(std::fs::read(&state).unwrap(), original);
}

#[tokio::test]
async fn plan_reservations_survive_lost_owner_without_replaying_the_turn() {
    let (_temp, db) = database();
    let mut owner = Owner::open(&db).await.unwrap();
    let (plan, source, target) = graph(&mut owner).await;
    let revision = owner.revision;
    let outcome = owner
        .handle(Call::Assign {
            key: RequestKey::generate(),
            session: target,
            instruction: Text::new("report").unwrap(),
        })
        .await
        .unwrap();
    assert!(matches!(
        outcome,
        Outcome::Error(Fault { code: -32009, .. })
    ));
    assert_eq!(owner.revision, revision);
    let active = owner.schedule().await.unwrap().unwrap();
    assert_eq!(active.session, source);
    owner.close().await;
    let mut owner = Owner::open(&db).await.unwrap();
    assert!(owner.schedule().await.unwrap().is_none());
    let Reply::Plan { view, attempts, .. } = ok(&mut owner, Call::Plan { plan }).await else {
        panic!()
    };
    assert!(view.done);
    assert_eq!(view.tasks[0].state, TaskState::Uncertain);
    assert_eq!(view.tasks[1].state, TaskState::Blocked);
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].task, active.task);
    owner.state.validate().unwrap();
    owner.close().await;
}

#[tokio::test]
async fn queued_join_is_reauthorized_after_restart_and_consumed_inputs_never_reappear() {
    let (_temp, db) = database();
    let mut owner = Owner::open(&db).await.unwrap();
    let (plan, source, target) = graph(&mut owner).await;
    let first = owner.schedule().await.unwrap().unwrap();
    let result = TurnResult {
        output: Text::new("secret-free result").unwrap(),
        acknowledged_through: None,
    };
    owner
        .finish(*first, Finished::Fake(Ok(result)))
        .await
        .unwrap();
    ok(
        &mut owner,
        Call::Revoke {
            key: RequestKey::generate(),
            from: source,
            to: target,
        },
    )
    .await;
    owner.close().await;
    let mut resumed = Owner::open(&db).await.unwrap();
    assert!(resumed.schedule().await.unwrap().is_none());
    let Reply::Plan { view, attempts, .. } = ok(&mut resumed, Call::Plan { plan }).await else {
        panic!()
    };
    assert!(view.done);
    assert_eq!(attempts.len(), 1);
    assert_eq!(view.tasks[1].state, TaskState::Failed);
    let Reply::Sessions { sessions } = resumed.state.sessions() else {
        panic!()
    };
    assert_eq!(sessions[1].queued, 0);
    resumed.state.validate().unwrap();
    resumed.close().await;
}

#[tokio::test]
async fn cancelled_backoff_withdraws_only_join_copies_and_never_loses_a_user_message() {
    let (_temp, db) = database();
    let mut owner = Owner::open(&db).await.unwrap();
    let (plan, source, target) = graph(&mut owner).await;
    let join = source_complete(&mut owner).await;
    let Reply::Sent { message } = ok(
        &mut owner,
        Call::Send {
            key: RequestKey::generate(),
            from: source,
            to: target,
            body: Text::new("independent").unwrap(),
        },
    )
    .await
    else {
        panic!()
    };
    owner
        .finish(join, Finished::Fake(Err(ProviderError::Unavailable)))
        .await
        .unwrap();
    owner.close().await;
    let mut owner = Owner::open(&db).await.unwrap();
    let Reply::Plan { view, .. } = ok(&mut owner, Call::Plan { plan }).await else {
        panic!()
    };
    assert_eq!(view.tasks[1].state, TaskState::Retrying);
    ok(
        &mut owner,
        Call::CancelPlan {
            key: RequestKey::generate(),
            plan,
            label: None,
        },
    )
    .await;
    assert!(owner.schedule().await.unwrap().is_none());
    let Reply::Sessions { sessions } = owner.state.sessions() else {
        panic!()
    };
    assert_eq!(sessions[1].queued, 1);
    let Reply::Delivery { delivery } = ok(&mut owner, Call::MessageStatus { message }).await else {
        panic!()
    };
    assert_eq!(delivery.state, DeliveryState::Queued);
    assert_eq!(delivery.attempts, 0);
    owner.state.validate().unwrap();
    owner.close().await;
}

#[test]
fn native_usage_requires_comparable_counters_and_observes_resets() {
    use superquinch_harness::{Basis, Usage};
    let cumulative = |input, output| {
        Some(Usage {
            basis: Basis::Cumulative,
            input: Some(input),
            output: Some(output),
        })
    };
    assert_eq!(schedule::usage(None, cumulative(0, 4)), Meter::default());
    assert_eq!(
        schedule::usage(cumulative(5, 1), cumulative(3, 8)),
        Meter::default()
    );
    assert_eq!(
        schedule::usage(cumulative(5, 1), cumulative(6, 2)),
        Meter {
            tokens: Some(2),
            cost_micros: None
        }
    );
}

#[tokio::test]
async fn resumed_turn_keeps_cumulative_baseline_across_native_binding() {
    use superquinch_harness::{Basis, Usage};
    use superquinch_protocol::{Activity, Harness, Observation};
    let (_tmp, db) = database();
    let mut owner = Owner::open(&db).await.unwrap();
    let profile = ProfileId::new("native").unwrap();
    // Skip executable preflight in this offline fixture but give registration
    // its own journaled command, just as the live owner does after preflight.
    let key = RequestKey::generate();
    let request = Call::Register {
        key,
        provider: Harness::Codex.name().to_owned(),
        profile: profile.clone(),
    };
    let mut next = owner.state.clone();
    let registered = next
        .bind(
            profile.clone(),
            policy::Binding {
                provider: Harness::Codex,
                policy: [5; 32],
            },
        )
        .unwrap();
    owner
        .commit(
            next,
            &key.to_string(),
            &fingerprint(&request).unwrap(),
            Record::Complete(&encode(&Outcome::Result(registered)).unwrap()),
        )
        .await
        .unwrap();
    let Reply::Created { session } = ok(
        &mut owner,
        Call::Create {
            key: RequestKey::generate(),
            profile,
            parent: None,
        },
    )
    .await
    else {
        panic!()
    };
    for (input, expected) in [(4, None), (10, Some(6))] {
        let spec = serde_json::from_value(
            json!({"tasks":[{"label":"native","session":session,"instruction":"inspect"}]}),
        )
        .unwrap();
        let Reply::Submitted { plan } = ok(
            &mut owner,
            Call::Submit {
                key: RequestKey::generate(),
                spec,
            },
        )
        .await
        else {
            panic!()
        };
        let work = owner.schedule().await.unwrap().unwrap();
        assert!(
            owner
                .observe(session, work.task, Effect::Bound("native1".into()))
                .await
                .unwrap()
        );
        let child = Activity::Child {
            id: "child1".into(),
            status: "running".into(),
        };
        let observed = Observation {
            usage: Some(Usage {
                basis: Basis::Cumulative,
                input: Some(input),
                output: Some(3),
            }),
            activity: vec![child.clone(), child],
            ..Observation::default()
        };
        owner
            .finish(
                *work,
                Finished::Native(
                    Box::new(observed),
                    Ok(crate::providers::End::Complete("done".into(), None)),
                ),
            )
            .await
            .unwrap();
        let Reply::Plan { view, .. } = ok(&mut owner, Call::Plan { plan }).await else {
            panic!()
        };
        assert_eq!(view.spent.tokens, expected);
        owner.close().await;
        owner = Owner::open(&db).await.unwrap();
    }
    let Reply::History { events, .. } = ok(
        &mut owner,
        Call::History {
            session: Some(session),
            after: 0,
            limit: 128,
        },
    )
    .await
    else {
        panic!()
    };
    assert_eq!(
        events
            .iter()
            .filter(|e| matches!(e.change, Change::NativeChild { .. }))
            .count(),
        2
    );
    let Reply::Sessions { sessions } = owner.state.sessions() else {
        panic!()
    };
    assert_eq!(sessions.len(), 1);
    owner.close().await;
}

#[tokio::test]
async fn cancellations_and_revocations_must_reduce_work_at_capacity() {
    let (_dir, db) = database();
    let mut owner = Owner::open(&db).await.unwrap();
    let (plan, from, to) = graph(&mut owner).await;
    for control in [
        Call::CancelPlan {
            key: RequestKey::generate(),
            plan,
            label: None,
        },
        Call::Revoke {
            key: RequestKey::generate(),
            from,
            to,
        },
        Call::Cancel {
            key: RequestKey::generate(),
            session: from,
        },
    ] {
        assert_eq!(
            revision_budget(REVISION_LIMIT, &control),
            RevisionBudget::ReductionOnly
        );
        let mut next = owner.state.clone();
        next.apply(control.clone()).unwrap();
        assert!(next.reduces(&owner.state));
        ok(&mut owner, control.clone()).await;
        let mut duplicate = owner.state.clone();
        duplicate.apply(control).unwrap();
        assert!(!duplicate.reduces(&owner.state));
    }
    owner.close().await;
}

#[tokio::test]
async fn rejected_claim_must_match_the_recorded_session_and_label() {
    // Preserve the receipt, dispatch count, checkpoint and plan ID. Both
    // owners and both labels exist, but only the first task was claimed.
    for (wrong_session, wrong_label) in [(false, false), (true, false), (false, true), (true, true)]
    {
        let (_dir, db) = database();
        let mut owner = Owner::open(&db).await.unwrap();
        let (_, source, other) = graph(&mut owner).await;
        let mut next = owner.state.clone();
        let crate::projection::Step::Run(step) = next.advance(now_ms()).unwrap() else {
            panic!("expected the source claim");
        };
        next.reject(step, -32004, now_ms()).unwrap();
        let mut changes = next.take_changes().unwrap();
        let Change::PlanRejectedStep { session, label, .. } = &mut changes[0] else {
            panic!("missing rejection");
        };
        assert_eq!(*session, source);
        assert_eq!(label, "source");
        if wrong_session {
            *session = other;
        }
        if wrong_label {
            *label = "join".into();
        }
        let events = changes
            .iter()
            .map(encode)
            .collect::<Result<Vec<_>>>()
            .unwrap();
        let id = format!("maintenance-{}", owner.revision + 1);
        owner
            .store
            .commit(Commit {
                expected_revision: owner.revision,
                key: &id,
                fingerprint: &Sha256::digest(id.as_bytes()),
                projection: &encode(&next).unwrap(),
                events: &events,
                outcome: Record::Complete(b"{}"),
            })
            .await
            .unwrap();
        owner.close().await;
        let opened = Owner::open(&db).await;
        if wrong_session || wrong_label {
            assert!(opened.is_err(), "replayed a rejection for the wrong task");
        } else {
            opened.unwrap().close().await;
        }
    }
}
