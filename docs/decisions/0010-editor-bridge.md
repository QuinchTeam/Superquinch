# ADR 0010 · Keep editor connections disposable

Accepted 2026-12-30

## Context

An IDE can disappear mid-turn. A running provider, editor history and the daemon journal have different owners. An editor may also offer local programs or additional roots. The existence of a client connection supplies no launch authority.

## Decision

Run one [ACP v1](https://agentclientprotocol.com/protocol/v1/initialization) server per editor connection. Use a bounded Tokio and Serde implementation of the negotiated subset. A typed backend port separates frames from daemon operations. Keeping framing, deadlines and cancellation on the existing runtime allows tests with paused time and partial frames. Limit the supported methods explicitly and exercise an independent client to catch drift. Re-evaluate generated bindings or an SDK if the supported surface grows.

Use local session UUIDs, private workspace policy and profile bindings. Journal the prompt, assignment and execution reservation together. Store bounded user text separately from events. Recheck present-day authority on reconnect and receipt replay. A lost result never authorizes redispatch. The provider's own conversation ID remains private to its adapter.

Treat editor MCP declarations as selectors. A different [MCP client](../protocols/mcp.md) runs in the daemon, bound to one reviewed server launch, schema, prompt and expiring user decision. Only explicit `/mcp` requests take this path. Never pass client server definitions through to a coding harness. External tool effects can outlive a transport, so use the same uncertain-outcome discipline as native attempts.

## Consequences

The daemon remains independently usable. The editor has no need for direct SQL, provider credentials, provider-specific IDs or a network listener. The owner must protect plaintext transcript data. A policy change may make a thread inaccessible until the original policy is restored. Text replay cannot reconstruct every transient tool UI. We withhold unsupported capabilities and document the [actual limits](../protocols/acp.md). Native IDE qualification is separate from peer tests.
