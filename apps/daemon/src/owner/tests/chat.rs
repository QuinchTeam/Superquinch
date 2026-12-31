use super::*;
use superquinch_protocol::{ChatState, ChatTarget};

fn spawn() -> ChatTarget {
    ChatTarget::Spawn {
        profile: ProfileId::new("dev").unwrap(),
    }
}

fn post(lead: Option<SessionRef>, targets: Vec<ChatTarget>, text: &str) -> Call {
    Call::ChatPost {
        step: None,
        title: None,
        scope: None,
        key: RequestKey::generate(),
        lead,
        targets,
        text: Some(Text::new(text).unwrap()),
    }
}

async fn open(path: &Path) -> Owner {
    let mut owner = Owner::open(path).await.unwrap();
    ok(
        &mut owner,
        Call::Register {
            key: RequestKey::generate(),
            provider: "fake".into(),
            profile: ProfileId::new("dev").unwrap(),
        },
    )
    .await;
    owner
}

async fn finish(owner: &mut Owner, work: Work) {
    owner
        .finish(
            work,
            Finished::Fake(Ok(TurnResult {
                output: Text::new("answer").unwrap(),
                acknowledged_through: None,
            })),
        )
        .await
        .unwrap();
}

#[tokio::test]
async fn one_chat_fans_out_and_routes_a_follow_up_after_the_current_turn() {
    let (_dir, db) = database();
    let mut owner = open(&db).await;
    let mut request = post(None, vec![spawn(), spawn()], "count");
    if let Call::ChatPost { title, .. } = &mut request {
        *title = Some(Text::new("Queue review").unwrap().try_into().unwrap());
    }
    let accepted = ok(&mut owner, request.clone()).await;
    assert_eq!(ok(&mut owner, request.clone()).await, accepted);
    let Reply::ChatAccepted {
        lead,
        ref sessions,
        offset: 0,
    } = accepted
    else {
        panic!()
    };
    let worker = sessions[1];
    assert_eq!(lead, sessions[0]);
    assert_ne!(worker, lead);
    let first = owner.schedule().await.unwrap().unwrap();
    let second = owner.schedule().await.unwrap().unwrap();
    assert_eq!((first.session, second.session), (lead, worker));
    ok(
        &mut owner,
        post(
            Some(lead),
            vec![ChatTarget::Member { session: worker }],
            "report",
        ),
    )
    .await;
    assert!(owner.schedule().await.unwrap().is_none());
    finish(&mut owner, *first).await;
    assert!(owner.schedule().await.unwrap().is_none());
    finish(&mut owner, *second).await;
    let follow = owner.schedule().await.unwrap().unwrap();
    assert_eq!(follow.session, worker);
    assert_eq!(follow.turn.task.instruction.as_str(), "report");
    let task = follow.task;
    finish(&mut owner, *follow).await;
    owner.close().await;

    let mut restored = Owner::open(&db).await.unwrap();
    assert_eq!(ok(&mut restored, request).await, accepted);
    let summaries = serde_json::to_value(ok(&mut restored, Call::Chats {}).await).unwrap();
    assert_eq!(summaries["chats"][0]["title"], "Queue review");
    assert!(!summaries.to_string().contains("count"));
    let mut changed = post(Some(lead), vec![member(worker)], "report");
    if let Call::ChatPost { title, .. } = &mut changed {
        *title = Some(Text::new("Another label").unwrap().try_into().unwrap());
    }
    rejected(&mut restored, changed).await;
    let Reply::ChatPage { posts, .. } =
        ok(&mut restored, Call::ChatHistory { lead, before: None }).await
    else {
        panic!()
    };
    assert_eq!(posts.len(), 2);
    assert_eq!(posts[1].deliveries[0].state, ChatState::Dispatched { task });
    assert!(
        matches!(ok(&mut restored, Call::Result{task}).await,Reply::Completed {output,..} if output.as_str()=="answer")
    );
    assert!(restored.schedule().await.unwrap().is_none());
}

fn member(session: SessionRef) -> ChatTarget {
    ChatTarget::Member { session }
}

#[tokio::test]
async fn chat_grants_are_single_use_and_bound_to_the_original_request_during_replay() {
    use crate::setup::project;
    use superquinch_ipc::DataDir;

    let (root, _) = database();
    let data = root.path().join("service");
    let db = data.join("state.sqlite3");
    let work = root.path().join("legacy");
    let home = root.path().join("home");
    for path in [&data, &home, &work] {
        DataDir::create_new(path).unwrap();
    }
    let mut config = tempfile::NamedTempFile::new_in(&data).unwrap();
    serde_json::to_writer(
        &mut config,
        &serde_json::json!({"profiles":[{
            "name":"dev","provider":"codex","home":home,"workspace":work,"trusted":true,
            "binary":root.path().join("never-launched"),"sha256":"a".repeat(64)
        }]}),
    )
    .unwrap();
    config
        .persist_noclobber(data.join("providers.json"))
        .unwrap();
    let profile = ProfileId::new("dev").unwrap();
    let binding = Profile::load(&data, &profile).unwrap().binding().unwrap();
    let mut owner = Owner::open(&db).await.unwrap();
    assert!(matches!(
        owner
            .register(RequestKey::generate(), profile, "codex".into(), binding)
            .await
            .unwrap(),
        Outcome::Result(Reply::Registered { .. })
    ));
    let scope = project::grant(&data, None).unwrap();
    let path = project::resolve(&data, &scope).unwrap();
    let other = project::grant(&data, Some(&work)).unwrap();
    let create = |key, scope| Call::ChatPost {
        step: None,
        key,
        lead: None,
        title: None,
        targets: vec![spawn()],
        text: None,
        scope: Some(scope),
    };
    let key = RequestKey::generate();
    let accepted = ok(&mut owner, create(key, scope)).await;
    let Reply::ChatAccepted { lead, .. } = accepted else {
        panic!()
    };
    rejected(&mut owner, create(key, other)).await;
    rejected(&mut owner, create(RequestKey::generate(), scope)).await;
    let mut follow = post(Some(lead), vec![member(lead)], "hello");
    if let Call::ChatPost { scope, .. } = &mut follow {
        *scope = Some(other);
    }
    rejected(&mut owner, follow).await;
    assert!(
        !serde_json::to_string(&owner.state)
            .unwrap()
            .contains("superquinch-chat-")
    );
    owner.close().await;

    // Restoring the database alone must allow history and receipt queries,
    // but cannot authorize a new turn against the original profile folder.
    std::fs::remove_dir(path).unwrap();
    let mut owner = Owner::open(&db).await.unwrap();
    assert_eq!(ok(&mut owner, create(key, scope)).await, accepted);
    assert_eq!(owner.state.chat_scope(lead), Some(scope));
    rejected(&mut owner, post(Some(lead), vec![member(lead)], "resume")).await;
    assert!(owner.schedule().await.unwrap().is_none());
    let mut edited = serde_json::to_value(&owner.state).unwrap();
    edited["chats"]["scopes"][lead.to_string()] = serde_json::json!(other);
    owner.state = serde_json::from_value(edited).unwrap();
    owner.state.validate().unwrap();
    assert!(owner.audit(&BTreeMap::new()).await.is_err());
    owner.close().await;
}

async fn create(owner: &mut Owner, size: usize) -> Vec<SessionRef> {
    let Reply::ChatAccepted { sessions, .. } = ok(
        owner,
        Call::ChatPost {
            step: None,
            title: None,
            scope: None,
            key: RequestKey::generate(),
            lead: None,
            targets: vec![spawn(); size],
            text: None,
        },
    )
    .await
    else {
        panic!()
    };
    sessions
}

async fn rejected(owner: &mut Owner, call: Call) {
    let previous = (
        owner.revision,
        owner.cursor,
        owner.state.sessions(),
        owner.state.chats(false),
    );
    let outcome = owner.handle(call).await.unwrap();
    assert!(matches!(outcome, Outcome::Error(_)), "{outcome:?}");
    assert_eq!(
        (
            owner.revision,
            owner.cursor,
            owner.state.sessions(),
            owner.state.chats(false)
        ),
        previous
    );
}

#[tokio::test]
async fn recipients_must_belong_to_the_chat_and_failed_batches_leave_no_partial_member() {
    let (_dir, db) = database();
    let mut owner = open(&db).await;
    let ids = create(&mut owner, 2).await;
    let lead = ids[0];
    let other = create(&mut owner, 1).await[0];
    for call in [
        post(None, vec![member(lead)], "new room"),
        post(Some(lead), vec![spawn(), member(other)], "cross-room"),
        post(
            Some(lead),
            vec![member(ids[1]), member(ids[1])],
            "duplicate",
        ),
        post(Some(lead), vec![member(lead)], "password=example"),
        post(Some(lead), vec![spawn()], "hidden\u{1b}sequence"),
        post(Some(lead), vec![spawn()], "direction\u{202e}sequence"),
        post(Some(lead), vec![spawn()], "Secret=example"),
        post(Some(lead), vec![spawn(); 7], "too many"),
        Call::Create {
            key: RequestKey::generate(),
            profile: ProfileId::new("dev").unwrap(),
            parent: Some(lead),
        },
        Call::Assign {
            key: RequestKey::generate(),
            session: lead,
            instruction: Text::new("outside chat").unwrap(),
        },
        Call::Grant {
            key: RequestKey::generate(),
            from: lead,
            to: ids[1],
            cross_profile: false,
            ttl_secs: 30,
        },
        Call::ChatHistory {
            lead,
            before: Some(2),
        },
        Call::ChatHistory {
            lead,
            before: Some(0),
        },
    ] {
        rejected(&mut owner, call).await;
    }
    assert!(owner.schedule().await.unwrap().is_none());
    owner.audit(&BTreeMap::new()).await.unwrap();
}

#[tokio::test]
async fn withdrawal_releases_one_slot_and_cancellation_revokes_remaining_queued_turns() {
    let (_dir, db) = database();
    let mut owner = open(&db).await;
    let room = create(&mut owner, 2).await;
    let (lead, worker) = (room[0], room[1]);
    for n in 0..8 {
        ok(
            &mut owner,
            post(Some(lead), vec![member(worker)], &format!("queued {n}")),
        )
        .await;
    }
    rejected(
        &mut owner,
        post(Some(lead), vec![member(lead), member(worker)], "overflow"),
    )
    .await;
    let withdraw = Call::ChatWithdraw {
        key: RequestKey::generate(),
        lead,
        offset: 1,
        session: worker,
    };
    let receipt = ok(&mut owner, withdraw.clone()).await;
    assert_eq!(ok(&mut owner, withdraw.clone()).await, receipt);
    ok(&mut owner, post(Some(lead), vec![member(worker)], "next")).await;
    let work = owner.schedule().await.unwrap().unwrap();
    assert_eq!(work.turn.task.instruction.as_str(), "queued 1");
    rejected(
        &mut owner,
        Call::ChatWithdraw {
            key: RequestKey::generate(),
            lead,
            offset: 2,
            session: worker,
        },
    )
    .await;
    finish(&mut owner, *work).await;
    ok(
        &mut owner,
        Call::Cancel {
            key: RequestKey::generate(),
            session: worker,
        },
    )
    .await;
    assert!(owner.schedule().await.unwrap().is_none());
    let Reply::ChatPage { posts, .. } =
        ok(&mut owner, Call::ChatHistory { lead, before: None }).await
    else {
        panic!()
    };
    assert!(
        posts
            .iter()
            .all(|p| p.deliveries[0].state == ChatState::Unsent)
    );
    owner.close().await;
    let mut restored = Owner::open(&db).await.unwrap();
    assert_eq!(ok(&mut restored, withdraw).await, receipt);
    let Reply::ChatPage { posts, .. } = ok(
        &mut restored,
        Call::ChatHistory {
            lead,
            before: Some(4),
        },
    )
    .await
    else {
        panic!()
    };
    assert_eq!(posts[1].deliveries[0].state, ChatState::Withdrawn);
    assert!(matches!(
        posts[2].deliveries[0].state,
        ChatState::Dispatched { .. }
    ));
    assert_eq!(posts[3].deliveries[0].state, ChatState::Unsent);
}

#[tokio::test]
async fn replay_rejects_edited_text_and_reassigned_dispatches() {
    let (_dir, db) = database();
    let mut owner = open(&db).await;
    let lead = create(&mut owner, 1).await[0];
    for text in ["first", "second"] {
        ok(&mut owner, post(Some(lead), vec![member(lead)], text)).await;
        let work = owner.schedule().await.unwrap().unwrap();
        finish(&mut owner, *work).await;
    }
    owner.audit(&BTreeMap::new()).await.unwrap();
    let saved = serde_json::to_value(&owner.state).unwrap();
    for edit in [false, true] {
        let mut altered = saved.clone();
        let posts = &mut altered["chats"]["rooms"][lead.to_string()];
        if edit {
            posts[1]["text"] = serde_json::json!("replaced");
        } else {
            let first = posts[1]["deliveries"].take();
            posts[1]["deliveries"] = posts[2]["deliveries"].take();
            posts[2]["deliveries"] = first;
        }
        owner.state = serde_json::from_value(altered).unwrap();
        owner.state.validate().unwrap();
        assert!(owner.audit(&BTreeMap::new()).await.is_err());
    }
}

#[tokio::test]
async fn pre_chat_checkpoint_reopens_without_requiring_a_dispatch_for_ordinary_work() {
    let (_dir, db) = database();
    let mut owner = Owner::open(&db).await.unwrap();
    let (session, task) = setup(&mut owner).await;
    let key = RequestKey::generate();
    let call = Call::Execute { key, session, task };
    let mut next = owner.state.clone();
    assert!(matches!(next.apply(call.clone()), Ok(Action::Start(_))));
    let events = next
        .take_changes()
        .unwrap()
        .iter()
        .map(encode)
        .collect::<Result<Vec<_>>>()
        .unwrap();
    let mut old = serde_json::to_value(next).unwrap();
    old.as_object_mut().unwrap().remove("chats");
    owner
        .store
        .commit(Commit {
            expected_revision: owner.revision,
            key: &key.to_string(),
            fingerprint: &fingerprint(&call).unwrap(),
            projection: &encode(&old).unwrap(),
            events: &events,
            outcome: Record::Begin,
        })
        .await
        .unwrap();
    owner.close().await;

    let mut owner = Owner::open(&db).await.unwrap();
    assert!(
        matches!(ok(&mut owner, Call::Chats {}).await, Reply::Chats { chats } if chats.is_empty())
    );
    assert!(matches!(
        owner.handle(call).await.unwrap(),
        Outcome::Error(Fault { code: -32011, .. })
    ));
    ok(&mut owner, post(None, vec![spawn()], "count")).await;
    let work = owner.schedule().await.unwrap().unwrap();
    finish(&mut owner, *work).await;
    owner.audit(&BTreeMap::new()).await.unwrap();
}

#[tokio::test]
async fn replay_keeps_the_receipt_on_the_dispatched_post_when_another_was_unsent() {
    let (_dir, db) = database();
    let mut owner = open(&db).await;
    let lead = create(&mut owner, 1).await[0];
    // Both posts precede the sole assignment in the journal. Checking task
    // order alone cannot tell which of their instructions actually ran.
    for text in ["first", "second"] {
        ok(&mut owner, post(Some(lead), vec![member(lead)], text)).await;
    }
    let work = owner.schedule().await.unwrap().unwrap();
    assert_eq!(work.turn.task.instruction.as_str(), "first");
    finish(&mut owner, *work).await;
    owner.close().await;
    let mut owner = Owner::open(&db).await.unwrap();
    let mut altered = serde_json::to_value(&owner.state).unwrap();
    let room = &mut altered["chats"]["rooms"][lead.to_string()];
    let sent = room[1]["deliveries"][0]["state"].take();
    room[1]["deliveries"][0]["state"] = room[2]["deliveries"][0]["state"].take();
    room[2]["deliveries"][0]["state"] = sent;
    owner.state = serde_json::from_value(altered).unwrap();
    owner.state.validate().unwrap();
    assert!(owner.audit(&BTreeMap::new()).await.is_err());
}

#[test]
fn manual_native_turn_waits_for_chat_and_chat_waits_for_manual_native_turn() {
    let mut state = Projection::default();
    let profile = ProfileId::new("native").unwrap();
    state
        .bind(
            profile.clone(),
            policy::Binding {
                provider: Harness::Antigravity,
                policy: [5; 32],
            },
        )
        .unwrap();
    let Action::Complete(Reply::Created { session }) = state
        .apply(Call::Create {
            key: RequestKey::generate(),
            profile: profile.clone(),
            parent: None,
        })
        .unwrap()
    else {
        panic!()
    };
    let Action::Complete(Reply::Assigned { task }) = state
        .apply(Call::Assign {
            key: RequestKey::generate(),
            session,
            instruction: Text::new("manual").unwrap(),
        })
        .unwrap()
    else {
        panic!()
    };
    let manual = Call::Execute {
        key: RequestKey::generate(),
        session,
        task,
    };
    let Action::Complete(Reply::ChatAccepted { lead, .. }) = state
        .apply(post(None, vec![ChatTarget::Spawn { profile }], "chat"))
        .unwrap()
    else {
        panic!()
    };
    let chat = state
        .dispatch_chat(state.next_chat().unwrap(), RequestKey::generate(), now_ms())
        .unwrap();
    assert!(matches!(state.apply(manual.clone()), Err(error) if error.code == -32009));
    state
        .finish_provider(
            &chat,
            Default::default(),
            Ok(crate::providers::End::Interrupted),
        )
        .unwrap();
    assert!(matches!(state.apply(manual), Ok(Action::Start(_))));
    state
        .apply(post(Some(lead), vec![member(lead)], "next"))
        .unwrap();
    assert!(state.next_chat().is_none());
}

#[tokio::test]
async fn plan_first_authorizes_only_the_lead_and_idle_workers_survive_replay() {
    let (_dir, db) = database();
    let mut owner = open(&db).await;
    let idle = ChatTarget::Join {
        profile: ProfileId::new("dev").unwrap(),
    };
    rejected(&mut owner, post(None, vec![idle.clone()], "no lead")).await;
    rejected(
        &mut owner,
        post(None, vec![spawn(), idle.clone(), spawn()], "ambiguous"),
    )
    .await;
    let proposal = post(
        None,
        vec![spawn(), idle.clone(), idle.clone()],
        "plan the work",
    );
    let accepted = ok(&mut owner, proposal.clone()).await;
    let Reply::ChatAccepted {
        lead, ref sessions, ..
    } = accepted
    else {
        panic!()
    };
    assert_eq!(sessions.len(), 3);
    rejected(&mut owner, post(Some(lead), vec![idle], "another")).await;
    let work = owner.schedule().await.unwrap().unwrap();
    assert_eq!(work.session, lead);
    finish(&mut owner, *work).await;
    assert!(owner.schedule().await.unwrap().is_none());
    owner.close().await;
    let mut owner = Owner::open(&db).await.unwrap();
    assert_eq!(ok(&mut owner, proposal).await, accepted);
    assert!(owner.schedule().await.unwrap().is_none());
    let Reply::ChatPage { posts, .. } =
        ok(&mut owner, Call::ChatHistory { lead, before: None }).await
    else {
        panic!()
    };
    assert!(
        posts[0].deliveries[1..]
            .iter()
            .all(|d| d.state == ChatState::Added)
    );
    ok(
        &mut owner,
        post(
            Some(lead),
            vec![member(sessions[2])],
            "review this assignment",
        ),
    )
    .await;
    let work = owner.schedule().await.unwrap().unwrap();
    assert_eq!(work.session, sessions[2]);
    assert_eq!(
        work.turn.task.instruction.as_str(),
        "review this assignment"
    );
    finish(&mut owner, *work).await;
    assert!(owner.schedule().await.unwrap().is_none());
}
