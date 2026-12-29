# ADR 0003. Local transactions before persistent execution

**Accepted 2026-12-29.** [ADR 0005](0005-local-daemon.md) records the implemented Phase 2 subset, including plaintext retention and the limits of recovery.

## Context

The first runtime needs ordered facts and consistent observations, but it has no independent lifetime. Durable recovery introduces transactions, schema upgrades, access checks, retention, crash reconciliation and installation constraints that cannot be satisfied by saving a snapshot on exit.

## Decision

Keep Phase 1 in memory with bounded lifetime event growth. The daemon owns a storage member using SQLite through SQLx with [versioned migrations](https://docs.rs/sqlx/0.9.1/sqlx/migrate/struct.Migrator.html), per-connection foreign-key enforcement, bounded busy handling and [WAL](https://sqlite.org/wal.html) on a private local filesystem. Verify journal mode on open. Keep database and sidecar files under equivalent permissions.

Use one logical writer. Atomically commit accepted command IDs, appended facts, projections and any outbox changes. External side effects occur outside database transactions and need leases, receipts and reconciliation. Use minimal append-only metadata with separately erasable payloads. Do not serialize live provider handles. Keep clients and adapters away from the driver.

Introduce [FTS5](https://www.sqlite.org/fts5.html) only with permission-filtered memory search and synchronized deletion. Test the linked engine rather than assuming every system library enables the extension. Do not require a separate database server or vector service.

## Consequences

WAL supports readers during writes but requires same-host coordination. Do not store a live WAL database on a network share. Exercise busy writers, checkpoints, disk exhaustion, interrupted migration, consistent backups and restore before making durability claims. Revisit only with evidence of a bottleneck or a new multi-host requirement.
