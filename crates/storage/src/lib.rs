//! Atomic SQLite checkpoints for a single daemon owner.
//!
//! The caller owns command encoding, authorization and recovery. Stored bytes
//! and request keys never appear in storage errors or derived debug output.
#![deny(missing_docs)]
#![forbid(unsafe_code)]

use std::{path::Path, time::Duration};

use sqlx::{
    ConnectOptions, SqliteConnection, SqlitePool,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions, SqliteSynchronous},
};

// Bounds apply both before writes and before fetching an existing journal.
// A receipt can include a 32 KiB provider result escaped as JSON.
const MAX_KEY: usize = 128;
const MAX_EVENT: usize = 64 * 1024;
const MAX_RECEIPT: usize = 256 * 1024;
const MAX_PROJECTION: usize = 128 * 1024 * 1024;

mod backup;
mod files;
mod memory;
mod schema;

pub use backup::Version;
pub use memory::MemoryChange;

#[cfg(test)]
mod tests;

/// Redacted storage failure. Details from SQLite may contain sensitive data.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum Error {
    /// Another writer committed, a key was reused, or an attempt did not match.
    #[error("stale revision or conflicting command receipt")]
    Conflict,
    /// SQLite could not acquire a lock within the configured wait.
    #[error("storage is busy")]
    Busy,
    /// An empty record or unrepresentable cursor was supplied.
    #[error("invalid storage input")]
    Invalid,
    /// The directory, file or its sidecars failed privacy checks.
    #[error("storage requires a private directory and regular files")]
    UnsafePath,
    /// The migration history was inconsistent or the upgrade failed.
    #[error("storage migration failed or the recorded history has changed")]
    Migration,
    /// The required bundled full-text search module is unavailable.
    #[error("storage requires SQLite with FTS5 enabled")]
    MissingFts5,
    /// An I/O error, an integrity failure or an unexpected database error.
    #[error("storage operation failed")]
    Database,
}

impl From<sqlx::Error> for Error {
    fn from(error: sqlx::Error) -> Self {
        // SQLite extended error codes retain the primary code in the low byte.
        let code = error
            .as_database_error()
            .and_then(|db| db.code())
            .and_then(|code| code.parse::<u32>().ok());
        if matches!(code.map(|n| n & 0xff), Some(5 | 6))
            || matches!(error, sqlx::Error::PoolTimedOut)
        {
            Self::Busy
        } else {
            Self::Database
        }
    }
}

/// Last committed state. A saved attempt provides no evidence of liveness.
pub struct Checkpoint {
    /// Number of committed changes, including starts and resolutions.
    pub revision: u64,
    /// Encoded application state at this revision.
    pub projection: Vec<u8>,
    /// Highest event sequence included, or zero before the first event.
    pub cursor: u64,
    /// Ordered keys for attempts that may have caused effects without known results.
    pub pending: Vec<String>,
}

/// Durable evidence for one previously admitted command.
pub struct Receipt {
    /// Caller-supplied digest of the canonical request.
    pub fingerprint: Vec<u8>,
    /// Encoded reply, absent until the command has been resolved.
    pub response: Option<Vec<u8>>,
}

/// The only permitted receipt transitions.
#[derive(Clone, Copy)]
pub enum Outcome<'a> {
    /// Record a new command and its final result together.
    Complete(&'a [u8]),
    /// Reserve a new command before dispatching an external effect.
    Begin,
    /// Commit observations without consuming the matching pending command.
    Observe,
    /// Record the result of the matching pending command.
    Resolve(&'a [u8]),
}

/// A transaction submitted by the daemon owner.
pub struct Change<'a> {
    /// Version of the source projection, zero for an empty database.
    pub expected_revision: u64,
    /// Unique idempotency key. A retry should first use [`Store::lookup`].
    pub key: &'a str,
    /// Digest of the canonical request, including its authorization scope.
    pub fingerprint: &'a [u8],
    /// Replacement projection, encoded by the caller.
    pub projection: &'a [u8],
    /// Encoded events to append in order. May be empty.
    pub events: &'a [Vec<u8>],
    /// Requested receipt transition.
    pub outcome: Outcome<'a>,
}

/// Private event store. Connections and raw SQL stay within this crate.
pub struct Store(SqlitePool);

impl Store {
    /// Open a local database under a trusted, owner-only data directory.
    ///
    /// The caller must authenticate the parent, its ancestors and platform ACL
    /// before opening. SQLite WAL requires a local filesystem. New Unix files
    /// use mode 0600. SQLite manages its own journal and shared-memory files.
    pub async fn open(db_file: &Path) -> Result<Self, Error> {
        files::prepare(db_file)?;
        let options = options(db_file);
        let pool = SqlitePoolOptions::new()
            .max_connections(3)
            .acquire_timeout(Duration::from_secs(2))
            .connect_with(options)
            .await?;
        if let Err(error) = schema::initialize(&pool).await {
            pool.close().await;
            return Err(error);
        }
        Ok(Self(pool))
    }

    /// Read an atomic snapshot, or `None` before the first accepted command.
    pub async fn load(&self) -> Result<Option<Checkpoint>, Error> {
        let mut tx = self.0.begin().await?;
        let row = sqlx::query_as(
            "SELECT revision, projection, cursor FROM checkpoint WHERE singleton = 1",
        )
        .fetch_optional(&mut *tx)
        .await?;
        let pending = sqlx::query_scalar(
            "SELECT request_key FROM receipts WHERE response IS NULL ORDER BY request_key",
        )
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(row.map(|(revision, projection, cursor)| Checkpoint {
            revision,
            projection,
            cursor,
            pending,
        }))
    }

    /// Read the durable reply or pending state. Compare its fingerprint
    /// against the authorized request before returning a cached response.
    pub async fn lookup(&self, key: &str) -> Result<Option<Receipt>, Error> {
        let row =
            sqlx::query_as("SELECT fingerprint, response FROM receipts WHERE request_key = ?")
                .bind(key)
                .fetch_optional(&self.0)
                .await?;
        Ok(row.map(|(fingerprint, response)| Receipt {
            fingerprint,
            response,
        }))
    }

    /// Audit one page in primary key order, starting strictly after `after`.
    /// Pass the empty string for the first page. Only the offline owner may
    /// reconcile a sequence of pages, before admitting any other writer.
    pub async fn receipts(&self, after: &str, limit: u32) -> Result<Vec<(String, Receipt)>, Error> {
        if !(1..=128).contains(&limit) {
            return Err(Error::Invalid);
        }
        let rows = sqlx::query_as(
            "SELECT request_key, fingerprint, response FROM receipts
             WHERE request_key > ? ORDER BY request_key LIMIT ?",
        )
        .bind(after)
        .bind(limit)
        .fetch_all(&self.0)
        .await?;
        Ok(rows
            .into_iter()
            .map(|(key, fingerprint, response)| {
                (
                    key,
                    Receipt {
                        fingerprint,
                        response,
                    },
                )
            })
            .collect())
    }

    /// Advance one revision atomically. A pending command reserves its own key
    /// through resolution. Other independent effects can still be admitted.
    ///
    /// After a lost response, look up the key before retrying. Dropping an
    /// in-flight future does not prove the database rejected its commit.
    pub async fn commit(&self, change: Change<'_>) -> Result<(), Error> {
        self.commit_with_memory(change, &[]).await
    }

    /// Commit revocable bodies, index entries, the receipt and the journal as one
    /// revision. Keep bodies out of the supplied checkpoint, events and receipt.
    pub async fn commit_with_memory(
        &self,
        change: Change<'_>,
        memory: &[MemoryChange],
    ) -> Result<(), Error> {
        if change.key.is_empty()
            || change.key.len() > MAX_KEY
            || change.fingerprint.len() > MAX_KEY
            || change.projection.len() > MAX_PROJECTION
            || change.key.contains('\0')
            || change.fingerprint.is_empty()
            || change.projection.is_empty()
            || change
                .events
                .iter()
                .any(|event| event.is_empty() || event.len() > MAX_EVENT)
            || matches!(change.outcome, Outcome::Complete(b) | Outcome::Resolve(b) if b.is_empty() || b.len() > MAX_RECEIPT)
        {
            return Err(Error::Invalid);
        }
        let mut tx = self.0.begin_with("BEGIN IMMEDIATE").await?;
        let (revision, mut cursor): (u64, i64) =
            sqlx::query_as("SELECT revision, cursor FROM checkpoint WHERE singleton = 1")
                .fetch_optional(&mut *tx)
                .await?
                .unwrap_or_default();
        if change.expected_revision != revision {
            return Err(Error::Conflict);
        }
        let next_revision = i64::try_from(revision + 1).map_err(|_| Error::Invalid)?;
        write_receipt(&mut tx, &change).await?;
        memory::apply(&mut tx, memory).await?;
        for body in change.events {
            cursor = cursor.checked_add(1).ok_or(Error::Invalid)?;
            sqlx::query("INSERT INTO events (sequence, request_key, body) VALUES (?, ?, ?)")
                .bind(cursor)
                .bind(change.key)
                .bind(body)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query(
            "INSERT INTO checkpoint (singleton, revision, cursor, projection) VALUES (1, ?, ?, ?)
             ON CONFLICT(singleton) DO UPDATE SET revision = excluded.revision,
                 cursor = excluded.cursor, projection = excluded.projection",
        )
        .bind(next_revision)
        .bind(cursor)
        .bind(change.projection)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Return up to `limit` events strictly after the supplied cursor, in
    /// sequence order. Limits must be 1–1024. An exhausted cursor yields no rows.
    pub async fn events(&self, after: u64, limit: u32) -> Result<Vec<(u64, Vec<u8>)>, Error> {
        Ok(self
            .journal(after, limit)
            .await?
            .into_iter()
            .map(|(n, _, event)| (n, event))
            .collect())
    }

    /// Like [`Self::events`], retaining private request keys for startup replay.
    pub async fn journal(
        &self,
        after: u64,
        limit: u32,
    ) -> Result<Vec<(u64, String, Vec<u8>)>, Error> {
        if !(1..=1024).contains(&limit) {
            return Err(Error::Invalid);
        }
        let cursor = i64::try_from(after).map_err(|_| Error::Invalid)?;
        Ok(sqlx::query_as(
            "SELECT sequence, request_key, body FROM events WHERE sequence > ? ORDER BY sequence LIMIT ?",
        )
        .bind(cursor)
        .bind(limit)
        .fetch_all(&self.0)
        .await?)
    }

    /// Drain the connection pool and wait for the database workers to close.
    pub async fn close(self) {
        self.0.close().await;
    }
}

fn options(db_file: &Path) -> SqliteConnectOptions {
    SqliteConnectOptions::new()
        .filename(db_file)
        .create_if_missing(false)
        .foreign_keys(true)
        .synchronous(SqliteSynchronous::Full)
        .pragma("trusted_schema", "OFF")
        .pragma("secure_delete", "ON")
        .busy_timeout(Duration::from_millis(250))
        .disable_statement_logging()
}

async fn write_receipt(conn: &mut SqliteConnection, change: &Change<'_>) -> Result<(), Error> {
    let result = match change.outcome {
        Outcome::Observe => {
            let exists:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM receipts WHERE request_key = ? AND fingerprint = ? AND response IS NULL)")
               .bind(change.key).bind(change.fingerprint).fetch_one(conn).await?;
            return if exists { Ok(()) } else { Err(Error::Conflict) };
        }
        Outcome::Resolve(response) => {
            sqlx::query(
                "UPDATE receipts SET response = ?
                 WHERE request_key = ? AND fingerprint = ? AND response IS NULL",
            )
            .bind(response)
            .bind(change.key)
            .bind(change.fingerprint)
            .execute(conn)
            .await?
        }
        Outcome::Begin | Outcome::Complete(_) => {
            let response = match change.outcome {
                Outcome::Complete(response) => Some(response),
                _ => None,
            };
            sqlx::query(
                "INSERT INTO receipts (request_key, fingerprint, response)
                 VALUES (?, ?, ?)
                 ON CONFLICT(request_key) DO NOTHING",
            )
            .bind(change.key)
            .bind(change.fingerprint)
            .bind(response)
            .execute(conn)
            .await?
        }
    };
    if result.rows_affected() != 1 {
        return Err(Error::Conflict);
    }
    Ok(())
}
