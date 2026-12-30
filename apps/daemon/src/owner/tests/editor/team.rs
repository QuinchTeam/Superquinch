use super::*;
use serde_json::{Value, json};
use superquinch_protocol::{PlanRef, TaskState};

struct Fixture {
    _store: TempDir,
    root: TempDir,
    _managed: TempDir,
    db: PathBuf,
    file: PathBuf,
    scope: EditorScope,
}

fn save(path: &Path, config: &Value) {
    fs::write(path, config.to_string()).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o600)).unwrap();
}

fn definition() -> Value {
    json!({"teams":[{
        "name":"review", "repository":"fixture",
        "roles":[{"label":"logic","profile":"dev","brief":"Check behavior."},
                 {"label":"tests","profile":"other","brief":"Find missing tests."}],
        "parallel":2, "elapsed_ms":60000, "allow_unmetered":false
    }]})
}

impl Fixture {
    async fn new() -> (Self, Owner) {
        let (data, db) = database();
        let (root, _) = database();
        let (managed, _) = database();
        save(
            &data.path().join("workspaces.json"),
            &json!({"repositories":[{
                "name":"fixture", "profiles":["dev","other"], "trusted":true,
                "root":root.path().canonicalize().unwrap(),
                "managed_root":managed.path().canonicalize().unwrap(),
                "checks":[], "elapsed_ms":900000, "max_corrections":1
            }]}),
        );
        let file = data.path().join("teams.json");
        save(&file, &definition());
        let mut owner = Owner::open(&db).await.unwrap();
        for label in ["dev", "other"] {
            ok(
                &mut owner,
                Call::Register {
                    key: RequestKey::generate(),
                    provider: "fake".into(),
                    profile: ProfileId::new(label).unwrap(),
                },
            )
            .await;
        }
        let scope = EditorScope {
            repository: ProfileId::new("fixture").unwrap(),
            profile: ProfileId::new("dev").unwrap(),
            team: Some(ProfileId::new("review").unwrap()),
        };
        (
            Self {
                _store: data,
                root,
                _managed: managed,
                db,
                file,
                scope,
            },
            owner,
        )
    }

    fn create(&self) -> Call {
        Call::EditorNew {
            key: RequestKey::generate(),
            scope: self.scope.clone(),
            cwd: self
                .root
                .path()
                .canonicalize()
                .unwrap()
                .to_str()
                .unwrap()
                .into(),
            servers: vec![],
        }
    }

    fn submit(&self, session: SessionRef, text: &str) -> Call {
        Call::EditorSubmit {
            key: RequestKey::generate(),
            scope: self.scope.clone(),
            session,
            text: Text::new(text).unwrap(),
        }
    }

    async fn start(&self, owner: &mut Owner) -> (Call, SessionRef, PlanRef) {
        let create = self.create();
        let ready = ok(owner, create.clone()).await;
        let Reply::EditorReady { session, turns: 0 } = ready else {
            panic!()
        };
        assert_eq!(ok(owner, create).await, ready);
        let call = self.submit(session, "Read the diff.");
        let receipt = ok(owner, call.clone()).await;
        let Reply::Submitted { plan } = receipt else {
            panic!()
        };
        assert_eq!(ok(owner, call.clone()).await, receipt);
        (call, session, plan)
    }

    fn view(&self, session: SessionRef, plan: PlanRef) -> Call {
        Call::EditorPlan {
            scope: self.scope.clone(),
            session,
            plan,
        }
    }
}

async fn rejected(owner: &mut Owner, call: Call, expected: i32) {
    let before = owner.revision;
    let outcome = owner.handle(call).await.unwrap();
    assert!(
        matches!(&outcome, Outcome::Error(fault) if fault.code == expected),
        "{outcome:?}"
    );
    assert_eq!(before, owner.revision);
}

#[tokio::test]
async fn every_member_is_private_and_one_receipt_survives_partial_dispatch() {
    let (f, mut owner) = Fixture::new().await;
    let (submit, lead, plan) = f.start(&mut owner).await;
    rejected(&mut owner, f.submit(lead, "Competing work"), -32009).await;
    let first = owner.schedule().await.unwrap().unwrap();
    let second = owner.schedule().await.unwrap().unwrap();
    assert!(owner.schedule().await.unwrap().is_none());
    assert_eq!(first.session, lead);
    assert_ne!(first.session, second.session);
    assert_eq!(
        first.context.as_ref().unwrap().as_str(),
        "Check behavior.\n\nRead the diff."
    );
    assert_eq!(
        second.context.as_ref().unwrap().as_str(),
        "Find missing tests.\n\nRead the diff."
    );
    let other = second.session;
    let task = first.task;
    let outcome = owner
        .finish(
            *first,
            Finished::Fake(Ok(TurnResult {
                output: Text::new("recorded once").unwrap(),
                acknowledged_through: None,
            })),
        )
        .await
        .unwrap();
    drop(second);
    owner.close().await;
    let mut owner = Owner::open(&f.db).await.unwrap();
    assert_eq!(
        ok(&mut owner, submit.clone()).await,
        Reply::Submitted { plan }
    );
    assert!(owner.schedule().await.unwrap().is_none());
    let Reply::Plan { view, attempts, .. } = ok(&mut owner, f.view(lead, plan)).await else {
        panic!()
    };
    assert!(view.done);
    assert_eq!(attempts.len(), 2);
    assert_eq!(view.tasks[0].state, TaskState::Completed);
    assert_eq!(view.tasks[1].state, TaskState::Uncertain);
    rejected(
        &mut owner,
        f.submit(lead, "Cannot use a disconnected role"),
        -32004,
    )
    .await;
    assert_eq!(owner.handle(Call::Result { task }).await.unwrap(), outcome);
    let history = Call::EditorHistory {
        scope: f.scope.clone(),
        session: lead,
        offset: 0,
    };
    assert!(
        matches!(ok(&mut owner,history.clone()).await,Reply::EditorObjective{plan:id,text,..}
              if id==plan && text.as_str()=="Read the diff.")
    );
    for session in [lead, other] {
        rejected(
            &mut owner,
            Call::MemoryBind {
                key: RequestKey::generate(),
                session,
                space: superquinch_protocol::Space::default(),
            },
            -32005,
        )
        .await;
        rejected(
            &mut owner,
            Call::Assign {
                key: RequestKey::generate(),
                session,
                instruction: Text::new("count").unwrap(),
            },
            -32005,
        )
        .await;
        rejected(
            &mut owner,
            Call::Submit {
                key: RequestKey::generate(),
                spec: serde_json::from_value(json!({"tasks":[
                    {"label":"override","session":session,"instruction":"count"}
                ]}))
                .unwrap(),
            },
            -32005,
        )
        .await;
    }
    rejected(&mut owner, f.view(other, plan), -32005).await;
    rejected(&mut owner, f.view(lead, PlanRef::generate()), -32005).await;
    rejected(
        &mut owner,
        Call::EditorRun {
            key: RequestKey::generate(),
            prompt: Box::new(EditorPrompt {
                session: lead,
                scope: f.scope.clone(),
                task: TaskRef::generate(),
                text: Text::new("direct").unwrap(),
            }),
        },
        -32005,
    )
    .await;
    let mut policy = definition();
    policy["teams"][0]["roles"][1]["brief"] = json!("Changed.");
    save(&f.file, &policy);
    for call in [submit, history, f.view(lead, plan), Call::Result { task }] {
        rejected(&mut owner, call, -32005).await;
    }
    owner.close().await;
}

#[tokio::test]
async fn queued_team_rechecks_policy_before_launch_and_never_donates_inputs() {
    let (f, mut owner) = Fixture::new().await;
    let (_, lead, plan) = f.start(&mut owner).await;
    owner.close().await;
    fs::remove_file(&f.file).unwrap();
    let mut owner = Owner::open(&f.db).await.unwrap();
    assert!(owner.schedule().await.unwrap().is_none());
    let Reply::Plan { view, attempts, .. } = ok(&mut owner, Call::Plan { plan }).await else {
        panic!()
    };
    assert!(view.done && attempts.is_empty());
    assert!(
        view.tasks
            .iter()
            .all(|node| node.state == TaskState::Failed)
    );
    save(&f.file, &definition());
    let Reply::Submitted { plan } = ok(&mut owner, f.submit(lead, "Next")).await else {
        panic!()
    };
    let next = owner.schedule().await.unwrap().unwrap();
    assert!(next.turn.inbox.is_empty());
    assert_eq!(
        next.context.as_ref().unwrap().as_str(),
        "Check behavior.\n\nNext"
    );
    ok(
        &mut owner,
        Call::CancelPlan {
            key: RequestKey::generate(),
            plan,
            label: None,
        },
    )
    .await;
    assert_eq!(owner.cancellations(), [next.task]);
    assert!(owner.schedule().await.unwrap().is_none());
    owner.close().await;
    Owner::open(&f.db).await.unwrap().close().await;
}

#[tokio::test]
async fn policy_and_objective_validation_precede_every_mutation() {
    let (f, mut owner) = Fixture::new().await;
    for (pointer, invalid) in [
        ("/teams/0/roles/0/profile", json!("other")),
        ("/teams/0/roles/1/label", json!("logic")),
        ("/teams/0/roles/1/profile", json!("unregistered")),
        ("/teams/0/roles/1/brief", json!("x".repeat(513))),
        ("/teams/0/parallel", json!(0)),
        ("/teams/0/parallel", json!(3)),
        ("/teams/0/elapsed_ms", json!(0)),
        ("/teams/0/repository", json!("different")),
    ] {
        let mut policy = definition();
        *policy.pointer_mut(pointer).unwrap() = invalid;
        save(&f.file, &policy);
        rejected(&mut owner, f.create(), -32005).await;
    }
    save(&f.file, &definition());
    let Reply::EditorReady { session, .. } = ok(&mut owner, f.create()).await else {
        panic!()
    };
    rejected(&mut owner, f.submit(session, "/mcp run {}"), -32005).await;
    rejected(&mut owner, f.submit(session, &"x".repeat(4096)), -32602).await;
    let mut call = f.submit(session, "Run once");
    ok(&mut owner, call.clone()).await;
    let Call::EditorSubmit { text, .. } = &mut call else {
        panic!()
    };
    *text = Text::new("Replacement").unwrap();
    rejected(&mut owner, call, -32010).await;
    owner.close().await;
}

#[tokio::test]
async fn audit_checks_the_order_and_content_of_team_objectives() {
    let (f, mut owner) = Fixture::new().await;
    let (_, lead, first) = f.start(&mut owner).await;
    ok(
        &mut owner,
        Call::CancelPlan {
            key: RequestKey::generate(),
            plan: first,
            label: None,
        },
    )
    .await;
    ok(&mut owner, f.submit(lead, "Second objective")).await;
    owner.audit(&BTreeMap::new()).await.unwrap();
    let original = serde_json::to_value(&owner.state).unwrap();
    let lead = lead.to_string();
    for tamper_order in [false, true] {
        let mut snapshot = original.clone();
        let objectives = snapshot["editors"][&lead]["team"]["objectives"]
            .as_array_mut()
            .unwrap();
        if tamper_order {
            objectives.swap(0, 1);
        } else {
            objectives[1]["text"] = json!("Different objective");
        }
        owner.state = serde_json::from_value(snapshot).unwrap();
        assert!(owner.state.validate().is_err() || owner.audit(&BTreeMap::new()).await.is_err());
    }
    owner.close().await;
}

#[tokio::test]
async fn team_cannot_inherit_a_profile_memory_subject_on_restore() {
    let (f, mut owner) = Fixture::new().await;
    let (_, lead, _) = f.start(&mut owner).await;
    let mut snapshot = serde_json::to_value(&owner.state).unwrap();
    snapshot["memory"]["subjects"][lead.to_string()] = json!({"profile":"dev","space":{}});
    let restored: Projection = serde_json::from_value(snapshot).unwrap();
    assert!(restored.validate().is_err());
    owner.close().await;
}

#[tokio::test]
async fn exhausted_plan_store_rejects_new_teams_before_allocating_sessions() {
    let (f, mut owner) = Fixture::new().await;
    let Reply::EditorReady { session, .. } = ok(&mut owner, f.create()).await else {
        panic!()
    };
    for _ in 0..16 {
        let Reply::Submitted { plan } = ok(&mut owner, f.submit(session, "Check")).await else {
            panic!()
        };
        ok(
            &mut owner,
            Call::CancelPlan {
                key: RequestKey::generate(),
                plan,
                label: None,
            },
        )
        .await;
    }
    owner.close().await;
    let mut owner = Owner::open(&f.db).await.unwrap();
    rejected(&mut owner, f.submit(session, "Another"), -32006).await;
    rejected(&mut owner, f.create(), -32006).await;
    assert!(
        matches!(ok(&mut owner,Call::Sessions{}).await,Reply::Sessions{sessions} if sessions.len()==2)
    );
    owner.close().await;
}

#[tokio::test]
async fn transcript_order_matches_dispatch_even_for_prior_single_session_threads() {
    let (mut f, mut owner) = Fixture::new().await;
    f.scope.team = None;
    let Reply::EditorReady { session, .. } = ok(&mut owner, f.create()).await else {
        panic!()
    };
    for text in ["first", "second"] {
        let call = Call::EditorRun {
            key: RequestKey::generate(),
            prompt: Box::new(EditorPrompt {
                session,
                scope: f.scope.clone(),
                text: Text::new(text).unwrap(),
                task: TaskRef::generate(),
            }),
        };
        let Admission::Run(work) = owner.admit(call).await.unwrap() else {
            panic!()
        };
        owner
            .finish(
                *work,
                Finished::Fake(Ok(TurnResult {
                    output: Text::new("done").unwrap(),
                    acknowledged_through: None,
                })),
            )
            .await
            .unwrap();
    }
    owner.audit(&BTreeMap::new()).await.unwrap();
    let mut snapshot = serde_json::to_value(&owner.state).unwrap();
    let thread = &mut snapshot["editors"][session.to_string()];
    assert!(thread.get("team").is_none());
    assert!(thread["scope"].get("team").is_none());
    thread["entries"].as_array_mut().unwrap().swap(0, 1);
    owner.state = serde_json::from_value(snapshot).unwrap();
    assert!(owner.audit(&BTreeMap::new()).await.is_err());
    owner.close().await;
}

#[tokio::test]
async fn team_policy_requires_named_fields_at_each_level() {
    let (f, mut owner) = Fixture::new().await;
    let mut role_list = definition();
    role_list["teams"][0]["roles"][0] = json!(["logic", "dev", "Check behavior."]);
    let roles = definition()["teams"][0]["roles"].clone();
    let team_list = json!({"teams":[["fixture","review",roles,2,60000,false]]});
    let inventory = json!([definition()["teams"]]);
    for value in [role_list, team_list, inventory] {
        save(&f.file, &value);
        rejected(&mut owner, f.create(), -32005).await;
    }
    owner.close().await;
}
