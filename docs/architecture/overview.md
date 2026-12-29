# Architecture

Superquinch coordinates locally installed coding harnesses from one owner-controlled runtime. Editors, model names and provider protocols stay outside the domain. The design is a modular monolith with ports at actual boundaries.

## What runs today

```mermaid
flowchart LR
    Operator["Local operator"] --> CLI["superquinch CLI"]
    CLI <-->|"authenticated local RPC"| Server["Independent daemon"]
    Server --> Mailbox["32-slot Tokio channel"]
    Mailbox --> Engine["Single state owner"]
    Engine <-->|"commit or recover"| Store["SQLite WAL"]
    Engine -->|"reserved turn"| Supervisor["Process supervisor"]
    Supervisor <-->|"bounded stdio"| Worker["Built-in fake worker"]
    CLI -->|"demo or console"| Demo["In-process owner and fake"]
    Demo --> Rules["Coordinator"]
    Engine --> Rules
```

The [daemon](../protocols/local.md) accepts a request per same-user connection. Connection tasks can read and write concurrently. The owner processes one admitted command at a time, persists accepted mutations and records ordered evidence. Dropping a client cannot undo admission. The owner can return an original result to another invocation using its durable request key. It reconciles every pending reservation before serving clients after restart.

The [console](../protocols/console.md) and demo still use `Runtime::start` to spawn a temporary in-process owner. They exercise the same domain transitions and routing rules without opening a database or launching another executable. A joined shutdown closes every live in-process handle. This mode loses state on exit. Both modes run only the deterministic fake.

## Source dependencies

An arrow points from a package to a package it imports. The dashed edge exists only for tests.

```mermaid
flowchart TD
    CLI["apps/cli"] --> Engine["crates/orchestrator"]
    CLI --> Daemon["apps/daemon"]
    CLI --> IPC["crates/ipc"]
    CLI --> Protocol["crates/protocol"]
    CLI --> Supervisor["crates/supervisor"]
    CLI --> Core["crates/core"]
    CLI --> Fake["adapters/fake"]
    Daemon --> Engine
    Daemon --> Core
    Daemon --> Fake
    Daemon --> IPC
    Daemon --> Protocol
    Daemon --> Supervisor
    Daemon --> Storage["crates/storage"]
    Protocol --> Core
    Fake --> Core
    Engine --> Core
    Engine -. "dev only" .-> Fake
    Tools["xtask (no product dependencies)"]
```

| Member | Owns | Excludes |
| --- | --- | --- |
| `superquinch-core` | Typed IDs, validated text and profile labels, state transitions, capabilities and provider ports. Builds with `core` and `alloc`. | Tokio, file access, CLI options, concrete providers |
| `superquinch-orchestrator` | Task reservations, message policy, session ownership, events and lifecycle. Public observations contain no live handles. | Parsing vendor protocols, storage drivers, editor APIs |
| `superquinch-fake` | Per-session behavior, input checks, output and explicit receipts | Network, account state, workspace access |
| `superquinch-protocol` | RPC methods, durable references, typed outcomes, bounded framing | Endpoint discovery, database and authorization decisions |
| `superquinch-ipc` | Private state directory and same-user sockets or named pipes | RPC methods, scheduling and persistence |
| `superquinch-storage` | SQLx, embedded migrations, revision checks and atomic SQLite writes | Orchestration policy, wire semantics and process ownership |
| `superquinch-supervisor` | Fixed launch roles, startup handles, worker limits, pipe lifetimes and process cleanup | Model selection, command parsing and arbitrary executable paths |
| `superquinch-daemon` | Service composition, idempotency, durable mapping, worker entry point, recovery and redacted tracing | Direct SQL, arbitrary commands, editor-specific APIs |
| `superquinch-cli` | CLI input, presentation, example workflow and wiring of concrete dependencies | Transition rules, access rules, provider implementation |
| `xtask` | Tool invocation and architecture policy | Runtime behavior |

The orchestrator calls domain-owned traits. Adapters implement those traits. The application selects concrete implementations. The engine never selects a provider by matching a vendor name. [Executable checks](deterministic-enforcement.md) protect those directions.

## Target topology

**Planned extensions** add real providers, authorization, memory, scheduling and additional clients to the existing daemon. An editor losing its stdio bridge must not transfer process ownership or revoke all previously authorized work.

```mermaid
flowchart TB
    Zed["Zed and other ACP clients"] <-->|"ACP stdio"| Bridge["ACP bridge"]
    Bridge <--> IPC["Private JSON-RPC 2.0 endpoint"]
    Clients["CLI, TUI, desktop"] <--> IPC
    IPC <--> Daemon["Per-user daemon"]
    Daemon --> Engine["Orchestration and policy"]
    Engine --> Store["SQLite WAL, events and projections"]
    Engine --> Context["Scoped memory and context budgets"]
    Engine --> Work["Workspaces and verification"]
    Engine --> Adapters["Negotiated provider adapters"]
    Adapters --> Supervisor["Process supervisor"]
    Supervisor --> Harnesses["Local harnesses and native children"]
    Engine --> Observations["Redacted events and metrics"]
    Observations --> IPC
```

The table describes the intended responsibilities across the complete system.

| Component | Target responsibility and boundary |
| --- | --- |
| Transport and daemon | Per-user Unix domain socket or Windows named pipe, peer verification, version negotiation, bounded frames, request correlation and disconnect handling. Only the composition root sees drivers. |
| Session manager and supervisor | Associate a durable identity with a profile, workspace and native session. Reconcile process evidence. The supervisor exclusively launches, limits, cancels and reaps process trees. |
| Scheduler and delegation | Validate proposals, enforce ownership, acyclic dependencies, budgets, bounded depth, resource limits and fairness. Derive task progress from evidence. |
| Message broker | Authorize senders and targets, keep durable ordered inboxes, deduplicate retries and record delivery evidence. |
| Memory and context | Select authorized, expiring facts within a budget, preserve provenance and keep private summaries isolated. |
| Workspace and verification | Reserve branches and files, inspect diffs, run approved checks against an immutable policy and require authorization for integration. |
| Permissions | Intersect account, organization, workspace, session and tool policy. Bind each approval to an exact action. Deny stale or missing grants. |
| Event store and telemetry | Commit events and projections consistently, recover after interruption and expose redacted observations. Unknown usage stays unknown. External telemetry remains off by default. |
| Protocol adapters | Map [ACP](../protocols/acp.md) editor sessions and optionally [MCP](research.md) tools to authorized commands. Provider-facing protocol versions are independent. |

See [lifecycle](session-lifecycle.md), [orchestration](orchestration.md), [messaging](messaging.md) and [memory](memory.md). Architecture decisions cover [runtime ownership](../decisions/0001-local-runtime.md), [provider boundaries](../decisions/0002-provider-interfaces.md), [persistence](../decisions/0003-storage.md), [engineering gates](../decisions/0004-quality-gates.md) and [daemon recovery](../decisions/0005-local-daemon.md).
