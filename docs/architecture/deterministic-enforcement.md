# Deterministic engineering constraints

A check should reject a concrete invalid state and explain the remedy. Use the cheapest reliable mechanism that understands the rule. Layering, API ergonomics, naming quality and whether a module hides enough complexity still need review.

## In force

| Constraint | Mechanism and evidence |
| --- | --- |
| Dependency direction and provider isolation | [xtask policy](../../xtask/src/policy.rs) parses [Cargo metadata format 1](https://doc.rust-lang.org/cargo/commands/cargo-metadata.html) for every member. It inspects original package names, kinds, source and local paths, including renamed, optional and target-specific declarations. The only engine-to-adapter edge is a dev dependency. Negative tests substitute a production edge and an unexpected path. |
| Package layout, naming and circular dependencies | Explicit allowed names, directories, file paths, library or binary targets and direct edges. Only integration tests under the member's tests directory are extra targets. Build scripts and unregistered manifests are rejected. Cargo rejects dependency cycles during resolution. Allowed edges also rule out circular dev dependencies between these members. |
| Domain independence | The production domain builds with `#![no_std]` via `cfg_attr`, using `alloc`. Its normal dependencies are restricted to Serde and thiserror. A separate compiler invocation checks it without application feature unification. |
| Public API and state ownership | Private modules, explicit re-exports, documented public library APIs, `unreachable_pub`, distinct nonzero ID types, validated text and an owner-only engine. Metadata views expose no session handles. Compile errors and exhaustive transition tests enforce invariants. |
| Application and error boundaries | CLI and xtask alone may depend on anyhow or Clap. Libraries return typed errors. Workspace lints forbid unsafe code and deny ignored must-use results, debug macros, unfinished code and unchecked production unwraps and expects. |
| Subprocess and database access | Clippy resolves `std::process::Command::new` and denies it, including through aliases. Only the fixed xtask runner and CLI binary test use scoped `#[expect]` exceptions. [cargo-deny checks resolved features](https://embarkstudios.github.io/cargo-deny/checks/bans/cfg.html), including forwarded features, limiting Tokio to macros, runtime and synchronization. No database crate or build dependency is allowed. |
| Migration ownership | No storage exists yet. The tree check rejects any SQL file until the storage ticket adds a versioned migration validator. It never reports a database migration as tested today. |
| Policy, input and backpressure | Access checks before enqueue, bounded inputs, channels and inboxes, lifetime allocation caps, one assignment per session, monotonic IDs and receipt validation. [Runtime tests](../../crates/orchestrator/tests/workflow.rs) exercise races and unauthorized routes. |
| Configuration and dependencies | Members inherit workspace lints. xtask checks TOML parsing, an exact toolchain pin, allowed targets, test discovery, library doctests and repository-level dependency overrides. Cargo uses the lockfile. Offline [cargo-deny](https://embarkstudios.github.io/cargo-deny/cli/check.html) checks license, ban and source policy. RustSec is separate because its database changes. |
| Secret exposure | Ignore common local credential formats. The local check runs [Gitleaks](https://github.com/gitleaks/gitleaks) on the working tree with redaction and built-in rules. CI runs it on checkout. It covers untracked files locally, subject to scanner exclusions. No scanner proves absence or examines a complete Git history in this configuration. |
| Regression and CI | The same [xtask](../../xtask/src/main.rs) runs locally and in [CI](../../.github/workflows/ci.yml). Fixed argv, required tool failures and unsuccessful exits propagate as nonzero. Missing tools cannot turn a gate into a pass. |

The policy is a guardrail for trusted development. It cannot sandbox a malicious contributor, detect all indirect I/O, or prove the absence of business logic in a UI. A gate change needs the same review as the behavior it protects. Keep checks that inspect a repository separate from running code from an untrusted checkout.

## Gate sequence

`cargo xtask verify` stops at the first failure. After `cargo fetch --locked`, it needs no provider, cloud account or online advisory service.

1. `check` inspects metadata, package and repository policy, dependencies and the working tree.
2. `lint` checks rustfmt and runs Clippy on all targets and features with warnings denied.
3. `typecheck` compiles the domain separately, then checks all workspace targets and features. No custom feature combinations exist yet.
4. `test` runs Nextest for all targets and then `cargo test --workspace --doc`. The architecture test calls the same policy function as `check` so a focused test run catches structural drift too.
5. `build` compiles production targets for the workspace in release mode.

`cargo xtask audit` updates the advisory database. `cargo xtask coverage` instruments code for diagnosis. Neither belongs in the fast deterministic loop. Tool versions and setup are in [CONTRIBUTING.md](../../CONTRIBUTING.md).

## Extending a constraint

Reproduce the failure first. Prefer a restrictive type or visibility change. Use metadata for package relationships and a compiler lint for resolved APIs. If an unresolved structural rule genuinely needs Rust syntax, use a targeted `syn` visitor and fixture tests. Never regex-parse Rust. Add a passing neighbor case and a failing case, verify the exit status through xtask and document the boundary.

The first storage change must restrict SQL to that member, validate ordered unique version prefixes, track migration integrity and run empty and upgrade fixtures. A future supervisor must become the sole approved process launcher with explicit argument and environment policy. Frontend gates begin with the actual frontend. Add each to the shared local command before CI depends on it.
