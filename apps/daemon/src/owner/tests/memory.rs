use super::*;
use superquinch_protocol::{Kind, Scope, Space};

const PRIVATE: &str = "zirconium operating constraint";

async fn stored(owner: &mut Owner) -> (SessionRef, Call, u64) {
    let (session, _) = setup(owner).await;
    ok(
        owner,
        Call::MemoryBind {
            key: RequestKey::generate(),
            session,
            space: Space::default(),
        },
    )
    .await;
    let request = Call::Remember {
        key: RequestKey::generate(),
        session,
        task: None,
        scope: Scope::Session,
        kind: Kind::Decision,
        source: "review-18".into(),
        body: Text::new(PRIVATE).unwrap(),
        ttl_secs: 7200,
    };
    let Reply::Remembered { expires_at, .. } = ok(owner, request.clone()).await else {
        panic!()
    };
    (session, request, expires_at)
}

#[tokio::test]
async fn replay_rejects_reassigning_a_fact_to_a_different_partition() {
    let (_temp, db) = database();
    let mut owner = Owner::open(&db).await.unwrap();
    let (_, request, _) = stored(&mut owner).await;
    let Reply::Remembered { fact, .. } = ok(&mut owner, request).await else {
        unreachable!()
    };
    let Reply::Created { session } = ok(
        &mut owner,
        Call::Create {
            key: RequestKey::generate(),
            profile: ProfileId::new("dev").unwrap(),
            parent: None,
        },
    )
    .await
    else {
        unreachable!()
    };
    ok(
        &mut owner,
        Call::MemoryBind {
            key: RequestKey::generate(),
            session,
            space: Space {
                organization: Some("other".into()),
                ..Space::default()
            },
        },
    )
    .await;
    owner.audit(&BTreeMap::new()).await.unwrap();
    let mut snapshot = serde_json::to_value(&owner.state).unwrap();
    snapshot["memory"]["facts"][fact.to_string()]["info"]["owner"] = serde_json::json!(session);
    owner.state = serde_json::from_value(snapshot).unwrap();
    owner.state.validate().unwrap();
    assert!(owner.audit(&BTreeMap::new()).await.is_err());
    owner.close().await;
}

#[tokio::test]
async fn expired_catalog_and_old_receipts_do_not_restore_the_body() {
    let (_temp, db) = database();
    let mut owner = Owner::open(&db).await.unwrap();
    let (session, request, end) = stored(&mut owner).await;
    let first = ok(&mut owner, request.clone()).await;
    let Reply::Remembered { fact, .. } = first else {
        panic!()
    };
    ok(
        &mut owner,
        Call::Compact {
            key: RequestKey::generate(),
            session,
            task: None,
            facts: vec![fact],
            max_bytes: 2048,
            ttl_secs: 8000,
        },
    )
    .await;
    let snapshot = owner.store.load().await.unwrap().unwrap();
    assert!(
        !String::from_utf8(snapshot.projection)
            .unwrap()
            .contains(PRIVATE)
    );
    let receipt = owner
        .store
        .lookup(&request.key().unwrap().to_string())
        .await
        .unwrap()
        .unwrap();
    assert!(
        !String::from_utf8(receipt.response.unwrap())
            .unwrap()
            .contains(PRIVATE)
    );
    assert_eq!(owner.state.memory.expiry(), Some(end));
    let mut candidate = owner.state.clone();
    assert!(!candidate.expire_memory(end - 1));
    assert!(candidate.expire_memory(end));
    // Simulate an interrupted erase before durable commit.
    drop(candidate);
    assert_eq!(owner.store.memory_ids().await.unwrap().len(), 2);
    let mut candidate = owner.state.clone();
    assert!(candidate.expire_memory(end));
    let release = Call::Forget {
        key: RequestKey::generate(),
        session,
        fact,
    };
    let result = encode(&Outcome::Result(Reply::Forgotten { fact })).unwrap();
    owner
        .commit(
            candidate,
            &release.key().unwrap().to_string(),
            &fingerprint(&release).unwrap(),
            Record::Complete(&result),
        )
        .await
        .unwrap();
    owner.close().await;

    let mut recovered = Owner::open(&db).await.unwrap();
    assert_eq!(ok(&mut recovered, request).await, first);
    assert_eq!(
        ok(
            &mut recovered,
            Call::Reindex {
                key: RequestKey::generate()
            }
        )
        .await,
        Reply::Reindexed { facts: 0 }
    );
    assert!(recovered.store.memory_ids().await.unwrap().is_empty());
    let Reply::Recalled { packet } = ok(
        &mut recovered,
        Call::Recall {
            session,
            task: None,
            query: "zirconium".into(),
            budget: Default::default(),
        },
    )
    .await
    else {
        panic!()
    };
    assert!(packet.ids.is_empty());
    assert!(packet.text.is_empty());
    recovered.close().await;
}

#[tokio::test]
async fn task_cancellation_retires_working_memory_in_the_same_commit() {
    let (_temp, db) = database();
    let mut owner = Owner::open(&db).await.unwrap();
    let (session, task) = setup(&mut owner).await;
    ok(
        &mut owner,
        Call::MemoryBind {
            key: RequestKey::generate(),
            session,
            space: Space::default(),
        },
    )
    .await;
    let Reply::Remembered { fact, .. } = ok(
        &mut owner,
        Call::Remember {
            key: RequestKey::generate(),
            session,
            task: Some(task),
            scope: Scope::Temporary,
            kind: Kind::Progress,
            source: "draft".into(),
            body: Text::new(PRIVATE).unwrap(),
            ttl_secs: 1200,
        },
    )
    .await
    else {
        panic!()
    };
    ok(
        &mut owner,
        Call::Attach {
            key: RequestKey::generate(),
            session,
            task,
            facts: vec![fact],
            budget: Default::default(),
        },
    )
    .await;
    ok(
        &mut owner,
        Call::Cancel {
            key: RequestKey::generate(),
            session,
        },
    )
    .await;
    assert!(owner.store.memory_ids().await.unwrap().is_empty());
    owner.close().await;
    let restored = Owner::open(&db).await.unwrap();
    assert!(restored.state.memory.ids().is_empty());
    restored.close().await;
}

#[tokio::test]
async fn rebuilt_search_index_cannot_hide_a_changed_private_body() {
    use superquinch_storage::MemoryChange;
    let (_temp, db) = database();
    let mut owner = Owner::open(&db).await.unwrap();
    stored(&mut owner).await;
    let id = owner.state.memory.ids().pop().unwrap();
    let key = format!("maintenance-{}", owner.revision + 1);
    owner
        .store
        .commit_with_memory(
            Commit {
                expected_revision: owner.revision,
                key: &key,
                fingerprint: &Sha256::digest(key.as_bytes()),
                projection: &encode(&owner.state).unwrap(),
                events: &[],
                outcome: Record::Complete(b"{}"),
            },
            &[
                MemoryChange::Delete { id: id.clone() },
                MemoryChange::Put {
                    id,
                    body: "substituted".into(),
                },
                MemoryChange::Rebuild,
            ],
        )
        .await
        .unwrap();
    owner.close().await;
    let Err(error) = Owner::open(&db).await else {
        panic!("admitted mismatched body")
    };
    assert!(!error.to_string().contains("substituted"));
}
