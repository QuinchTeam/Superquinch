# ADR 0004. One verification entry point

**Accepted 2026-12-29.**

## Context

Humans, automated coding agents and CI need the same reproducible checks. String matching over Rust source cannot resolve imports, dependency renames, build targets or method calls reliably.

## Decision

Keep required gates in a Rust xtask. Use rustup, a pinned toolchain, a workspace lockfile and Cargo's locked mode. Rust visibility and lints enforce language-level restrictions. Metadata and an explicit package policy enforce dependency directions. Clippy checks resolved process creation. Phase 2 uses `syn` only in xtask to inspect lint exceptions and crate-root restrictions that metadata cannot see. The [daemon decision](0005-local-daemon.md) explains the Win32 exception.

Use Nextest for test binaries, Cargo for documentation tests, cargo-deny for offline dependency policy, Gitleaks for working-tree scanning, and separate RustSec and LLVM coverage commands. No silent fallback when a required tool is absent. Use full action revisions, verified tool archives and read-only permissions in CI.

## Consequences

Contributors need extra tools for verification, while a user installing the CLI needs only the Rust build environment. Re-evaluate pins with dependency updates and run the same gate on every supported platform. Hardcoded membership makes changes visible in review. A new member needs a real function, an allowed direction and tests. Subjective design remains a review responsibility.

See the [constraint map](../architecture/deterministic-enforcement.md) and [failure workflow](../testing/strategy.md).
