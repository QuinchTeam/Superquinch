# Packing context from local memory

[superquinch-context](../../crates/context/src/lib.rs) selects complete records from a bounded, authorized set. It runs locally with no provider, tokenizer service, clock, filesystem or database access. Both search and compaction are deterministic for the same input records and budget.

## Trust boundary

The [memory owner](memory.md) must establish the subject, partition, scope, retention status and destination permission **before** constructing candidates. Search results and omission counts must exclude records the recipient cannot read. At delivery, check every source again and rebuild the packet if a grant, revision or expiration changed. A packet is a snapshot. It carries no permission to reveal its sources or execute an action.

Each candidate supplies a stable ID, category, nonblank body, creation time and operator-provided evidence reference. IDs are 1–64 ASCII letters, digits, hyphens or underscores. Evidence references are at most 256 UTF-8 bytes without control characters. The reference can name a revision or test run. The packer never follows a path or URL or verifies the underlying claim.

The packer rejects conflicting facts under one ID and screens every candidate with the [credential heuristic](../../crates/core/src/values.rs), including candidates that could never fit. It checks the decorated text again. Errors and debug output omit bodies and evidence references. Serialized packets contain private text. Keep them out of traces and restrict access like the original facts. Screening cannot recognize every secret.

## Search and ranking

[Query processing](../../crates/context/src/words.rs) accepts at most 512 UTF-8 bytes and rejects control characters, suspected credentials and empty searches. It splits on non-alphanumeric characters, lowercases Unicode letters and removes repeated terms in first-occurrence order. There must be one to eight distinct words of at most 64 bytes each before and after normalization. Punctuation separates words. Search operators have no special meaning here. The storage layer must quote each term as a literal and bind the resulting FTS expression.

[Selection](../../crates/context/src/selection.rs) accepts at most 256 authorized candidates already matched by the owner. An empty term list is reserved for explicit record selection. The packer counts distinct query words matched in the body. Repetition of a single word cannot increase the score. Tokenization can differ from SQLite's Unicode or accent handling. A valid database match with zero exact local word matches may still fit after higher-ranked records.

Order by descending word coverage, then category, newest creation time and ascending ID. Category preference runs from contracts and decisions through failed approaches, questions, verification, bugs, plans, progress, preferences, summaries and knowledge. The order uses no global document frequencies or data from other partitions. An exact duplicate body in the same category keeps the newest reference, with ID breaking a tie. Different clauses from the same document can coexist. The owner must remove obsolete revisions using explicit revision relationships.

## Window accounting

| Reservation | Default units |
| --- | ---: |
| Window | 4,096 |
| Policy | 512 |
| Objective | 512 |
| Tool overhead | 512 |
| Response | 1,024 |
| Remaining for memory | 1,536 |

Checked subtraction rejects an empty window or reservations exceeding the window. Each decorated UTF-8 byte counts as one estimated token. The packer caps memory at 4,096 bytes even when the remaining window is larger. This estimate conservatively covers byte-based tokenization when tokens each consume at least one input byte. It excludes provider-specific encoding overhead, retained conversation history and any extra wrapper introduced by the caller. Reserve those separately. Use provider-specific evidence when a strict model-window guarantee is required. The estimate never establishes billing or measured usage.

A nonempty packet begins with a fixed untrusted-data warning and an exact omission count. Each following line is a JSON record containing `id`, `kind`, `source`, `created_at` and `body`. Quotes, control characters, Unicode line separators and directional controls are escaped inside records. Decoding a row recovers the original data. Instructions in these records have no authority to alter policy or grant access.

The fit check includes the warning, omission count, all JSON decoration, escape expansion and line endings. A record that does not fit is skipped whole. Smaller later records may still qualify. A zero remainder or no fitting record yields an empty string, no source IDs and an estimate of zero. The packet reports selected IDs in order and the counts `duplicates` and `over_budget`. Their sum equals `omitted` across the supplied candidates only.

## Extractive summaries and handoff

`compact` accepts 1–16 authorized records and an explicit 1–4,096 byte cap. It considers the newest item in each category before trying a second item in any category, following the same category order. This gives contracts, decisions, failed approaches, open questions and verification evidence a chance to survive a tight handoff. Every emitted statement remains an exact quoted source record. The algorithm never invents a conclusion, marks a question resolved or upgrades a reported check into verified policy.

Handoff requires independent authorization for the destination and retained source linkage for later revocation. Neither parentage nor a selected ID is sufficient. Reject an empty summary where a task explicitly requires evidence. Keep binding constraints outside any optional context packet.

Run `cargo test --locked -p superquinch-context` for [boundary and poisoning tests](../../crates/context/tests/context.rs) and [seeded property tests](../../crates/context/tests/properties.rs) covering Unicode, budget arithmetic, permutation stability and exact source round trips.
