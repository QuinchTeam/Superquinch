# ADR 0008. Separate revocable memory from the command journal

Accepted for Phase 5, 2026-12-30.

## Context

Search, provenance and restart recovery must coexist with revocation. An append-only history containing every fact body would make deletion ineffective. Global ranking can leak changes in inaccessible records. Untrusted text can try to influence orchestration policy.

## Decision

Use an immutable session-to-space binding. Check the recorded profile and partition before scope, grant and provenance rules. Keep subject metadata and body digests in the durable projection. Commit fact text and its derived FTS entries in the same SQLite transaction, outside replayable command responses. Issue bounded literal searches with an explicit set of accessible IDs. Rank authorized matches locally. Use extractive summaries with one level of source lineage.

Keep attachments as references until the exact task is reserved. Recheck authority and budget at dispatch. A missing source blocks the turn. User and provider instructions cannot silently add memory, waive policy or raise a budget. The [context crate](../../crates/context/src/lib.rs) has no storage or launch authority.

## Trade-offs

A cap of 256 records bounds ranking and recovery cost. Large corpora need another measured design. Broader organizational sharing requires independently verified subject identities. Context byte estimates bound injected text, but cannot guarantee a provider's complete window or bill. Erasure cannot clean provider histories or old backups under separate control. See [retention](../architecture/memory.md#retention-and-recovery) and the [threat model](../security/threat-model.md).

## Evidence

[Storage faults](../../crates/storage/src/tests/memory.rs) verify integrity checks, rebuilds and rollback. [Owner regressions](../../apps/daemon/src/owner/tests/memory.rs) exercise expiry and cancellation. [CLI scenarios](../../apps/cli/tests/daemon/memory.rs) exercise all eight scopes, handoff, restart and revocation.
