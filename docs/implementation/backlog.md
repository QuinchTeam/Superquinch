# Engineering backlog

Use one ticket as a work unit. Keep IDs stable. The dependency column lists direct prerequisites. Work on unrelated ready tickets can proceed independently. Each row defines an observable acceptance condition and a verification obligation in addition to `cargo xtask verify`. For design and manual qualification work, attach the dated evidence to the ticket. Update the [roadmap](roadmap.md), tests, security review and relevant ADRs when scope changes.

**Next ticket · QNC-115.** Qualify the desktop connection and chat flow with an operator-controlled account. No credentials or live provider access belong in CI. Keep release work under the [separate candidate gate](release.md).

## Phase 0 · Evidence collected

| ID and task | Requires | Acceptance | Verification |
| --- | --- | --- | --- |
| QNC-001 · Survey harnesses | None | Matrix separates native capabilities, partial guarantees and unverified behavior. | Check each row against dated official links and distinguish SDK from CLI. |
| QNC-002 · Evaluate ACP and MCP | None | Record editor, registry, authentication, capability and transport constraints. | Compare supported revisions and identify required and optional operations. |
| QNC-003 · Review coordination precedents | None | Describe worktree hazards, AWS Labs CAO and other open-source designs. | Check upstream manuals, document applicable and rejected techniques. |
| QNC-004 · Probe installed interfaces safely | QNC-001, QNC-002 | Record binary versions and unauthenticated schema, help and negotiation observations. | Confirm no account state, login, prompts or paid calls. Keep authenticated behavior open for QNC-036. |

## Phase 1 · Implemented and published

| ID and task | Requires | Acceptance | Verification |
| --- | --- | --- | --- |
| QNC-010 · Establish workspace and domain | QNC-001 | Root workspace builds. IDs, text and session transitions are typed. | Standalone domain build, exhaustive transition table and seeded invalid sequences. |
| QNC-011 · Define provider port and fake | QNC-010 | Independent handles produce deterministic count and report results. | Shared contract, wrong recipient and Unicode tests. |
| QNC-012 · Implement in-process owner | QNC-011 | Enforce task ownership, delegation depth, bounded inboxes, receipts and joined cleanup. | Competing clients, failure fixtures, scope property, shutdown with failed closes. |
| QNC-013 · Compose CLI | QNC-012 | Demo, provider listing and console operate without credentials. | Launch compiled binary, exercise example, reject malformed commands and check status. |
| QNC-014 · Enforce local quality | QNC-010 | All six required gates run with locked dependencies and fail on violations. | Metadata fixtures, negative subprocess and dependency checks, secret scan and release build. |
| QNC-015 · Share CI and contributor workflow | QNC-013, QNC-014 | Three-platform verification and separate audit workflows reuse xtask. Core documentation is navigable. | Validate workflow syntax, source install and local gates. Hosted results remain separate. |

## Phase 2 · Implemented local fake runtime

The [compiled CLI tests](../../apps/cli/tests/daemon.rs) and [owner recovery tests](../../apps/daemon/src/owner/tests.rs) exercise restart and crash recovery on Linux x86-64, macOS ARM64 and Windows x64. The [manual example](../protocols/local.md#try-a-restart) uses Bash and jq. See the [testing strategy](../testing/strategy.md) for evidence still needed before release.

| ID and task | Requires | Acceptance | Verification |
| --- | --- | --- | --- |
| QNC-020 · Define the daemon wire contract | QNC-015 | Add a protocol member, versioned JSON-RPC 2.0 types, opaque durable IDs, request keys, event cursors, error codes and bounded UTF-8 framing. Keep console input independent. | Golden request, response, notification and error fixtures. Split and combine frames, reject oversized input and unsupported versions. Check dependency direction. |
| QNC-021 · Authenticate local transports | QNC-020 | Same-user Unix socket and local Windows pipe validate peer identity and secure endpoint ownership before dispatch. | Native peer, stale path, symlink, restrictive mode or DACL, duplicate server and disconnect tests. |
| QNC-022 · Introduce the event store | QNC-020 | Add storage-only SQLx access, private SQLite WAL, foreign keys, transaction API and ordered, checksum-verified migrations. Replace the no-SQL rule with a storage-only migration policy. | Empty DB, upgrade, repeated start, modified migration, failed transaction, concurrent read and busy writer. |
| QNC-023 · Reconcile attempts and state | QNC-022 | Commit command key, event and projection together. Distinguish live leases, disconnected attempts and saved context. | Kill the owner at commit boundaries, compare recovered history, reject altered payloads and check that a checkpoint naming a reused PID cannot signal any process. |
| QNC-024 · Supervise fixture process trees | QNC-020 | A single supervisor launches fixed argv with a minimal environment. Bound stdout, stderr, runtime, descendants and restart attempts. | Controlled child and grandchild fixtures exercise nonzero exit, malformed output, timeout, graceful stop and forced cleanup. |
| QNC-025 · Compose per-user daemon | QNC-021, QNC-023, QNC-024 | One daemon serves authenticated clients while retaining ownership across detach. Add local, redacted tracing and graceful drain. | Two clients, interrupted response, duplicate start, signal shutdown, log redaction and orphan checks. |
| QNC-026 · Add daemon CLI commands | QNC-025 | Offer start, status, profile registration, session creation, listing, assignment, send, history, cancel and stop through the same protocol. | Execute commands under a temporary data directory. Verify scriptable output, error codes and cursor continuity. |
| QNC-027 · Prove durable end-to-end workflow | QNC-026 | Fake work remains inspectable after CLI exit. Restart reconstructs history and explicitly reconciles unfinished attempts. | Start, register, create, assign, send, verify, disconnect, restart, reconnect and stop. Assert no duplicated side effects. |

## Phase 3 · Experimental adapter host

The [qualification table](../providers/setup.md#check-the-integration-boundary) records the supported test boundary for QNC-030 through QNC-037. QNC-038 adds an independent [local inventory](../providers/setup.md#find-local-programs). The [shared contract](../../apps/daemon/src/providers/contract.rs) covers three wire codecs. [Scripted executables](../../apps/cli/tests/daemon/providers.rs) exercise asynchronous controls against the daemon. A [mixed team](../../apps/cli/tests/daemon/ide/team/harnesses.rs) covers adapter isolation, restart and uncertain effects under a single editor objective. QNC-036 rejects unproven account combinations. No authenticated or paid turn is qualified. Retain this restriction until independently authorized testing under QNC-093.

| ID and task | Requires | Acceptance | Verification |
| --- | --- | --- | --- |
| QNC-030 · Discover trusted executables and bind profiles | QNC-027, QNC-004 | Resolve configured executables outside repository control, report versions and require a trusted workspace before launch. Persist opaque profile references only. | Missing binary, path shadowing, unexpected version, malicious project settings and secret-free config fixtures. |
| QNC-031 · Add asynchronous provider channels | QNC-024, QNC-030 | Isolate provider I/O from the owner. Represent capability negotiation, streamed updates, native IDs and bounded cancellation. | Slow reader, oversized event, version mismatch, lost response, reordered deltas and command admission during a turn. |
| QNC-032 · Bind tool approvals | QNC-031 | Correlate a one-use grant to principal, attempt, tool, normalized arguments, workspace, policy digest and expiry. Deny when no authority is connected. | Replayed, expired, changed, cross-profile and cancelled requests cannot execute. |
| QNC-033 · Build Codex App Server adapter | QNC-032 | Implement supported stdio initialization, thread discovery and resume, turn input, steering, interrupt and permission handling from versioned schemas. | Cover [unloaded thread discovery and resume](../providers/codex.md#stored-and-loaded-threads), changed workspace denial before prompting, interrupted completion, stale turn IDs, token updates, unknown items and denied file edits. |
| QNC-034 · Build Claude Code adapter | QNC-032 | Parse structured CLI results. Restrict optional SDK or hook behavior to authorized, documented capabilities. | Test partial and trailing messages, subagent attribution, hook denial, missing approval host, cancellation and credential precedence. |
| QNC-035 · Build Antigravity adapter | QNC-032 | Negotiate ACP as a client, keep session and account boundaries, handle permission requests, updates and explicit close. | Scripted negotiation, unsupported methods, active steering, CLI-only discovery, cumulative usage and failed sign-in. |
| QNC-036 · Qualify multiple accounts | QNC-033, QNC-034, QNC-035 | Publish a platform and version matrix of proven identity separation. Block unsupported or ambiguous combinations. | Simulate keychain and environment overrides. Run separately approved, isolated account tests if permitted. Verify no credential copying or fallback. |
| QNC-037 · Enforce the expanded contract | QNC-031, QNC-032 | All enabled adapters use the same lifecycle and delivery tests against offline protocol peers. Each capability has an operation, denial path and evidence source. | CI enumerates registered adapters and fails if a contract fixture is absent. |
| QNC-038 · Find installed candidates | QNC-030 | A passive CLI scan shows ordered PATH candidates, partial results and explicit limits without selecting or probing any installation. | Use synthetic programs, ambiguous paths, repository markers, duplicate entries, link and shim fixtures. Confirm the CLI never launches them. |

## Phase 4 · Durable orchestration

Implemented through the [plan owner](../../apps/daemon/src/owner/schedule.rs), [scheduler](../architecture/scheduling.md) and [broker](../architecture/messaging.md). The [offline exercise](../../examples/plan.sh) covers parallel workers and fan-in. Native cost ceilings, safe native retries and child controls without provider evidence remain unavailable.

| ID and task | Requires | Acceptance | Verification |
| --- | --- | --- | --- |
| QNC-040 · Admit task graphs | QNC-023, QNC-037 | Validate planner proposals atomically. Reject cycles, unknown owners, dangling references, excess depth and invalid joins. | Generate DAGs and cycles. Rejected plans change no projection or reservation. |
| QNC-041 · Schedule fairly under permits | QNC-040 | Run ready tasks with stable priority, aging, deadlines, fan-out and fan-in. Reserve global, profile and workspace permits together. | Competing claims, starvation cases and property tests for capacity and single assignment. |
| QNC-042 · Bound retries and cancellation | QNC-041 | Respect retry-after, jitter, elapsed time and attempt limits. Escalate uncertain effects. Cancel descendants without losing permits. | Virtual-clock rate limits, crash windows, duplicate cancellation and simultaneous completion. |
| QNC-043 · Persist delivery and retry evidence | QNC-023, QNC-037 | Transactional outbox and inbox record stable correlation keys, sequence, leases, receipts, expiry and unresolved delivery. | Duplicate sends, changed payload on reused key, lost receipt, restart and saturation tests. |
| QNC-044 · Authorize peers and broadcast | QNC-032, QNC-043 | Derive sender from the authenticated channel. Require explicit revocable grants per recipient, including cross-provider work. | Revocation during queueing, partial broadcast, unauthorized tenant and spoofed sender fixtures. |
| QNC-045 · Correlate delegated and native children | QNC-041, QNC-044 | Distinguish runtime-owned workers from observed native subagents. Link progress without granting invented controls. | Missing lifecycle event, resumed child, duplicate ID and attempted recursive spawning. |
| QNC-046 · Meter resource budgets | QNC-041, QNC-042 | Reserve time, token and cost limits before dispatch. Normalize reported units and surface missing evidence. | Cumulative versus incremental counters, reset, concurrent reservation and unavailable-meter policy tests. |
| QNC-047 · Pause new attempts | QNC-041, QNC-042, QNC-046 | Prepare or pause a whole plan without stopping running work. Resume once against a reviewed revision. Persist holds and continue deadlines. | Replay old checkpoints, reordered controls, timed expiry, concurrent settlement, stale gestures, cancellation, restore and a live editor reconnect with a queued successor. |

## Phase 5 · Scoped memory and context

Implemented through [FTS5](../../crates/storage/migrations/0004_memory.sql), [local authorization](../architecture/memory.md) and [bounded packing](../architecture/context-packing.md). The [demo](../../examples/memory.sh) covers restart and revocation. Cleanup covers active local records. Operator-owned historical backups and remote copies require independent handling.

| ID and task | Requires | Acceptance | Verification |
| --- | --- | --- | --- |
| QNC-050 · Model scopes and provenance | QNC-022, QNC-044 | Store facts in all eight documented scopes with subject, partition, grants, source and expiration. Screen secret-bearing content. | Cross-organization and cross-profile deny tables, revocation and sensitive fixture tests. |
| QNC-051 · Index authorized knowledge | QNC-050 | FTS5 queries return authorized source-linked matches in stable order. Detect missing extension and stale indexes. | Identical terms across partitions, malformed queries and interrupted reindex. |
| QNC-052 · Pack context | QNC-051, QNC-046 | Reserve policy and response room. Fit relevant facts inside a measured or conservative context budget. | Unicode, tight windows, large histories, deduplication and unknown tokenizer cases. |
| QNC-053 · Compact and hand off | QNC-052 | Generate task summaries with references, contracts, failed approaches, open questions and revision-specific evidence. Require destination authorization. | Poisoned instructions, revoked source, stale fact and unsupported summary content tests. |
| QNC-054 · Enforce erasure and retention | QNC-053 | Expiry and explicit deletion immediately block reads and clean derived rows under a documented retention policy. | Fake-clock expiry, cancelled deletion, restart, reindex and backup-restore privacy checks. |

## Phase 6 · Managed workspaces and verification

[Git operations](../architecture/workspaces.md) require a supported system Git and a private repository policy on Unix. Other hosts refuse the operation. The [verification path](../architecture/verification.md) handles trusted checks and correction evidence. Integration ends at a reviewable preview. No method merges or publishes a branch.

| ID and task | Requires | Acceptance | Verification |
| --- | --- | --- | --- |
| QNC-060 · Detect repositories safely | QNC-003, QNC-030, QNC-032 | Identify canonical repository and approved roots. Handle worktree metadata, hooks, nested repos and symlink boundaries. | Disposable repos with path replacement, spaces, non-ASCII names, submodules and hostile configuration. |
| QNC-061 · Create owned worktrees | QNC-060, QNC-041 | Reserve task, base SHA, branch and destination. Create a clean isolated checkout. Reconcile interrupted creation. | Concurrent branch requests, locked checkout, stale reservation, missing base and crash after creation. |
| QNC-062 · Enforce file ownership | QNC-061 | Reject conflicting normalized writes and detect changes made outside the lease. | Case folding, rename collisions, symlinks, outside writers and overlapping directory claims. |
| QNC-063 · Inspect diffs and retire safely | QNC-062 | Show tracked, staged, untracked and ignored changes. Remove only confirmed clean, owned workspaces. | Snapshot original worktree and refs before and after dirty, moved, ignored and locked cases. |
| QNC-064 · Run independent checks | QNC-024, QNC-062 | Execute approved compiler, linter, build, test and custom checks under immutable policy. Bind findings to revision, location, constraint and remediation. | Modified checking script, failed command, timeout, partial diagnostics and stale revision. |
| QNC-065 · Route bounded corrections | QNC-064, QNC-042, QNC-046 | Send evidence to the owner. Accept scoped runtime, log, browser and independent review feedback. Stop after repeated failure or exhausted budget. | Changed criteria, forged success, repeated error, failed review and successful correction cases. |
| QNC-066 · Coordinate integration | QNC-063, QNC-065 | Present a reviewable plan with conflicts and exact source and destination SHAs. Require independent, fresh authorization for each mutating action. | Dry-run merge fixtures, changed base, revoked grant and proof that no implicit merge or push occurs. |

## Phase 7 · Experimental editor support

QNC-070 through QNC-074 have offline fixtures and a [Linux Zed smoke record](../providers/zed.md#qualification). QNC-075 has a [configuration guide](../providers/jetbrains.md) and independent client contract. A native JetBrains run remains open. QNC-076 reports observed IDs and status only within negotiated limits. Rich child registration awaits verified child root and parent evidence. QNC-077 supports [named editor teams](../protocols/acp.md#team-threads) with a native Linux Zed run and synthetic provider checks. Carry these qualification limits into QNC-093.

| ID and task | Requires | Acceptance | Verification |
| --- | --- | --- | --- |
| QNC-070 · Gate MCP connections | QNC-032, QNC-060 | Bind approved stdio servers and tools to a workspace and principal. Negotiate supported MCP revisions before invoking tools. | Legacy and current handshake fixtures, rejected command, tool schema mismatch and reconnect without duplicate invocation. |
| QNC-071 · Expose ACP stdio | QNC-025, QNC-070 | Add an editor bridge with negotiation, session creation, prompt updates and protocol-only stdout. | Duplex golden tests with split frames, unknown methods, absent capabilities and denied roots. |
| QNC-072 · Reopen editor sessions | QNC-071, QNC-023 | Authorize lists, cursor paging, history replay and resume independently. Distinguish editor EOF from explicit close. | Disconnect mid-turn, stale cursor, workspace change, unauthorized session and duplicate prompt tests. |
| QNC-073 · Resolve ACP permissions and cancel | QNC-071, QNC-042 | Keep reading while waiting for a grant. Invalidate stale prompts. Confirm one final stop outcome for every accepted turn. | Cancellation races, late updates, concurrent tools, editor failure and retry tests. |
| QNC-074 · Qualify Zed | QNC-072, QNC-073 | Document a tested custom installation and one complete objective, approval, disconnect and reopen workflow. | Run recorded protocol contract and a versioned Zed smoke test with the fake. |
| QNC-075 · Qualify JetBrains | QNC-072, QNC-073 | Verify an independent ACP client and document administrator controls and supported platform limits. | Repeat contract tests with JetBrains capability fixtures and record tested IDE and plugin versions. |
| QNC-076 · Surface native children | QNC-045, QNC-071 | Forward observed child activity only to clients advertising support. Preserve parent summaries otherwise. | Opt-out, delayed first update, duplicate children, cancellation and missing-stop cases. |
| QNC-077 · Run one objective across editor sessions | QNC-041, QNC-046, QNC-072, QNC-073 | Owner policy chooses role profiles and budgets. One prompt admits one durable plan and replays ordered results under current authority. | Exercise two roles in Zed, mixed scripted and fake workers, interruption, policy revocation, membership denial, budget exhaustion and transcript order after restart. |

## Phase 8 · Local interfaces

QNC-080 through QNC-083 share a bounded Rust client, [operator guide and Linux evidence](../architecture/interfaces.md). QNC-084 declines a browser listener in [ADR 0011](../decisions/0011-local-dashboards.md). QNC-085 has terminal, keyboard, stale control and automated accessibility coverage. Physical assistive technology and other native OS windows remain separate qualifications under QNC-093.

| ID and task | Requires | Acceptance | Verification |
| --- | --- | --- | --- |
| QNC-080 · Build observable read models | QNC-045, QNC-046, QNC-047, QNC-064 | Expose hierarchy, tasks, messages, approvals, verification, errors, resource data and explicit unknowns. | Ordered projections, cursor resume, slow consumers and redaction tests. |
| QNC-081 · Build terminal dashboard | QNC-080 | Ratatui displays live state and sends authorized commands with supported controls only. | Terminal snapshots, keyboard navigation, disconnect recovery and disabled-action checks. |
| QNC-082 · Establish desktop shell | QNC-080 | Tauri 2 uses narrow IPC capabilities. Svelte 5, TypeScript, Vite and pinned pnpm integrate with shared gates. | Frozen install, type checks, frontend tests, production build and blocked privileged calls. |
| QNC-083 · Implement dashboard interactions | QNC-082 | Inspect timeline, assignments, diffs, approval details and budgets. Redirect or pause only when authorized and supported. | Component fixtures, malicious output escaping, stale action denial and end-to-end fake workflow. |
| QNC-084 · Decide optional browser transport | QNC-080, QNC-083 | Document a real browser use case or decline the listener. If needed, implement disabled-by-default authenticated loopback Axum and WebSockets. | Origin, token, replay, slow-reader, binding and disabled-by-default checks before enabling. |
| QNC-085 · Qualify accessible controls | QNC-081, QNC-083 | Keyboard and assistive use cover intervention, alert recovery and reconnect without duplicate actions. | Accessibility checks, focus review, high contrast and interrupted-operation tests. |

## Phase 9 · Reliability and recovery

QNC-090 through QNC-095 have [bounded replay](../decisions/0012-recovery.md), [regressions](../testing/strategy.md), [repeatable measurements](../testing/performance.md) and [upgrade exercises](recovery.md). The [native matrix](../testing/qualification.md) limits qualification to tested configurations. Only a reviewed artifact with matching results is eligible for release.

| ID and task | Requires | Acceptance | Verification |
| --- | --- | --- | --- |
| QNC-090 · Test replay and crash recovery | QNC-027, QNC-043, QNC-054, QNC-063 | Replay reconstructs authorized state. Every interrupted external effect is reconciled or explicitly uncertain. | Fault injection at all durable boundaries, storage corruption and lost responses. |
| QNC-091 · Stress concurrency and parsers | QNC-042, QNC-073 | Check permit, lease and message invariants. Bound parser memory and CPU. Use Loom only for owned synchronization models. | Model races, seeded stress, fuzz corpora and mutation cases for policy and transition checks. |
| QNC-092 · Profile resources | QNC-080, QNC-090 | Publish repeatable baselines for startup, queue latency, FTS queries, memory and event growth. | Controlled benchmarks and long-running leak checks including file descriptors and descendants. |
| QNC-093 · Qualify native systems | QNC-036, QNC-038, QNC-074, QNC-075, QNC-076, QNC-077, QNC-085 | Maintain an OS, editor, adapter and profile support matrix tied to tested builds. | Native smoke and integration suites for each declared combination, including process cleanup and upgrade. |
| QNC-094 · Review security and privacy | QNC-066, QNC-073, QNC-084 | Review the threat model, dependencies, abuse cases, grants, data flows and deployment policy. Fix release blockers. | Re-run denial tests, secret and advisory scans, data-deletion exercises and independent review. |
| QNC-095 · Rehearse upgrade and rollback | QNC-090, QNC-093 | Back up, upgrade, verify state and recover safely under a documented schema compatibility policy. | Earlier DB fixtures, interrupted upgrade, WAL handling, low disk and failed restore tests. |

## Phase 10 · Distribution tools and publication gates

QNC-100 and QNC-101 supply [local packages and release controls](release.md), [notices](notices.md), synthetic multi-platform tests and a human approval gate. Native release qualification is bounded by [the evidence record](../testing/qualification.md). QNC-102 provides [governance](../../GOVERNANCE.md), [private reporting](../../SECURITY.md), an [adapter guide](../../CONTRIBUTING.md#add-an-adapter) and [install instructions](../../INSTALL.md). Reporting has been verified without submitting a report. QNC-103 keeps [manual editor setup](registry.md) because Registry authentication is unresolved. QNC-104 has development rehearsals only. QNC-105 requires explicit publication authority, a protected environment, independent review, signing and verification of the exact release set. No stable support claim is active.

| ID and task | Requires | Acceptance | Verification |
| --- | --- | --- | --- |
| QNC-100 · Package platforms | QNC-093, QNC-095 | Evaluate cargo-dist and produce local versioned platform archives, checksums and dependency notices. | Test clean install, offline demo, upgrade, rollback and uninstall in disposable systems. |
| QNC-101 · Secure release automation | QNC-100, QNC-094 | Build from reviewed tags with pinned tools, provenance, signing and approval-gated publishing. | Dry run without publication, verify artifacts and negative tests for wrong tags, checksums and permissions. |
| QNC-102 · Establish project governance | QNC-015 | Confirm license, maintenance and support policy, verified private vulnerability reporting, release notes and adapter guide. | New-contributor setup rehearsal and private reporting dry run with maintainers. |
| QNC-103 · Prepare ACP Registry entry | QNC-074, QNC-100, QNC-102 | Prepare compliant metadata, icon, artifact URLs and hashes. Resolve genuine authentication eligibility or retain manual setup. | Schema and checksum validation, offline install fixture and explicit submission approval check. |
| QNC-104 · Rehearse release candidate | QNC-084, QNC-091, QNC-092, QNC-095, QNC-101, QNC-102, QNC-103 | Assemble support evidence, compatibility limits, rollback instructions and a signed-off list of resolved blockers. | Run the entire offline workflow, required native jobs, security checks and installation rehearsal on exact artifacts. |
| QNC-105 · Gate stable release | QNC-104 | Maintainers approve an exact revision and artifacts. Publish only with explicit authorization. Record verification, known issues and support contacts. | Verify released hashes and signatures against approved artifacts, test clean installation and retain rollback evidence. |

## Phase 11 · Desktop team sessions

QNC-110 through QNC-114 are implemented for offline development qualification. See the [operator guide](../desktop.md), [ADR 0015](../decisions/0015-desktop-sessions.md) and [evidence](../testing/qualification.md). The remaining rows are open. An account-specific check requires an authorized operator and explicit permission for chargeable work.

| ID and task | Requires | Acceptance | Verification |
| --- | --- | --- | --- |
| QNC-110 · Start and upgrade the local service | QNC-021, QNC-082, QNC-090 | One desktop binary starts the daemon, reuses a compatible service and offers guarded stop and legacy replacement. | Private temporary stores, authenticated PID and cursor drift, active work, stale startup, window closure and restart. |
| QNC-111 · Connect a reviewed installation | QNC-033, QNC-034, QNC-035, QNC-038, QNC-110 | Connect a supported harness from the UI. Confirm executable and workspace outside the renderer. Keep account login separate. | Changed paths, pin drift, unsupported versions, operator key file, synthetic device and OAuth prompts, cancellation, retry and no ambient fallback. |
| QNC-112 · Admit and recover a chat | QNC-023, QNC-090, QNC-110 | Create one lead and up to seven workers atomically. Serialize blocked work, preserve per-member order and bind every receipt to its original delivery. | Fan-out, duplicates, queue overflow, workspace contention, withdrawals, invalid ownership, tampered dispatches and prior checkpoints. |
| QNC-113 · Review assignments and replies | QNC-111, QNC-112 | Address one session or a reviewed roster. Offer editable worker assignments and summary drafts. Preserve accepted work across UI loss. | Malformed plan text, changed recipients, concurrent additions, late replies, partial answers, disconnect and restart. |
| QNC-114 · Display live harness evidence | QNC-037, QNC-080, QNC-113 | Show reported model, effort, tier, speed, usage and native children, with unknown values, a persistent theme and a distinct desktop mark. | Per-adapter transcripts, private field suppression, cycle rejection, frame sizes, component accessibility and narrow native layout. |
| QNC-115 · Qualify the operator journey | QNC-114 | With the operator's own approved test identity, verify registration, sign-in, a harmless turn, follow-up, disconnect and restoration for each platform and provider. Record supported and refused cases without identifiers or secrets. | Record OS, exact binary versions, policy class, actions, evidence and charge consent. Reproduce any mismatch in an offline regression first. |
| QNC-116 · Select runtime settings safely | QNC-115 | Offer only officially negotiated model, reasoning or speed choices. Show policy and cost effects and reconcile requested versus observed settings. | Fixtures covering unsupported, changed, refused, upgraded and downgraded selections. Never infer billing or effort from a model name. |
| QNC-117 · Qualify another harness | QNC-111, QNC-114 | Add an independently reviewed adapter with an explicit identity, permission and continuation contract. Keep arbitrary executable arguments out of the renderer. | Dated capability matrix, pinned local peer, denial, malformed output, cleanup and restart contract suite. |

## Phase 12 · Desktop accounts and session folders

QNC-120 through QNC-123 and QNC-125 have offline coverage. QNC-115 remains the operator qualification gate. [ADR 0016](../decisions/0016-desktop-accounts.md) records the account and folder boundaries.

| Ticket | Depends on | Acceptance | Verification |
| --- | --- | --- | --- |
| QNC-120 · Save accounts without a project | QNC-111 | Accept a name, provider and installation. Create private storage internally. Keep earlier policy and session bindings intact. | Reject injected paths, dropped or stale reviews, replaced directories and identity reuse. Confirm private fields never serialize. |
| QNC-121 · Select a folder per chat | QNC-112, QNC-120 | Use a fresh scratch directory or the exact native selection. Resume or add workers there. Reject scope substitution, reuse and moved folders. | Offline provider cwd, native continuation, approval, steering, queued dispatch, restart, replay and an idle-service upgrade. |
| QNC-122 · Open Claude Code directly | QNC-120, QNC-121 | Keep personal and organization accounts separate. Support sign-in, checking, launch and native session selection. Keep subscription prompts out of automated routing. | Synthetic terminal, separate homes, wrong method and directory, absent or failed status, clean environment, fixed arguments, webview permissions and private drafts. |
| QNC-123 · Match the Linux launcher | QNC-114 | Use one stable desktop identifier, taskbar icon and matching X11 class. Keep multiple stores usable. | Native identifier regression, launcher validation, isolated Wayland and X11 window checks. |
| QNC-124 · Qualify additional terminal launchers | QNC-122 | Establish a native macOS launch path and verify interactive Windows console behavior. Keep the terminal user-owned and deny arbitrary commands. | Packaged platform runs with synthetic accounts, spaces and non-ASCII paths, sign-in cancellation, clean terminal environment, closing and reopening. |
| QNC-125 · Review private Linux harness installations | QNC-120 | Recognize native installations below owner-only directories. Validate the launcher and resolved target on each use. Keep tool and script policy unchanged. | Reproduce a Claude symlink and an Antigravity binary under 0775 directories. Reject changed permissions, shared or excluded roots, writable files and scripts. Check the desktop error and preserve file modes. |

## Phase 13 · Lead delegation and team controls

QNC-130 through QNC-135 cover the offline implementation. QNC-132 implements the selection part of QNC-116. QNC-115, QNC-116 and QNC-136 still require operator evidence. See [ADR 0017](../decisions/0017-worker-delegation.md).

| Ticket | Depends on | Acceptance | Verification |
| --- | --- | --- | --- |
| QNC-130 · Constrain lead delegation | QNC-113, QNC-121 | A Codex lead can stage one validated batch for existing workers or approved new profiles. Bound new workers by both available seats and the request limit. Only local sessions have addresses. Disable native lead agents. | Correlate tool items, responses and final status. Reject duplicate fields, out-of-range aliases, excess jobs, unexpected tools and interrupted batches. Exercise [fresh and resumed assignments without a Code Mode host](../providers/codex.md#desktop-delegation) and earlier threads. |
| QNC-131 · Return worker evidence | QNC-130 | Admit each assignment with its own receipt. Reserve room for one review. Send bounded results, omissions, failures and native Codex counts to the originating lead once. | Exercise busy and failed workers, queue saturation, cancellation, late replies, forged claims, partial counts, duplicate and stale events, replay and service loss. |
| QNC-132 · Apply member preferences | QNC-114, QNC-130 | Offer supported per-member settings and recruitment defaults. Allow a minimum of one to six native subagents per Codex worker turn. Separate requested values from provider evidence. Require an explicit action to load models. | Verify Codex list, fresh and resumed worker requests, off and required modes, refreshed Antigravity choices, closed discovery sessions, CLI argument validation and settings reset. |
| QNC-133 · Integrate manual handoffs | QNC-122, QNC-131 | From the same chat, open the selected Claude account and let the user return a report tied to one brief. No automated subscription exchange. | Verify edited reports, duplicate rejection, pending cards across pages, removal of a profile, no terminal input capture and no implicit prompt launch. |
| QNC-134 · Explain project rejections | QNC-121 | Accept unrelated Git projects with benign metadata. Keep sensitive directories, managed worktrees and unsafe per-provider settings protected. | Use disposable repositories, private ancestors, changed folders, links and provider-specific configuration fixtures. |
| QNC-135 · Clarify the team view | QNC-131, QNC-132, QNC-133 | Center the lead on the [team map](../desktop.md#understanding-the-live-view). Show assignment and review direction, distinct native children, empty observations and missed requirements. Resize or hide chat while preserving drafts and original quotations. | Check light and dark, narrow and wide, reduced motion, keyboard controls, missing parents, late reports, a seven-worker batch across pages, settings changes, aligned tables, lists, code, source labels, hostile markup and service upgrade guidance. |
| QNC-136 · Qualify live delegation | QNC-115, QNC-130 through QNC-135 | With operator-approved usage, compare a fresh and a resumed Codex lead, an Antigravity worker and a manual personal or company handoff on each target OS. Verify settings, subagent restrictions, usage, review and account isolation. | Record versions, policy class, refusal cases and redacted evidence. Stop on ambiguous delivery or account selection. Add offline reproductions for differences before expanding support. |
