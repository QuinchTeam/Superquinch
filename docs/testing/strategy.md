# Testing strategy

Run `cargo xtask setup` and `cargo xtask verify` with the [development tools](../../CONTRIBUTING.md) installed. The suite starts its own local daemons and worker fixtures. It needs no existing service, provider account, AI subscription or external provider call.

## Executable coverage

| Boundary | Tests and evidence |
| --- | --- |
| Domain and adapter | [Transitions](../../crates/core/src/state.rs) cover every state pair, rejected-edge atomicity and terminal invariants. [Values](../../crates/core/src/values.rs) check validation and sensitive debug output. The [fake](../../adapters/fake/src/lib.rs) checks Unicode counts, wrong recipients and oversized reports. |
| Provider contract | The [shared contract](../../crates/orchestrator/tests/provider_contract.rs) checks declared capabilities, distinct sessions, route admission, exact assignment, receipt evidence, replay rejection, timeline prefixes and shutdown. The [external contract](../../apps/daemon/src/providers/contract.rs) enumerates Codex, Claude Code and Antigravity against scripted protocol peers. It covers unsupported controls, interruption, permission denial, partial and malformed streams, workspace scope and native identity. |
| In-process owner | [Actor](../../crates/orchestrator/src/runtime.rs) and [workflow](../../crates/orchestrator/tests/workflow.rs) tests cover saturation, drain, abandoned replies, client replacement, two-way messages, competing commands, cancellation, stale IDs, depth, quotas and profile isolation. [Faults](../../crates/orchestrator/tests/failures.rs) include failed startup and close, missing or malformed receipts, rate limits and disconnects. |
| Wire | [Golden fixtures and framing](../../crates/protocol/tests/wire.rs) cover requests, responses, notifications, errors, conflicting success and error fields, unknown methods, redaction, fragmented and coalesced UTF-8 and exact 64 KiB frame limits. |
| Local transport | [Common tests](../../crates/ipc/src/tests.rs) cover endpoint ownership, mutual identity checks, cancelled accepts and rebind. [Unix](../../crates/ipc/src/unix/tests.rs) covers UID mismatch, modes, stale sockets and replacements. [Windows](../../crates/ipc/src/windows.rs) covers SID mismatch, access grants, hard links and ambiguous paths. Platform cases run under their target configurations. |
| SQLite | [Store tests](../../crates/storage/src/tests.rs) check initial migration, upgrade and checksum drift, WAL reopen, bounded cursor reads, concurrent writers, pending attempts, rollback after event failure, exhausted page budget, journal mismatch and foreign files. |
| Worker | [Supervisor tests](../../crates/supervisor/src/worker/tests.rs) launch a controlled test binary, check input and environment, exercise saturated pipes, malformed output, bounded restart and deadlines, and use inherited pipe closure to detect surviving descendants after force-stop or cancellation. |
| Daemon transactions | [Owner tests](../../apps/daemon/src/owner/tests.rs) kill an isolated owner at four transaction boundaries, reopen twice and check stable cursors. They reject inconsistent fingerprints, mismatched task results, reversed message metadata and saved PIDs. Invalid requests must leave revision and cursor unchanged. [Checkpoint tests](../../crates/orchestrator/tests/checkpoint.rs) reject invalid state, ownership, routes and counters. Cancellation cannot overwrite a disconnected outcome. |
| Compiled CLI | [Demo and console](../../apps/cli/tests/cli.rs) cover text and JSON, receipt accounting, EOF, rejected input, policy denial and exit status. [PATH inventory fixtures](../../apps/cli/tests/cli/installed.rs) check that a candidate cannot run, a missing PATH never searches the working directory and skips and truncation remain visible. [Daemon workflows](../../apps/cli/tests/daemon.rs) run multiple clients, duplicate requests, malformed and interrupted connections, abrupt owner exit after commit and Unix signal shutdown. |
| Scheduling and routing | [Plan properties](../../crates/scheduler/tests/) exercise acyclicity, admission, replay, permit return, budget bounds, retries and time. [Routing](../../crates/orchestrator/tests/routing.rs) checks leases, late messages and grant expiry. [Owner recovery](../../apps/daemon/src/owner/tests/planning.rs) and [CLI fixtures](../../apps/cli/tests/daemon/plans.rs) test crash windows, exact claim order including rejections, peer denial, revoked joins, backoff withdrawal, cancellation and fan-in. [Control regressions](../../apps/daemon/src/owner/tests/planning/control.rs) cover the ordinary revision limit and the separate bound on effective changes. |
| Scoped memory | [Storage tests](../../crates/storage/src/tests/memory.rs) cover FTS corruption, migration, SQL binding, capacity, deletion and rollback. [Context properties](../../crates/context/tests/) cover Unicode and injection budgets. [Owner tests](../../apps/daemon/src/owner/tests/memory.rs) exercise exact expiry and cancellation. [Daemon clients](../../apps/cli/tests/daemon/memory.rs) verify isolation, compaction lineage, credential screening and grant loss across restart. |
| Git and verification | [Temporary repositories](../../crates/workspace/src/tests.rs) cover interrupted creation, moved directories, nested metadata, path escapes, staged and ignored changes, renames and merge conflicts. [Daemon exercises](../../apps/cli/tests/daemon/workspace.rs) verify task claims, dirty cleanup, policy drift, correction evidence and repeated requests. [Check fixtures](../../crates/verification/tests/checks.rs) cover partial output and modified criteria. |
| Desktop setup | [Native service tests](../../apps/desktop-host/src/service.rs) check authenticated reuse, refusal of busy or changing peers, legacy replacement and PID controls. [Setup tests](../../apps/daemon/src/setup/tests.rs) use isolated homes, version probes and synthetic sign-in exchanges. [UI tests](../../apps/desktop/src/setup.test.ts) cover retry, cancellation and registration labels. |
| Desktop accounts | [Account tests](../../apps/daemon/src/setup/tests/accounts.rs) cover independent homes, directory changes and scope reuse. [Terminal tests](../../crates/supervisor/src/program/claude/tests.rs) exercise the fixed actions, login reports and Linux launcher selection. [Desktop tests](../../apps/desktop/src/accounts.test.ts) cover separate accounts, optional folders and direct launch. The Unix policy lock test holds a duplicate descriptor across a retry. |
| Desktop chat | [Owner regressions](../../apps/daemon/src/owner/tests/chat.rs) test room isolation, bounded admission, exact dispatch replay and restart. [Daemon integration](../../apps/cli/tests/daemon/chat.rs) runs local synthetic peers for all three protocols on Unix. [Svelte tests](../../apps/desktop/src/studio.test.ts) check explicit recipients, planning, stale results, broadcast changes, setup and accessible structure. |
| Dashboards | [Daemon tests](../../apps/cli/tests/daemon/dashboard.rs) cover competing listeners, stale controls, stalled readers, steering, interruption and redaction. [TUI tests](../../apps/tui/src/tests.rs) render test buffers and exercise keyboard, paging and recovery. [Vitest](../../apps/desktop/src/dashboard.test.ts) covers the webview with a mocked host. [Tauri tests](../../apps/desktop/src-tauri/src/tests.rs) use bundled assets and generated permissions. Rehearse native UI behavior [separately](../architecture/interfaces.md#qualification). |
| Startup replay | [Projection replay](../../apps/daemon/src/projection/replay.rs) independently folds ordered, body-free changes. Inject contradictory transitions, changed bodies with a rebuilt index, swapped generated IDs, mismatched results and orphaned foreign keys. Fail before reconciling pending effects. |
| Offline upgrade | [Storage fixtures](../../crates/storage/src/tests/backup.rs) exercise prior schemas, checksums and WAL recovery. [CLI tests](../../apps/cli/tests/daemon/recovery.rs) exercise exclusivity, damaged copies, interrupted publication, symlinks, no-clobber restore and rollback to an unchanged original. [Rehearsals](../implementation/recovery.md#testing-binary-compatibility) use historical executables. |
| Race and parser coverage | [Barrier-driven clients](../../apps/cli/tests/daemon/concurrency.rs) race duplicate and conflicting commands, FIFO admission, nested cancellation and grant withdrawal. [Decoder corpus](../../crates/protocol/tests/corpus.rs) mutates every byte of known messages and checks depth, byte, version and framing limits. |
| Distribution | [Format fixtures](../../tools/test_distribution.py) cover the three native headers, unsafe members, target mismatch, stale digests, failed installs and retries. [Release tests](../../tools/test_release.py) reject partial artifact sets, incorrect source, switched tags, unprotected environments and invalid reviews. [Notice checks](../../tools/test_notices.py) and the [Registry diagnostic](../../tools/registry/test_prepare.py) use local inputs only. |
| Architecture and tooling | [Metadata](../../xtask/src/policy.rs), [source policy](../../xtask/src/source.rs) and [runner](../../xtask/src/main.rs) tests check the actual workspace, forbidden dependencies, lint exceptions, disabled tests and failed or missing tools. Cargo runs API doctests separately. |

### Team delegation

[Daemon scenarios](../../apps/cli/tests/daemon/chat/team.rs) exercise genuine local IPC against scripted provider peers. Assert worker session IDs and task receipts, including a mixed-provider review. A prose answer claiming two workers is insufficient. Cover denied aliases, incomplete decisions, untrusted reports, queue pressure, earlier chats and a stopped service. Check [Codex](../../adapters/codex/src/tests.rs) tool correlation and [Antigravity](../../adapters/antigravity/tests/transcript.rs) option changes alongside the shared contract.

[Desktop tests](../../apps/desktop/src/coordination.test.ts) cover routing and saved settings. Exercise manual handoff cards, later report submission, unsafe Markdown and the difference between requested and observed settings. Use disposable project roots with conflicting provider metadata. Live account, cost, tool and model behavior require [QNC-136](../implementation/backlog.md#phase-13--lead-delegation-and-team-controls).

### Reproducing recovery

Run `cargo test --locked -p superquinch-cli --test daemon` for the full local workflow. A fresh private directory isolates each test. The detached workflow registers a fake profile, creates a hierarchy, queues a message and assigns a task. After restart it checks restored state, runs the supervised worker and verifies the result, acknowledgment and history page. A second restart must preserve the result and deduplicate a retried command. Cancellation propagates through the hierarchy.

Run `cargo test --locked -p superquinch-daemon` for the precise interruption points. A child process signals the parent at a selected boundary and waits with SQLite open. The parent kills it and checks the recovered database.

| Kill point | Required recovery |
| --- | --- |
| Before the reservation commits | Keep the task assigned and allow the original request. |
| After reservation, before dispatch | Mark the attempt disconnected once. Never repeat uncertain work. |
| After a synthetic worker result, before its commit | Preserve unconfirmed input and record disconnection. |
| After the result commits, before reply | Return the saved receipt on retry without duplicating events. |

The compiled CLI suite also kills a foreground daemon after a completed registration. See the [local protocol](../protocols/local.md) and [recovery decision](../decisions/0005-local-daemon.md).

### External provider and process evidence

Run `cargo test --locked -p superquinch-daemon providers::contract` for the common external contract. On Unix the [compiled CLI fixtures](../../apps/cli/tests/daemon/providers.rs) exercise explicit path selection, pinning, policy and directory replacement, live updates, interruption, grant invalidation during a tool update and native continuation through restart. No vendor process is on this path. A controlled peer blocks on an explicit release signal for the approval race. The [supervisor tests](../../crates/supervisor/src/worker/tests.rs) include a descendant that closes inherited pipes. A successful leader exit must still close the descendant's connection.

Use `cargo test --locked -p superquinch-cli --test daemon ide::team::harnesses` on Unix for [all three external protocols together](../../apps/cli/tests/daemon/ide/team/harnesses.rs). A foreground daemon starts with a cleared environment and one literal test marker. Only the scripted Claude print-mode turn can receive the marker. The App Server, ACP and print-mode peers validate role inputs and log their start or resume operation. The ACP peer holds a FIFO barrier. Despite three parallel slots, only one role can occupy the shared workspace. After restart, verify native IDs, missing versus reported usage, ordered reports and one invocation per role per objective.

A failure fixture sends two JSON objects on one line before a success result. The editor must preserve both other reports, mark the malformed stream uncertain and refuse another objective on that thread, even after restart.

The [owner tests](../../apps/daemon/src/owner/tests.rs) recover multiple independent open reservations, reject malformed references, and read earlier projections with no real-provider bindings. Test expiry by setting the challenge deadline directly. The [provider matrix](../providers/setup.md) tracks live qualification separately.

### Editor and MCP evidence

Run `cargo test --locked -p superquinch-acp -p superquinch-mcp` for bounded duplex, negotiation, malformed frames, approval races, timeout, one-shot tool and schema fixtures. Run `cargo test --locked -p superquinch-cli --test daemon ide::` on Unix. The [compiled suite](../../apps/cli/tests/daemon/ide.rs) replaces the editor and daemon, replays results, denies conflicting policies, checks cancelled grants, records tool errors and counts actual server calls in an independent marker. The [owner test](../../apps/daemon/src/owner/tests/editor.rs) stops between reservation and reply, starts twice and revokes access to the receipt.

[Control tests](../../apps/cli/tests/daemon/plans/controls.rs) exercise atomic preparation, concurrent progress, held work, cancellation and replay. [Owner tests](../../apps/daemon/src/owner/tests/planning/control.rs) reject stale and unrelated dashboard commands and missing journal evidence. An editor test holds a third role while a scripted second role settles, restarts the daemon and resumes from the dashboard.

[Team tests](../../apps/cli/tests/daemon/ide/team.rs) verify the exact role inputs, native permission denial, scoped thread listing and ordered results. A private FIFO holds one scripted role across EOF. [Recovery tests](../../apps/daemon/src/owner/tests/editor/team.rs) reject conflicting submissions, revoked policy, reordered transcript entries, unexpected memory subjects and duplicate work after a lost owner. [Separate-store fixtures](../../apps/cli/tests/daemon/providers/isolation.rs) route identical synthetic IDs through different private homes.

After building the CLI on Unix, run `python3 examples/ide_contract.py` for a second implementation of the client. It needs no SDK, login or network. [Zed](../providers/zed.md) and [JetBrains](../providers/jetbrains.md) have separate smoke instructions and qualification status. Record exact versions and never retain real user transcripts in fixtures.

### Determinism and provider contracts

Use fresh runtimes, isolated temporary directories, controlled child processes and explicit readiness or completion signals. Treat timeouts as failure bounds. The [Nextest profile](../../.config/nextest.toml) guards against hangs and runs independent tests after a failure. Any failure still blocks the gate. Proptest uses fixed seeds for transitions and unauthorized routing. Save minimized counterexamples as direct regressions.

For each new adapter, add a scripted local counterpart to the shared contract. Assert supported behavior and explicit denial for unsupported operations. Include versioned synthetic or sanitized fixtures for negotiation, correlation, reordered and malformed events, missing evidence, delayed approvals and cancellation. Keep authorized, authenticated checks opt-in and outside default CI. Fake success establishes no live provider or editor compatibility.

The daemon serializes mutations. Tests release independent IPC clients through a barrier, then compare observed commit order, receipts and restarted state. They do not require any particular winner. Revisit [Loom](https://docs.rs/loom/latest/loom/) when implementing custom synchronization, concurrent lease claims or permit release. Model those algorithms separately from Tokio and OS I/O.

### Extended qualification

Use `cargo xtask benchmark` after changes to admission, storage, replay, IPC or process lifecycle. The Python safeguards run in the ordinary suite. The [longer workload](performance.md) checks 512 fake turns and 128 facts, not a speed threshold. See [native qualifications and review findings](qualification.md). For mutation checks work only in a disposable copy, change one invariant, rerun the focused tests and confirm that the intended assertion fails. Keep new failing inputs as compact fixtures.

## Evidence still needed

| Area | Required cases before claiming support |
| --- | --- |
| Native reliability | Exercise distinct OS accounts, client loss during live dispatch, native power loss during SQLite writes, sustained multi-client process and handle soaks and filesystem failures on each target. |
| Scheduling and permissions | Stress simultaneous external preflights and loaded schedulers. Qualify real rate limits and hard provider usage bounds only when supported. |
| Broker and context | Replay high fan-out delivery with concurrent revocations. Qualify provider-specific token counts and historical backup restore with post-snapshot access changes. |
| Workspace qualification | Exercise native Windows repository ownership before enabling it, supported Git versions, crash cleanup, mount changes, platform ACLs and concurrent writers. |
| Providers, ACP, MCP and UIs | Reconcile provider history after restart. Extend the duplex fixtures when adding protocol revisions, new permissions or verified child relationships. Check Zed and JetBrains separately and display unavailable evidence explicitly. |
| Release | Rehearse install, upgrade, rollback and uninstall. Extend bounded decoder cases with coverage-guided fuzzing. Compare startup, queue delay and retrieval with the measured baseline for the exact artifact. |

[CI](../../.github/workflows/ci.yml) invokes `cargo xtask verify --test-install` on Linux, macOS and Windows runners. It builds and starts native programs in a private directory, verifies demo receipts, exercises backup and rollback with fresh state and removes the program files. ZIP fixtures are synthetic. See [release procedures](../implementation/release.md) for additional checks on real packages. A cross-target compile cannot establish native behavior. [RustSec and npm audits](../../.github/workflows/audit.yml) run separately on relevant changes, on demand and on a schedule. Use `cargo xtask coverage` to identify gaps in assertions.

## Permanent failure workflow

1. Reproduce with the smallest safe input. Save the command, environment and observable mismatch.
2. Trace ownership to the first incorrect decision and identify other operations sharing the failure mode.
3. Write a failing regression or explain why deterministic reproduction is impractical.
4. Fix the cause. Prefer a type, state edge, ownership boundary or compiler check that prevents recurrence.
5. Run the reproducer, negative cases and `cargo xtask verify`. Review the diff for weakened criteria.
6. Record significant decisions in an ADR. For repeated agent mistakes, improve the API, gate or diagnostic before adding instructions.

For example, failed provider cleanup once discarded the final timeline. The error now carries the snapshot. A regression checks both failures, child-first close order and the stop event.
