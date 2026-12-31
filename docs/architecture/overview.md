# Architecture

Superquinch coordinates locally installed coding harnesses from one owner-controlled runtime. Editors, model names and provider protocols stay outside the domain. The design is a modular monolith with ports at actual boundaries.

## What runs today

```mermaid
flowchart LR
    Operator["Local operator"] --> CLI["superquinch CLI"]
    CLI <-->|"authenticated local RPC"| Server["Independent daemon"]
    Operator --> Terminal["Terminal dashboard"]
    Operator --> Desktop["Local Tauri window"]
    Terminal --> Dashboard["Shared Rust dashboard"]
    Desktop --> Dashboard
    Desktop --> Host["Native connection review"]
    Host -->|"launch or reconnect"| Server
    Host -->|"supervised version and sign-in"| Supervisor
    Dashboard <-->|"authenticated local RPC"| Server
    Editor["Zed"] <-->|"ACP v1 stdio"| Bridge["superquinch acp"]
    Bridge <--> Server
    Server --> Tools["Approved local MCP tools"]
    Server --> Mailbox["32-slot Tokio channel"]
    Mailbox --> Engine["Single state owner"]
    Engine <-->|"commit or recover"| Store["SQLite WAL and FTS5"]
    Engine --> Git["Managed Git worktrees"]
    Engine --> Checks["Pinned checks and correction evidence"]
    Checks --> Supervisor
    Engine --> Context["Authorized context packing"]
    Engine <-->|"reservations and observations"| Turns["Independent turn tasks"]
    Turns --> Supervisor["Process supervisor"]
    Supervisor <-->|"bounded stdio"| Worker["Built-in fake worker"]
    Supervisor <-->|"bounded stdio"| Native["Trusted local harnesses"]
    Turns <-->|"frames and actions"| Adapters["Native protocol adapters"]
    Engine <-->|"one-use decisions"| Desk["Approval desk"]
    CLI -->|"demo or console"| Demo["In-process owner and fake"]
    Demo --> Rules["Coordinator"]
    Engine --> Rules
```

The [daemon](../protocols/local.md) accepts one request per authenticated same-user connection. One owner serializes durable changes. It reserves each turn in SQLite before starting an independent I/O task. Other clients can query state, review an approval or launch unrelated work during execution. Losing the caller does not undo admission. The owner returns recorded results by durable request key and reconciles pending reservations before serving clients after restart.

Phase 2 introduced the daemon and its built-in fake. Phase 3 adds experimental [Codex App Server](../providers/codex.md), [Claude Code](../providers/claude.md) and [Antigravity ACP](../providers/antigravity.md) adapters. Native use requires an explicit [private profile policy](../providers/setup.md). Account isolation and authenticated behavior still need qualification. Superquinch can act as an ACP **client** of Antigravity. The CLI also hosts an independent [editor-facing ACP server](../protocols/acp.md).

The [desktop](../desktop.md) is a standalone entry point. The native host handles service startup, trusted setup and provider-managed sign-in. The same daemon implementation serves both CLI and desktop launches. A chat ties independent harness sessions to one operator-selected lead. A Codex lead can request workers through a bounded [assignment and review protocol](../decisions/0017-worker-delegation.md). Otherwise the operator selects recipients. Session inspection keeps provider-native children separate from Superquinch workers. Each new desktop chat has its own folder grant. Claude subscription terminals participate through manual handoffs. See [ADR 0015](../decisions/0015-desktop-sessions.md) and [ADR 0016](../decisions/0016-desktop-accounts.md).

The [console](../protocols/console.md) and demo use `Runtime::start` to spawn a temporary in-process owner. They exercise the same domain transitions and routing rules with the deterministic fake, without opening a database or launching another executable. A joined shutdown closes every live handle. This mode loses state on exit.

The offline [recovery path](../implementation/recovery.md) obtains exclusive directory ownership, verifies the migration ledger, then rehearses startup on a private copy. [Journal replay](../decisions/0012-recovery.md) checks consistency before recovery writes. No scheduler, active provider, external policy or RPC listener processes work in this path.

## Source dependencies

An arrow points from a package to a package it imports. The dashed edge exists only for tests.

```mermaid
flowchart TD
    CLI["apps/cli"] --> Engine["crates/orchestrator"]
    CLI --> Client["crates/client"]
    CLI --> TUI["apps/tui"]
    CLI --> Dashboard["crates/dashboard"]
    TUI --> Dashboard
    Desktop["apps/desktop/src-tauri"] --> Dashboard
    Desktop --> Host["apps/desktop-host"]
    Host --> Client
    Host --> Core
    Host --> Daemon
    Host --> Protocol
    Host --> IPC
    Host --> Supervisor
    Dashboard --> Client
    Dashboard --> Core
    Dashboard --> Protocol
    Dashboard --> IPC
    Client --> Protocol
    Client --> IPC
    CLI --> Daemon["apps/daemon"]
    CLI --> IPC["crates/ipc"]
    CLI --> Protocol["crates/protocol"]
    CLI --> Supervisor["crates/supervisor"]
    CLI --> Core["crates/core"]
    CLI --> Fake["adapters/fake"]
    Protocol --> Context["crates/context"]
    Daemon --> Context
    Context --> Core
    Daemon --> Workspace["crates/workspace"]
    Daemon --> Verification["crates/verification"]
    Verification --> Supervisor
    Verification --> Core
    Daemon --> Scheduler["crates/scheduler"]
    Protocol --> Scheduler
    Scheduler --> Core
    Daemon --> Engine
    Daemon --> Core
    Daemon --> Fake
    Daemon --> IPC
    Daemon --> Protocol
    Daemon --> Supervisor
    Daemon --> Storage["crates/storage"]
    Daemon --> Harness["crates/harness"]
    Daemon --> Native["adapters/codex, claude, antigravity"]
    Native --> Harness
    Protocol --> Core
    Protocol --> Harness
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
| `superquinch-context` | Literal search terms, ranking, compaction and budgeted packet construction | Subject binding, credentials, provider calls, SQL |
| `superquinch-workspace` | [Reservation identity, safe system Git operations and review](workspaces.md) | Commit, merge, push, arbitrary Git arguments |
| `superquinch-verification` | [Check criteria, stale input rejection and correction policy](verification.md) | Launch authority, client-provided success or automatic reassignment |
| `superquinch-scheduler` | Admitted dependency graph, claims, aging, replay, budgets, cancellation and retry | Live clocks, transport, storage, providers |
| `superquinch-harness` | Transport-independent protocol actions, controls, capabilities and usage types for native attempts | Process I/O, host policy, concrete adapters |
| `superquinch-codex`, `superquinch-claude`, `superquinch-antigravity` | Individual wire state machines, fixed launch arguments and correlated evidence | Process creation, account management, permission authority, peer adapters |
| `superquinch-protocol` | RPC methods, durable references, typed outcomes, bounded framing | Endpoint discovery, database and authorization decisions |
| `superquinch-acp` | Editor negotiation, request correlation, scoped updates and permission responses | Concrete provider, daemon and file access |
| `superquinch-mcp` | Tool fingerprints, schema matching, bounded supervised client exchanges | Selecting authority, granting approvals and persistent retry decisions |
| `superquinch-ipc` | Private state directory, bounded private policy reads and same-user sockets or named pipes | RPC methods, policy interpretation, scheduling and persistence |
| `superquinch-storage` | SQLx, embedded migrations, revision checks and atomic SQLite writes | Orchestration policy, wire semantics and process ownership |
| `superquinch-supervisor` | Executable preflight, fixed launch roles, startup handles, worker limits, pipe lifetimes and process cleanup | Model selection, provider frame parsing and profile authorization |
| `superquinch-client` | Passive program inventory, authenticated request transport and typed response checks | Command authorization and presentation |
| `superquinch-dashboard` | Selection, guarded actions, metadata projections and timeline cursors | Launch policies, credentials and rendering |
| `superquinch-desktop-host` | Fixed service modes, private theme, approved connection review, registration and sign-in coordination | SQL, provider-specific wire parsing, general-purpose shell access |
| `superquinch-tui` and `superquinch-desktop` | Rendering and operator gestures | Direct database access, arbitrary IPC and provider launch |
| `superquinch-daemon` | Service composition, profile policy, approval decisions, turn tasks, idempotency, durable mapping, recovery and redacted tracing | Direct SQL, client-supplied launch commands, editor-specific APIs |
| `superquinch-cli` | CLI input, presentation, example workflow and wiring of concrete dependencies | Transition rules, access rules, provider implementation |
| `xtask` | Tool invocation and architecture policy | Runtime behavior |

The temporary owner calls the domain's synchronous provider trait. The daemon uses the same coordinator to reserve and resolve tasks. Its [native host](../../apps/daemon/src/providers.rs) selects the adapter and drives the [incremental port](../../crates/harness/src/lib.rs) over supervised pipes. The orchestrator never matches on a vendor name. [Executable checks](deterministic-enforcement.md) protect those directions.

## Target topology

The daemon submits a [validated graph](scheduling.md) and routes authorized dependency results through the [broker](messaging.md). An operator can also grant expiring peer routes across profiles.

[Memory](memory.md) is opt-in and explicitly bound to a profile and partition. Dispatch authorizes selected context again and records references.

The [editor bridge](../decisions/0010-editor-bridge.md) detaches on EOF. The daemon retains ownership of accepted work. A [named editor team](../decisions/0014-editor-teams.md) binds one thread to a fixed set of sessions and creates a plan per prompt. The [terminal and desktop](interfaces.md) share a bounded read model and guarded intervention path. Closing either leaves the daemon running.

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
| Protocol adapters | Map [ACP](../protocols/acp.md) editor sessions and optionally [MCP](../protocols/mcp.md) tools to authorized commands. Provider-facing protocol versions are independent. |

See [lifecycle](session-lifecycle.md), [orchestration](orchestration.md), [supervision](supervision.md), [messaging](messaging.md) and [memory](memory.md). Architecture decisions cover [runtime ownership](../decisions/0001-local-runtime.md), [provider boundaries](../decisions/0002-provider-interfaces.md), [persistence](../decisions/0003-storage.md), [engineering gates](../decisions/0004-quality-gates.md), [daemon recovery](../decisions/0005-local-daemon.md) and [the native provider host](../decisions/0006-provider-host.md). Later decisions cover [plans](../decisions/0007-durable-plans.md), [memory](../decisions/0008-revocable-context.md), [Git](../decisions/0009-workspaces.md), [editors](../decisions/0010-editor-bridge.md), [interfaces](../decisions/0011-local-dashboards.md), [recovery](../decisions/0012-recovery.md) and [distribution](../decisions/0013-portable-distribution.md).
