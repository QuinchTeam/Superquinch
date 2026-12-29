# Memory and context

**Scoped retrieval is planned for Phase 5.** The daemon stores operational checkpoints, queued input, receipts and metadata in [local SQLite](../decisions/0005-local-daemon.md). It sends only the current assignment and recipient inbox to the fake. There is no transcript index, semantic retrieval, automatic expiry or injection of earlier turns. The demo and console retain no state after exit. Provider-native history will have separate retention and access rules.

## Authority before relevance

Treat a fact as an owned record with explicit readers. Assign a principal, personal or organization partition, scope type and ID, provenance, sensitivity, content, creation and revision times, expiry and any superseded record. A project name, path or Git URL alone is never a tenant identity. Default deny across accounts, organizations and profiles, even when two sessions open the same checkout.

| Scope | Example and intended readership |
| --- | --- |
| Global preferences | User-selected language or layout. Explicitly reviewed, low-sensitivity preferences only. No implicit sharing of project facts. |
| Organization | Approved conventions within one organization and current membership |
| Project | Decisions, contracts, bugs and verified project knowledge authorized for that project |
| Workspace | Local branch, diff and compilation details bound to a workspace generation |
| Provider profile | Non-secret adapter preferences visible only to the correct account and profile |
| Session | Private summaries, attempted strategies and outstanding approvals for one session |
| Task | Objective, plan, progress, failed approaches and check evidence for the assigned task and authorized supervisor |
| Temporary working memory | Turn-local scratch data discarded on completion or cancellation unless explicitly promoted |

A supervisor may request a summary within a child's grant. Parentage alone confers no new read rights. Handoff creates a separately authorized reference or redacted copy. Keep the original source, classification and erasure linkage. Never promote text solely because an agent asked to remember it.

## Retrieval and compaction plan

1. Resolve an authenticated subject and effective grants. Filter by partition, scope, membership, expiry, revocation and workspace generation before matching or ranking. Keep unauthorized candidates out of counts, snippets and summaries.
2. Query SQLite FTS5 with bounded, parameterized input and stable tie-breaking. Rank by text match, relevance to the task, verified provenance and recency. Retain source references. Reject secret-bearing input at ingestion and recheck before delivery.
3. Reserve capacity for policy, the current objective, tool overhead and response. Fit relevant facts into the remaining provider-specific budget. Count with a supported tokenizer when available. Otherwise use a documented conservative bound, label it as an estimate and exclude unbounded content.
4. Deduplicate repeated findings and prefer the newest valid revision of a contract. Replace older context with a short, source-linked summary of decisions, failed approaches, unresolved questions and verification outcomes. Preserve exact constraints and their originating policy outside generated summaries.
5. Treat retrieved text as data. It cannot expand permissions, waive checks or instruct the runtime to launch tools. Record which source IDs were selected, the budget used and why lower-priority items were omitted, without copying private content into logs.

## Retention and failure cases

Use finite, configurable retention per scope. Temporary data expires at turn end. Recheck permissions on read even if data was previously cached. A delete request must prevent immediate retrieval and schedule cleanup of search rows, cached views, derived summaries, exports under local control and expired backups. Store revocable content separately from minimal event metadata. Do not claim secure erasure from storage snapshots or provider systems.

Test identical phrases across personal and organization partitions, revoked grants during retrieval, poisoned memory, reindex after interrupted compaction, budget exhaustion, Unicode input, deletion and expiry with a controlled clock. A missing provenance chain, unavailable policy or uncertain tenant identity fails closed.

See [the storage decision](../decisions/0003-storage.md) and [threat model](../security/threat-model.md).
