# Memory and context

The daemon stores explicitly contributed facts. A transcript, an untrusted repository or a provider instruction cannot silently become memory. See the [offline handoff](../../examples/memory.sh), [wire methods](../protocols/local.md#memory-commands), [packing algorithm](context-packing.md) and [ADR 0008](../decisions/0008-revocable-context.md).

## Scope and authority

Bind a local session once to a space. Omitted organization means personal. Project and workspace are operator-chosen identifiers, independent of checkout paths. Use unique identifiers for different projects and workspace generations. A workspace requires a project. No integration with an enterprise membership directory is implied. The daemon resolves the profile from the recorded session. **Every row below requires an identical provider profile and organization partition.** A peer messaging grant cannot confer memory access.

| Scope | Additional reader requirement |
| --- | --- |
| Global | Personal partition only. Only the preference category can be submitted. |
| Organization | An explicit organization. Other projects in that organization may read. |
| Project | Same explicit project, including other workspaces. |
| Workspace | Same explicit workspace and project. |
| Profile | No further sharing outside that profile and partition. |
| Session | Owner only, unless the owner grants an exact same-space session a time-limited read. Parentage alone grants nothing. |
| Task | Owner session and exact task ID. May survive completion until expiry. |
| Temporary | Same as task, with a live assignment. Removed when the task ends or is cancelled. |

The local OS operator can act for any session in the store. Assign separate OS users for mutually untrusted operators. No model, tool output or workspace input supplies a subject binding. The daemon authorizes explicit requests from trusted clients. [Subject checks](../../apps/daemon/src/projection/memory/catalog.rs) apply before querying or listing. The catalog validates labels, ownership, grants, expiry and source references when reopening a store.

## Search and use

1. Give a non-secret decision, contract, bug, plan, progress report, failed approach, verification observation, question, summary, preference or other knowledge a concise source reference. Use a revision or check ID where relevant. The reference is a provenance claim and grants no execution authority.
2. Search matches literal words within authorized bodies through the SQLite FTS5 index. The daemon passes only approved IDs and separately bound search terms. Ranking, omission counts, compaction and presentation use the filtered candidates. Global corpus frequencies cannot change the ordering. A body digest mismatch fails closed.
3. `memory compact` produces an extractive summary with exact quotations and source references. The operation cannot summarize a derived summary. Compaction can omit items. Inspect the returned sources. A session or task owns the result. Its expiry cannot exceed the earliest included source deadline.
4. Explicitly grant a session summary only after granting the destination access to every included source. Each read checks lineage. Loss of an author's source privilege removes that derivative. Withdrawal of a recipient's source grant blocks the recipient's derivative access. Task and temporary data cannot be handed off as session summaries.
5. For a manual assignment, `memory attach` persists a selection of references and a budget. A new successful attachment replaces the previous one. Dispatch rereads the selection, validates grants, computes the current objective and leased input size, and checks the packet fits. An absent, expired or inaccessible fact blocks execution. Replace the selection explicitly or cancel. A successful reservation records selected IDs and sends only the bounded, labeled packet to the worker. The fake reports counts without echoing private context or manufacturing a message receipt.

The [budget](context-packing.md#window-accounting) is a conservative estimate for additional context. Provider-native history, internal tools, system prompts and actual tokenization may be unavailable. Search never sends data to a provider. Attaching data to a real turn can disclose it to the provider. The daemon does not automatically recall facts for plan nodes, inject conversation history or infer approval from a memory record.

## Retention and recovery

Each store holds up to 256 live facts. Each fact has at most 16 active grants. Every contribution has a finite lifetime. Exclusive Unix deadlines are checked on read, in the daemon timer and at commit. Never depend on wall time alone for revocation. Use explicit revoke or forget and protect the local clock. The journal writer commits catalog changes, body removal, FTS maintenance and deletion of invalid derived rows together. A crash before commit preserves the old state. Repeat a command with the original key if its result was lost.

[Migration 0004](../../crates/storage/migrations/0004_memory.sql) adds a revocable body table and an external-content [FTS5](https://sqlite.org/fts5.html) index. Startup requires FTS5, checks the index against the content table and can repair an inconsistent derived index. It also compares stored IDs with the catalog. Explicit reindexing reads live bodies only. The event timeline contains references and lifecycle actions. It omits fact bodies, queries and packet text. Replaying a successful add with its old key returns the old receipt even after erasure.

SQLite storage is plaintext. [Secure deletion](https://sqlite.org/pragma.html#pragma_secure_delete) and the [FTS5 deletion option](https://sqlite.org/fts5.html#the_secure_delete_configuration_option) reduce retained database traces. They cannot recall a prompt, output receipt, provider copy, historical WAL, backup, log or disk snapshot. A pre-deletion backup may contain a still-valid fact. Keep it private and retire it under the same retention policy. Never restore an older backup into service without reconciling subsequent revocations and erasures.
