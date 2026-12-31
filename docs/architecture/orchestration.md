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
| Plans | 16 durable graphs per store, 32 tasks and 80 total proposed attempts per graph. Up to eight direct predecessors per join. |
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
| Durable changes | At 8,192 committed revisions, reject new ordinary mutations. Permit actual cancellations, revocations and erasures. Previously admitted plans retain their [64 scheduling changes](scheduling.md#pause-and-resume), including changes already used. Admitted work, reconciliation and expiration can finish. |

Persistent quotas span restarts. An ordinary mutation uses one revision. A turn uses a reservation and a resolution, plus any intervening binding and permission records. Reusing a committed key consumes no additional revision. The supervisor's eight process permits are shared by fake workers, probes, listings and native turns. A reservation does not guarantee a permit. Concurrent queries can exhaust capacity and cause preflight or launch to fail.

The temporary runtime has no preemptive deadline and accepts only trusted, bounded Rust implementations. There is no OS memory quota. Checkout ownership requires an explicit daemon reservation. Real profiles can refer to overlapping directories. Coordinate manual turns explicitly.

## Durable scheduling

Submit [a plan](../protocols/local.md#plans-and-delivery) to the running daemon. The [scheduler](scheduling.md) accepts data and deterministic time inputs. Only the daemon can resolve a public UUID to a profile, compute authority, admit independent owners and start workers. Plan admission requires idle owners. While active, each graph reserves its session trees against conflicting plans and manual assignments, executions or cancellation. Siblings may be independent. Interventions and extra messages still use the owner's live control paths.

An [editor team](../decisions/0014-editor-teams.md) translates one objective into a bounded set of independent roles. No editor can supply the underlying graph or use a regular plan to acquire a role session. The daemon authenticates each member before dispatch. Only the bridge aggregates results for display.

The journal owner rotates among eligible plans on every grant. It includes external running jobs in the contention snapshot. Parallel, profile and workspace limits constrain each new claim against that snapshot. A pure fake owns an independent logical workspace. Native sessions without a managed checkout share a conservative workspace key because their private policy roots may overlap. A ready checkout gives its owning session a distinct key. A plan cannot change checkout while active. A manual task outside the reserved tree uses the ordinary daemon limits. Profile limits in a plan are admission constraints for that plan's dispatches, not account-wide process quotas.

On a timer or owner event the [driver](../../apps/daemon/src/owner/schedule.rs) reaps expired messages, marks due deadlines and claims eligible tasks. It rechecks dependency forwarding at the final dispatch boundary, binds a fresh task UUID and commits that reservation before starting I/O. A failed join leaves no partial input. A failed prerequisite blocks dependent work. The graph is finite. Neither provider replies nor native-child updates can add tasks. The provider may emit child metadata scoped to a local parent and attempt. Filtering repeated status updates does not infer liveness, privileges or completion.

A [scheduling pause](scheduling.md#pause-and-resume) blocks new claims. Active attempts continue. Prepare a paused plan in one transaction when no initial task may run before review.

Cancellation keeps a live permit until resolution. Deadline expiry requests interruption and bars a late result from satisfying the join. A confirmed normal completion can win an explicit cancellation race. Real turns with unknown effects are never retried automatically. An unavailable pure worker may retry within the plan budget. Its eligible inputs remain queued. Revocation, expiry or cancellation cannot donate join inputs to an unrelated task. See [ADR 0007](../decisions/0007-durable-plans.md).

## Operator-led desktop teams

The [desktop workflow](../desktop.md#work-as-a-team) offers automatic delegation with a Codex lead and manual planning. An operator selects the approved profiles, task limit and worker settings. A lead-only objective with coordination enabled allows one batch. The daemon resolves validated tool targets to existing workers, fresh sessions or manual handoffs. Each new session gets the same workspace grant. A direct update, review, manual report or broadcast never authorizes another batch.

[ADR 0017](../decisions/0017-worker-delegation.md) describes the protocol and partial failure cases. The owner checks the full batch against a disposable projection before committing each assignment separately. It waits for automated assignments to settle and reserves space for one lead review. The review can use task receipts and explicit failure markers. A report from interactive Claude Code requires the operator to copy the answer. In manual planning, proposals remain editable text until the operator submits them.

The owner services ordinary scheduled deadlines and claims before eligible chat work. Search pending deliveries in insertion order for the first available session. Preserve FIFO per member while allowing an unrelated member to progress. The global live-attempt ceiling remains eight. Chat turns may overlap when the pinned configuration permits read-only Codex or text-only Claude with interactive approvals disabled. Limit this to two concurrent turns per eligible profile. Serialize other native chat work. An ordinary native launch cannot enter a shared workspace held by chat. Isolated managed checkouts keep their existing rules.

Chat relies on the same attempt ledger, launch checks, timeouts and receipt logic as direct work. The desktop does not create a durable autonomous plan from provider text. The lead never controls limits, policies, retries or approval decisions.

## Verification and correction

An authenticated operator selects a fixed [check](verification.md) by name and inspected fingerprint for a [managed checkout](workspaces.md). The owner reserves a durable job before any process launch. Output is bounded and treated as untrusted. Only the supervisor's independent execution can produce a successful result. Policy, criterion or checkout drift invalidates the evidence.

Novel failures debit the correction journal. A later deliberate task in the owning session receives one pending finding as untrusted data if the task has no explicit context attachment. The offer is recorded before execution and never implies receipt. A failed launch does not automatically repeat it. External review can only request correction. Repeated findings, elapsed time or budget exhaustion close that loop. A later deliberate check after a pass begins a fresh review under the original lease deadline. Integration requires a fresh pass on every required check.

See [delivery](messaging.md), [testing](../testing/strategy.md) and [the ticket dependencies](../implementation/backlog.md).
