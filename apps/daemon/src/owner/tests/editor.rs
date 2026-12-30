mod team;

use super::*;
use std::{fs, os::unix::fs::PermissionsExt};
use superquinch_protocol::{EditorPrompt, EditorScope};

#[tokio::test]
async fn editor_attempt_survives_loss_once_and_replay_requires_current_authority() {
    let (data, db) = database();
    let (root, _) = database();
    let (managed, _) = database();
    let policy = data.path().join("workspaces.json");
    let root = root.path().canonicalize().unwrap();
    fs::write(
        &policy,
        serde_json::json!({"repositories":[{
            "name":"fixture","root":root,
            "managed_root":managed.path().canonicalize().unwrap(),"profiles":["dev"],
            "trusted":true,"checks":[],"elapsed_ms":900000,"max_corrections":1
        }]})
        .to_string(),
    )
    .unwrap();
    fs::set_permissions(&policy, fs::Permissions::from_mode(0o600)).unwrap();
    let mut owner = Owner::open(&db).await.unwrap();
    let (other, _) = setup(&mut owner).await;
    let scope = EditorScope {
        repository: ProfileId::new("fixture").unwrap(),
        profile: ProfileId::new("dev").unwrap(),
        team: None,
    };
    let create = Call::EditorNew {
        key: RequestKey::generate(),
        scope: scope.clone(),
        cwd: root.to_str().unwrap().into(),
        servers: Vec::new(),
    };
    let Reply::EditorReady { session, turns: 0 } = ok(&mut owner, create.clone()).await else {
        panic!("expected new session")
    };
    for call in [
        Call::Assign {
            key: RequestKey::generate(),
            session,
            instruction: Text::new("count").unwrap(),
        },
        Call::Grant {
            key: RequestKey::generate(),
            from: other,
            to: session,
            cross_profile: false,
            ttl_secs: 60,
        },
        Call::Create {
            key: RequestKey::generate(),
            profile: scope.profile.clone(),
            parent: Some(session),
        },
    ] {
        assert!(matches!(
            owner.handle(call).await.unwrap(),
            Outcome::Error(Fault { code: -32005, .. })
        ));
    }
    let task = TaskRef::generate();
    let run = Call::EditorRun {
        key: RequestKey::generate(),
        prompt: Box::new(EditorPrompt {
            scope: scope.clone(),
            session,
            task,
            text: Text::new("test recovery").unwrap(),
        }),
    };
    let history = Call::EditorHistory {
        scope,
        session,
        offset: 0,
    };
    let Admission::Run(_) = owner.admit(run.clone()).await.unwrap() else {
        panic!("expected reservation")
    };
    owner.close().await;
    for _ in 0..2 {
        let mut owner = Owner::open(&db).await.unwrap();
        assert!(matches!(
            owner.handle(run.clone()).await.unwrap(),
            Outcome::Error(Fault { code: -32011, .. })
        ));
        assert!(
            matches!(ok(&mut owner,history.clone()).await,Reply::EditorEntry{task:id,text,..} if id==task && text.as_str()=="test recovery")
        );
        assert_eq!(owner.state.pending().count(), 0);
        owner.close().await;
    }
    fs::remove_file(&policy).unwrap();
    let mut owner = Owner::open(&db).await.unwrap();
    for call in [history, run, create, Call::Result { task }] {
        assert!(matches!(
            owner.handle(call).await.unwrap(),
            Outcome::Error(Fault { code: -32005, .. })
        ));
    }
    owner.close().await;
}
