use super::{command, database};
use crate::{Error, MemoryChange, Store, schema};

const PERSONAL: &str = "11111111-1111-4111-8111-111111111111";
const ORG: &str = "22222222-2222-4222-8222-222222222222";
const PROJECT: &str = "33333333-3333-4333-8333-333333333333";

fn put(id: &str, body: &str) -> MemoryChange {
    MemoryChange::Put {
        id: id.into(),
        body: body.into(),
    }
}

fn remove(id: &str) -> MemoryChange {
    MemoryChange::Delete { id: id.into() }
}

fn words(values: &[&str]) -> Vec<String> {
    values.iter().map(|s| (*s).to_owned()).collect()
}

#[tokio::test]
async fn search_applies_authority_before_returning_exact_or_literal_or_matches() {
    let (_dir, db) = database();
    let store = Store::open(&db).await.unwrap();
    let one = "common café Καλημέρα";
    let two = "common organization only";
    let three = "common OR NOT NEAR AND";
    store
        .commit_with_memory(
            command(0, "create", &[]),
            &[put(PROJECT, three), put(ORG, two), put(PERSONAL, one)],
        )
        .await
        .unwrap();
    assert_eq!(
        store.memory_ids().await.unwrap(),
        words(&[PERSONAL, ORG, PROJECT])
    );
    let allowed = words(&[PROJECT, PERSONAL, PROJECT]);
    let personal = (PERSONAL.to_owned(), one.to_owned());
    let project = (PROJECT.to_owned(), three.to_owned());
    for terms in [vec![], words(&["common"]), words(&["Καλημέρα", "NEAR"])] {
        assert_eq!(
            store.memory_search(&allowed, &terms).await.unwrap(),
            [personal.clone(), project.clone()]
        );
    }
    assert_eq!(
        store
            .memory_search(&allowed, &words(&["café"]))
            .await
            .unwrap(),
        [personal]
    );
    for literal in ["OR", "AND", "NOT", "NEAR"] {
        assert_eq!(
            store
                .memory_search(&allowed, &words(&[literal]))
                .await
                .unwrap(),
            std::slice::from_ref(&project)
        );
    }
    assert!(
        store
            .memory_search(&allowed, &words(&["organization"]))
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        store
            .memory_search(&[], &words(&["common"]))
            .await
            .unwrap()
            .is_empty()
    );
    assert!(store.memory_search(&[], &[]).await.unwrap().is_empty());
    assert_eq!(
        store.memory_search(&words(&[ORG]), &[]).await.unwrap(),
        [(ORG.to_owned(), two.to_owned())]
    );
    store.close().await;
}

#[tokio::test]
async fn malformed_ids_terms_and_oversize_content_are_rejected_without_diagnostics() {
    let (_dir, db) = database();
    let store = Store::open(&db).await.unwrap();
    let allowed = words(&[PERSONAL]);
    for invalid in [
        words(&[""]),
        words(&["alpha OR beta"]),
        words(&["body:keyword"]),
        words(&["prefix*"]),
        words(&["\"double quotes\""]),
        words(&["-term"]),
        words(&["%"]),
        vec!["a".repeat(4097)],
        vec!["keyword".to_owned(); 9],
    ] {
        assert_eq!(
            store.memory_search(&allowed, &invalid).await,
            Err(Error::Invalid)
        );
    }
    assert_eq!(
        store
            .memory_search(&vec![PERSONAL.to_owned(); 257], &[])
            .await,
        Err(Error::Invalid)
    );
    let injection = "private diagnostic' OR 1=1 --";
    for invalid in [
        injection,
        "",
        "111111111111111111111111111111111111",
        "11111111-1111-4111-8111-11111111111g",
    ] {
        assert_eq!(
            store.memory_search(&words(&[invalid]), &[]).await,
            Err(Error::Invalid)
        );
        for change in [put(invalid, "body"), remove(invalid)] {
            let error = store
                .commit_with_memory(command(0, "bad", &[]), &[change])
                .await
                .unwrap_err();
            assert_eq!(error, Error::Invalid);
            assert!(!format!("{error:?} {error}").contains("private diagnostic"));
        }
    }
    for body in [String::new(), "🌙".repeat(1025)] {
        assert_eq!(
            store
                .commit_with_memory(command(0, "bad", &[]), &[put(PERSONAL, &body)])
                .await,
            Err(Error::Invalid)
        );
    }
    assert!(store.lookup("bad").await.unwrap().is_none());
    assert!(store.load().await.unwrap().is_none());
    let boundary = "🌙".repeat(1024);
    store
        .commit_with_memory(command(0, "ok", &[]), &[put(PERSONAL, &boundary)])
        .await
        .unwrap();
    assert_eq!(
        store.memory_search(&allowed, &[]).await.unwrap()[0].1,
        boundary
    );
    store.close().await;
}

#[tokio::test]
async fn erasure_removes_body_and_index_tokens_across_reopen_and_row_reuse() {
    let (_dir, db) = database();
    let store = Store::open(&db).await.unwrap();
    let mut connections = Vec::new();
    for _ in 0..store.0.options().get_max_connections() {
        let mut conn = store.0.acquire().await.unwrap();
        let secure: i64 = sqlx::query_scalar("PRAGMA secure_delete")
            .fetch_one(&mut *conn)
            .await
            .unwrap();
        let trusted: i64 = sqlx::query_scalar("PRAGMA trusted_schema")
            .fetch_one(&mut *conn)
            .await
            .unwrap();
        assert_eq!((secure, trusted), (1, 0));
        connections.push(conn);
    }
    drop(connections);
    let fts_secure: i64 =
        sqlx::query_scalar("SELECT v FROM memory_fts_config WHERE k = 'secure-delete'")
            .fetch_one(&store.0)
            .await
            .unwrap();
    assert_eq!(fts_secure, 1);
    store
        .commit_with_memory(
            command(0, "create", &[]),
            &[put(PERSONAL, "private marker")],
        )
        .await
        .unwrap();
    store
        .commit_with_memory(command(1, "remove", &[]), &[remove(PERSONAL)])
        .await
        .unwrap();
    assert!(store.memory_ids().await.unwrap().is_empty());
    let rows: Vec<i64> =
        sqlx::query_scalar("SELECT rowid FROM memory_fts WHERE memory_fts MATCH 'marker'")
            .fetch_all(&store.0)
            .await
            .unwrap();
    assert!(rows.is_empty());
    store
        .commit_with_memory(command(2, "fresh", &[]), &[put(ORG, "unrelated")])
        .await
        .unwrap();
    store.close().await;

    let reopened = Store::open(&db).await.unwrap();
    assert!(
        reopened
            .memory_search(&words(&[PERSONAL]), &[])
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        reopened
            .memory_search(&words(&[ORG]), &words(&["marker"]))
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(reopened.memory_ids().await.unwrap(), words(&[ORG]));
    reopened.close().await;
}

#[tokio::test]
async fn startup_rebuilds_stale_external_content_and_restores_secure_index_settings() {
    let (_dir, db) = database();
    let store = Store::open(&db).await.unwrap();
    store
        .commit_with_memory(command(0, "save", &[vec![1]]), &[put(ORG, "original")])
        .await
        .unwrap();
    sqlx::query("INSERT INTO memory_fts(memory_fts, rank) VALUES ('secure-delete', 0)")
        .execute(&store.0)
        .await
        .unwrap();
    // Simulate a maintenance operation that skipped the derived index.
    sqlx::query("UPDATE memory_facts SET body = 'corrected'")
        .execute(&store.0)
        .await
        .unwrap();
    let scope = words(&[ORG]);
    let correct = words(&["corrected"]);
    assert!(
        store
            .memory_search(&scope, &correct)
            .await
            .unwrap()
            .is_empty()
    );
    store.close().await;
    let reopened = Store::open(&db).await.unwrap();
    let setting: i64 =
        sqlx::query_scalar("SELECT v FROM memory_fts_config WHERE k = 'secure-delete'")
            .fetch_one(&reopened.0)
            .await
            .unwrap();
    assert_eq!(setting, 1);
    assert_eq!(
        reopened.memory_search(&scope, &correct).await.unwrap(),
        [(ORG.to_owned(), "corrected".to_owned())]
    );
    assert!(
        reopened
            .memory_search(&scope, &words(&["original"]))
            .await
            .unwrap()
            .is_empty()
    );
    let checkpoint = reopened.load().await.unwrap().unwrap();
    assert_eq!((checkpoint.revision, checkpoint.cursor), (1, 1));
    reopened.close().await;
}

#[tokio::test]
async fn interrupted_rebuild_and_delete_roll_back_with_the_failed_journal() {
    let (_dir, db) = database();
    let store = Store::open(&db).await.unwrap();
    store
        .commit_with_memory(
            command(0, "before", &[vec![1]]),
            &[put(ORG, "kept"), put(PERSONAL, "delete")],
        )
        .await
        .unwrap();
    sqlx::query("UPDATE memory_facts SET body = 'corrected' WHERE id = ?")
        .bind(ORG)
        .execute(&store.0)
        .await
        .unwrap();
    sqlx::query(
        "CREATE TRIGGER fail_event BEFORE INSERT ON events WHEN NEW.sequence = 3
         BEGIN SELECT RAISE(ABORT, 'private diagnostic'); END",
    )
    .execute(&store.0)
    .await
    .unwrap();
    let changes = [
        remove(PERSONAL),
        put(PROJECT, "uncommitted"),
        MemoryChange::Rebuild,
    ];
    let error = store
        .commit_with_memory(command(1, "after", &[vec![2], vec![3]]), &changes)
        .await
        .unwrap_err();
    assert_eq!(error, Error::Database);
    assert!(!format!("{error:?} {error}").contains("private diagnostic"));
    assert_eq!(store.memory_ids().await.unwrap(), words(&[PERSONAL, ORG]));
    assert!(
        store
            .memory_search(&words(&[ORG]), &words(&["corrected"]))
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        store
            .memory_search(&words(&[PERSONAL]), &words(&["delete"]))
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(store.lookup("after").await.unwrap().is_none());
    assert_eq!(store.events(0, 8).await.unwrap(), [(1, vec![1])]);
    assert_eq!(store.load().await.unwrap().unwrap().revision, 1);
    store
        .commit_with_memory(command(1, "after", &[vec![4]]), &changes)
        .await
        .unwrap();
    assert_eq!(
        store
            .memory_search(&words(&[ORG]), &words(&["corrected"]))
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(store.memory_ids().await.unwrap(), words(&[ORG, PROJECT]));
    store.close().await;
}

#[tokio::test]
async fn catalog_capacity_is_transactional_and_erasure_restores_space() {
    let (_dir, db) = database();
    let store = Store::open(&db).await.unwrap();
    let ids: Vec<_> = (0..256)
        .map(|n| format!("aaaaaaaa-aaaa-4aaa-8aaa-{n:012x}"))
        .collect();
    let rows: Vec<_> = ids.iter().rev().map(|id| put(id, "shared")).collect();
    store
        .commit_with_memory(command(0, "fill", &[]), &rows)
        .await
        .unwrap();
    let terms = vec![String::from("shared"); 8];
    let found = store.memory_search(&ids, &terms).await.unwrap();
    assert!(found.iter().map(|(id, _)| id).eq(ids.iter()));
    assert!(
        store
            .commit_with_memory(command(1, "overflow", &[vec![9]]), &[put(ORG, "extra")])
            .await
            .is_err()
    );
    assert!(store.lookup("overflow").await.unwrap().is_none());
    assert!(store.events(0, 1).await.unwrap().is_empty());
    assert_eq!(store.memory_ids().await.unwrap(), ids);
    store
        .commit_with_memory(
            command(1, "replace", &[]),
            &[remove(&ids[0]), put(ORG, "extra")],
        )
        .await
        .unwrap();
    assert_eq!(store.memory_ids().await.unwrap().len(), 256);
    assert_eq!(store.memory_search(&ids, &terms).await.unwrap().len(), 255);
    store.close().await;
}

#[tokio::test]
async fn conflicting_fact_changes_leave_no_partial_catalog_or_receipt() {
    let (_dir, db) = database();
    let store = Store::open(&db).await.unwrap();
    store
        .commit_with_memory(command(0, "create", &[]), &[put(ORG, "original")])
        .await
        .unwrap();
    for conflict in [remove(PROJECT), put(ORG, "conflicting")] {
        assert_eq!(
            store
                .commit_with_memory(
                    command(1, "conflict", &[]),
                    &[put(PERSONAL, "partial"), conflict]
                )
                .await,
            Err(Error::Conflict)
        );
        assert!(store.lookup("conflict").await.unwrap().is_none());
        assert_eq!(store.memory_ids().await.unwrap(), words(&[ORG]));
        assert_eq!(
            store
                .memory_search(&words(&[ORG]), &words(&["original"]))
                .await
                .unwrap()
                .len(),
            1
        );
    }
    assert_eq!(
        store
            .commit_with_memory(command(1, "create", &[]), &[remove(ORG)])
            .await,
        Err(Error::Conflict)
    );
    assert_eq!(store.memory_ids().await.unwrap(), words(&[ORG]));
    store.close().await;
}

#[tokio::test]
async fn writers_racing_the_same_revision_publish_one_matching_body_and_receipt() {
    let (_dir, db) = database();
    let store = Store::open(&db).await.unwrap();
    let left = [put(PERSONAL, "left")];
    let right = [put(ORG, "right")];
    let (a, b) = tokio::join!(
        store.commit_with_memory(command(0, "left", &[]), &left),
        store.commit_with_memory(command(0, "right", &[]), &right),
    );
    let (id, winner, loser) = match (a, b) {
        (Ok(()), Err(Error::Conflict | Error::Busy)) => (PERSONAL, "left", "right"),
        (Err(Error::Conflict | Error::Busy), Ok(())) => (ORG, "right", "left"),
        other => panic!("unexpected storage outcomes {other:?}"),
    };
    assert_eq!(store.memory_ids().await.unwrap(), words(&[id]));
    assert!(store.lookup(winner).await.unwrap().is_some());
    assert!(store.lookup(loser).await.unwrap().is_none());
    assert_eq!(
        store
            .commit_with_memory(command(0, loser, &[]), &[remove(id)])
            .await,
        Err(Error::Conflict)
    );
    assert_eq!(
        store
            .memory_search(&words(&[PERSONAL, ORG]), &words(&[winner]))
            .await
            .unwrap(),
        [(id.to_owned(), winner.to_owned())]
    );
    store.close().await;
}

#[tokio::test]
async fn missing_module_aborts_before_migrating_an_empty_database() {
    let (_dir, db) = database();
    crate::files::prepare(&db).unwrap();
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(&db))
        .await
        .unwrap();
    // This connection-local fixture shadows the SQLite module inventory.
    sqlx::query("CREATE TEMP TABLE pragma_module_list(name TEXT)")
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(schema::initialize(&pool).await, Err(Error::MissingFts5));
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM main.sqlite_schema")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(rows, 0);
    pool.close().await;
}
