# ADR 0002. Negotiate each integration independently

**Accepted 2026-12-29.** [ADR 0006](0006-provider-host.md) records the subsequent implementation.

## Context

The [capability matrix](../providers/capability-matrix.md) shows different framing, approval, identity and lifecycle rules. A terminal's visible prompt cannot establish a machine-readable receipt. A second process can still share the first account's keyring.

## Decision

Implement provider behavior behind profile-bound instances. Use the smallest working contract. Phase 1 supports opening independent handles, running deterministic turns, reporting a FIFO receipt and consuming a handle on close. Message support is explicit. Future ports must distinguish lack of support, unknown evidence and a policy denial.

For experiments, prefer Codex App Server stdio, Claude Code structured print mode or an authorized Agent SDK bridge, and Antigravity ACP. Preserve each native protocol inside its adapter. No scraping, private credential files, implicit account rotation or editing a shared configuration for another profile. Gate unverified identity combinations and honor vendor and organization terms.

Use [ACP](../protocols/acp.md) for editor interaction. Use [MCP](../architecture/research.md) only for authorized tool and context exchange. Keep each side's negotiation, permissions and request IDs independent. Route process creation exclusively through a supervisor using [Tokio process APIs](https://docs.rs/tokio/latest/tokio/process/struct.Command.html). A PTY is justified only by a documented terminal requirement.

## Consequences

The first fake is a test of orchestration semantics. It cannot establish compatibility with real binaries. A new adapter must prove each advertised capability through fixture tests, then run separately authorized smoke tests before receiving a supported label. Unknown receipts, tool effects and liveness remain visible. The cost is more provider-specific tests and occasional refusal to start an ambiguous configuration.
