# ADR 0014 · Run a fixed team from one editor objective

Accepted 2026-12-30

## Context

The [disposable editor bridge](0010-editor-bridge.md) originally addressed a single session. A [durable plan](0007-durable-plans.md) could coordinate many, but required the owner to create sessions and prepare a graph for each objective. Letting the prompt choose recipients would give repository content and linked resources influence over where private text goes and who gets billed.

## Decision

The owner explicitly selects a named team when launching the bridge. A separate private file binds a repository, ordered roles, eligible profiles, instructions and limits. The digest covers both the selected definition and the established workspace policy. Adding an unrelated team does not change existing worktree leases or single-session bindings. No server command, profile selector, grant or budget comes from the objective.

Create one root per role in one transaction. The first UUID addresses the editor thread and participates as a worker. Independent roots can run together without implied messaging or an idle supervisor consuming a process permit. Only the daemon can construct the [internal plan](../../apps/daemon/src/projection/editor/team.rs) for these sessions. It reuses ordinary contention limits, claim receipts, interruption and crash recovery. The bridge reports labeled results in policy order. No result is automatically sent to another model. Use an explicitly authorized CLI graph for dependencies and input forwarding.

## Consequences

A request can expose the objective to every listed role. Native profiles require explicit consent to unmetered use, a current binding for the same root and interactive permissions disabled. Team delivery is unsuitable for tools requiring approval. Existing provider and organizational restrictions still apply. Use the [offline example](../providers/zed.md#run-a-team) before considering these experimental paths.

One turn consumes one of the 16 persistent plan slots in a store. Each role has one scheduled attempt. Dashboard users can inspect members as local sessions. Only the lead appears in an editor list. Team membership stays fixed for the life of the thread. Replacing a member could mix conversations or repeat uncertain work, so a terminal role requires a new thread. Current policy is required for transcript and result access, including on a repeated request key.

The serialized single-session shape and receipt digests are unchanged. Recovery checks group issuance, per-thread chronology, request fingerprints and plan ownership without loading private policy files. A pre-team binary cannot interpret team threads. [Back up before switching](../implementation/recovery.md).
