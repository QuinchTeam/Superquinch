# Orchestration and ownership

## Current execution

Both execution modes use one `Coordinator` and a bounded Tokio mailbox per owner. The temporary runtime runs one synchronous turn at a time. The [daemon](../protocols/local.md) serializes durable changes behind authenticated IPC while [independent tasks](../../apps/daemon/src/turns.rs) drive subprocesses. Each command has a separate reply channel. Once a turn is accepted, losing the response does not cancel it.

A task is a reservation on an idle session. `assign` gives it an ID and fixed owner. `execute` must match both. A second assignment, wrong owner, stale ID or duplicate execution cannot start another turn. The owner snapshots the assignment and [pending messages](messaging.md), then commits the running reservation before dispatch. A native conversation can also retain its own prior context.

Siblings and independent roots may run concurrently, including sessions on one profile. A running ancestor or descendant blocks admission. A valid result or confirmed interruption releases the session. A provider failure closes it and cancels its descendants. The daemon preserves a typed execution receipt even when the caller disconnects. [Recovery](session-lifecycle.md#recovery-boundary) distinguishes confirmed failure from uncertain effects.

The owner checks each notice against the live session and attempt key. A turn waits for a durable acknowledgement of each native binding or permission decision. The owner can meanwhile service other turns, queries and [one-use approvals](../protocols/local.md#approval-watch-and-decision). A watch channel holds the latest progress for each attempt. The progress view can skip intermediate updates.

The demo creates one supervisor, assigns one worker per input, executes worker turns in order, forwards each observed output and asks the supervisor to collate. It requires matching receipts and successful shutdown. Independent reservations illustrate fan-out and collection. They do not imply simultaneous provider execution.

| Budget | Current enforcement |
| --- | --- |
| Command mailbox | 32 operations, senders wait when full |
| Profiles | 16 distinct registrations per temporary runtime or durable store |
| Sessions | 64 total including closed sessions |
| Delegation | Root at zero, maximum depth four |
| Task ownership | One task per session, one turn in the temporary runtime, up to eight simultaneous reservations in the daemon |
| Lifetime work | 1,024 issued tasks and 1,024 issued messages, counted separately |
| Delivery | Eight pending envelopes per recipient, oldest first |
| Instructions, messages, steering and fake output | 1–4,096 UTF-8 bytes, including at least one non-whitespace character |
| Connections | 32 daemon connection tasks, one frame per stream, five seconds per read or write |
| Provider controls | 16 notices shared across attempts, one queued steering request per turn in addition to one awaiting confirmation |
| Permissions | Eight waiting listeners in total, one per session. One outstanding challenge at a time per session, up to 32 host requests per turn. A decision expires after 30 seconds. |
| Provider queries | Reject new discovery, native registration and native listing jobs when 16 or more jobs are outstanding, including turn jobs |
| Fake worker | 256 KiB input, 64 KiB output, 8 KiB discarded diagnostics, five seconds per attempt |
| Native process | Eight seconds for a version probe. After preflight, 30 seconds for a list or 300 seconds for a turn, including permission waits. Writes have a five-second deadline. |
| Native pipes | 1 MiB per input chunk or output line, 8 MiB total stdin, 16 MiB total stdout, at most 32,768 output lines, 1 MiB discarded stderr |
| Native result | Nonblank, at most 32 KiB of UTF-8 and 60,000 bytes as a JSON string. Partial output cannot complete a task. |
| Cleanup | Three seconds for native interruption evidence or a graceful EOF drain. Forced process cleanup has a separate two-second limit. |
| Retries | A pure fake subprocess may restart once, after 50 ms, on a nonzero exit. No automatic native retry or account switching. |
| Durable changes | Reject new mutations at 8,192 committed revisions. Admitted turns can still record observations and resolve. |

Persistent quotas span restarts. An ordinary mutation uses one revision. A turn uses a reservation and a resolution, plus any intervening binding and permission records. Reusing a committed key consumes no additional revision. The supervisor's eight process permits are shared by fake workers, probes, listings and native turns. A reservation does not guarantee a permit. Concurrent queries can exhaust capacity and cause preflight or launch to fail.

There is no graph scheduler, workspace exclusion, OS memory cap or enforced spend budget yet. Only use trusted workspaces where overlapping access is acceptable. Usage reports can be unavailable or cumulative. They cannot serve as hard limits. The temporary runtime has no preemptive deadline and accepts only trusted, bounded Rust implementations.

## Planned scheduling

An AI planner may propose task descriptions, dependencies, estimates and candidates. Deterministic admission must reject unauthorized requests before allocating processes. Clients submit proposals rather than mutating projections.

1. Bind a proposal to an owner, project and workspace. Check every reference, unique identity, parent depth and cumulative fan-out. Reject missing dependencies, self-edges and cycles using a topological walk before commit.
2. Run only ready tasks whose dependencies satisfy their declared outcome policy. Order by effective priority, age and stable sequence. Reserve global, profile, workspace and tool permits atomically. A waiting task holds no partial reservation.
3. Record each attempt, lease and budget reservation before dispatch. Run providers under independent supervised workers. Reconcile returned usage against reservations. If a hard policy requires metering and no safe upper bound exists, refuse dispatch.
4. Release permits on all observed terminal paths. Fan-in waits for definitive predecessor results. A failed prerequisite blocks dependants and escalates the cause to the owning supervisor. Cancellation propagates to authorized descendants and stops new dispatch.
5. Respect retry-after hints, maximum attempts, cumulative cost and elapsed time. Apply bounded exponential backoff with jitter for retryable, idempotent cases only. Never switch accounts to route around limits. Unknown side effects require reconciliation.

## Planned verification loop

The user or a trusted project policy selects revision-bound checks. A worker cannot edit the policy or replace its own evidence. Run approved compilers, tests, linters, builds and custom checks under the same isolation boundary as tools. Future evidence may include runtime logs, browser checks and an independent review tied to a specific diff.

Record the check identity and digest, workspace revision, exit status, relevant location, sanitized diagnostic and possible remediation. Invalidate results after a revision or check change. Route failures back to the task owner under an explicit correction-attempt and resource budget. Stop on repeated identical failures, exhausted budgets or a request for new permissions. Escalate with the evidence intact. No autonomous merge or publication follows success.

See [delivery](messaging.md), [testing](../testing/strategy.md) and [the ticket dependencies](../implementation/backlog.md).
