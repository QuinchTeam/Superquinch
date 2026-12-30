//! Reversible fact storage and a derived FTS5 index. The owner supplies an
//! allowlist after checking scope, grants, provenance, revocation and time.
use sqlx::{QueryBuilder, Sqlite, SqliteConnection};

use super::{Error, Store};

const MAX_FACTS: usize = 256;
const MAX_BYTES: usize = 4096;
const MAX_TERMS: usize = 8;

/// A change applied only as part of a journal transaction.
/// Do not include revocable body text in durable receipts or event data.
#[derive(Clone)]
pub enum MemoryChange {
    /// Insert a fresh fact. Superseding a fact requires a distinct ID.
    Put {
        /// Canonical lowercase hyphenated UUID.
        id: String,
        /// Private UTF-8 text, 1–4,096 bytes.
        body: String,
    },
    /// Remove a live fact and its indexed tokens.
    Delete {
        /// Existing fact ID.
        id: String,
    },
    /// Replace the derived index from the current set of bodies and verify it.
    Rebuild,
}

fn valid_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, byte)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                matches!(byte, b'0'..=b'9' | b'a'..=b'f')
            }
        })
}

impl Store {
    /// Reconcile the daemon's complete private catalog at startup. Do not expose
    /// this unfiltered list to a client. IDs are in stable ascending order.
    pub async fn memory_ids(&self) -> Result<Vec<String>, Error> {
        let ids: Vec<String> =
            sqlx::query_scalar("SELECT id FROM memory_facts ORDER BY id LIMIT 257")
                .fetch_all(&self.0)
                .await?;
        if ids.len() > MAX_FACTS || ids.iter().any(|id| !valid_id(id)) {
            return Err(Error::Database);
        }
        Ok(ids)
    }

    /// Return only authorized (ID, body) pairs in ascending ID order. Empty
    /// terms read the exact allowlist. Otherwise match any of up to eight
    /// literal Unicode alphanumeric words, without corpus-wide scores.
    pub async fn memory_search(
        &self,
        allowed: &[String],
        terms: &[String],
    ) -> Result<Vec<(String, String)>, Error> {
        if allowed.is_empty() {
            return Ok(Vec::new());
        }
        if allowed.len() > MAX_FACTS
            || allowed.iter().any(|id| !valid_id(id))
            || terms.len() > MAX_TERMS
            || terms.iter().any(|term| {
                !(1..=MAX_BYTES).contains(&term.len()) || !term.chars().all(char::is_alphanumeric)
            })
        {
            return Err(Error::Invalid);
        }

        let mut query = QueryBuilder::<Sqlite>::new(
            "SELECT f.id, f.body FROM memory_facts AS f WHERE f.id IN (",
        );
        let mut ids = query.separated(", ");
        for id in allowed {
            ids.push_bind(id.as_str());
        }
        query.push(")");
        if !terms.is_empty() {
            // SQL parameter binding alone does not neutralize MATCH operators.
            // Even words such as OR, NOT and NEAR are quoted as FTS literals.
            let expression = terms
                .iter()
                .map(|word| format!("\"{word}\""))
                .collect::<Vec<_>>()
                .join(" OR ");
            query.push(" AND EXISTS (SELECT 1 FROM memory_fts WHERE rowid = f.fact_rowid AND memory_fts MATCH ")
                .push_bind(expression)
                .push(")");
        }
        query.push(" ORDER BY f.id");
        Ok(query.build_query_as().fetch_all(&self.0).await?)
    }
}

pub(super) async fn apply(
    conn: &mut SqliteConnection,
    changes: &[MemoryChange],
) -> Result<(), Error> {
    // A complete replacement can delete and add one full catalog, then reindex.
    if changes.len() > MAX_FACTS * 2 + 1 {
        return Err(Error::Invalid);
    }
    for change in changes {
        match change {
            MemoryChange::Put { id, body } => {
                if !valid_id(id) || !(1..=MAX_BYTES).contains(&body.len()) {
                    return Err(Error::Invalid);
                }
                let row: Option<i64> = sqlx::query_scalar(
                    "INSERT INTO memory_facts(id, body) VALUES (?, ?)
                     ON CONFLICT(id) DO NOTHING RETURNING fact_rowid",
                )
                .bind(id.as_str())
                .bind(body.as_str())
                .fetch_optional(&mut *conn)
                .await?;
                let row = row.ok_or(Error::Conflict)?;
                sqlx::query("INSERT INTO memory_fts(rowid, body) VALUES (?, ?)")
                    .bind(row)
                    .bind(body.as_str())
                    .execute(&mut *conn)
                    .await?;
            }
            MemoryChange::Delete { id } => {
                if !valid_id(id) {
                    return Err(Error::Invalid);
                }
                // External-content FTS requires the original row and body to
                // identify every old token. Remove them before the source row.
                sqlx::query(
                    "INSERT INTO memory_fts(memory_fts, rowid, body)
                     SELECT 'delete', fact_rowid, body FROM memory_facts WHERE id = ?",
                )
                .bind(id.as_str())
                .execute(&mut *conn)
                .await?;
                let deleted = sqlx::query("DELETE FROM memory_facts WHERE id = ?")
                    .bind(id.as_str())
                    .execute(&mut *conn)
                    .await?;
                if deleted.rows_affected() != 1 {
                    return Err(Error::Conflict);
                }
            }
            MemoryChange::Rebuild => rebuild(conn).await?,
        }
    }
    Ok(())
}

async fn integrity(conn: &mut SqliteConnection) -> Result<(), sqlx::Error> {
    // rank=1 checks both the index structure and agreement with external content.
    sqlx::query("INSERT INTO memory_fts(memory_fts, rank) VALUES ('integrity-check', 1)")
        .execute(conn)
        .await?;
    Ok(())
}

async fn rebuild(conn: &mut SqliteConnection) -> Result<(), Error> {
    sqlx::query("INSERT INTO memory_fts(memory_fts) VALUES ('rebuild')")
        .execute(&mut *conn)
        .await?;
    integrity(conn).await?;
    Ok(())
}

pub(super) async fn verify(conn: &mut SqliteConnection) -> Result<(), Error> {
    // FTS5 has a separate persistent secure-delete option. Restore it if a
    // maintenance tool disabled it. Neither option erases backups or old WALs.
    sqlx::query("INSERT INTO memory_fts(memory_fts, rank) VALUES ('secure-delete', 1)")
        .execute(&mut *conn)
        .await?;
    match integrity(conn).await {
        Ok(()) => Ok(()),
        // SQLITE_CORRUPT_VTAB indicates a failed FTS integrity check. Other
        // errors (I/O, lock, missing table) must propagate without a rebuild.
        Err(e) if e.as_database_error().and_then(|db| db.code()).as_deref() == Some("267") => {
            rebuild(conn).await
        }
        Err(e) => Err(e.into()),
    }
}
