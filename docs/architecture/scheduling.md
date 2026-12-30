# Task graph scheduling

Phase 4 adds a deterministic [scheduler](../../crates/scheduler/src/lib.rs) and a [daemon host](../../apps/daemon/src/projection/plans.rs). The caller supplies a complete proposal. The host authenticates it, resolves session owners, checks message routes and serializes changes. The scheduler evaluates a proposal without opening a file, launching a process, consulting a provider or reading the clock.

## Submit and inspect

Use `superquinch plan submit FILE` or `superquinch plan submit -` for JSON on stdin. Both the file and encoded [RPC request](../protocols/local.md) must fit 64 KiB. Keep the file private. Instructions and committed results remain in the local store.

This example expects three idle fake sessions. Replace the UUIDs with two child sessions and their parent, respectively. Queue at least one message for each child from its parent before submitting the plan. Each child counts its inbox. The parent receives the two outputs in the order specified by `depends_on`.

```json
{
  "limits": { "parallel": 2, "elapsed_ms": 60000, "tokens": 0, "cost_micros": 0 },
  "tasks": [
    {
      "label": "left",
      "session": "00000000-0000-4000-8000-000000000001",
      "instruction": "count"
    },
    {
      "label": "right",
      "session": "00000000-0000-4000-8000-000000000002",
      "instruction": "count"
    },
    {
      "label": "collect",
      "session": "00000000-0000-4000-8000-000000000003",
      "instruction": "report",
      "depends_on": ["left", "right"],
      "include_results": true
    }
  ]
}
```

- `plan list` returns plan summaries. `plan show PLAN` returns the current view and the daemon task UUID for each dispatched attempt. Inspect an individual execution with `task result TASK`.
- `plan wait PLAN` polls the view and exits unsuccessfully if time runs out or any node ends without success. Timing out or losing the client leaves the plan under daemon ownership.
- `plan cancel PLAN [--label NAME]` stops a whole plan or one node and its dependency descendants. The reply acknowledges the request. Inspect the view until `done` is true. That flag means all nodes are terminal. Check individual states for success.
- A submission uses the normal durable request key. Retry an uncertain submission with the same key and unchanged proposal. The daemon generates a separate plan UUID and execution references. A task label is unique within a plan.

## Pause and resume

Pausing stops **new attempts across a whole plan**. A running provider keeps working and can still consume resources, request approval or finish. Use interruption or cancellation for work that must stop. Ordinary single-session turns have no scheduling pause.

1. Use `superquinch plan submit --paused FILE` to reserve the sessions and block the first claim atomically. Ordinary submission can dispatch immediately.
2. Run `superquinch --json plan show PLAN`. Inspect the tasks, `view.deadline_ms` and `view.control`. A missing control or `can_change: false` means the action is unavailable. A new prepared plan has revision 1.
3. Use `superquinch plan pause PLAN --revision N` or `superquinch plan resume PLAN --revision N`. Replace `N` with the observed `view.control.revision`. Resuming permits immediate dispatch. See the [example](../../examples/plan.sh).
4. A claim, settlement, timer transition, cancellation or other control changes the plan revision. If the view is stale, inspect it again before deciding. After an uncertain response retry the **identical** arguments and request key. A receipt describes that decision. Always read the current state separately.

Holds survive client exit and daemon restart. They retain the plan's reserved sessions. Running and cancelling work keeps its permits until settlement. Other eligible plans may run. Deadlines, message expiry, permission validity and retry clocks continue. A ready step still requires a new claim. The scheduler denies controls on terminal plans and plans with no further work that could run. Pausing cannot extend a budget, restore a revoked route or repeat a completed step.

A plan allows 64 control changes, including preparation. This bounds the journal and leaves the final change for resume. A plan admitted at the [store revision limit](orchestration.md) keeps that allowance. The limit blocks new plans. Repeated no-op requests cannot extend the allowance or grow the journal.

`can_change` describes the instant of the read. For example, a running task may run out of time for a retry before its next state transition. The daemon evaluates the same eligibility rule on read and on mutation. Reading does not advance the journal. If the action expires, refresh before deciding again.

## Admission

The [graph validator](../../crates/scheduler/src/graph.rs) constructs an index, validates every edge and walks the graph in topological order. It rejects unknown fields, duplicate labels or dependencies, missing owners, self-edges, cycles, invalid joins, impossible ceilings and excess depth before returning a runnable plan. The daemon applies the proposal to a candidate projection. Rejection commits no reservation, event or new receipt.

| Input | Accepted values and default |
| --- | --- |
| `tasks` | 1–32 nodes. The daemon allows a sum of at most 80 requested attempts per plan and retains at most 16 plans per store. |
| `label` | 1–64 ASCII letters, digits, underscores or hyphens. Case-sensitive. |
| `session` | Existing canonical local session UUID. The daemon checks idle state, ownership and conflicts with reservations on the session tree. |
| `instruction` | 1–4,096 UTF-8 bytes with non-whitespace content. The usual sensitive-text screen applies. |
| `depends_on` | Defaults to an empty array. At most eight incoming and eight outgoing edges per node. Maximum dependency path is eight edges. |
| `include_results` | Defaults to false. True requires at least one dependency and a separately authorized route from every direct predecessor. |
| `priority` | 0–255, default 0. Higher values run first subject to eligibility and aging. |
| `max_attempts` | 1–5 including the first claim, default 1. Only host-approved retry classes qualify. |
| `timeout_ms` | 1–3,600,000 per attempt, default 300,000. The remaining plan time can shorten it. |
| `backoff_ms` | 1–60,000, default 1,000. |
| `limits.parallel`, `per_profile`, `per_workspace` | Integers from 1 to 8. Defaults are 4, 2 and 1 respectively. |
| `limits.elapsed_ms` | 1–86,400,000 from admission including queueing and retries, default 900,000. |
| `limits.tokens`, `cost_micros` | Optional unsigned totals. Zero is a real ceiling. Cost units are millionths of one host-defined currency unit. No price is inferred. |

The host supplies one trusted owner record per distinct session. It includes a profile, workspace contention key, ancestry from root to parent, optional worst-case usage and permission to retry safe failures. The validator checks shared ancestry even when ancestors have no proposed work. [Session depth](session-lifecycle.md) remains a separate limit of four. Neither a proposal nor any task output can change these records.

## Dispatch and joins

The [plan state machine](../../crates/scheduler/src/plan.rs) tracks each node separately.

| State | Meaning and exit |
| --- | --- |
| `waiting` | At least one prerequisite has yet to finish. Only completion of every prerequisite makes the node ready. |
| `ready` | Eligible to compete for a claim. It may still lack a permit or a budget reservation. |
| `running` | One outstanding claim owns the session, process capacity and worst-case budget. |
| `cancelling` | The host should interrupt the live attempt. All reservations remain held until settlement. |
| `retrying` | Waiting for the next permitted attempt on the same session. Other work on that session waits to protect any retained inbox. |
| `completed` | The owner accepted a successful result within the scheduling deadline. |
| `blocked` | A prerequisite terminated without success. This propagates across joins. |
| `failed` | A provider failure, elapsed deadline, unsafe retry, attempt limit or budget violation prevents success. |
| `cancelled` | Queued work was withdrawn or a live attempt has confirmed cancellation. |
| `uncertain` | Effects or delivery cannot be established. No retry or automatic success follows. |

The daemon rotates between active plans after each winning claim. Within a plan the score is the declared priority plus one point for each full second since readiness. Equal scores use the original array order. A newly ready node cannot permanently outrank an older eligible node by priority alone. A task waiting on a permit holds no partial allocation.

The owner supplies active work outside the current plan. The scheduler counts those attempts and its own live claims against the candidate's limits. It rejects overlapping use of a session, ancestor or descendant and checks all three concurrency thresholds and both budgets together. Separate process and storage limits still apply. Fake sessions use individual workspace keys. Native profiles currently share a conservative contention domain. This key provides no filesystem isolation. Increasing the workspace limit allows concurrent access.

For each claim the [journal writer](../../apps/daemon/src/owner/schedule.rs) stages any requested predecessor messages, assignment, inbox lease and execution reservation together before dispatch. Dependency ordering alone transfers no content. Forwarding reads successful execution receipts, validates the [message routes](messaging.md) again and observes the recipient's inbox capacity and 4,096-byte message limit. An oversized output or withdrawn grant can therefore reject a step after admission. Partial forwarding is rolled back. A safe retry reuses session input instead of appending the same predecessor results again.

## Deadlines, cancellation and retries

Time is supplied as absolute milliseconds. The scheduler clamps backward inputs to the last recorded transition. It exposes the next deadline or retry time so the owner can sleep until an event requires work. Time spent disconnected still counts toward elapsed limits. A system clock adjustment may affect a wall-clock deadline. The supervisor has independent [process deadlines](supervision.md).

A running timeout sets `requires_cancel`. Only settlement releases capacity. A late confirmation after a timeout cannot start dependent work. An explicit user cancellation can race a confirmed success. That success remains visible while withdrawn descendants stay cancelled. Missing evidence always leaves the attempt uncertain. Finishing twice, naming a stale attempt or cancelling an unknown label cannot mutate the plan.

Retry requires explicit retryable evidence, a safe owner, remaining attempts, affordable capacity and enough time. For attempt number `n`, the base delay is `backoff_ms × 2^(n−1)`. Stable jitter adds up to one quarter of the base. The later of this delay and a supplied retry-after interval wins. A delay reaching the overall deadline fails immediately. The daemon currently classifies only an unavailable side-effect-free fake worker as retryable. A native rate limit or unknown effect never causes an automatic retry or account switch.

## Budget evidence

The [meter](../../crates/scheduler/src/meter.rs) tracks tokens and cost independently. A hard limit requires a trusted per-attempt maximum for that resource on **every** participating session. The fake's upper bounds are zero. Native adapters have no qualified hard maxima, so the daemon rejects hard token or cost limits on plans containing native work. Omitting those ceilings permits unmetered work and possible provider charges.

- `reserved` sums live worst cases, including attempts awaiting cancellation. Temporary pressure only delays a claim. When settled charges alone make a further claim unaffordable, it fails with `budget`.
- `spent` sums observed amounts. Missing readings, counter reset and overflow produce unknown values. Turn usage sums known input and output. Cumulative usage requires a prior baseline and separately monotone input and output counts. Context occupancy cannot establish billable usage.
- `charged` uses observed amounts when available and the trusted maximum for missing measurements. An unavailable upper bound leaves that dimension unknown. A measured value above the promised maximum invalidates the guarantee, prevents new claims and requests cleanup of remaining active work. No retrospective check can undo external spending.

## Checkpoint and evidence

A checkpoint stores the original specification, owner bindings, admission time and a bounded decision sequence. Replaying a checkpoint reconstructs eligibility, selected claims, attempts, timers and balances. A claim records which candidate indices were unavailable due to concurrent work outside this plan. Replay can validate the plan's internal selection and permit rules. It cannot independently authenticate that historical contention or an external result. The daemon checks stored owner bindings and correlates live attempts with the execution journal. It resolves lost attempts as uncertain before dispatching new work.

On recovery, the daemon compares every successful dispatch and every rejection with the scheduler's original claim order. The task label and owner must match. The attempt number must identify the same dispatch, or be absent from dispatched attempts for a rejection. A correct total count alone cannot establish this.

The public view excludes instructions and outputs. Durable projections remain sensitive. Verify the scheduler without credentials using `cargo test --locked -p superquinch-scheduler`. Tests cover [admission and replay](../../crates/scheduler/tests/graph.rs), [timing and races](../../crates/scheduler/tests/runtime.rs), [pause and replay](../../crates/scheduler/tests/control.rs), [meter behavior](../../crates/scheduler/tests/budgets.rs) and [seeded property checks](../../crates/scheduler/tests/properties.rs).
