mod chat;
#[cfg(unix)]
mod editor;
mod memory;
mod planning;
mod replay;
#[cfg(unix)]
mod workspaces;

use std::path::PathBuf;

use superquinch_core::{ProfileId, SessionState, Text, TurnResult};
use superquinch_protocol::{TaskOutcome, TaskRef};
use tempfile::TempDir;

use super::*;

fn database() -> (TempDir, PathBuf) {
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    builder.prefix("sq-owner-");
    // Darwin TMPDIR often starts with the /var symlink. Use the same
    // trusted parent as the CLI tests and pass canonical roots to policy I/O.
    #[cfg(target_os = "macos")]
    let dir = builder.tempdir_in("/private/tmp").unwrap();
    #[cfg(not(target_os = "macos"))]
    let dir = builder.tempdir().unwrap();
    let db = dir.path().canonicalize().unwrap().join("state.sqlite3");
    (dir, db)
}

async fn ok(owner: &mut Owner, call: Call) -> Reply {
    let Outcome::Result(reply) = owner.handle(call).await.unwrap() else {
        panic!("unexpected fault")
    };
    reply
}

async fn setup(owner: &mut Owner) -> (SessionRef, TaskRef) {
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
    let create = |parent| Call::Create {
        key: RequestKey::generate(),
        profile: profile.clone(),
        parent,
    };
    let Reply::Created { session: root } = ok(owner, create(None)).await else {
        unreachable!()
    };
    let Reply::Created { session } = ok(owner, create(Some(root))).await else {
        unreachable!()
    };
    ok(
        owner,
        Call::Send {
            key: RequestKey::generate(),
            from: root,
            to: session,
            body: Text::new("input").unwrap(),
        },
    )
    .await;
    let Reply::Assigned { task } = ok(
        owner,
        Call::Assign {
            key: RequestKey::generate(),
            session,
            instruction: Text::new("count").unwrap(),
        },
    )
    .await
    else {
        unreachable!()
    };
    (session, task)
}

// Run this test executable as its own disposable repository owner. There are no
// fault injection switches, delays or crash-only commands in the product binary.
const CHILD: &str = "SUPERQUINCH_TEST_CRASH_CHILD";

#[derive(serde::Serialize, serde::Deserialize, Clone, Copy, PartialEq, Eq)]
enum Cut {
    BeforeReservation,
    Reserved,
    WorkerReturned,
    Resolved,
}

#[expect(
    clippy::disallowed_methods,
    reason = "Re-execute only the current owner test at an exact commit boundary"
)]
fn kill_at(db: &Path, call: &Call, cut: Cut) {
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};

    let mut command = Command::new(std::env::current_exe().unwrap());
    command.env_clear().env(CHILD, "1");
    #[cfg(windows)]
    command.env("SystemRoot", std::env::var_os("SystemRoot").unwrap());
    let mut child = command
        .args([
            "--exact",
            "owner::tests::loss_at_dispatch_is_reconciled_once",
            "--nocapture",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    serde_json::to_writer(&mut input, &(db, call, cut)).unwrap();
    writeln!(input).unwrap();
    let mut stdout = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    loop {
        line.clear();
        if stdout.read_line(&mut line).unwrap() == 0 {
            panic!(
                "owner exited before the requested boundary: {:?}",
                child.wait()
            );
        }
        if line.trim() == "owner-ready" {
            break;
        }
    }
    child.kill().unwrap();
    assert!(!child.wait().unwrap().success());
}

async fn crash_child() {
    use std::io::{Read, Write};

    let mut line = String::new();
    std::io::stdin().read_line(&mut line).unwrap();
    let (db, call, cut): (PathBuf, Call, Cut) = serde_json::from_str(&line).unwrap();
    let mut owner = Owner::open(&db).await.unwrap();
    let key = call.key().unwrap().to_string();
    let digest = fingerprint(&call).unwrap();
    let mut next = owner.state.clone();
    let Action::Start(turn) = next.apply(call).unwrap() else {
        unreachable!()
    };
    if cut != Cut::BeforeReservation {
        owner
            .commit(next, &key, &digest, Record::Begin)
            .await
            .unwrap();
    }
    if matches!(cut, Cut::WorkerReturned | Cut::Resolved) {
        let mut volatile = owner.state.clone();
        let result = volatile.resolve(
            &turn,
            Ok(TurnResult {
                output: Text::new("committed").unwrap(),
                acknowledged_through: Some(turn.inbox[0].id),
            }),
        );
        assert!(matches!(result, Outcome::Result(Reply::Completed { .. })));
        if cut == Cut::Resolved {
            owner
                .commit(
                    volatile,
                    &key,
                    &digest,
                    Record::Resolve(&encode(&result).unwrap()),
                )
                .await
                .unwrap();
        }
    }
    println!("\nowner-ready");
    std::io::stdout().flush().unwrap();
    // The parent retains stdin while waiting, then kills this process with
    // SQLite connections still open. If the parent dies, EOF also stops us.
    let _ = std::io::stdin().read_exact(&mut [0]);
}

#[tokio::test]
async fn loss_at_dispatch_is_reconciled_once() {
    if std::env::var_os(CHILD).is_some() {
        return crash_child().await;
    }
    for cut in [Cut::Reserved, Cut::WorkerReturned] {
        let (_dir, db) = database();
        let mut owner = Owner::open(&db).await.unwrap();
        let (session, task) = setup(&mut owner).await;
        let call = Call::Execute {
            key: RequestKey::generate(),
            session,
            task,
        };
        let start = owner.cursor + 1;
        owner.close().await;
        kill_at(&db, &call, cut);
        let mut recovered = Owner::open(&db).await.unwrap();
        let Reply::Sessions { sessions } = recovered.state.sessions() else {
            unreachable!()
        };
        assert_eq!(sessions[0].state, SessionState::Idle);
        assert_eq!(sessions[1].state, SessionState::Disconnected);
        assert_eq!(sessions[1].task, None);
        let outcome = recovered.handle(call.clone()).await.unwrap();
        assert!(matches!(
            outcome,
            Outcome::Error(Fault { code: -32011, .. })
        ));
        assert_eq!(
            recovered.handle(Call::Result { task }).await.unwrap(),
            outcome
        );
        let Reply::History { events, head, .. } = ok(
            &mut recovered,
            Call::History {
                session: None,
                after: start,
                limit: PAGE_LIMIT,
            },
        )
        .await
        else {
            unreachable!()
        };
        assert_eq!(events.len(), 3);
        assert!(matches!(
            events[0].change,
            Change::TaskFinished {
                outcome: TaskOutcome::Disconnected,
                ..
            }
        ));
        assert!(matches!(
            events[1].change,
            Change::MessageUnconfirmed { .. }
        ));
        assert!(matches!(
            events[2].change,
            Change::Transition {
                to: SessionState::Disconnected,
                ..
            }
        ));
        recovered.close().await;
        let mut second = Owner::open(&db).await.unwrap();
        assert_eq!(second.handle(call).await.unwrap(), outcome);
        assert_eq!(second.cursor, head);
        second.close().await;
    }
}

#[tokio::test]
async fn before_commit_nothing_changes_and_after_commit_a_lost_reply_is_recoverable() {
    let (_dir, db) = database();
    let mut owner = Owner::open(&db).await.unwrap();
    let (session, task) = setup(&mut owner).await;
    let key = RequestKey::generate();
    let call = Call::Execute { key, session, task };
    let before = owner.state.sessions();
    owner.close().await;
    kill_at(&db, &call, Cut::BeforeReservation);
    let restored = Owner::open(&db).await.unwrap();
    assert_eq!(restored.state.sessions(), before);
    assert!(
        restored
            .store
            .lookup(&key.to_string())
            .await
            .unwrap()
            .is_none()
    );
    restored.close().await;
    kill_at(&db, &call, Cut::Resolved);
    let mut recovered = Owner::open(&db).await.unwrap();
    let cursor = recovered.cursor;
    let result = recovered.handle(call).await.unwrap();
    let Outcome::Result(Reply::Completed {
        output,
        acknowledged_through: Some(_),
        ..
    }) = &result
    else {
        unreachable!()
    };
    assert_eq!(output.as_str(), "committed");
    assert_eq!(
        recovered.handle(Call::Result { task }).await.unwrap(),
        result
    );
    assert_eq!(recovered.cursor, cursor);
    recovered.close().await;
}

#[tokio::test]
async fn a_saved_pid_cannot_recreate_or_signal_a_live_process() {
    let (_dir, db) = database();
    let mut owner = Owner::open(&db).await.unwrap();
    setup(&mut owner).await;
    let mut invalid = serde_json::to_value(&owner.state).unwrap();
    // Even a valid, currently assigned OS PID is outside the checkpoint schema.
    invalid["pid"] = serde_json::json!(std::process::id());
    owner
        .store
        .commit(Commit {
            expected_revision: owner.revision,
            key: &RequestKey::generate().to_string(),
            fingerprint: b"fixture",
            projection: &encode(&invalid).unwrap(),
            events: &[],
            outcome: Record::Complete(b"fixture"),
        })
        .await
        .unwrap();
    owner.close().await;
    assert!(Owner::open(&db).await.is_err());
}

#[tokio::test]
async fn recovery_rejects_a_reversed_route_even_when_both_ids_exist() {
    let (_dir, db) = database();
    let mut owner = Owner::open(&db).await.unwrap();
    setup(&mut owner).await;
    let mut snapshot = serde_json::to_value(&owner.state).unwrap();
    let envelope = &mut snapshot["messages"]["1"];
    let from = envelope["from"].take();
    envelope["from"] = envelope["to"].take();
    envelope["to"] = from;
    let invalid: Projection = serde_json::from_value(snapshot).unwrap();
    assert!(invalid.validate().is_err());
    owner.close().await;
}

#[tokio::test]
async fn result_lookup_checks_the_execution_fingerprint_and_returned_task() {
    for wrong_digest in [true, false] {
        let (_dir, db) = database();
        let mut owner = Owner::open(&db).await.unwrap();
        let (session, task) = setup(&mut owner).await;
        let key = RequestKey::generate();
        let call = Call::Execute { key, session, task };
        let mut next = owner.state.clone();
        let Action::Start(turn) = next.apply(call.clone()).unwrap() else {
            unreachable!()
        };
        let mut result = next.resolve(
            &turn,
            Ok(TurnResult {
                output: Text::new("private").unwrap(),
                acknowledged_through: None,
            }),
        );
        let mut digest = fingerprint(&call).unwrap();
        if wrong_digest {
            digest[0] ^= 1;
        } else if let Outcome::Result(Reply::Completed { task, .. }) = &mut result {
            *task = TaskRef::generate();
        } else {
            unreachable!()
        }
        owner
            .commit(
                next,
                &key.to_string(),
                &digest,
                Record::Complete(&encode(&result).unwrap()),
            )
            .await
            .unwrap();
        assert!(owner.handle(Call::Result { task }).await.is_err());
        if !wrong_digest {
            assert!(owner.handle(call).await.is_err());
        }
        owner.close().await;
        assert!(Owner::open(&db).await.is_err());
    }
}

#[tokio::test]
async fn inconsistent_attempt_digest_fails_closed_before_recovery() {
    let (_dir, db) = database();
    let mut owner = Owner::open(&db).await.unwrap();
    let (session, task) = setup(&mut owner).await;
    let key = RequestKey::generate();
    let mut next = owner.state.clone();
    next.apply(Call::Execute { key, session, task }).unwrap();
    owner
        .commit(next, &key.to_string(), b"wrong", Record::Begin)
        .await
        .unwrap();
    owner.close().await;
    assert!(Owner::open(&db).await.is_err());
}

#[tokio::test]
async fn invalid_session_and_history_reads_do_not_reserve_keys_or_advance_the_cursor() {
    let (_dir, db) = database();
    let mut owner = Owner::open(&db).await.unwrap();
    let key = RequestKey::generate();
    let invalid = Call::Cancel {
        key,
        session: SessionRef::generate(),
    };
    assert!(matches!(
        owner.handle(invalid).await.unwrap(),
        Outcome::Error(Fault { code: -32002, .. })
    ));
    for (after, limit) in [(0, 0), (1, 1), (0, PAGE_LIMIT + 1)] {
        let result = owner
            .handle(Call::History {
                session: None,
                after,
                limit,
            })
            .await
            .unwrap();
        assert!(matches!(result, Outcome::Error(Fault { code: -32602, .. })));
    }
    assert_eq!((owner.revision, owner.cursor), (0, 0));
    assert!(
        owner
            .store
            .lookup(&key.to_string())
            .await
            .unwrap()
            .is_none()
    );
    owner.close().await;
}

#[tokio::test]
async fn restart_disconnects_all_independent_leases_and_preserves_newer_mutations() {
    let (_dir, db) = database();
    let mut owner = Owner::open(&db).await.unwrap();
    let (first, a) = setup(&mut owner).await;
    let Reply::Created { session: second } = ok(
        &mut owner,
        Call::Create {
            profile: ProfileId::new("dev").unwrap(),
            parent: None,
            key: RequestKey::generate(),
        },
    )
    .await
    else {
        unreachable!()
    };
    let Reply::Assigned { task: b } = ok(
        &mut owner,
        Call::Assign {
            session: second,
            instruction: Text::new("count").unwrap(),
            key: RequestKey::generate(),
        },
    )
    .await
    else {
        unreachable!()
    };
    let mut pending = vec![];
    for (session, task) in [(first, a), (second, b)] {
        let call = Call::Execute {
            session,
            task,
            key: RequestKey::generate(),
        };
        assert!(matches!(
            owner.admit(call.clone()).await.unwrap(),
            Admission::Run(_)
        ));
        pending.push(call);
    }
    ok(
        &mut owner,
        Call::Register {
            profile: ProfileId::new("new").unwrap(),
            provider: "fake".into(),
            key: RequestKey::generate(),
        },
    )
    .await;
    owner.close().await;
    let mut restored = Owner::open(&db).await.unwrap();
    assert!(
        restored
            .store
            .load()
            .await
            .unwrap()
            .unwrap()
            .pending
            .is_empty()
    );
    for call in pending {
        assert!(matches!(
            restored.handle(call).await.unwrap(),
            Outcome::Error(Fault { code: -32011, .. })
        ));
    }
    let Reply::Profiles { profiles, .. } = ok(&mut restored, Call::Profiles {}).await else {
        unreachable!()
    };
    assert_eq!(profiles.len(), 2);
    restored.close().await;
}

#[tokio::test]
async fn pre_adapter_projection_upgrades_without_inventing_a_real_profile() {
    let (_dir, db) = database();
    let mut owner = Owner::open(&db).await.unwrap();
    setup(&mut owner).await;
    let mut state = serde_json::to_value(&owner.state).unwrap();
    let object = state.as_object_mut().unwrap();
    object.remove("bindings");
    object.remove("observed");
    let old: Projection = serde_json::from_value(state).unwrap();
    old.validate().unwrap();
    let Reply::Profiles { provider, .. } = old.profiles() else {
        unreachable!()
    };
    assert_eq!(provider, "fake");
    owner.close().await;
}

#[tokio::test]
async fn divergent_history_stops_before_reconciling_otherwise_valid_reservations() {
    let (_dir, db) = database();
    let mut owner = Owner::open(&db).await.unwrap();
    let (session, task) = setup(&mut owner).await;
    let key = RequestKey::generate();
    let call = Call::Execute { key, session, task };
    assert!(matches!(
        owner.admit(call).await.unwrap(),
        Admission::Run(_)
    ));
    let id = format!("maintenance-{}", owner.revision + 1);
    // Schema, cursor, digest and this edge are individually legal. History
    // would leave a different state and no corresponding execution result.
    let change = Change::Transition {
        session,
        from: SessionState::Running,
        to: SessionState::Idle,
    };
    owner
        .store
        .commit(Commit {
            expected_revision: owner.revision,
            key: &id,
            fingerprint: &Sha256::digest(id.as_bytes()),
            projection: &encode(&owner.state).unwrap(),
            events: &[encode(&change).unwrap()],
            outcome: Record::Complete(b"{}"),
        })
        .await
        .unwrap();
    owner.close().await;
    assert!(Owner::open(&db).await.is_err());
    let store = Store::open(&db).await.unwrap();
    let snapshot = store.load().await.unwrap().unwrap();
    assert_eq!(snapshot.pending, [key.to_string()]);
    store.close().await;
}

#[tokio::test]
async fn two_valid_creation_receipts_cannot_swap_sessions() {
    let (_dir, db) = database();
    let mut owner = Owner::open(&db).await.unwrap();
    let (first, _) = setup(&mut owner).await;
    let key = RequestKey::generate();
    let create = Call::Create {
        key,
        profile: ProfileId::new("dev").unwrap(),
        parent: None,
    };
    let mut next = owner.state.clone();
    let Action::Complete(Reply::Created { session }) = next.apply(create.clone()).unwrap() else {
        panic!()
    };
    assert_ne!(first, session);
    let wrong = Outcome::Result(Reply::Created { session: first });
    owner
        .commit(
            next,
            &key.to_string(),
            &fingerprint(&create).unwrap(),
            Record::Complete(&encode(&wrong).unwrap()),
        )
        .await
        .unwrap();
    owner.close().await;
    assert!(Owner::open(&db).await.is_err());
}
