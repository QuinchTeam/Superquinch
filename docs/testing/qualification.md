# Qualification record

Reviewed 2026-12-30. This record applies to the listed development builds. A green CI job covers only the tests enabled on that target. Re-run the complete matrix against the exact release artifacts before extending support.

## Native evidence

| Area | Linux x86-64 | macOS ARM64 | Windows x64 |
| --- | --- | --- | --- |
| CLI, SQLite, IPC, supervised fake worker | Native integration, restart and recovery tests | Native integration and restart | Native integration and restart |
| Git worktrees and checks | Disposable repository and local checks | Unix fixture tests | Unsupported, no managed Git launch |
| Provider protocols | Offline codecs, scripted peers and [native Codex continuation with a local model fixture](../providers/codex.md#stored-and-loaded-threads) | Offline codecs and Unix fixtures | Offline codecs. External harnesses unqualified |
| Editor | [Zed 1.33.0](../providers/zed.md#qualification) isolated native run using fake and scripted adapters, [standalone client](../providers/jetbrains.md) | Native Zed and JetBrains unverified | Native Zed and JetBrains unverified |
| Desktop connections and teams | [Isolated X11/WebKitGTK](../architecture/interfaces.md#qualification), synthetic providers, old service replacement, live queue and UI reconnect | Native window and sign-in unverified | Native window and sign-in unverified |
| Terminal and desktop | [PTY and X11/WebKitGTK runs](../architecture/interfaces.md#qualification), fixtures and keyboard tests | Native window, physical keyboard and accessibility unverified | Native window, physical keyboard and accessibility unverified |
| Offline migration | Real schema 2, 3 and 4 binaries, [restored state and rollback](../implementation/recovery.md#testing-binary-compatibility) | Historical executable rehearsal pending | Historical executable rehearsal pending |
| Resource use | [512 fake turns](performance.md) with procfs observations | Handle and memory soak pending | Handle and memory soak pending |

On 2026-12-30 an isolated Linux desktop upgrade used CLI revision [d05a619](https://github.com/QuinchTeam/Superquinch/commit/d05a61902b29b21fdd9c5273edd405d1854017f8) with a registered profile and two completed turns against a scripted Codex peer. The replacement confirmed the original binding, preserved both receipts and ran a new two-turn chat. This verifies the local transition and protocol handling independently of any real account.

A separate Linux X11/WebKitGTK run on 2026-12-30 upgraded an idle service from [0191fb6](https://github.com/QuinchTeam/Superquinch/commit/0191fb6bc6c13c8863e4ec5f3b6a6a153f825543). It retained the earlier session and exercised four account labels in a disposable store. Scripted executables simulated Codex turns, Antigravity browser authorization and Claude Code status. The release build reopened the previous two-turn chat without a project. Another chat used a chosen folder. From that chat, a real Ptyxis window launched the synthetic Claude executable with the matching working directory and no chat arguments. Opening the provider’s session picker without a project passed only `--resume` and used the work account's private directory. The personal account received neither launch. The desktop controls were checked at 800 × 560 in both themes.

In an isolated GNOME Wayland session the release window reported `org.quinchteam.superquinch`. Its X11 class matched the launcher and all 65,536 icon pixels matched the 256-pixel source artwork. These checks cover window identity and the desktop handoff. Production logins, billing, organization access and live provider turns remain unverified.

[Phase 7 verification](https://github.com/QuinchTeam/Superquinch/actions/runs/52687669491) ran on all three native systems. [Phase 8 verification](https://github.com/QuinchTeam/Superquinch/actions/runs/52695267956) adds the two dashboards, web assets and Tauri. [Dependency audit](https://github.com/QuinchTeam/Superquinch/actions/runs/52694298481) covers both Rust locks and pnpm. [Phase 9 verification](https://github.com/QuinchTeam/Superquinch/actions/runs/52701912752) passed all three hosts after fixing Windows restart and recovery cases. Its [dependency audit](https://github.com/QuinchTeam/Superquinch/actions/runs/52699426580) ran on the same lockfiles before the last code-only fix. Local runs used Ubuntu 26.04.1 LTS, Rust 1.101.0 and Python 3.14.4. IPC also passed target-specific Clippy checks for `x86_64-pc-windows-gnu` and `aarch64-apple-darwin`. These checks only establish compilation.

[Distribution verification](https://github.com/QuinchTeam/Superquinch/actions/runs/52704305973) exercised a temporary install, upgrade and rollback on all three systems. [Team verification](https://github.com/QuinchTeam/Superquinch/actions/runs/52708656763) adds editor reconnect, fan-in, independent stores and synthetic identity tests. [Inventory verification](https://github.com/QuinchTeam/Superquinch/actions/runs/52711332887) passed on all three systems with passive PATH discovery. The [Linux Zed exercise](../providers/zed.md#qualification) also covers a second team turn after both processes restart.

A separate Linux upgrade check wrote two fake turns through the Phase 8 ACP bridge (`99f08c6`). The team-capable build reopened the same store, listed the original UUID, replayed both turns and accepted two more. A second restart reproduced all four prompts and replies in order. This tests forward compatibility for single threads only.

The Linux x86-64 archive from [26f521e](https://github.com/QuinchTeam/Superquinch/commit/26f521e) passed a clean install and native replay on 2026-12-30. Its unsigned ZIP had SHA-256 `6c4f80365170691062d257c66ebbf134503af1840c4f16ecaad39311e6c95162` in two builds on the same host. Zed reopened two earlier team plans, submitted a third and reloaded both results after the daemon and editor restarted. The plan ID, attempt IDs and event cursor remained unchanged. The extracted desktop refused a stale resume confirmation. The installed CLI passed all four shell examples and the [historical upgrades](../implementation/recovery.md#testing-binary-compatibility). The 512-turn run retained 17 open descriptors and zero descendants at both idle samples. These observations apply only to this local build.

These checks did not use a hosted model, paired accounts or a native JetBrains session. The [provider matrix](../providers/capability-matrix.md) describes upstream evidence. The [adapter guide](../providers/setup.md) lists the exact experimental versions, unsupported capabilities and separate operator checks. Paid requests and account access stay outside CI. Use the fake with disposable policies for routine qualification.

## Installation and publication evidence

On 2026-12-30, a Linux x86-64 source install used `git archive 6abc4a6`, a clean home, a private copy of the dependency cache, Rust 1.101.0 and GCC 15.2. `cargo install --locked --offline --path apps/cli --root "$ROOT"` ran without Node, pnpm, a display, GTK or WebKitGTK development metadata. The installed version, text and JSON demos, terminal snapshot, stop, restart, session list, queued count, result replay and cancellation passed. `cargo uninstall --root "$ROOT" superquinch-cli` removed the program and preserved both private database hashes.

[Phase 10 verification](https://github.com/QuinchTeam/Superquinch/actions/runs/52704305973) passed native temporary installation, upgrade, restore, rollback and removal on all three hosts. Its [dependency audit](https://github.com/QuinchTeam/Superquinch/actions/runs/52704305909) also passed. Normal verification creates no hosted portable package.

The Linux [portable ZIP exercise](../implementation/release.md) on the development tree used the same architecture as this host. The builder checked both program headers, ran the installed fake demo, verified the recovery round trip and removed its disposable installation. [Offline approval tests](../../tools/test_release.py) use synthetic data for the full matrix. No hosted candidate, deployment review, signing, Registry submission or public release was performed. Check the actual CI run for a given commit before relying on its platform-specific install evidence.

## Security and failure review

The [threat model](../security/threat-model.md) sets one trust domain per OS account. Reviewed the local endpoint, untrusted JSON, policy reload at use, mutable worktrees, approvals, receipt replay, data erasure, recovery staging and package dependencies. The following defects have focused regressions. This was a code and fixture review, with separate reviewers for the storage, workspace and replay paths. It was not an external security audit.

| Failure | Prevention and evidence |
| --- | --- |
| A later configuration protects the executable or changes its trust boundary | [Workspace tests](../../apps/cli/tests/daemon/workspace.rs) recheck all protected roots before a launch, before accepting the result and before reporting ready. Invalid provider policy denies the check without stopping the daemon. |
| An ambiguous JSON object changes the meaning of a permission or result | The [bounded decoder](../../crates/protocol/src/json.rs), [adapter contract](../../apps/daemon/src/providers/contract.rs) and [ACP fixtures](../../crates/acp/src/tests.rs) reject duplicate keys, malformed envelopes and non-exact permission choices. |
| Inconsistent audit data survives a database integrity check | [Owner tests](../../apps/daemon/src/owner/tests.rs) reject changed private bodies, altered fact owners, replaced execution digests, swapped IDs, acknowledgments outside the dispatch offer and contradictory transitions before reconciling pending effects. |
| A rejected claim names another session or task | [Owner replay tests](../../apps/daemon/src/owner/tests/planning.rs) alter the label, owner or both while preserving the claim count. Reopening requires an exact match to the scheduler journal. |
| An admitted plan cannot resume at the ordinary revision limit | [Control tests](../../apps/daemon/src/owner/tests/planning/control.rs) keep the bounded allowance separate. A Linux IPC rehearsal prepared a plan at revision 8,192, denied new sessions and a redundant cancellation, resumed once and reopened the completed result at revision 8,195. |
| The displayed control outlives the last possible retry | [Scheduler tests](../../crates/scheduler/tests/control.rs) advance the read clock without committing a transition. [Dashboard tests](../../crates/dashboard/src/project.rs) reject an expired or changed review. |
| A failed lookup is mistaken for a failed checkout creation | The replay reducer uses the stored command digest. A conflicting branch survives denial, two restarts and subsequent explicit inspection. |
| A partial restore or unrelated socket is treated as a managed service | [Maintenance tests](../../apps/daemon/src/recovery/tests.rs) cover a distinct scratch filename, guard file, exclusive ownership, short writes and no overwrite. |
| Editor records may arrive in the wrong order | [Transcript tests](../../apps/daemon/src/owner/tests/editor/team.rs) swap entries without changing memberships or successful receipts. Startup compares each recorded offset with the event order for that thread. |
| Retried commands race delivery or revocation | [Barrier tests](../../apps/cli/tests/daemon/concurrency.rs) prove a single receipt per key, FIFO capacity, correct nested cancellation and post-restart denial independent of the winner. |

Targeted mutation trials used throwaway source copies. Removing the disconnected terminal status, allowing a direct running-to-cancelled transition and accepting a prefix of the one-use ACP permission all failed focused tests. Continuous [byte mutations](../../crates/protocol/tests/corpus.rs) and property tests supplement these trials. They cannot establish completeness.

## Conditions for a broader claim

- Preserve platform, artifact hash, command, dependency audit date and test output for each candidate. Record any skipped hardware, editor, accessibility or account test explicitly.
- Follow [the verification sequence](../architecture/deterministic-enforcement.md#gate-sequence), exercise an empty private install and replay a real earlier fixture. Check idle resources, disconnection, rollback and removal. Use separate OS users for any real account isolation claim.
- Stop qualification on disclosure, unexpected execution, silent corruption, authorization bypass, unreliable cleanup or reproducible unbounded growth. Keep the affected path disabled or withdraw the affected build until there is a regression and verified fix.
