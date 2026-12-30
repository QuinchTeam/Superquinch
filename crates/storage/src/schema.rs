use sqlx::{
    Connection, SqlSafeStr, SqlitePool,
    migrate::{Migration, MigrationType, Migrator},
};

use crate::Error;

pub(super) const APPLICATION_ID: i64 = 0x5351_4e43;

// Compiled bytes are the source of truth. Never execute SQL from the user's
// current directory. SQLx checks the SHA-384 digest of every applied version.
pub(super) fn migrations() -> Migrator {
    Migrator::with_migrations(vec![
        Migration::new(
            1,
            "store".into(),
            MigrationType::Simple,
            include_str!("../migrations/0001_store.sql").into_sql_str(),
            false,
        ),
        Migration::new(
            2,
            "pending".into(),
            MigrationType::Simple,
            include_str!("../migrations/0002_pending.sql").into_sql_str(),
            false,
        ),
        Migration::new(
            3,
            "attempts".into(),
            MigrationType::Simple,
            include_str!("../migrations/0003_attempts.sql").into_sql_str(),
            false,
        ),
        Migration::new(
            4,
            "memory".into(),
            MigrationType::Simple,
            include_str!("../migrations/0004_memory.sql").into_sql_str(),
            false,
        ),
    ])
}

pub(super) async fn initialize(pool: &SqlitePool) -> Result<(), Error> {
    let mut connection = pool.acquire().await?;
    let id: i64 = sqlx::query_scalar("PRAGMA application_id")
        .fetch_one(&mut *connection)
        .await?;
    if id != APPLICATION_ID {
        let empty: bool = sqlx::query_scalar("SELECT NOT EXISTS(SELECT 1 FROM sqlite_schema)")
            .fetch_one(&mut *connection)
            .await?;
        if id != 0 || !empty {
            // Refuse to change journal mode or install tables in another application.
            return Err(Error::UnsafePath);
        }
    }
    let fts5: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM pragma_module_list WHERE name = 'fts5')")
            .fetch_one(&mut *connection)
            .await?;
    if !fts5 {
        return Err(Error::MissingFts5);
    }
    // WAL persists in the database header and applies to later pool connections.
    let journal: String = sqlx::query_scalar("PRAGMA journal_mode = WAL")
        .fetch_one(&mut *connection)
        .await?;
    if !journal.eq_ignore_ascii_case("wal") {
        return Err(Error::Database);
    }

    // SQLite has no SQLx advisory migration lock. Hold its writer reservation
    // through validation and all upgrades, including the migration ledger.
    let mut tx = connection.begin_with("BEGIN IMMEDIATE").await?;
    migrations()
        .run(&mut *tx)
        .await
        .map_err(|_| Error::Migration)?;
    validate_journal(&mut tx).await?;
    crate::memory::verify(&mut tx).await?;
    tx.commit().await?;
    Ok(())
}

pub(super) async fn validate_journal(connection: &mut sqlx::SqliteConnection) -> Result<(), Error> {
    let consistent: bool = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM events) = COALESCE((SELECT max(sequence) FROM events), 0)
           AND (SELECT count(*) FROM events) = COALESCE((SELECT cursor FROM checkpoint), 0)
           AND EXISTS(SELECT 1 FROM receipts) = EXISTS(SELECT 1 FROM checkpoint)
           AND NOT EXISTS(SELECT 1 FROM pragma_foreign_key_check)
           AND NOT EXISTS(SELECT 1 FROM checkpoint WHERE length(projection) > ?)
           AND NOT EXISTS(SELECT 1 FROM events WHERE length(body) > ?)
           AND NOT EXISTS(SELECT 1 FROM receipts WHERE length(CAST(request_key AS BLOB)) > ?
               OR instr(request_key, char(0)) OR length(fingerprint) > ? OR length(response) > ?)",
    )
    .bind(super::MAX_PROJECTION as i64)
    .bind(super::MAX_EVENT as i64)
    .bind(super::MAX_KEY as i64)
    .bind(super::MAX_KEY as i64)
    .bind(super::MAX_RECEIPT as i64)
    .fetch_one(connection)
    .await?;
    if !consistent {
        return Err(Error::Database);
    }
    Ok(())
}
