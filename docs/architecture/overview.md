# Architecture

Superquinch coordinates locally installed coding harnesses from one owner-controlled runtime. Editors, model names and provider protocols stay outside the domain. The design is a modular monolith with ports at actual boundaries.

## What runs today

```mermaid
flowchart LR
    Operator["Local operator"] --> CLI["superquinch CLI"]
    CLI -->|"typed Client calls"| Mailbox["32-slot Tokio channel"]
    Mailbox --> Engine["Single owner task"]
    Engine --> State["Session tree, inboxes and event log"]
    Engine -->|"Provider and ProviderSession"| Fake["In-process fake"]
    Fake -->|"output and optional receipt"| Engine
    Engine -->|"oneshot responses"| CLI
```

`Runtime::start` spawns one Tokio owner. Each `Client` sends a private command and waits for its own response. Only the owner mutates the engine. A dropped receiver cannot undo an accepted operation. A new client can inspect the same live runtime. The CLI owns its lifetime and joins shutdown. Nothing survives process exit.

The fake provider computes counts or collates reports. There is no provider process, local listener, model, database, daemon or external service in this slice. The [console](../protocols/console.md) is developer input to the CLI. Its JSON lines are separate from the future daemon protocol.

## Source dependencies

An arrow points from a package to a package it imports. The dashed edge exists only for tests.

```mermaid
flowchart TD
    CLI["apps/cli"] --> Engine["crates/orchestrator"]
    CLI --> Core["crates/core"]
    CLI --> Fake["adapters/fake"]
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
| `superquinch-cli` | CLI input, presentation, example workflow and wiring of concrete dependencies | Transition rules, access rules, provider implementation |
| `xtask` | Tool invocation and architecture policy | Runtime behavior |

The orchestrator calls domain-owned traits. Adapters implement those traits. The application selects concrete implementations. The engine never selects a provider by matching a vendor name. [Executable checks](deterministic-enforcement.md) protect those directions.

## Target topology

**Planned** work runs locally under a user-owned daemon. An editor losing its stdio bridge does not transfer ownership of a process or revoke all previously authorized work.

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

These are responsibilities, not a list of crates to create immediately.

| Planned component | Responsibility and boundary |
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

See [lifecycle](session-lifecycle.md), [orchestration](orchestration.md), [messaging](messaging.md) and [memory](memory.md). Architecture decisions cover [runtime ownership](../decisions/0001-local-runtime.md), [provider boundaries](../decisions/0002-provider-interfaces.md), [persistence](../decisions/0003-storage.md) and [engineering gates](../decisions/0004-quality-gates.md).
