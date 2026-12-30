# Contributing to Superquinch

## Local setup

Use [rustup](https://rust-lang.org/tools/install/) and a linker. Linux needs a C toolchain such as GCC with libc development headers. macOS needs Xcode Command Line Tools. Windows needs MSVC C++ build tools and the Windows SDK. Run commands from the workspace root.

```sh
rustup show active-toolchain
cargo fetch --locked
cargo install cargo-nextest@0.9.154 --locked
cargo install cargo-deny@0.22.3 --locked
```

The developer and release checks use Python 3.11+ and its standard library. Use `python3` on Unix or `python` on Windows. Full verification also builds [Tauri 2](https://v2.tauri.app/start/prerequisites/). Use Node 22.23.4 and [pnpm](https://pnpm.io/installation) 11.29.1. With a current Corepack installation run `corepack enable` and let the desktop manifest select pnpm. Alternatively install the exact pnpm release as in the [CI setup](.github/actions/frontend/action.yml). On Debian or Ubuntu install `libwebkit2gtk-4.1-dev libgtk-3-dev libxdo-dev librsvg2-dev` and `pkg-config`. Windows needs WebView2. On macOS use the system WebKit with an up-to-date SDK.

If administrator access is unavailable on Linux, the [desktop runner](xtask/src/desktop.rs) also recognizes a trusted local SDK at `target/desktop-sdk`. Extract matching development packages, expose `lib`, `share` and `include` under that directory and relocate pkg-config prefixes and linker paths to those files. This assumes a Debian-style multiarch include tree and installed runtime libraries. Providing your own `PKG_CONFIG_PATH` disables this fallback. The directory is ignored by Git and removed by `cargo clean`. Never unpack a third party's build cache here.

Install [Gitleaks 8.30.1](https://github.com/gitleaks/gitleaks/releases/tag/v8.30.1) on your path. Verify the archive against its published checksum. CI pins hashes in [the installer](.github/scripts/install-gitleaks.sh). Verified prebuilt [Nextest](https://nexte.st/docs/installation/pre-built-binaries/) and [cargo-deny](https://github.com/EmbarkStudios/cargo-deny/releases) binaries also work.

```sh
cargo xtask setup
cargo xtask doctor
cargo run --locked -p superquinch-cli -- demo
cargo xtask verify
```

Setup fetches both Rust lockfiles and installs the frontend with a frozen lock and disabled lifecycle scripts. After setup, the local gates can run offline. Use `CARGO_NET_OFFLINE=true cargo xtask verify` on POSIX shells to check. Missing tools or uncached target dependencies are errors. Source installation of the CLI alone does not require any of these extra developer tools.

Optional extended checks have separate prerequisites.

```sh
cargo install cargo-audit@0.23.0 --locked
cargo xtask audit
rustup component add llvm-tools-preview
cargo install cargo-llvm-cov@0.9.4 --locked
cargo xtask coverage
cargo xtask benchmark
```

An incomplete registry lookup fails the audit even when the underlying tool exits successfully. Check registry access and the pinned cargo-audit version, then rerun the entire audit. See [gate behavior](docs/architecture/deterministic-enforcement.md#gate-sequence).

To work on the dashboard, run `pnpm run test` or `pnpm run typecheck` in `apps/desktop`. Use `cargo xtask build` from the root for the native release window. The [desktop and terminal guide](docs/architecture/interfaces.md) walks through starting and stopping a separate test daemon. Only the bundled page has IPC access. Keep shared session controls in the Rust dashboard and enforce authority in the daemon. Native startup and user-approved setup live in `apps/desktop-host`. See [desktop sessions](docs/decisions/0015-desktop-sessions.md). Test setup with an isolated home and synthetic peers. Never send a paid request in CI.

Edit `apps/desktop/public/mark.svg` for the desktop mark. With `rsvg-convert` on PATH, run `node tools/desktop-icon.mjs` at the repository root. Inspect the small and large icon sizes and include the regenerated PNG and ICO together. Registry assets have a separate approval process.

## Check installation and distribution

Use a trusted Git checkout and run `cargo xtask verify --test-install` on a [native build target](docs/implementation/release.md). This adds a private install, mock workflow, restart, rollback and uninstall without a ZIP. Use `cargo xtask package` for an explicitly local package. For the command combining verification and local packaging, run `cargo xtask verify --package`. The three version declarations and both executable paths must agree with the build. Keep [notices](docs/implementation/notices.md) current when dependencies change. Inspect changed licenses, package manifests and source URLs before accepting a new attribution digest.

Use [actionlint](https://github.com/rhysd/actionlint) for workflow changes. Review action pins, cache scope, permissions and artifact handling. Read the [release procedure](docs/implementation/release.md) and [governance](GOVERNANCE.md) before proposing publication. Local verification requires no release credentials, repository settings or deployment approvals.

## Exercise the service

Run `cargo test --locked -p superquinch-cli --test daemon` to launch isolated clients and workers against disposable stores. For manual testing follow [the two-session example](docs/protocols/local.md#try-a-restart). Use a dedicated directory outside the checkout. Stop a running development daemon before replacing its binary.

For schema changes add the next four-digit migration under `crates/storage/migrations`, register its embedded bytes in `crates/storage/src/schema.rs` and append its SHA-384 digest to `xtask/src/source.rs`. Never edit a released migration. Cover upgrades, rollback on error and interrupted recovery. Test old projections explicitly when changing the persisted JSON schema. Pair the older trusted CLI with the candidate using [the upgrade exercise](docs/implementation/recovery.md#testing-binary-compatibility). Keep the historical executable and target directory separate. [Resource measurements](docs/testing/performance.md) are diagnostic and should run on a quiet host.

## Make a change

1. Start from an up-to-date base on a focused branch. Choose a [ticket](docs/implementation/backlog.md) or describe a small observable improvement. Check existing changes before editing.
2. Identify the layer that owns the behavior. Write a focused failing test for a defect when practical. Use isolated fixtures and no real credentials. Explain any changed dependency, migration, permission or event contract.
3. Run a narrow test such as `cargo test --locked -p superquinch-orchestrator --test workflow`. Format with `cargo xtask fmt` and run `cargo xtask verify`. Run the audit after dependency changes.
4. Keep `Cargo.lock` with dependency changes. Review the diff for secrets and unrelated churn. Describe behavior, risk, tests, limitations and linked tickets in the pull request. Update the documentation and record significant decisions. Separate unrelated changes.

For a recurring mistake, record the smallest reproducer, identify the underlying invalid state or missing check, and prevent the whole class of mistakes when feasible. The [testing strategy](docs/testing/strategy.md) explains the regression process.

## Add an adapter

1. Establish an official, supported surface and document versions, terms, profiles, capability evidence and unresolved risks in the [matrix](docs/providers/capability-matrix.md). Never inspect private credential files.
2. Start with sanitized fixtures and a failing case for the most dangerous ambiguity. Distinguish provider acceptance, actual completion and unknown delivery. Test unsupported features explicitly.
3. Add a workspace member under `adapters/`, its direct dependency allowlist in `xtask/src/policy.rs` and a dev-only edge for contract tests. Keep provider types out of the domain and runtime. Supply the configured instance only at the application composition root.
4. Implement the [wire port](crates/harness/src/lib.rs) as a pure state machine. Register the provider in the typed catalog, [host factory](apps/daemon/src/providers.rs) and [policy](apps/daemon/src/policy.rs). Only trusted in-process adapters use `ProviderSession::turn`. Keep process control in the supervisor.
5. Exercise the [external](apps/daemon/src/providers/contract.rs) or [in-process](crates/orchestrator/tests/provider_contract.rs) contract with an offline fixture. Cover start failure, malformed output, acknowledgements, denial, interruption, cleanup and capability changes. Keep optional live tests outside default CI, opt-in and policy-compliant.
6. Review isolation and redaction, update the user-facing status and run every applicable gate. Keep unverified operations disabled.

See [the enforcement map](docs/architecture/deterministic-enforcement.md) for the rationale behind each check.
