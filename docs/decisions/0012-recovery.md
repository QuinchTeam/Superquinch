# ADR 0012 · Audit recovery before resuming local service

Accepted for Phase 9 on 2026-12-30. Extends [ADR 0005](0005-local-daemon.md).

## Context

SQLite can commit internally consistent bytes that disagree at the application level. A changed result, misrouted receipt or stale inbox can survive integrity checks. Reissuing stored commands would risk repeating external effects. Rebuilding all data from events would require keeping message bodies and erased context in the append-only log.

## Decision

Keep one authoritative checkpoint, private bodies, per-command receipts and an ordered metadata journal in the same writer transaction. During open, validate the checkpoint and FTS index. Verify every private body against its original digest. Independently [fold the timeline](../../apps/daemon/src/projection/replay.rs) in pages of 128 and [audit receipts](../../apps/daemon/src/owner/replay.rs) in pages of 32 before resolving any pending effects.

Replay reconstructs session transitions, ownership, task outcomes, inbox order, delivery evidence, active fact IDs, plan attempts, native bindings and checkout state. It compares these with the checkpoint and checks authority for surviving routes. Metadata may precede a same-commit assignment. For a failed operation on a reserved worktree, the original request digest distinguishes create from reconcile. The latter can leave a reservation intact.

Reconstruct execution requests from retained references and editor inputs. Match their digests, issued IDs, results and prefix acknowledgments. Match generated references from other mutations against the exact command key in history. Some requests consumed data that is intentionally absent from the store. Check the retained response type and require an exact fingerprint on any retry. A failed audit stops service. Never use replay to repair, retry, authorize a tool or infer liveness.

For upgrades, support an [offline workflow](../implementation/recovery.md) using a verified, standalone SQLite snapshot, a disposable migration rehearsal and a fresh destination. Never overwrite the only copy. Require a separate explicit decision to cancel any unfinished graphs on a restored copy. Keep service auto-dispatch disabled throughout recovery. Refuse to start from an archive or uncommitted staging directory.

## Consequences

Startup cost grows with bounded history. [Measurements](../testing/performance.md) include a populated restart. Database and backup contents remain sensitive plaintext. Local integrity checks cannot authenticate a store against someone who can rewrite every table or the backup and manifest. Some evidence exists only in provider history or external workspaces. Reconciliation still requires operator review.

The owner serializes durable changes. A duplicate command cannot add a fresh row with the same key. At capacity, allow new control keys only for actual reductions in live authority, outstanding work or retained facts. Test this with concurrent authenticated clients and deterministic scheduler properties. Reconsider a concurrency model checker if synchronization moves outside the single writer.
