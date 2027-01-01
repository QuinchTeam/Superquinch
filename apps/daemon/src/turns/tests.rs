use super::*;
use superquinch_harness::Assignment;
use superquinch_ipc::DataDir;
use superquinch_protocol::{ChatTarget, Recruit, TeamConfig, TeamStep};

// Reserve an actual lead turn, but no executable is present or launched.
async fn reserve_lead(root: &std::path::Path) -> Result<(Owner, Box<Work>)> {
    let data = root.join("data");
    let workspace = root.join("project");
    let home = root.join("home");
    for path in [&data, &workspace, &home] {
        DataDir::create_new(path)?;
    }
    let mut config = tempfile::NamedTempFile::new_in(&data)?;
    serde_json::to_writer(
        &mut config,
        &serde_json::json!({"profiles":[{
            "name":"dev","provider":"codex","home":home,"workspace":workspace,"trusted":true,
            "binary":root.join("never-launched"),"sha256":"a".repeat(64)
        }]}),
    )?;
    config.persist_noclobber(data.join("providers.json"))?;
    let mut owner = Owner::open(&data.join("state.sqlite3")).await?;
    let profile = ProfileId::new("dev").unwrap();
    let binding = Profile::load(&data, &profile)?.binding()?;
    assert!(matches!(
        owner
            .register(
                RequestKey::generate(),
                profile.clone(),
                "codex".into(),
                binding
            )
            .await?,
        Outcome::Result(Reply::Registered { .. })
    ));
    let post = Call::ChatPost {
        key: RequestKey::generate(),
        lead: None,
        title: None,
        scope: None,
        targets: vec![ChatTarget::Spawn {
            profile: profile.clone(),
        }],
        text: Some(Text::new("Inspect the project").unwrap()),
        step: Some(TeamStep::User {
            summary_only: false,
            config: Some(Box::new(TeamConfig {
                coordinate: true,
                limit: 1,
                members: vec![Default::default()],
                recruits: vec![Recruit {
                    profile,
                    handoff: false,
                    settings: Default::default(),
                }],
            })),
        }),
    };
    assert!(matches!(
        owner.admit(post).await?,
        Admission::Ready(Outcome::Result(Reply::ChatAccepted { .. }))
    ));
    let work = owner.schedule().await?.unwrap();
    assert!(
        owner
            .observe(work.session, work.task, Effect::Bound("lead-thread".into()))
            .await?
    );
    Ok((owner, work))
}

#[tokio::test]
async fn late_interrupt_withholds_delegation_and_preserves_completed_answers() -> Result<()> {
    for (result, expected) in [
        (
            End::Delegated(vec![Assignment {
                target: "new-1".into(),
                task: "Read the project notes".into(),
            }]),
            "Interruption requested. Worker assignments withheld.",
        ),
        (
            End::Complete("Already completed".into(), None),
            "Already completed",
        ),
    ] {
        let mut builder = tempfile::Builder::new();
        builder.prefix("sq-turn-");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            builder.permissions(std::fs::Permissions::from_mode(0o700));
        }
        #[cfg(target_os = "macos")]
        let root = builder.tempdir_in("/private/tmp")?;
        #[cfg(not(target_os = "macos"))]
        let root = builder.tempdir()?;
        let path = root.path().canonicalize()?;
        let (mut owner, work) = reserve_lead(&path).await?;
        let mut live = Live::new();
        let (session, task) = (work.session, work.task);
        live.active.insert(
            session,
            Active {
                key: work.key,
                task,
                target: work.target.clone(),
                tool: false,
                cancel: watch::channel(false).0,
                steer: mpsc::channel(1).0,
                progress: watch::channel(Progress::default()).1,
            },
        );
        // The provider has returned and dropped its cancellation receiver.
        // The actor accepts Interrupt just before handling that completion.
        let (reply, receipt) = oneshot::channel();
        let finished = Signal::Finished(work, Finished::Native(Box::default(), Ok(result)), reply);
        let (request, ack) = oneshot::channel();
        live.submit(&mut owner, Call::Interrupt { session, task }, request)
            .await?;
        assert_eq!(
            ack.await?,
            Outcome::Result(Reply::InterruptRequested { session, task })
        );
        live.receive(&mut owner, finished).await?;
        assert!(owner.schedule().await?.is_none());
        let outcome = receipt.await?;
        assert_eq!(
            outcome,
            Outcome::Result(Reply::ProviderCompleted {
                task,
                subagents: None,
                output: expected.into()
            })
        );
        owner.close().await;
        let mut owner = Owner::open(&path.join("data/state.sqlite3")).await?;
        assert!(
            matches!(owner.admit(Call::Result { task }).await?, Admission::Ready(recorded) if recorded == outcome)
        );
        let Admission::Ready(Outcome::Result(Reply::Chats { chats })) =
            owner.admit(Call::Chats {}).await?
        else {
            panic!("expected chat history");
        };
        assert_eq!(chats[0].members, [session]);
        assert_eq!(chats[0].total, 1);
        owner.close().await;
    }
    Ok(())
}
