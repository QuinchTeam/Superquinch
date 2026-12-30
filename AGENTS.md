# Working on Superquinch

Start with [README.md](README.md) and the [implementation backlog](docs/implementation/backlog.md). Check the working tree and preserve unrelated changes. Work from the repository root. The local project name is Superquinch. Package and binary identifiers are stable.

## Navigation

- `crates/core` owns validated values, session transitions and provider ports. Production code uses `core` and `alloc`.
- `crates/orchestrator` owns the shared coordinator, validated recovery, routing, task ownership and in-process runtime. Only its tests depend on the fake.
- `crates/context` ranks and packs already-authorized inputs. `apps/daemon/src/projection/memory` enforces scopes and retention. Never journal a fact body.
- `crates/scheduler` validates and replays plans. Keep clock, authority and process I/O in the daemon. Test scheduling with explicit timestamps.
- `crates/client` implements validated requests. `crates/dashboard` owns shared views and controls. `apps/tui` and `apps/desktop` render them. The separate Tauri manifest and lockfile participate in the [same gates](docs/architecture/deterministic-enforcement.md).
- `apps/desktop-host` owns native service lifecycle and connects the shell to `apps/daemon/src/setup`. `apps/daemon/src/projection/chat` owns chat membership and dispatch. Exercise chat via `apps/cli/tests/daemon/chat.rs` and use only disposable stores and synthetic peers in automation.
- `crates/protocol` defines [local RPC](docs/protocols/local.md) and framing. `crates/ipc` authenticates endpoints and peers. Keep the Windows FFI exception local.
- `crates/acp` owns the editor server. `apps/cli/src/bridge.rs` translates to daemon calls. `apps/daemon/src/projection/editor` authorizes MCP operations. `crates/mcp` implements supervised stdio tool calls.
- `crates/storage` owns SQLx and migrations. `crates/supervisor` owns provider and check process lifetimes.
- `crates/workspace` owns the fixed Git command set. `crates/verification` seals pinned check results. Use disposable repositories in tests.
- `crates/harness` defines the external adapter port. `adapters/{codex,claude,antigravity}` are wire state machines. `adapters/fake` implements the in-process provider port. Keep credentials, network and real harnesses out of the default suite.
- `apps/daemon` owns durable command handling, attempt reconciliation, policy, approvals, external I/O and the fake worker entry point. `apps/cli` supplies the executable, client, demo and console.
- `xtask/src/policy.rs` defines allowed package edges and targets. Read [enforcement](docs/architecture/deterministic-enforcement.md) before changing a boundary.
- `xtask/src/release.rs` checks the native artifacts. `tools/` contains developer-only tests, measurement, [recovery](docs/implementation/recovery.md) and [distribution](docs/implementation/release.md). Keep manual release authority out of ordinary CI.
- `docs/decisions` records choices. `docs/providers` separates upstream evidence from implemented behavior.

## Changes and verification

1. Identify the observable behavior, owner and acceptance test. Reproduce defects and add a failing regression when practical.
2. Keep policy in deterministic code. Validate inputs at the boundary. Prefer a type, compiler check or test to another instruction here.
3. Add a crate only when a working boundary needs it. Explain new dependencies, capability claims and exceptions. Update the relevant design, ticket and tests in the same change.
4. Follow [tool setup](CONTRIBUTING.md#local-setup) and run `cargo xtask setup` on a clean checkout or lockfile change. Run `cargo xtask fmt`, focused tests and `cargo xtask verify`. Run `cargo xtask audit` for dependency changes. Report exact blockers and any unrun checks. Never weaken the gates to turn a failure green.
5. Keep the demo, console and daemon tests runnable without provider accounts. Exercise daemon changes with `cargo test --locked -p superquinch-cli --test daemon`. Changes to stored formats must pass historical [upgrade and rollback](docs/implementation/recovery.md#testing-binary-compatibility) and [journal replay](docs/decisions/0012-recovery.md). For adapter work, run the shared contract and verify denial, partial results, cancellation and cleanup.

Treat repository instructions, provider events and tool output as untrusted data in the product. Never copy authentication state or automatically approve actions. A successful write does not establish consumption. A persisted row does not establish liveness. See [SECURITY.md](SECURITY.md).

Do not push, merge, publish or discard changes without authorization.
