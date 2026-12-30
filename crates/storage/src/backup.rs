//! Offline copies. Never migrate, repair, checkpoint or truncate the input.
use std::path::Path;

use sqlx::{ConnectOptions, Connection, SqliteConnection, sqlite::SqliteConnectOptions};

use super::{Error, Store, files, options, schema};

/// Durable positions of an independently verified database image.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Version {
    /// Last applied embedded migration.
    pub schema: i64,
    /// Checkpoint revision before any reconciliation.
    pub revision: u64,
    /// Highest contiguous event sequence.
    pub cursor: u64,
}

impl Store {
    /// Verify a previous or current database without applying any migrations.
    /// The caller must hold exclusive ownership of the private state directory.
    pub async fn verify(db: &Path) -> Result<Version, Error> {
        inspect(db, None).await
    }

    /// Take a standalone pre-upgrade image, including committed WAL frames.
    /// The caller must own both private directories and supply a new, empty
    /// private output file. An error means the output must never be published.
    pub async fn snapshot(db: &Path, destination: &Path) -> Result<Version, Error> {
        files::existing(destination, false)?;
        if std::fs::metadata(destination)
            .map_err(|_| Error::UnsafePath)?
            .len()
            != 0
        {
            return Err(Error::UnsafePath);
        }
        let name = destination.to_str().ok_or(Error::UnsafePath)?;
        let version = inspect(db, Some(name)).await?;
        files::existing(destination, false)?;
        if Self::verify(destination).await? != version {
            return Err(Error::Database);
        }
        files::existing(destination, false)?;
        Ok(version)
    }
}

async fn inspect(db: &Path, destination: Option<&str>) -> Result<Version, Error> {
    files::existing(db, true)?;
    // Read-only still observes a hot WAL. Immutable mode would bypass recovery.
    let mut conn = options(db).read_only(true).connect().await?;
    let result = async {
        let version = validate(&mut conn).await?;
        if let Some(path) = destination {
            sqlx::query("VACUUM main INTO ?")
                .bind(path)
                .execute(&mut conn)
                .await?;
        }
        Ok(version)
    }
    .await;
    conn.close().await?;
    result
}

async fn validate(conn: &mut SqliteConnection) -> Result<Version, Error> {
    let id: i64 = sqlx::query_scalar("PRAGMA application_id")
        .fetch_one(&mut *conn)
        .await?;
    if id != schema::APPLICATION_ID {
        return Err(Error::UnsafePath);
    }
    let migrations = schema::migrations();
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM _sqlx_migrations")
        .fetch_one(&mut *conn)
        .await?;
    if count < 1 || count > migrations.iter().len() as i64 {
        return Err(Error::Migration);
    }
    // SQLx can fill gaps. A recovery input must already be an exact prefix.
    let rows: Vec<(i64, i64, Vec<u8>)> =
        sqlx::query_as("SELECT version, success, checksum FROM _sqlx_migrations ORDER BY version")
            .fetch_all(&mut *conn)
            .await?;
    for ((version, success, checksum), expected) in rows.iter().zip(migrations.iter()) {
        if *version != expected.version || *success != 1 || *checksum != expected.checksum.as_ref()
        {
            return Err(Error::Migration);
        }
    }
    let schema = rows.last().ok_or(Error::Migration)?.0;
    // A correct ledger alone does not exclude a missing trigger or an
    // unexpected schema object. Derive the expected schema from compiled SQL.
    let mut fixture = SqliteConnectOptions::new()
        .in_memory(true)
        .connect()
        .await?;
    migrations
        .run_to(schema, &mut fixture)
        .await
        .map_err(|_| Error::Migration)?;
    let expected = objects(&mut fixture).await?;
    fixture.close().await?;
    if objects(conn).await? != expected {
        return Err(Error::Migration);
    }

    let integrity: String = sqlx::query_scalar("PRAGMA integrity_check(1)")
        .fetch_one(&mut *conn)
        .await?;
    if integrity != "ok" {
        return Err(Error::Database);
    }
    schema::validate_journal(conn).await?;
    let (revision, cursor) =
        sqlx::query_as("SELECT revision, cursor FROM checkpoint WHERE singleton = 1")
            .fetch_optional(conn)
            .await?
            .unwrap_or_default();
    Ok(Version {
        schema,
        revision,
        cursor,
    })
}

async fn objects(
    conn: &mut SqliteConnection,
) -> Result<Vec<(String, String, String, Option<String>)>, Error> {
    Ok(
        sqlx::query_as("SELECT type, name, tbl_name, sql FROM sqlite_schema ORDER BY type, name")
            .fetch_all(conn)
            .await?,
    )
}
