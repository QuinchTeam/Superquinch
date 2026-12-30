use std::{fs, path::PathBuf};

use tempfile::TempDir;

use super::*;

mod backup;
mod memory;

fn database() -> (TempDir, PathBuf) {
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    let dir = builder.prefix("superquinch-store-").tempdir().unwrap();
    let db = dir.path().join("store.sqlite");
    (dir, db)
}

fn command<'a>(expected_revision: u64, key: &'a str, events: &'a [Vec<u8>]) -> Change<'a> {
    Change {
        expected_revision,
        key,
        fingerprint: b"digest",
        projection: b"projection",
        events,
        outcome: Outcome::Complete(b"reply"),
    }
}

#[test]
fn embedded_versions_match_every_migration_file() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations");
    let mut files: Vec<_> = fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    files.sort();
    let migrations = schema::migrations();
    assert_eq!(files.len(), migrations.iter().count());
    for (file, migration) in files.iter().zip(migrations.iter()) {
        assert_eq!(
            file.file_name().unwrap().to_str().unwrap(),
            format!("{:04}_{}.sql", migration.version, migration.description)
        );
        assert_eq!(fs::read_to_string(file).unwrap(), migration.sql.as_str());
    }
}

#[tokio::test]
async fn empty_store_enforces_durability_and_integrity_across_reopen() {
    let (_dir, db) = database();
    for _ in 0..2 {
        let store = Store::open(&db).await.unwrap();
        assert!(store.load().await.unwrap().is_none());
        assert!(store.lookup("new").await.unwrap().is_none());
        assert!(store.events(0, 1).await.unwrap().is_empty());
        let journal: String = sqlx::query_scalar("PRAGMA journal_mode")
            .fetch_one(&store.0)
            .await
            .unwrap();
        assert_eq!(journal, "wal");
        let synchronous: i64 = sqlx::query_scalar("PRAGMA synchronous")
            .fetch_one(&store.0)
            .await
            .unwrap();
        assert_eq!(synchronous, 2);
        assert!(
            sqlx::query("INSERT INTO events VALUES (1, 'missing', x'01')")
                .execute(&store.0)
                .await
                .unwrap_err()
                .as_database_error()
                .unwrap()
                .is_foreign_key_violation()
        );
        store.close().await;
    }
}

#[tokio::test]
async fn upgrade_preserves_the_previous_projection_and_detects_checksum_drift() {
    let (_dir, db) = database();
    files::prepare(&db).unwrap();
    let mut conn = SqliteConnectOptions::new()
        .filename(&db)
        .connect()
        .await
        .unwrap();
    schema::migrations().run_to(1, &mut conn).await.unwrap();
    sqlx::query("INSERT INTO receipts VALUES ('old', x'01', x'02')")
        .execute(&mut conn)
        .await
        .unwrap();
    sqlx::query("INSERT INTO checkpoint VALUES (1, 1, 0, x'03')")
        .execute(&mut conn)
        .await
        .unwrap();
    sqlx::Connection::close(conn).await.unwrap();

    let store = Store::open(&db).await.unwrap();
    assert_eq!(store.load().await.unwrap().unwrap().projection, [3]);
    assert_eq!(
        store.lookup("old").await.unwrap().unwrap().response,
        Some(vec![2])
    );
    let versions: Vec<i64> =
        sqlx::query_scalar("SELECT version FROM _sqlx_migrations ORDER BY version")
            .fetch_all(&store.0)
            .await
            .unwrap();
    assert_eq!(
        versions,
        (1..=schema::migrations().iter().count() as i64).collect::<Vec<_>>()
    );
    sqlx::query("UPDATE _sqlx_migrations SET checksum = zeroblob(48) WHERE version = 1")
        .execute(&store.0)
        .await
        .unwrap();
    store.close().await;
    assert!(matches!(Store::open(&db).await, Err(Error::Migration)));
}

#[tokio::test]
async fn replay_is_ordered_exclusive_and_bounded() {
    let (_dir, db) = database();
    let store = Store::open(&db).await.unwrap();
    store
        .commit(command(0, "one", &[vec![1], vec![2]]))
        .await
        .unwrap();
    store.commit(command(1, "two", &[vec![3]])).await.unwrap();
    store.commit(command(2, "three", &[])).await.unwrap();
    let current = store.load().await.unwrap().unwrap();
    assert_eq!((current.cursor, current.revision), (3, 3));
    assert_eq!(
        store.events(0, 2).await.unwrap(),
        [(1, vec![1]), (2, vec![2])]
    );
    assert_eq!(store.events(2, 2).await.unwrap(), [(3, vec![3])]);
    assert!(store.events(3, 2).await.unwrap().is_empty());
    assert_eq!(store.events(u64::MAX, 1).await, Err(Error::Invalid));
    assert_eq!(store.events(0, 0).await, Err(Error::Invalid));
    assert_eq!(store.events(0, 1025).await, Err(Error::Invalid));
    assert!(
        sqlx::query("DELETE FROM events")
            .execute(&store.0)
            .await
            .is_err()
    );
    assert!(
        sqlx::query("UPDATE events SET body = x'ff'")
            .execute(&store.0)
            .await
            .is_err()
    );
    store.close().await;
}

#[tokio::test]
async fn incomplete_attempt_survives_reopen_and_requires_exact_resolution() {
    let (_dir, db) = database();
    let store = Store::open(&db).await.unwrap();
    store
        .commit(Change {
            outcome: Outcome::Begin,
            ..command(0, "attempt", &[vec![1]])
        })
        .await
        .unwrap();
    store.close().await;

    let store = Store::open(&db).await.unwrap();
    let cp = store.load().await.unwrap().unwrap();
    assert_eq!(cp.pending, ["attempt"]);
    let receipt = store.lookup("attempt").await.unwrap().unwrap();
    assert_eq!(receipt.fingerprint, b"digest");
    assert!(receipt.response.is_none());
    for rejected in [
        Change {
            outcome: Outcome::Begin,
            ..command(1, "attempt", &[])
        },
        Change {
            outcome: Outcome::Resolve(b"a"),
            ..command(1, "other", &[])
        },
        Change {
            outcome: Outcome::Resolve(b"a"),
            fingerprint: b"altered",
            ..command(1, "attempt", &[])
        },
        command(1, "attempt", &[]),
    ] {
        assert_eq!(store.commit(rejected).await, Err(Error::Conflict));
    }
    store
        .commit(Change {
            outcome: Outcome::Resolve(b"uncertain"),
            ..command(1, "attempt", &[vec![2]])
        })
        .await
        .unwrap();
    assert_eq!(
        store.commit(command(2, "attempt", &[])).await,
        Err(Error::Conflict)
    );
    assert_eq!(
        store
            .commit(Change {
                outcome: Outcome::Resolve(b"again"),
                ..command(2, "attempt", &[])
            })
            .await,
        Err(Error::Conflict)
    );
    store.close().await;

    let store = Store::open(&db).await.unwrap();
    let cp = store.load().await.unwrap().unwrap();
    assert!(cp.pending.is_empty());
    assert_eq!((cp.revision, cp.cursor), (2, 2));
    let receipt = store.lookup("attempt").await.unwrap().unwrap();
    assert_eq!(receipt.response.as_deref(), Some(b"uncertain".as_slice()));
    assert_eq!(
        store.events(0, 10).await.unwrap(),
        [(1, vec![1]), (2, vec![2])]
    );
    store.close().await;
}

#[tokio::test]
async fn independent_reservations_survive_mutations_and_have_a_storage_ceiling() {
    let (_dir, db) = database();
    let store = Store::open(&db).await.unwrap();
    for index in 0..8 {
        store
            .commit(Change {
                outcome: Outcome::Begin,
                ..command(index, &format!("job-{index}"), &[])
            })
            .await
            .unwrap();
    }
    assert!(
        store
            .commit(Change {
                outcome: Outcome::Begin,
                ..command(8, "ninth", &[])
            })
            .await
            .is_err()
    );
    store.commit(command(8, "unrelated", &[])).await.unwrap();
    store
        .commit(Change {
            outcome: Outcome::Resolve(b"done"),
            ..command(9, "job-4", &[])
        })
        .await
        .unwrap();
    let keys = store.load().await.unwrap().unwrap().pending;
    assert_eq!(keys.len(), 7);
    assert!(!keys.iter().any(|k| k == "job-4"));
    store.close().await;
}

#[tokio::test]
async fn failed_second_event_rolls_back_receipt_projection_and_first_event() {
    let (_dir, db) = database();
    let store = Store::open(&db).await.unwrap();
    store
        .commit(command(0, "before", &[vec![1]]))
        .await
        .unwrap();
    sqlx::query(
        "CREATE TRIGGER fail_event BEFORE INSERT ON events WHEN NEW.sequence = 3
         BEGIN SELECT RAISE(ABORT, 'private diagnostic'); END",
    )
    .execute(&store.0)
    .await
    .unwrap();
    let error = store
        .commit(Change {
            projection: b"uncommitted",
            ..command(1, "after", &[vec![2], vec![3]])
        })
        .await
        .unwrap_err();
    assert_eq!(error, Error::Database);
    assert!(!format!("{error:?}: {error}").contains("private diagnostic"));
    store.close().await;

    let store = Store::open(&db).await.unwrap();
    let cp = store.load().await.unwrap().unwrap();
    assert_eq!((cp.revision, cp.cursor), (1, 1));
    assert_eq!(cp.projection, b"projection");
    assert!(store.lookup("after").await.unwrap().is_none());
    assert_eq!(store.events(0, 10).await.unwrap(), [(1, vec![1])]);
    store.commit(command(1, "after", &[vec![4]])).await.unwrap();
    assert_eq!(store.events(1, 1).await.unwrap(), [(2, vec![4])]);
    store.close().await;
}

#[tokio::test]
async fn exhausted_page_budget_cannot_publish_a_partial_command() {
    let (_dir, db) = database();
    let store = Store::open(&db).await.unwrap();
    store
        .commit(command(0, "original", &[b"event".to_vec()]))
        .await
        .unwrap();
    // Force SQLITE_FULL at a deterministic page boundary without filling the host disk.
    let mut connections = Vec::new();
    for _ in 0..store.0.options().get_max_connections() {
        let mut connection = store.0.acquire().await.unwrap();
        let pages: i64 = sqlx::query_scalar("PRAGMA max_page_count = 1")
            .fetch_one(&mut *connection)
            .await
            .unwrap();
        assert!(pages > 0);
        connections.push(connection);
    }
    drop(connections);
    let huge = vec![0; 1024 * 1024];
    let events = [vec![1]];
    let mut change = command(1, "full", &events);
    change.projection = &huge;
    assert!(matches!(store.commit(change).await, Err(Error::Database)));
    store.close().await;
    let reopened = Store::open(&db).await.unwrap();
    let checkpoint = reopened.load().await.unwrap().unwrap();
    assert_eq!((checkpoint.revision, checkpoint.cursor), (1, 1));
    assert!(reopened.lookup("full").await.unwrap().is_none());
    assert_eq!(
        reopened.events(0, 8).await.unwrap(),
        vec![(1, b"event".to_vec())]
    );
    reopened.close().await;
}

#[tokio::test]
async fn wal_reader_sees_committed_data_while_a_busy_writer_fails_closed() {
    let (_dir, db) = database();
    let store = Store::open(&db).await.unwrap();
    store.commit(command(0, "first", &[])).await.unwrap();
    let mut transaction = store.0.begin_with("BEGIN IMMEDIATE").await.unwrap();
    sqlx::query("UPDATE checkpoint SET projection = x'ff'")
        .execute(&mut *transaction)
        .await
        .unwrap();
    assert_eq!(
        store.load().await.unwrap().unwrap().projection,
        b"projection"
    );
    assert_eq!(
        store.commit(command(1, "second", &[])).await,
        Err(Error::Busy)
    );
    assert!(store.lookup("second").await.unwrap().is_none());
    transaction.rollback().await.unwrap();
    store.commit(command(1, "second", &[])).await.unwrap();
    store.close().await;
}

#[tokio::test]
async fn racing_same_revision_commits_only_one_result() {
    let (_dir, db) = database();
    let store = Store::open(&db).await.unwrap();
    let events = [vec![1]];
    let (first, second) = tokio::join!(
        store.commit(command(0, "first", &events)),
        store.commit(command(0, "second", &events)),
    );
    // A competing writer can exhaust its lock budget on a slow filesystem.
    // Once the winner commits, a retry must deterministically see a stale revision.
    let loser = match (first, second) {
        (Ok(()), Err(Error::Conflict | Error::Busy)) => "second",
        (Err(Error::Conflict | Error::Busy), Ok(())) => "first",
        outcomes => panic!("unexpected writer outcomes {outcomes:?}"),
    };
    assert_eq!(
        store.commit(command(0, loser, &events)).await,
        Err(Error::Conflict)
    );
    assert!(store.lookup(loser).await.unwrap().is_none());
    assert_eq!(store.events(0, 10).await.unwrap(), [(1, vec![1])]);
    assert_eq!(store.load().await.unwrap().unwrap().revision, 1);
    store.close().await;
}

#[tokio::test]
async fn refuses_to_resume_a_projection_ahead_of_its_journal() {
    let (_dir, db) = database();
    let store = Store::open(&db).await.unwrap();
    store.commit(command(0, "one", &[vec![1]])).await.unwrap();
    sqlx::query("UPDATE checkpoint SET cursor = 2")
        .execute(&store.0)
        .await
        .unwrap();
    store.close().await;
    assert!(matches!(Store::open(&db).await, Err(Error::Database)));
}

#[tokio::test]
async fn rejects_invalid_inputs_and_altered_commands_without_writing() {
    let (_dir, db) = database();
    let store = Store::open(&db).await.unwrap();
    let empty_event = [vec![]];
    let oversized = [vec![1; MAX_EVENT + 1]];
    let long_key = "a".repeat(MAX_KEY + 1);
    let long_reply = vec![0; MAX_RECEIPT + 1];
    for invalid in [
        command(0, "", &[]),
        command(0, "nul\0key", &[]),
        command(0, "a", &empty_event),
        command(0, "a", &oversized),
        command(0, &long_key, &[]),
        Change {
            outcome: Outcome::Complete(&long_reply),
            ..command(0, "a", &[])
        },
        Change {
            projection: &[],
            ..command(0, "a", &[])
        },
        Change {
            fingerprint: &[],
            ..command(0, "a", &[])
        },
        Change {
            outcome: Outcome::Complete(&[]),
            ..command(0, "a", &[])
        },
        Change {
            outcome: Outcome::Resolve(&[]),
            ..command(0, "a", &[])
        },
    ] {
        assert_eq!(store.commit(invalid).await, Err(Error::Invalid));
    }
    assert!(store.load().await.unwrap().is_none());
    store.commit(command(0, "a", &[])).await.unwrap();
    assert_eq!(
        store
            .commit(Change {
                fingerprint: b"changed",
                ..command(1, "a", &[vec![1]])
            })
            .await,
        Err(Error::Conflict)
    );
    assert_eq!(
        store.lookup("a").await.unwrap().unwrap().fingerprint,
        b"digest"
    );
    assert!(store.events(0, 10).await.unwrap().is_empty());
    store.close().await;
}

#[tokio::test]
async fn rejects_non_files_and_foreign_databases_without_modifying_them() {
    let (dir, db) = database();
    for path in [
        dir.path(),
        Path::new("relative.sqlite"),
        &dir.path().join("../outside.sqlite"),
    ] {
        assert!(matches!(Store::open(path).await, Err(Error::UnsafePath)));
    }
    let journal = dir.path().join("store.sqlite-journal");
    files::prepare(&journal).unwrap();
    assert!(matches!(Store::open(&db).await, Err(Error::UnsafePath)));
    assert!(!db.exists());
    fs::remove_file(journal).unwrap();
    files::prepare(&db).unwrap();
    let mut conn = SqliteConnectOptions::new()
        .filename(&db)
        .connect()
        .await
        .unwrap();
    sqlx::query("CREATE TABLE unrelated (record TEXT)")
        .execute(&mut conn)
        .await
        .unwrap();
    sqlx::Connection::close(conn).await.unwrap();
    let original = fs::read(&db).unwrap();
    assert!(matches!(Store::open(&db).await, Err(Error::UnsafePath)));
    assert_eq!(fs::read(&db).unwrap(), original);
}

#[cfg(unix)]
#[tokio::test]
async fn rejects_links_sockets_and_public_modes_without_following_targets() {
    use std::os::unix::{
        fs::{PermissionsExt, symlink},
        net::UnixListener,
    };

    let (dir, db) = database();
    let other = dir.path().join("other");
    files::prepare(&other).unwrap();
    fs::write(&other, b"keep").unwrap();
    symlink(&other, &db).unwrap();
    assert!(matches!(Store::open(&db).await, Err(Error::UnsafePath)));
    fs::remove_file(&db).unwrap();
    fs::hard_link(&other, &db).unwrap();
    assert!(matches!(Store::open(&db).await, Err(Error::UnsafePath)));
    fs::remove_file(&db).unwrap();
    let socket = UnixListener::bind(&db).unwrap();
    assert!(matches!(Store::open(&db).await, Err(Error::UnsafePath)));
    drop(socket);
    fs::remove_file(&db).unwrap();

    files::prepare(&db).unwrap();
    for suffix in ["-wal", "-shm", "-journal"] {
        let sidecar = dir.path().join(format!("store.sqlite{suffix}"));
        symlink(&other, &sidecar).unwrap();
        assert!(matches!(Store::open(&db).await, Err(Error::UnsafePath)));
        fs::remove_file(sidecar).unwrap();
    }
    fs::set_permissions(&db, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(matches!(Store::open(&db).await, Err(Error::UnsafePath)));
    fs::remove_file(&db).unwrap();
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(Store::open(&db).await, Err(Error::UnsafePath)));
    assert!(!db.exists());
    assert_eq!(fs::read(other).unwrap(), b"keep");
}

#[cfg(unix)]
#[tokio::test]
async fn recovery_from_private_database_and_uncheckpointed_wal_rebuilds_shared_memory() {
    use std::os::unix::fs::PermissionsExt;

    let (dir, db) = database();
    let store = Store::open(&db).await.unwrap();
    store
        .commit(Change {
            outcome: Outcome::Begin,
            ..command(0, "work", &[vec![1]])
        })
        .await
        .unwrap();
    for name in ["store.sqlite", "store.sqlite-wal", "store.sqlite-shm"] {
        let file = fs::metadata(dir.path().join(name)).unwrap();
        assert_eq!(file.permissions().mode() & 0o777, 0o600);
    }
    // Freeze a deterministic crash image while no writer or checkpoint is
    // active. The WAL carries committed pages that are absent from the base.
    let (recovery, copy) = database();
    for name in ["store.sqlite", "store.sqlite-wal"] {
        fs::copy(dir.path().join(name), recovery.path().join(name)).unwrap();
    }
    store.close().await;
    let reopened = Store::open(&copy).await.unwrap();
    let cp = reopened.load().await.unwrap().unwrap();
    assert_eq!(cp.pending, ["work"]);
    assert_eq!((cp.revision, cp.cursor), (1, 1));
    assert_eq!(reopened.events(0, 1).await.unwrap(), [(1, vec![1])]);
    reopened.close().await;
}

#[tokio::test]
async fn audit_pages_keep_keys_and_refuse_corrupt_foreign_references() {
    let (_dir, db) = database();
    let store = Store::open(&db).await.unwrap();
    for (i, key) in ["z", "a", "b"].into_iter().enumerate() {
        store
            .commit(command(i as u64, key, &[vec![i as u8]]))
            .await
            .unwrap();
    }
    assert_eq!(
        store.journal(1, 1).await.unwrap(),
        [(2, "a".into(), vec![1])]
    );
    for limit in [0, 129] {
        assert!(matches!(
            store.receipts("", limit).await,
            Err(Error::Invalid)
        ));
    }
    let rows = store.receipts("", 2).await.unwrap();
    assert_eq!(
        rows.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>(),
        ["a", "b"]
    );
    let last = store.receipts(&rows[1].0, 2).await.unwrap();
    assert_eq!(last.len(), 1);
    assert_eq!(last[0].0, "z");
    assert!(store.receipts("z", 2).await.unwrap().is_empty());
    let mut conn = store.0.acquire().await.unwrap();
    sqlx::query("PRAGMA foreign_keys = OFF")
        .execute(&mut *conn)
        .await
        .unwrap();
    sqlx::query("DELETE FROM receipts WHERE request_key = 'b'")
        .execute(&mut *conn)
        .await
        .unwrap();
    drop(conn);
    store.close().await;
    assert!(matches!(Store::open(&db).await, Err(Error::Database)));
}
