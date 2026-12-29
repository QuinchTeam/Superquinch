# Orchestration and ownership

## Current execution

Both execution modes use one `Coordinator` and a bounded Tokio mailbox per owner. The temporary runtime owns adapter handles. The [daemon](../protocols/local.md) serializes durable changes behind authenticated IPC. It can admit new clients while a worker runs, but the next command waits for that turn to resolve. Each response has a separate oneshot channel. Once accepted, losing the response does not cancel the operation.

A task is a reservation on an idle session. `assign` gives it an ID and fixed owner. `execute` must match both. A second assignment, wrong owner, stale ID or duplicate execution is rejected. The adapter receives only the assignment and its recipient's pending messages. A valid result releases the reservation. A provider failure terminates the session, cancels its descendants and preserves the failure category.

The demo creates one supervisor, assigns one worker per input, executes worker turns in order, forwards each observed output and asks the supervisor to collate. It requires matching receipts and successful shutdown. Independent reservations illustrate fan-out and collection. They do not imply simultaneous provider execution.

| Budget | Current enforcement |
| --- | --- |
| Command mailbox | 32 operations, senders wait when full |
| Profiles | 16 distinct registrations per temporary runtime or durable store |
| Sessions | 64 total including closed sessions |
| Delegation | Root at zero, maximum depth four |
| Task ownership | One pending task per session, one running turn across the runtime |
| Lifetime work | 1,024 issued tasks and 1,024 issued messages, counted separately |
| Delivery | Eight pending envelopes per recipient, oldest first |
| Text | 1–4,096 UTF-8 bytes, including at least one non-whitespace character |
| Connections | 32 daemon connection tasks, one frame per stream, five seconds per read or write |
| Worker | 256 KiB input, 64 KiB output, 8 KiB discarded diagnostics, five seconds per attempt, two seconds for cleanup |
| Retries | A pure fake subprocess may restart once, after 50 ms, on a nonzero exit. No replay of uncertain work. |
| Durable changes | Reject new mutations at 8,192 committed revisions. An admitted turn can still commit its resolution. |

Persistent quotas span restarts. A normal mutation uses one revision and a turn uses two. Reusing a committed key consumes no additional revision. The supervisor independently caps concurrent workers at eight per process. The current daemon uses one. These limits do not impose OS memory limits, token budgets or a deadline on arbitrary in-process adapter code. The synchronous port remains restricted to trusted, nonblocking implementations.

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
