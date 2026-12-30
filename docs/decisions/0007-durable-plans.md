# ADR 0007. Bind graph claims to durable task attempts

Accepted for Phase 4, 2026-12-30.

## Context

An editor or planner can disappear, submit conflicting work or propose disclosure across accounts. Providers differ on usage, cancellation, subagents and acknowledgements. The daemon already owns a single journal writer with transactional receipts and a bounded process supervisor.

## Decision

Accept a finite, complete DAG of existing session references. Preserve authority in the daemon. A pure [scheduler](../architecture/scheduling.md) receives trusted owner descriptors, clock readings, competing owners and measured outcomes. It replays a bounded decision sequence on load. Proposed instructions cannot extend that graph. A conflicting manual assignment cannot displace a live plan.

Serialize claims through the existing writer. Forward only requested, authorized direct predecessor results using the recorded assignment as sender. In one transaction record every forwarded copy, a fresh attempt key, the task-bound inbox lease, the schedule decision and the running reservation. Reject the entire candidate on any route or capacity failure. Preserve an explicit failure on the graph so dependent nodes cannot proceed.

Keep a provider-native child as observed evidence scoped to the local session and attempt. Exposing control requires an independent, verified capability. Missing cumulative baselines, unconfirmed delivery and uncertain external effects remain explicit. Refuse hard spend limits without trusted maxima. Retry only a pure fixture within the graph's attempt and time budgets. User messages belong to sessions. Forwarded data belongs to the requested join and cannot survive its cancellation as unrelated queued work.

### Amendment · Review dispatch changes before acting

A hold affects all new claims in a plan. The scheduler records each decision with its prior journal length. A claim or completion therefore invalidates an older choice even when the visible pause flag did not change. Preparation starts held in the same transaction as admission. Recovery checks the original proposal receipt and compares each control with its position among accepted and rejected claims. Earlier journals contain no controls. Use matching clients and daemons for new protocol fields and [back up](../implementation/recovery.md) before upgrading.

The store rejects ordinary new requests once its revision budget runs out. Each admitted plan retains its own finite control allowance. This prevents the last admission from stranding a prepared plan. Replaying a request key returns the original receipt. A new key must cause an actual scheduling change against a current revision.

A process signal cannot guarantee a safe stop across providers. Keeping active work under normal supervision preserves its approval, usage, deadline and settlement evidence. No provider pause method is assumed.

## Consequences

The same process handles direct and graph work. There is no distributed lock, polling worker fleet or separate queue service. Plans remain bounded by stored history and single-owner throughput. The checkpoint contains instructions and sensitive routing metadata. Protect the data directory. Local time changes can affect deadlines across restarts. In-process worker deadlines still use monotonic timers. A clean stop or crash interrupts running work, and independent undispatched nodes can run when the daemon returns.

[Scheduling tests](../../crates/scheduler/tests/) cover replay, budgets and contention. [Owner regressions](../../apps/daemon/src/owner/tests/planning.rs) cover lease recovery, retry cancellation and untrusted evidence.
