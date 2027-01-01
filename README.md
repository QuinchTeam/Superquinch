<p align="center">
  <img src="apps/desktop/src-tauri/icons/icon.png" width="112" height="112" alt="Superquinch">
</p>

# Superquinch

Superquinch coordinates locally installed AI coding harnesses. In the [desktop app](docs/desktop.md), give a Codex lead one objective. It can assign work to independent Codex and Antigravity sessions, then review their reports. Follow the lead, workers and reported subagents on the [team map](docs/desktop.md#understanding-the-live-view). Use the side chat to read answers or address a worker directly. Closing the window leaves admitted work with the background service.

**Desktop first.** Connect a harness once. Choose a project per chat or leave it empty. A personal or work Claude Code subscription can participate by [manual handoff](docs/desktop.md#return-a-claude-code-report). You send the brief in Claude Code and choose what to bring back. The [connection guide](docs/desktop.md#connect-a-harness) lists required versions, sign-in steps and limits. Live subscription access requires operator verification.

The CLI, terminal dashboard and experimental [Agent Client Protocol bridge](docs/protocols/acp.md) share the same local service and SQLite store. The CLI also offers an offline deterministic demo. No cloud service is required to run Superquinch.

**Pre-release.** Install from source or [build a local portable package](INSTALL.md). See [current limits](#status-and-limits) and [release notes](CHANGELOG.md). There is no official signed download yet.

## Quick start

Open `superquinch-desktop`. Click **Start local service** if prompted, then **Harnesses** and **Connect**. For an existing account, click **New session**. Choose a Codex lead. Under **Worker access**, check who may receive tasks and return results. Only the lead account starts selected.

With **Auto-delegate**, try “Have two workers independently draft and critique a release announcement. Summarize their recommendations.” Check the assignments and replies in chat. One objective can consume several provider turns. For manual review, add workers and select **Lead plans first**. See [the desktop walkthrough](docs/desktop.md#work-as-a-team) or [build the app](INSTALL.md#desktop).

### Try the CLI without an account

Install [Rust with rustup](https://rust-lang.org/tools/install/) and a [C toolchain](CONTRIBUTING.md#local-setup) for the bundled SQLite library. The workspace selects Rust 1.101.0. Cargo downloads locked dependencies on first use. Run the in-memory demo from the repository root.

```sh
cargo run -p superquinch-cli -- demo
cargo run -p superquinch-cli -- demo --text "Review the plan" --text "Run tests" --json
cargo run -p superquinch-cli -- providers
cargo run -p superquinch-cli -- providers --installed
```

The default run produces three completed sessions, two worker reports, four acknowledged messages and a final stop event. With `--json`, inspect `result`, `snapshot.profiles`, `snapshot.sessions` and `snapshot.events`. Repeat `--text` up to eight times. Use non-sensitive examples because command-line arguments may appear in process listings and shell history.

For a **first installation** with no existing store or binary, run `cargo install --locked --path apps/cli`. With Cargo's binary directory on your path, run `superquinch demo`. For an upgrade, [install side by side](INSTALL.md) and [rehearse recovery](docs/implementation/recovery.md) before switching. A new daemon can migrate an existing database and dispatch pending work. Set `SUPERQUINCH_BRAND` at **build time** to change the display name. The executable, crate names and JSON fields stay stable.

### Run a persistent session

On Linux or macOS, use the installed CLI with a fresh private store outside repositories. This example assumes a local home directory with a short absolute path and no symlinks. On Windows, follow the [PowerShell smoke test](INSTALL.md#test-a-fresh-store). **The database is plaintext.** Keep secrets out of commands and use only trusted tools under your account.

```sh
trial=$(mktemp -d "$HOME/sq-trial.XXXXXXXX") && (
  set -eu
  printf 'Trial store %s\n' "$trial"
  trial_cli() { superquinch --data-dir "$trial" "$@"; }
  trial_cli daemon start || exit 1
  trap 'trial_cli daemon stop || exit 1' EXIT
  trial_cli profile register local
  trial_cli session create local
  trial_cli session list
  trial_cli daemon status
)
```

The example stops its daemon and retains the printed directory. In the same shell, run `superquinch --data-dir "$trial" daemon start` and, after a successful start, `superquinch --data-dir "$trial" session list`. Expect the same session ID. Register the profile only once per store. Use the **same directory on every command**. Omitting it selects the [default store](docs/protocols/local.md#startup-and-state).

Closing a terminal after `daemon start` leaves the daemon running. Use `daemon run` for foreground diagnostics. To end a session, run `superquinch --data-dir "$trial" session cancel UUID` with its returned ID. Stop the service with `superquinch --data-dir "$trial" daemon stop`. Stopping preserves assignments and queued input.

For a two-session restart test on Linux or macOS, run `cargo build --locked -p superquinch-cli` and `bash examples/daemon.sh` with jq installed. The [local protocol guide](docs/protocols/local.md) lists all commands, data locations, error codes, retry keys and recovery rules.

### Back up a stopped daemon

Choose a **new** absolute directory outside any repository. With the trial daemon stopped, run `superquinch --data-dir "$trial" store backup --to ABSOLUTE_PATH`. If that succeeds, run `superquinch store verify --from ABSOLUTE_PATH`. Verification takes only the archive. Backups contain private plaintext. [Restore into a new directory](docs/implementation/recovery.md) and review pending work before starting the service. The [qualification record](docs/testing/qualification.md) lists tested upgrade paths.

### Monitor and intervene

With the trial daemon running, open `superquinch --data-dir "$trial" tui`. Select a session with j or k. Press ? for controls and q to detach. Add `--once` for a plain snapshot. The [desktop dashboard](docs/architecture/interfaces.md) uses the same local sessions and checks. With [desktop prerequisites](CONTRIBUTING.md#local-setup) installed, run `cargo xtask setup`, `cargo xtask build` and `target/desktop/release/superquinch-desktop --data-dir "$trial"`.

### Connect your editor

Follow the [Zed quick start](docs/providers/zed.md) to open a disposable project, submit an objective and reopen the thread after a restart. A [JetBrains configuration example](docs/providers/jetbrains.md) is available for manual qualification. To exercise the bridge independently on Unix, build the CLI and run `python3 examples/ide_contract.py`. It runs one prompt across two roles and checks replay after a daemon restart. The [team walkthrough](docs/providers/zed.md#run-a-team) uses `--team review` and two offline workers. [Local MCP tools](docs/protocols/mcp.md) require a separate private policy and a fresh approval for every invocation.

### Run a durable plan

```sh
cargo build --locked -p superquinch-cli
bash examples/plan.sh
```

The [offline example](examples/plan.sh) needs Bash and jq. It starts a private daemon, prepares a paused plan, confirms zero attempts, resumes it, counts two inputs in independent child sessions, joins their reports and retrieves the result after restart. The temporary store stays on disk for inspection. On any platform use `superquinch plan submit FILE` with a [JSON plan](docs/protocols/local.md#plans-and-delivery). Check progress with `plan show ID`, wait with `plan wait ID` or stop work with `plan cancel ID`.

To [pause new attempts](docs/architecture/scheduling.md#pause-and-resume), use `plan pause ID --revision N` with `view.control.revision` from `plan show ID`. Use the latest revision for `plan resume ID --revision N`. Running turns and deadlines continue. Start with `plan submit --paused FILE` when the first attempt must wait.

### Hand off a local fact

```sh
bash examples/memory.sh
```

Using the same build and tools, this [example](examples/memory.sh) creates a fresh private store. It grants a worker read access to one contract, attaches the reference, checks the received byte count after restart, then revokes access and deletes the fact. See [scope and retention rules](docs/architecture/memory.md). The database is plaintext. A real provider may retain what you attach.

### Verify a change in an isolated checkout

```sh
bash examples/workspace.sh
```

On Linux or macOS with system Git 2.38+, Bash and jq, the [example](examples/workspace.sh) creates a disposable repository. It reserves a task, edits a linked checkout, demonstrates refusal to remove dirty work, and runs an approved file check before retirement. Review the [workspace rules](docs/architecture/workspaces.md) and [check policy](docs/architecture/verification.md) before using trusted code. No integration command merges or pushes changes.

### Connect a coding harness

Read [provider setup](docs/providers/setup.md) before selecting a real account. The `providers` command lists compiled adapters. `providers --installed` [checks PATH](docs/providers/setup.md#find-local-programs) for unverified candidates without launching them. `profile discover NAME` runs a version probe for an explicitly trusted installation. Real tasks can disclose source code to a provider and incur charges. Start with the offline demo.

Use `session inspect SESSION` for an active turn's preview, recent activity and negotiated features. A provider-reported usage value can be absent. `session steer` and `session interrupt` target an exact task. One-use [approval requests](docs/providers/setup.md#permissions-and-intervention) require a live listener and explicit opt-in.

### Use a temporary console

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
| Runtime | Bounded command channel, per-user daemon, same-user IPC, SQLite WAL, cursor history, semantic replay, offline backups and native continuation | Importing existing conversations and restoring uncertain effects |
| Providers | Fake plus three [experimental adapters](docs/providers/setup.md), verified with offline peers | Live account qualification and multiple automated profiles per provider |
| Coordination | [Task graphs](docs/architecture/scheduling.md), eight independent attempts, scheduling controls, budgets, interruption, [peer grants and delivery evidence](docs/architecture/messaging.md) | OS-wide resource quotas |
| Workspaces | Private repository policy, Git worktrees on Unix, file claims, bounded diffs, supervised checks, correction budgets, integration preview | Windows Git qualification and stronger OS isolation |
| Memory | Eight scopes, permission-filtered FTS5 search, budgeted attachments, source-linked summaries, expiry and deletion | External organization membership checks and model-specific token counts |
| Clients | [Desktop team chat](docs/desktop.md), CLI, JSON, console, ACP, Zed on Linux and [dashboards](docs/architecture/interfaces.md) | Other editor builds, native desktop qualification outside Linux |
| Distribution | Local portable builds, offline notices and [installation checks](docs/implementation/release.md) | Reviewed releases, OS signing and [Registry eligibility](docs/implementation/registry.md) |
| Platforms | Fake daemon restart and recovery exercised on Linux x86-64 with procfs, macOS ARM64 and Windows x64 | Release qualification across OS, provider and editor versions |

Service startup and provider-managed sign-in require explicit action. Superquinch sends no telemetry. A profile label grants no external identity. One OS user controls all sessions in a store. Quotas apply across restarts. Unresolved executions become `disconnected` and need review. See [budgets](docs/architecture/orchestration.md) and [security boundaries](SECURITY.md).

## Development

Follow [tool setup](CONTRIBUTING.md#local-setup) before verification. Runtime use needs none of the optional audit or coverage tools.

| Command | Purpose |
| --- | --- |
| `cargo xtask setup` | Fetch locked Rust dependencies and install the frozen frontend graph |
| `cargo xtask doctor` | Check the required local tools |
| `cargo xtask fmt` | Format Rust and frontend sources |
| `cargo xtask lint` | Check formatting, Clippy and ESLint with warnings denied |
| `cargo xtask typecheck` | Check the domain, both Rust workspaces, TypeScript and Svelte |
| `cargo xtask test` | Run tooling tests, Vitest, Nextest and Rust documentation tests |
| `cargo xtask check` | Validate architecture, configuration, dependency policy and secrets |
| `cargo xtask build` | Build release binaries and embed production web assets |
| `cargo xtask verify` | Run all required local gates |
| `cargo xtask verify --test-install` | Include a disposable native install, offline upgrade, rollback and removal |
| `cargo xtask package` | Build and exercise a local ZIP and retain its checksum |
| `cargo xtask audit` | Query RustSec and npm advisories separately over the network |
| `cargo xtask benchmark` | Measure an isolated fake daemon and rehearse offline restore |
| `cargo xtask coverage` | Inspect uncovered lines with cargo-llvm-cov |

Start with the [architecture](docs/architecture/overview.md), [research](docs/architecture/research.md), [testing strategy](docs/testing/strategy.md) and [threat model](docs/security/threat-model.md). The [roadmap](docs/implementation/roadmap.md) and [ticket backlog](docs/implementation/backlog.md) describe the path to a stable release.

[Contributing](CONTRIBUTING.md) · [Governance](GOVERNANCE.md) · [Security reporting](SECURITY.md) · [MIT license](LICENSE)
