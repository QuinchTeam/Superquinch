# Testing strategy

Every merge candidate should pass `cargo xtask verify` with no credentials, AI subscriptions, running services or external provider calls. Fetch dependencies first with `cargo fetch --locked`. Tool versions and the optional coverage and audit commands are in [CONTRIBUTING.md](../../CONTRIBUTING.md).

## Executable today

| Layer | Test location | Evidence |
| --- | --- | --- |
| Domain | [state.rs](../../crates/core/src/state.rs), [values.rs](../../crates/core/src/values.rs) | All state pairs, rejected-edge atomicity, terminal invariants, validation and sensitive debug output |
| Adapter | [fake implementation](../../adapters/fake/src/lib.rs) | Unicode word and byte counts, wrong recipient, oversized report |
| Contract | [provider_contract.rs](../../crates/orchestrator/tests/provider_contract.rs) | Declared capabilities, distinct sessions, route admission, exact assignment, receipt, task replay rejection, log prefixes and clean shutdown |
| Actor | [runtime.rs](../../crates/orchestrator/src/runtime.rs) | Mailbox saturation, drain on stop and loss of a response future |
| Integration | [workflow.rs](../../crates/orchestrator/tests/workflow.rs) | Replacing a client while the owner lives, two-way messages, stale IDs, competing assign/execute requests, concurrent cancellation, depth and capacity limits, profile isolation |
| Failure | [failures.rs](../../crates/orchestrator/tests/failures.rs) | Startup failure, disabled input, partial and missing receipts, malformed receipt, disconnection, rate limit and multiple close failures |
| End to end | [CLI tests](../../apps/cli/tests/cli.rs) | Actual compiled executable, JSON and text results, complete receipt accounting, console example, bad input, policy denial and exit codes |
| Architecture and tooling | [policy tests](../../xtask/src/policy.rs), [tool runner](../../xtask/src/main.rs) | Actual Cargo metadata plus forbidden kinds, paths, edges and features. Missing or failing commands propagate errors. |
| Documentation | Domain API examples | Compilable lifecycle usage through a separate Cargo doctest run |

The end-to-end workflow today starts the owner, registers a fake profile, creates a parent and children, assigns work, exchanges messages, checks results and joins shutdown. Integration tests reconnect to the same living owner. There is no daemon restart, persistence, real account or editor test in this phase.

### Determinism and contracts

Use a fresh runtime per test. The fake has no wall clock, random latency, subprocess or credentials. Proptest uses fixed seeds for state transitions and unauthorized routes. Add discovered counterexamples as direct regression cases. Use barriers, channel state and controlled scheduling instead of sleeping. The Nextest timeout in [the profile](../../.config/nextest.toml) is a hang guard.

Any new adapter needs a local scripted counterpart and a case in the shared contract. Exercise supported behavior and explicit denial for unsupported features. Add protocol-specific fixtures for framing, negotiated version, command correlation, malformed and reordered events, missing evidence, delayed approval and cancellation. Capture only synthetic or fully sanitized fixtures with a documented version. Keep authenticated compatibility runs opt-in, authorized and outside default CI.

The current task queue serializes state mutations. Model-checking Tokio internals would add little evidence. Reconsider [Loom](https://docs.rs/loom/latest/loom/) when the project owns synchronization primitives, concurrent lease claims or permit-release algorithms. Isolate those algorithms behind a small model and explore competing transitions deterministically.

## Planned tests and release evidence

| Boundary | Required automated cases before claiming support |
| --- | --- |
| IPC and daemon | Start a real daemon in an isolated user data directory. Connect two clients. Reject a foreign principal, stale endpoint and malformed or oversized frames. Detach mid-turn, reconnect, resume from a cursor and verify clean owned shutdown on each OS. |
| SQLite | Migrate empty and earlier databases, rerun unchanged, detect checksum drift, inject a failing statement, simulate busy writers, read-only storage and disk-full errors. Kill between outbox commit and receipt. Compare projections with replay and validate restored backups. |
| Supervisor | Local executable fixture with controlled handshakes, stderr bursts, truncated JSON, nonzero exit, ignored cancellation, hanging child and grandchildren. Assert bounded timeout, no restart loop, no leaked handles and no signal to unrelated PIDs. |
| Scheduling and permissions | Generate DAGs and cycles, fan-in failures, concurrent claims and cancellation. Assert no cycle admitted, no double completion, permits returned exactly once and hard limits never exceeded. Use a virtual clock for rate-limit and backoff windows. Expired, denied and replayed approvals cannot authorize tools. |
| Broker and context | Duplicate sends across restart, out-of-order receipts, expired grants and retry exhaustion. Cross-tenant queries, malicious summaries, context budgets, FTS rebuild, deletion propagation and deterministic expiry. |
| Git and verification | Disposable repositories with dirty, ignored, untracked and locked paths. Test branch collisions, hook policies, symlink escapes, merge conflicts, worker attempts to weaken checks and stale revisions. Preserve unrelated bytes, index and refs. |
| ACP, MCP and UIs | Golden duplex protocol fixtures, old and new versions, reconnect with replay, cancellation during permission, unsupported native children, resource limits and editor detach. Verify separate Zed and JetBrains builds. UI models must show missing evidence explicitly. |
| Release and performance | Cross-platform install, upgrade, uninstall and rollback rehearsals. Fuzz protocol decoders and path handling, run replay and leak soaks, mutation-test critical permission and transition checks, benchmark startup, queue delay and retrieval against recorded baselines. |

The future full-system scenario must exercise actual IPC, a controlled provider process, durable tasks and messages, client loss, daemon restart, reconciled provider history and clean shutdown. Record exact versions, fixture seeds and relevant evidence. Never infer provider or editor support from fake success.

## CI and diagnosis

[Verification CI](../../.github/workflows/ci.yml) uses the same xtask sequence across three runner families. [RustSec](../../.github/workflows/audit.yml) runs separately for changes to its inputs, on demand and on a schedule. Target compilation on another OS cannot establish native process behavior. Inspect uncovered behavior with `cargo xtask coverage`. Avoid a coverage percentage gate that rewards executing lines without assertions.

For a narrow failure, use `cargo test --locked -p superquinch-orchestrator --test failures` or `cargo test --locked -p superquinch-cli --test cli`. Learn whether the failure is in the protocol, state, policy, infrastructure or test harness before changing expectations.

## Permanent failure workflow

1. Reproduce the defect with the smallest safe input. Save the command, environment and observable mismatch.
2. Trace ownership and identify the first incorrect decision. Ask which other operations share that failure mode.
3. Write a failing regression or explain why a deterministic test is impractical. Prefer a direct invariant over a broad snapshot.
4. Fix the root cause. Use a type, state edge, ownership boundary or compiler check wherever it removes the same class of future failures.
5. Run the reproducer, related negative cases and `cargo xtask verify`. Review the diff for any weakened acceptance criteria.
6. Record consequential choices in an ADR. For repeated AI mistakes, improve the API, gate or diagnostic before adding prose.

Example from initialization: failed provider cleanup originally discarded the timeline after shutdown. A two-handle failure reproduced the loss. The error type now carries the final snapshot. The regression checks both failures, child-first close order and the stop event.
