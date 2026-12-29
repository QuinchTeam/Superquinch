# ADR 0003. Local transactions before persistent execution

**Accepted direction 2026-12-29. Implementation deferred to Phase 2.**

## Context

The first runtime needs ordered facts and consistent observations, but it has no independent lifetime. Durable recovery introduces transactions, schema upgrades, access checks, retention, crash reconciliation and installation constraints that cannot be satisfied by saving a snapshot on exit.

## Decision

Keep Phase 1 in memory with bounded lifetime event growth. Introduce a storage member when the daemon can own it. Use SQLite through SQLx with [versioned migrations](https://docs.rs/sqlx/latest/sqlx/macro.migrate.html), per-connection foreign-key enforcement, bounded busy handling and [WAL](https://sqlite.org/wal.html) on a private local filesystem. Verify actual mode and SQLite features at startup. Keep the database and its WAL and shared memory files under equivalent permissions.

Use one logical writer. Atomically commit accepted command IDs, appended facts, projections and any outbox changes. External side effects occur outside database transactions and need leases, receipts and reconciliation. Use minimal append-only metadata with separately erasable payloads. Do not serialize live provider handles. Keep clients and adapters away from the driver.

Introduce [FTS5](https://www.sqlite.org/fts5.html) only with permission-filtered memory search and synchronized deletion. Test the linked engine rather than assuming every system library enables the extension. Do not require a separate database server or vector service.

## Consequences

WAL supports readers during writes but requires same-host coordination. Do not store a live WAL database on a network share. Exercise busy writers, checkpoints, disk exhaustion, interrupted migration, consistent backups and restore before making durability claims. Revisit only with evidence of a bottleneck or a new multi-host requirement.
