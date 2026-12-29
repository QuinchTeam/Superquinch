# Superquinch

Superquinch is a local-first orchestrator for AI coding harnesses. The goal is to submit one objective, delegate work across authorized sessions, inspect what happened and reconnect from another client. Zed through the Agent Client Protocol (ACP) is the first planned editor integration.

**Phase 1 is a working, in-memory foundation.** A Rust CLI runs a Tokio actor and a deterministic fake provider. The demo starts a supervisor and workers, sends text to each worker, assigns tasks, collects their reports and closes every session. The fake counts words, lines and UTF-8 bytes. It makes no model calls, starts no subprocesses and needs no credentials.

## Quick start

From this repository root, install [Rust with rustup](https://rust-lang.org/tools/install/) and a platform linker. The workspace selects Rust 1.101.0. Cargo downloads locked dependencies on first use.

```sh
cargo run -p superquinch-cli -- demo
cargo run -p superquinch-cli -- demo --text "Review the plan" --text "Run tests" --json
cargo run -p superquinch-cli -- providers
```

The default run produces three completed sessions, two worker reports, four acknowledged messages and a final stop event. With `--json`, inspect `result`, `snapshot.profiles`, `snapshot.sessions` and `snapshot.events`. Repeat `--text` up to eight times. Use non-sensitive examples because command-line arguments may appear in process listings and shell history.

To install the CLI from source, run `cargo install --locked --path apps/cli`. With Cargo's binary directory on your path, run `superquinch demo`. Set `SUPERQUINCH_BRAND` at **build time** to change the display name. The executable, crate names and JSON fields stay stable.

### Control sessions yourself

The development console runs one temporary runtime per invocation. Feed [the example](examples/console.jsonl) or type one JSON object per line.

```sh
cargo run -p superquinch-cli -- console < examples/console.jsonl
```

PowerShell users can run `Get-Content examples/console.jsonl | cargo run -p superquinch-cli -- console`.

```jsonl
{"op":"register","profile":"personal"}
{"op":"create","profile":"personal"}
{"op":"create","profile":"personal","parent":1}
{"op":"send","from":1,"to":2,"body":"Review this change"}
{"op":"assign","session":2,"instruction":"count"}
{"op":"list"}
{"op":"execute","session":2,"task":1}
{"op":"stop"}
```

Use IDs returned by this invocation. Each successful command emits a JSON line. `snapshot` shows profiles, sessions and events. `cancel` takes a `session` and closes its subtree. `stop` or EOF returns the final snapshot. Invalid input or a rejected command ends the run with a nonzero status. See [console semantics](docs/protocols/console.md) for limits, receipts and errors.

## Status and limits

| Area | Available today | Planned |
| --- | --- | --- |
| Runtime | One trusted process, bounded command channel, typed IDs, session tree, task ownership and ordered events | Independent daemon, private IPC, SQLite history and process recovery |
| Providers | Compiled fake adapter and separate local profile labels | [Codex, Claude Code and Antigravity](docs/providers/capability-matrix.md) subject to capabilities, authorization and policy |
| Coordination | Serialized turns, explicit assignment, cancellation between turns and next-turn messages for direct parent/child pairs | Parallel scheduling, durable delivery, scoped memory, worktree isolation and verification |
| Clients | CLI, JSON output and a local development console | [ACP bridge](docs/protocols/acp.md), Zed, other editors, terminal and desktop dashboards |
| Platforms | Executed on Linux x86-64. Cross-checked compilation for macOS ARM64 and Windows x64. | Native verification on macOS and Windows via GitHub Actions |

There is no provider discovery, sign-in, background service, persistent state, editor connection or remote telemetry. Closing the application ends the runtime. A profile label grants no external identity. The development console trusts its operator and must not be exposed to other users or agents.

## Development

Follow [tool setup](CONTRIBUTING.md#local-setup) before verification. Runtime use needs none of the optional audit or coverage tools.

| Command | Purpose |
| --- | --- |
| `cargo xtask doctor` | Check the required local tools |
| `cargo xtask fmt` | Format Rust sources |
| `cargo xtask lint` | Check formatting and run Clippy with warnings denied |
| `cargo xtask typecheck` | Check the standalone domain library and all workspace targets |
| `cargo xtask test` | Run Nextest and Rust documentation tests |
| `cargo xtask check` | Validate architecture, configuration, dependency policy and secrets |
| `cargo xtask build` | Build the release workspace |
| `cargo xtask verify` | Run all required local gates |
| `cargo xtask audit` | Query RustSec separately over the network |
| `cargo xtask coverage` | Inspect uncovered lines with cargo-llvm-cov |

Start with the [architecture](docs/architecture/overview.md), [research](docs/architecture/research.md), [testing strategy](docs/testing/strategy.md) and [threat model](docs/security/threat-model.md). The [roadmap](docs/implementation/roadmap.md) and [ticket backlog](docs/implementation/backlog.md) describe the path to a stable release.

[Contributing](CONTRIBUTING.md) · [Security reporting](SECURITY.md) · [MIT license](LICENSE)
