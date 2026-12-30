use super::*;
use sqlx::Connection;

async fn older(version: i64) -> (TempDir, PathBuf) {
    let (dir, db) = database();
    files::prepare(&db).unwrap();
    let mut conn = options(&db).connect().await.unwrap();
    schema::migrations()
        .run_to(version, &mut conn)
        .await
        .unwrap();
    sqlx::query("INSERT INTO receipts VALUES ('old', x'01', x'02')")
        .execute(&mut conn)
        .await
        .unwrap();
    sqlx::query("INSERT INTO checkpoint VALUES (1, 1, 0, x'03')")
        .execute(&mut conn)
        .await
        .unwrap();
    conn.close().await.unwrap();
    (dir, db)
}

#[tokio::test]
async fn previous_snapshots_upgrade_and_rollback_by_reopening_the_untouched_image() {
    for version in 1..=3 {
        let (_dir, db) = older(version).await;
        let original = fs::read(&db).unwrap();
        let (_archive, archive) = database();
        files::prepare(&archive).unwrap();
        let old = Store::snapshot(&db, &archive).await.unwrap();
        assert_eq!(old.schema, version);
        assert_eq!(fs::read(&db).unwrap(), original);
        let (_new, staged) = database();
        files::prepare(&staged).unwrap();
        Store::snapshot(&archive, &staged).await.unwrap();
        let upgraded = Store::open(&staged).await.unwrap();
        assert_eq!(upgraded.load().await.unwrap().unwrap().projection, [3]);
        assert_eq!(
            upgraded.lookup("old").await.unwrap().unwrap().response,
            Some(vec![2])
        );
        upgraded.close().await;
        assert_eq!(
            Store::verify(&staged).await.unwrap(),
            Version { schema: 4, ..old }
        );
        assert_eq!(Store::verify(&archive).await.unwrap(), old);
        let mut legacy_reader = options(&archive).read_only(true).connect().await.unwrap();
        let projection: Vec<u8> = sqlx::query_scalar("SELECT projection FROM checkpoint")
            .fetch_one(&mut legacy_reader)
            .await
            .unwrap();
        assert_eq!(projection, [3]);
        legacy_reader.close().await.unwrap();
    }
}

#[tokio::test]
async fn never_repair_or_upgrade_a_foreign_gapped_dirty_or_modified_input() {
    for change in [
        "PRAGMA application_id = 0",
        "DELETE FROM _sqlx_migrations WHERE version=1",
        "UPDATE _sqlx_migrations SET version=99 WHERE version=2",
        "UPDATE _sqlx_migrations SET success=0 WHERE version=2",
        "UPDATE _sqlx_migrations SET checksum=x'00' WHERE version=2",
        "DROP TRIGGER immutable_event_update",
        "CREATE TABLE unexpected (number INTEGER)",
        "UPDATE checkpoint SET cursor=1",
    ] {
        let (_dir, db) = older(2).await;
        let mut conn = options(&db).connect().await.unwrap();
        sqlx::raw_sql(change).execute(&mut conn).await.unwrap();
        conn.close().await.unwrap();
        let original = fs::read(&db).unwrap();
        let (_archive, target) = database();
        files::prepare(&target).unwrap();
        assert!(Store::snapshot(&db, &target).await.is_err(), "{change}");
        assert_eq!(fs::read(&db).unwrap(), original);
        assert_eq!(fs::metadata(target).unwrap().len(), 0);
    }
}

#[tokio::test]
async fn interrupted_and_full_disk_upgrades_leave_a_complete_previous_version() {
    let (_dir, db) = older(1).await;
    let old = Store::verify(&db).await.unwrap();
    let mut conn = options(&db).connect().await.unwrap();
    let mut transaction = conn.begin_with("BEGIN IMMEDIATE").await.unwrap();
    schema::migrations()
        .run_to(3, &mut *transaction)
        .await
        .unwrap();
    drop(transaction);
    let pages: i64 = sqlx::query_scalar("PRAGMA page_count")
        .fetch_one(&mut conn)
        .await
        .unwrap();
    conn.close().await.unwrap();
    assert_eq!(Store::verify(&db).await.unwrap(), old);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options(&db).pragma("max_page_count", pages.to_string()))
        .await
        .unwrap();
    assert_eq!(schema::initialize(&pool).await, Err(Error::Migration));
    pool.close().await;
    assert_eq!(Store::verify(&db).await.unwrap(), old);
    let healthy = Store::open(&db).await.unwrap();
    assert_eq!(
        healthy.lookup("old").await.unwrap().unwrap().response,
        Some(vec![2])
    );
    healthy.close().await;
}

#[tokio::test]
async fn snapshot_reads_committed_wal_without_checkpointing_the_source() {
    let (_dir, db) = database();
    let store = Store::open(&db).await.unwrap();
    let mut pinned = store.0.acquire().await.unwrap();
    sqlx::query("PRAGMA wal_checkpoint(TRUNCATE)")
        .execute(&mut *pinned)
        .await
        .unwrap();
    let before = fs::read(&db).unwrap();
    let fact = "00000000-0000-4000-8000-000000000001";
    store
        .commit_with_memory(
            command(0, "first", &[vec![1]]),
            &[MemoryChange::Put {
                id: fact.into(),
                body: "wal proof".into(),
            }],
        )
        .await
        .unwrap();
    let log = db.with_extension("sqlite-wal");
    let frames = fs::read(&log).unwrap();
    assert!(!frames.is_empty());
    let (_archive, copy) = database();
    files::prepare(&copy).unwrap();
    let version = Store::snapshot(&db, &copy).await.unwrap();
    assert_eq!(
        version,
        Version {
            schema: 4,
            revision: 1,
            cursor: 1
        }
    );
    assert_eq!(fs::read(&db).unwrap(), before);
    assert_eq!(fs::read(&log).unwrap(), frames);
    assert!(Store::snapshot(&db, &copy).await.is_err());
    drop(pinned);
    store.close().await;
    let recovered = Store::open(&copy).await.unwrap();
    assert_eq!(recovered.events(0, 1).await.unwrap(), [(1, vec![1])]);
    assert_eq!(
        recovered
            .memory_search(&[fact.into()], &["proof".into()])
            .await
            .unwrap(),
        [(fact.into(), "wal proof".into())]
    );
    recovered.close().await;
}
