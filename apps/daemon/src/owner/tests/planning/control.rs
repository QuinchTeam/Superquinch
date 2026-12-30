use super::*;
use superquinch_protocol::PlanGuard;

fn change(plan: PlanRef, revision: u16, paused: bool, guard: Option<PlanGuard>) -> Call {
    Call::ControlPlan {
        key: RequestKey::generate(),
        plan,
        revision,
        paused,
        guard,
    }
}

async fn stale(owner: &mut Owner, call: Call) {
    let head = (owner.revision, owner.cursor);
    assert!(matches!(
        owner.handle(call).await.unwrap(),
        Outcome::Error(Fault { code: -32009, .. })
    ));
    assert_eq!((owner.revision, owner.cursor), head);
}

#[tokio::test]
async fn controls_verify_membership_and_prior_revision_but_replay_the_original_receipt() {
    let (_temp, db) = database();
    let mut owner = Owner::open(&db).await.unwrap();
    let (plan, session, _) = graph(&mut owner).await;
    let cursor = owner.cursor;
    let guard = PlanGuard { session, cursor };
    for wrong in [
        PlanGuard {
            cursor: cursor - 1,
            ..guard
        },
        PlanGuard {
            session: SessionRef::generate(),
            ..guard
        },
    ] {
        stale(&mut owner, change(plan, 0, true, Some(wrong))).await;
    }
    let pause = change(plan, 0, true, Some(guard));
    let receipt = ok(&mut owner, pause.clone()).await;
    assert!(matches!(
        receipt,
        Reply::PlanControlled {
            paused: true,
            revision: 1,
            ..
        }
    ));
    stale(&mut owner, change(plan, 1, false, Some(guard))).await;
    let next = PlanGuard {
        session,
        cursor: owner.cursor,
    };
    let resume = change(plan, 1, false, Some(next));
    let resumed = ok(&mut owner, resume.clone()).await;
    ok(&mut owner, change(plan, 2, true, None)).await;
    owner.close().await;

    let mut owner = Owner::open(&db).await.unwrap();
    let head = (owner.revision, owner.cursor);
    assert_eq!(ok(&mut owner, pause).await, receipt);
    assert_eq!(ok(&mut owner, resume).await, resumed);
    stale(&mut owner, change(plan, 1, false, None)).await;
    for _ in 0..3 {
        assert!(owner.schedule().await.unwrap().is_none());
    }
    assert_eq!((owner.revision, owner.cursor), head);
    assert!(owner.cancellations().is_empty());
    assert!(owner.wake().is_some());
    let Reply::Plan { view, attempts, .. } = ok(&mut owner, Call::Plan { plan }).await else {
        panic!()
    };
    assert!(attempts.is_empty());
    let control = view.control.unwrap();
    assert!(control.paused && control.can_change);
    assert_eq!(control.revision, 3);
    owner.close().await;
}

#[tokio::test]
async fn replay_rejects_extra_controls_even_when_the_final_state_is_unchanged() {
    let (_dir, db) = database();
    let mut owner = Owner::open(&db).await.unwrap();
    let (plan, _, _) = graph(&mut owner).await;
    ok(&mut owner, change(plan, 0, true, None)).await;
    owner.audit(&BTreeMap::new()).await.unwrap();
    // The modified projection is a valid decision sequence but no durable
    // request or journal event accounts for the last resume and pause.
    owner.state.apply(change(plan, 1, false, None)).unwrap();
    owner.state.apply(change(plan, 2, true, None)).unwrap();
    owner.state.take_changes().unwrap();
    owner.state.validate().unwrap();
    assert!(owner.audit(&BTreeMap::new()).await.is_err());
    owner.close().await;
}

#[tokio::test]
async fn admission_receipt_binds_the_original_instructions() {
    let (_dir, db) = database();
    let mut owner = Owner::open(&db).await.unwrap();
    let (plan, _, _) = graph(&mut owner).await;
    let mut data = serde_json::to_value(&owner.state).unwrap();
    let instruction =
        &mut data["plans"][plan.to_string()]["plan"]["spec"]["tasks"][0]["instruction"];
    assert_eq!(*instruction, json!("count"));
    *instruction = json!("different");
    owner.state = serde_json::from_value(data).unwrap();
    owner.state.validate().unwrap();
    assert!(owner.audit(&BTreeMap::new()).await.is_err());
    owner.close().await;
}

#[tokio::test]
async fn an_admitted_plan_keeps_its_control_budget_after_the_last_ordinary_revision() {
    let (_dir, db) = database();
    let mut owner = Owner::open(&db).await.unwrap();
    let (plan, session, _) = graph(&mut owner).await;
    let assign = Call::Assign {
        key: RequestKey::generate(),
        session,
        instruction: Text::new("count").unwrap(),
    };
    assert_eq!(
        revision_budget(REVISION_LIMIT - 1, &assign),
        RevisionBudget::Available
    );
    for revision in 0..64 {
        let at = REVISION_LIMIT + u64::from(revision);
        let pause = revision % 2 == 0;
        let decision = change(plan, revision, pause, None);
        assert_eq!(revision_budget(at, &assign), RevisionBudget::Exhausted);
        assert_eq!(revision_budget(at, &decision), RevisionBudget::Available);
        ok(&mut owner, decision).await;
        stale(&mut owner, change(plan, revision + 1, pause, None)).await;
    }
    stale(&mut owner, change(plan, 64, true, None)).await;
    let Reply::Plan { view, .. } = ok(&mut owner, Call::Plan { plan }).await else {
        panic!()
    };
    assert!(!view.control.unwrap().paused);
    assert!(owner.schedule().await.unwrap().is_some());
    owner.close().await;
    Owner::open(&db).await.unwrap().close().await;
}
