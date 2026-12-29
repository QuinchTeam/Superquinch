# ADR 0001. One local owner, narrow ports

**Accepted 2026-12-29.** Applies to Phase 1 and the migration to a daemon. [ADR 0005](0005-local-daemon.md) records the resulting Phase 2 transport and ownership model.

## Context

Several clients will eventually share work. A model, editor plugin or provider process must not become the source of truth for task ownership. A separate network service per component would impose installation, policy and consistency costs before the project has a working provider.

## Decision

Build a modular Rust monolith. Keep the domain independent of the executor with `core`, `alloc`, Serde and thiserror. The CLI composes the adapter and runtime. Use [bounded Tokio channels](https://tokio.rs/tokio/tutorial/channels) with a single state owner and per-call replies. Reject invalid transitions in the domain. Use typed errors in libraries and anyhow at application boundaries.

Phase 1 deliberately uses a joined, in-process owner. This validates command ownership, queueing, receipts and failure handling without installing a service. The local console is a testable CLI input mode. It offers no IPC stability guarantee. The next layer will move the same ownership model behind a private, versioned [JSON-RPC 2.0](https://www.jsonrpc.org/specification) endpoint. The bridge, CLI, TUI and desktop become clients.

## Consequences

One owner serializes state changes and gives the event log a total order. It cannot run slow vendor I/O directly. Before enabling that I/O, split request admission from completion and supervise independent workers. Keep only a bounded number of inflight operations per session. Persist accepted command IDs before enabling reconnect retries.

Defer Ratatui, optional Axum and WebSockets, Tauri 2, Svelte 5, TypeScript, Vite and pnpm until there are actual interfaces. A system with private native IPC does not need an HTTP server by default. Structured event snapshots are sufficient for the current process. Add tracing and a redacting subscriber at the daemon boundary. Reconsider OpenTelemetry only if a concrete diagnostic need outweighs deployment and privacy costs.
