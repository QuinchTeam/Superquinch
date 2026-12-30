use super::*;
use std::{fs, os::unix::fs::PermissionsExt};

#[tokio::test]
async fn interrupted_reservation_stays_uncertain_and_cannot_race_parent_cancellation() {
    let (state, db) = database();
    let (root, _) = database();
    let (managed, _) = database();
    let policy = state.path().join("workspaces.json");
    fs::write(
        &policy,
        serde_json::json!({"repositories":[{
            "name":"fixture","root":root.path().canonicalize().unwrap(),
            "managed_root":managed.path().canonicalize().unwrap(),"profiles":["dev"],
            "trusted":true,"checks":[],"elapsed_ms":900000,"max_corrections":1
        }]})
        .to_string(),
    )
    .unwrap();
    fs::set_permissions(&policy, fs::Permissions::from_mode(0o600)).unwrap();
    let mut owner = Owner::open(&db).await.unwrap();
    let (session, task) = setup(&mut owner).await;
    let Reply::Sessions { sessions } = owner.state.sessions() else {
        unreachable!()
    };
    let parent = sessions.iter().find(|s| s.parent.is_none()).unwrap().id;
    let call = Call::WorkspaceReserve {
        key: RequestKey::generate(),
        repository: ProfileId::new("fixture").unwrap(),
        session,
        task,
        base: "1".repeat(40),
        claims: vec!["src".into()],
    };
    // Stop after the durable begin record, without ever touching a repository.
    let Admission::Workspace(_job) = owner.admit(call.clone()).await.unwrap() else {
        panic!("expected reservation")
    };
    for other in [
        call.clone(),
        Call::Cancel {
            key: RequestKey::generate(),
            session: parent,
        },
        Call::Execute {
            key: RequestKey::generate(),
            session,
            task,
        },
    ] {
        assert!(matches!(
            owner.handle(other).await.unwrap(),
            Outcome::Error(Fault { code: -32009, .. })
        ));
    }
    owner.close().await;
    for _ in 0..2 {
        let mut recovered = Owner::open(&db).await.unwrap();
        assert!(matches!(
            recovered.handle(call.clone()).await.unwrap(),
            Outcome::Error(Fault { code: -32034, .. })
        ));
        assert!(
            matches!(ok(&mut recovered,Call::Workspaces{}).await,Reply::Workspaces{workspaces} if workspaces.is_empty())
        );
        assert_eq!(recovered.state.pending().count(), 0);
        recovered.close().await;
    }
    assert_eq!(fs::read_dir(managed.path()).unwrap().count(), 0);
}
