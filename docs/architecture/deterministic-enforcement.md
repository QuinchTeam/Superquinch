# Deterministic engineering constraints

Choose the cheapest mechanism that can reject the invalid state and explain how to correct it. Keep subjective judgments about naming, API ergonomics, module depth and the placement of business logic in review.

## Build and repository policy

| Constraint | Mechanism |
| --- | --- |
| Package layout and direction | [xtask policy](../../xtask/src/policy.rs) inspects [locked Cargo metadata](https://doc.rust-lang.org/cargo/commands/cargo-metadata.html) for every member. Rules bind package names to manifest paths, primary targets, sources and direct normal or dev dependencies. They cover renamed, optional and target-specific declarations. Cargo rejects normal dependency cycles. The allowed edges also exclude circular dev dependencies here. |
| Domain and provider isolation | The production core uses `no_std` with `alloc`, Serde and thiserror. It compiles separately. The fake depends only on core. The orchestrator can import the fake only in tests. The daemon composes adapters and storage. The CLI can launch daemon mode but has no direct storage dependency. Only storage can depend on SQLx. |
| Targets and configuration | The tree check rejects unregistered manifests, build scripts and unapproved targets. Extra targets must be integration tests under the package tests directory. xtask checks test discovery, library doctests, inherited lints, tool configuration syntax, an exact Rust pin and repository-level dependency overrides. |
| API and errors | Private modules, explicit exports, `unreachable_pub`, typed identifiers and validated input limit access to state. Libraries use typed errors at domain boundaries. Only the CLI, daemon and xtask may depend on anyhow. Only CLI and xtask may use Clap. [Workspace lints](../../Cargo.toml) deny unused must-use results, debug macros, unfinished code and unchecked production unwraps and expects. |
| Process creation | [Clippy](../../clippy.toml) resolves and denies both standard and Tokio `Command::new`, including aliases. [Source checks](../../xtask/src/source.rs) permit one explicit exception per approved file in the supervisor, xtask runner, two compiled CLI test suites and the [owner crash tests](../../apps/daemon/src/owner/tests.rs). Production launchers use the [supervisor](../../crates/supervisor/src/lib.rs) with fixed subcommands, argument vectors and a minimal environment. |
| Unsafe Rust | Workspace lints deny unsafe code. The `syn` visitor checks crate roots for `forbid(unsafe_code)` outside IPC and restricts the relaxation to the [Windows IPC module](../../crates/ipc/src/windows.rs). The visitor also checks conditional lint attributes. Review OS calls and their safety comments whenever that boundary changes. |
| Resolved dependencies | xtask limits direct Tokio feature requests by package. Offline [cargo-deny](../../deny.toml) separately checks resolved features, including forwarded ones, plus sources, bans and licenses. SQLx is restricted to bundled SQLite, migrations and Tokio. Cargo uses the committed lockfile. |
| Secrets | [Gitleaks](https://github.com/gitleaks/gitleaks) scans the working tree with redacted output and built-in rules, including untracked files subject to exclusions. CI scans the checkout. This configuration neither checks all Git history nor proves the absence of secrets. |

These checks assume a trusted checkout. Feature unification can expose APIs beyond a member's direct requests. Source inspection checks explicit syntax before macro expansion. Review indirect I/O, new dependencies, policy changes and test exceptions. Running xtask executes repository code.

## Runtime constraints

| Boundary | Enforcement |
| --- | --- |
| Session ownership | The [coordinator](../../crates/orchestrator/src/coordinator.rs) enforces profile access, parentage, valid transitions, task ownership, inbox capacity and receipt evidence. The owner serializes mutations. Tests exercise competing assignments, cancellation and unauthorized routes. |
| Local clients | [IPC](../../crates/ipc/src/lib.rs) checks private data paths, exclusive endpoint ownership and both peers' OS identity. The [server](../../apps/daemon/src/server.rs) accepts one request per connection with up to 32 connection tasks, a 32-slot submission channel, a 64 KiB frame limit and separate five-second read and write deadlines. Admission survives client loss. |
| Worker capacity | The daemon dispatches one turn at a time. The [supervisor](../../crates/supervisor/src/worker.rs) independently caps workers at eight per process. Input, output and discarded stderr are bounded at 256, 64 and 8 KiB respectively. Each attempt gets five seconds and up to two seconds for forced cleanup. Only a failed process exit permits one retry of the side-effect-free fixture. |
| Persistence | The [owner](../../apps/daemon/src/owner.rs) matches a mutation key to a request fingerprint. Storage checks the expected revision and commits events, projection and receipt atomically. A pending execution is recorded before dispatch. Recovery resolves an interrupted attempt as disconnected without repeating it. See the [wire contract](../protocols/local.md) and [daemon decision](../decisions/0005-local-daemon.md). |

## Migration integrity

Only regular SQL files in [storage migrations](../../crates/storage/migrations) are permitted. xtask checks the directory count, sequential four-digit prefixes, exact filenames and SHA-384 digests. At runtime [schema initialization](../../crates/storage/src/schema.rs) rejects foreign databases, requires WAL and holds a SQLite writer reservation through SQLx ledger validation and upgrades. It checks journal and checkpoint consistency before commit.

To change the schema, append the next numbered file. Register the embedded bytes in `schema.rs` and the filename and digest in `xtask/src/source.rs`. Preserve all applied versions. Extend [storage tests](../../crates/storage/src/tests.rs) for empty and prior databases, checksum drift and rollback. The source check detects edits before release. The migration ledger detects drift in an installed database.

## Gate sequence

After `cargo fetch --locked`, `cargo xtask verify` runs the [local runner](../../xtask/src/main.rs) in the same order as [CI](../../.github/workflows/ci.yml). Missing tools and unsuccessful commands fail the gate and stop the sequence.

1. `check` validates metadata, source, migrations, configuration, dependencies and the working tree.
2. `lint` checks rustfmt and runs Clippy on all targets and features with warnings denied.
3. `typecheck` checks the core separately, then all workspace targets and features.
4. `test` runs Nextest for all targets and features, then Cargo doctests separately. Architecture tests include the same policy function used by `check` and negative fixtures.
5. `build` compiles the workspace in release mode with all features.

`cargo xtask audit` updates the advisory database separately. `cargo xtask coverage` instruments code for diagnosis. See [contributor setup](../../CONTRIBUTING.md) and the [test strategy](../testing/strategy.md).

## Extending enforcement

Reproduce the failure first. Prefer a type or visibility change, metadata for package relationships and a compiler lint for resolved APIs. Use a targeted `syn` visitor only for structural rules that need Rust syntax. Never regex-parse Rust. Add a rejected fixture and a nearby allowed case, verify the exit status through xtask and document the boundary. Add future frontend gates to the local runner when the frontend exists.
