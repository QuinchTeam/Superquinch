# From foundation to stable release

The [backlog](backlog.md) gives each ticket its dependencies, deliverable, acceptance condition and verification. IDs remain stable when work moves between phases. **QNC-115** is the next desktop qualification ticket. **QNC-104** remains the next distribution milestone. Use the [release checklist](release.md) to qualify one exact candidate.

Phases 0–3 cover the research, foundation, local runtime and experimental provider host. Phases 4–6 add durable plans, scoped memory, managed Unix checkouts and local verification. Phase 7 adds editor integration. Phase 8 adds local dashboards. Phase 9 adds replay validation, recovery drills and scoped platform qualification. Phase 10 covers distribution. Phase 11 makes the desktop the primary interactive client while provider and release qualification remain open. Phase 12 decouples account setup from optional session folders. A phase may start independent design or fixture work early. Do not enable a feature until its safety dependencies and acceptance checks pass. Every implementation ticket inherits the [local gates](../architecture/deterministic-enforcement.md), regression workflow and documentation update. Release actions always require separate authorization.

## Phase 0. Research and feasibility

**Objective and scope.** Determine whether supported interfaces can expose the session lifecycle without scraping terminals, sharing credentials or inventing control guarantees.

**Approach and components.** Start from official protocols and SDKs. Separate documentation, local binary metadata, negotiated features and live observations. No product code is required. QNC-001 inventories provider capabilities. QNC-002 checks transport and editor assumptions. QNC-003 examines worktrees and prior systems. QNC-004 records safe local probes and unknowns.

**Acceptance and checks.** Publish a dated matrix, official references, identity restrictions and the exact evidence level. Use offline schema and negotiation probes where safe. Before real integration, turn sanitized observations into repeatable fixture tests. Unknowns must remain disabled.

**Risk and exit.** Provider terms, version skew, keyring behavior and native-child visibility can change. The initial review is complete to the unauthenticated boundary. Authenticated behavior and independent account isolation require QNC-036. See [research](../architecture/research.md), [matrix](../providers/capability-matrix.md) and [ACP](../protocols/acp.md).

## Phase 1. Engineering foundation

**Objective and scope.** Prove the ownership and adapter model on one machine with zero external AI calls. Depends on Phase 0 interface choices.

**Approach and components.** QNC-010 builds the pinned workspace and domain. QNC-011 supplies the fake and contract. QNC-012 builds the actor, session tree, assignment, messages and observations. QNC-013 wires the CLI. QNC-014 enforces package and tool policy. QNC-015 adds CI, contributor guidance and the regression workflow.

**Acceptance and checks.** A clean source installation runs the demo and console. Tests cover all transition pairs, stale assignments, isolation, receipts, concurrent cancellation, failed cleanup and bounded queues. Require independent domain compilation, lint, metadata checks, dependency and secret scans, Nextest, doctests and a release build.

**Risk and exit.** The Phase 1 foundation passed [hosted checks on Linux, macOS and Windows](https://github.com/QuinchTeam/Superquinch/actions/runs/52473144344). Those checks cover the temporary runtime and tooling at that revision. Provider compatibility and native product qualification remain separate work.

## Phase 2. Persistent local runtime

**Objective and scope.** Let authorized clients come and go without losing work. Depends on the Phase 1 runtime, command semantics and deterministic gates.

**Approach and components.** QNC-020 defines protocol identities and frames. QNC-021 adds private platform transports. QNC-022 adds SQLx migrations, SQLite WAL and ordered events. QNC-023 reconciles projections, commands and leases. QNC-024 supervises fixture processes. QNC-025 composes the daemon. QNC-026 connects the CLI. QNC-027 exercises recovery end to end.

**Acceptance and checks.** Start a user-owned daemon, register a fake, assign work and detach a client. A new client lists the same sessions and reads events after a cursor. A restarted daemon reconciles unfinished work without duplicating tool effects. Assert endpoint permissions, malformed-frame rejection, migration upgrades, timeout, descendant cleanup, disk failure and single-writer ownership.

**Risk and exit.** The [fake-only daemon](../protocols/local.md) has passed the restart workflow on Linux, macOS and Windows. A surviving reservation becomes disconnected without process lookup or automatic replay. Process groups do not confine hostile tools. QNC-093 covers release qualification across native systems, editors and providers. See [the recovery decision](../decisions/0005-local-daemon.md).

## Phase 3. Provider adapters and profile safety

Implemented to the [offline qualification boundary](../providers/setup.md). Authenticated behavior remains unverified. Ambiguous account combinations are denied. See [ADR 0006](../decisions/0006-provider-host.md).

**Objective and scope.** Add independently replaceable local harnesses while preserving user sign-in and managed policy. Depends on supervised launch, scoped ownership and durable attempts.

**Approach and components.** QNC-030 discovers trusted executables and registers profile bindings. QNC-031 splits asynchronous provider commands from observations. QNC-032 resolves approvals. QNC-033, QNC-034 and QNC-035 implement Codex, Claude Code and Antigravity separately. QNC-036 qualifies identities. QNC-037 expands the shared capability contract. QNC-038 lists unverified [PATH candidates](../providers/setup.md#find-local-programs) independently of profile authorization.

**Acceptance and checks.** Each enabled adapter starts, streams, reports termination and closes against a local scripted peer. Verify version drift, partial events, tool denial, unknown usage, missing executables, native identity collisions and isolation. Intersect requested, advertised and authorized capabilities. Verify optional authenticated runs separately before marking a combination supported.

**Risk and exit.** Shared keyrings, licensing restrictions, hooks, protocol changes and implicit account fallback may rule out combinations. A qualified adapter has dated evidence and a reproducible test suite. Unverified combinations are blocked with actionable diagnostics. No credential copying or service routing is permitted.

## Phase 4. Scheduling, delegation and messaging

Implemented for operator-submitted plans. See [ADR 0007](../decisions/0007-durable-plans.md) for the persisted reservation, retry and metering boundaries.

**Objective and scope.** Coordinate independent sessions and hierarchical tasks with resource limits. Depends on stable event identities, provider readiness and permission decisions.

**Approach and components.** QNC-040 admits proposed DAGs. QNC-041 adds priority and permits. QNC-042 controls retry and cancellation. QNC-043 stores inboxes and receipts. QNC-044 adds explicit peer and broadcast grants. QNC-045 maps delegation and native children. QNC-046 enforces usage budgets. QNC-047 adds [durable pause and resume](../architecture/scheduling.md#pause-and-resume) between attempts.

**Acceptance and checks.** A bounded fan-out executes concurrently and joins only when dependencies qualify. Property-test graph acyclicity, terminal ownership, maximum concurrency and cost bounds. Fault-test duplicate sends, receipt loss, retries, grant revocation and cancellation during fan-in. Verify a provider without steering waits for a safe turn boundary.

**Risk and exit.** Missing usage, unfair scheduling, recursive delegation and ambiguous receipts can exhaust resources. Require a deterministic replay of schedule decisions, no permit leaks and explicit escalation for unmetered or uncertain work. Never transfer work to another account to dodge limits.

## Phase 5. Memory and context

Implemented for [explicitly bound local subjects](../architecture/memory.md). See [ADR 0008](../decisions/0008-revocable-context.md). Recovery and handoff run with an offline fake. No enterprise directory or provider retention control is assumed.

**Objective and scope.** Improve relevant handoffs without disclosing private context or flooding agents with transcripts. Depends on scoped identities, storage, task ownership and confirmed provenance.

**Approach and components.** QNC-050 models scope grants and provenance. QNC-051 adds SQLite FTS5. QNC-052 packs context within budgets. QNC-053 compacts and hands off summaries. QNC-054 handles retention and erasure.

**Acceptance and checks.** Retrieve relevant authorized decisions with source IDs. Test same-name projects in different organizations, expired grants, revoked access, index rebuilds, budget exhaustion, poisoned instructions, deletion and dependent summaries. Filter access before ranking and enforce a hard context bound.

**Risk and exit.** Derived summaries can leak deleted facts or misstate policy. Require verified lineage, immediate denial after revocation, measured retrieval on curated examples and clear behavior when indexing or exact token counts are unavailable.

## Phase 6. Workspace coordination and verification

Implemented for approved [Unix Git workspaces](../architecture/workspaces.md) under [ADR 0009](../decisions/0009-workspaces.md). The integration preview reports conflicts and fresh evidence. The operator retains all merge and publication authority.

**Objective and scope.** Allow isolated edits and verifiable review while preserving unrelated changes. Depends on trusted tool execution, task leases, permissions and cancellation.

**Approach and components.** QNC-060 discovers repository identity and trust. QNC-061 provisions owned worktrees. QNC-062 reserves branches and paths. QNC-063 tracks diffs and cleanup. QNC-064 runs fixed checks. QNC-065 routes bounded feedback. QNC-066 prepares integration for explicit approval.

**Acceptance and checks.** Two tasks can work independently on distinct branches. Conflict detection prevents overlapping ownership. Test dirty, ignored, locked, case-colliding and symlinked paths, hook refusal, interrupted cleanup, stale reviews and a worker attempting to edit a required check. Verification references the exact diff and policy revision.

**Risk and exit.** Worktrees share Git state and shell tools can escape path conventions. Require OS isolation appropriate to the trust level, no damage to unrelated content, no implicit push or merge and a complete verification trail for each proposed change.

## Phase 7. Editor integration

**Objective and scope.** Make Superquinch selectable in Zed through ACP and qualify other compatible editors. Depends on a stable daemon, workspace trust, supervised tools, approvals and recoverable sessions.

**Approach and components.** QNC-070 implements controlled MCP forwarding. QNC-071 adds the ACP stdio bridge. QNC-072 adds listing and reconnection. QNC-073 handles duplex permissions and cancellation. QNC-074 exercises Zed. QNC-075 qualifies JetBrains. QNC-076 exposes evidence-backed native children. QNC-077 uses [private team definitions](../decisions/0014-editor-teams.md) and the Phase 4 scheduler for one objective across several sessions.

**Acceptance and checks.** Replay protocol fixtures for initialization, UTF-8 framing, session creation, updates, optional capabilities and concurrent permission requests. Check editor EOF independently of explicit close. Reconnect without resubmission. Reopen a two-role plan across editor and daemon restart. Reject reordered transcripts, closed roles, policy changes, unsupported versions, unauthorized roots and unapproved MCP launches. Keep logs off protocol stdout.

**Risk and exit.** Editors differ in capability, authentication and lifecycle behavior. Require a recorded Zed round trip and independent editor/version evidence for each support claim. Advertise only negotiated behavior with passing permission and cancellation tests.

**Evidence.** [Zed 1.33.0](../providers/zed.md#qualification) ran single and team fake sessions, reconnected and used one-time decisions with a scripted provider on Linux. The [independent client](../../examples/ide_contract.py) and [duplex tests](../../crates/acp/src/tests.rs) cover protocol behavior. Native JetBrains UI and rich child registration remain unqualified. Only the [documented subset](../protocols/acp.md) is advertised.

## Phase 8. Operator interfaces

**Objective and scope.** Monitor, intervene and diagnose without moving policy into clients. Depends on stable event projections and authenticated command transport.

**Approach and components.** QNC-080 defines read models and local diagnostics. QNC-081 builds a Ratatui dashboard. QNC-082 establishes Tauri 2, Svelte 5, TypeScript, Vite and pnpm. QNC-083 renders the interactive desktop. QNC-084 evaluates an optional authenticated Axum/WebSocket surface. QNC-085 validates accessibility and recovery.

**Acceptance and checks.** UI fixtures show parentage, provider, unknown counters, task outcomes, pending grants and lost connections. Prove redirection, pause, resume and cancellation controls appear only where supported. Verify reconnect cursors, stale approvals, keyboard access, sanitized rendering and no permissions gained through a frontend. Add frontend checks to xtask before enabling the app.

**Risk and exit.** Browser origins, local listeners, stale projections and sensitive logs can widen exposure. Require native IPC by default, no external telemetry and parity between CLI and dashboard actions. Leave optional HTTP absent if it does not meet a demonstrated need.

**Evidence.** [Local dashboards](../architecture/interfaces.md) share a typed client and guarded commands. PTY and Linux Tauri smoke runs covered disconnects and selection. Keyboard and automated accessibility fixtures cover the trusted views. Native assistive technology remains open. [ADR 0011](../decisions/0011-local-dashboards.md) declines the optional HTTP listener.

## Phase 9. Reliability and security qualification

**Objective and scope.** Validate the supported configuration matrix before release. Depends on complete workflows and representative workloads.

**Approach and components.** QNC-090 injects failures and compares replay. QNC-091 explores concurrency and decoder robustness. QNC-092 measures latency, storage and leak behavior. QNC-093 runs native platform qualification. QNC-094 reviews trust boundaries. QNC-095 rehearses recovery and upgrades.

**Acceptance and checks.** Kill workers and the daemon at transaction boundaries, corrupt fixture frames, revoke grants, saturate queues and simulate disk pressure. Test cancellation races, resource cleanup and replay equivalence. Track benchmark distributions against a declared baseline. Gate supported platform claims on native evidence, audit findings and release-blocker triage.

**Risk and exit.** Timing races, silent resource leaks and stale authorizations are release blockers when reproducible. Require a documented tested support matrix, repeatable recovery, resolved security blockers and published limitations. No broad portability claim from cross-compilation alone.

**Evidence.** See [qualification](../testing/qualification.md), [profiling](../testing/performance.md), [recovery](recovery.md) and [ADR 0012](../decisions/0012-recovery.md). Experimental combinations remain outside the release support claim.

## Phase 10. Open-source distribution

**Objective and scope.** Produce installable, maintainable releases with a trustworthy upgrade path. Depends on Phase 9 evidence and an accountable maintainer.

**Approach and components.** QNC-100 prepares platform packages. QNC-101 automates signed release builds under controlled permissions. QNC-102 establishes governance and private reporting. QNC-103 prepares ACP Registry materials. QNC-104 rehearses release candidates. QNC-105 gates stable publication.

**Acceptance and checks.** Verify locked builds, checksums, provenance, dependency notices, clean installation, upgrade, rollback and removal in disposable environments. Run the demo offline after installation. Validate registry schema, authentication eligibility, archive targets and documented manual editor setup separately.

**Risk and exit.** Signing availability, registry rules, vendor terms and unresolved data migration risks can block distribution. Stable requires a reviewed support and security policy, green release evidence, explicit approval and a rollback plan. Registry submission and publication are separate human-authorized actions.

**Evidence.** [ADR 0013](../decisions/0013-portable-distribution.md) records the packaging decision. The [release procedure](release.md) explains offline checks, upgrade rehearsals and the separately approved workflow. [Governance](../../GOVERNANCE.md) and [private reporting](../../SECURITY.md) apply today. [Registry preparation](registry.md) remains diagnostic. The distribution tooling is implemented. Publishing, platform signing and stable support still require release-specific evidence and approval.

## Phase 11. Desktop team sessions

**Objective and scope.** Let one operator connect supported local harnesses, choose a team, chat, monitor and reconnect without opening a terminal. This phase builds on the Phase 2 daemon, Phase 3 provider boundaries, Phase 4 task ledger, Phase 8 shell and Phase 9 replay checks. It does not require editor or release changes.

**Approach and components.** [QNC-110 through QNC-114](backlog.md#phase-11--desktop-team-sessions) add native service controls, reviewed connections, atomic team admission, bounded chat scheduling and the live team view. The [desktop decision](../decisions/0015-desktop-sessions.md) describes dependency direction. QNC-115 covers operator qualification. QNC-116 and QNC-117 gate new controls and additional harnesses.

**Acceptance and checks.** A fresh private store can start, register a synthetic harness, select a lead and two workers, queue a message, reconnect mid-turn and inspect per-member results. Test typed RPC and ACL limits, rejection of unknown programs, sign-in cancellation, duplicate receipts, conflicting workspace starts, dispatch replay, service restart, plain-text rendering, keyboard navigation, both themes and a narrow window. All automated validation must be credential-free. Architecture checks retain the adapter, storage and supervisor boundaries.

**Risk and exit.** Offline acceptance covers the [implemented desktop workflow](../desktop.md). Browser handoff, exact vendor versions, managed accounts, native UI differences and real account isolation remain qualification risks. Keep authenticating and paid interactions opt-in. Stable distribution still requires the Phase 10 checklist. Defer broader IDE work until the desktop path has operator evidence.

## Phase 12. Desktop accounts and session folders

**Objective and scope.** Connect installations independent of projects. Keep direct Claude subscriptions separate from supervised chat. Fix the Linux application identity.

**Approach and components.** [QNC-120 through QNC-125](backlog.md#phase-12--desktop-accounts-and-session-folders) extend desktop setup, the native chooser, launch supervisor, service compatibility checks and chat replay. They depend on Phase 11 and the existing private policy and journal. [ADR 0016](../decisions/0016-desktop-accounts.md) defines the trust boundaries.

**Acceptance and checks.** Reuse one account across unrelated project folders and a private chat. Exercise two separate Claude labels and a native terminal without real credentials. Preserve earlier bindings and deny private-field injection, redirected work and automated use of Claude subscriptions. Check private Linux installation paths at review and launch. Reject shared directories and changes to either side of a link. Check both desktop themes, narrow layouts, local launcher validation and the same Rust, Tauri and frontend gates as other phases.

**Risk and exit.** The offline implementation covers QNC-120 through QNC-123 and QNC-125. Authenticated access, managed policies and terminal behavior still need platform-specific evidence. QNC-115 and QNC-124 remain open. Failure to confirm an account must never trigger a key fallback or a second paid request.

## Phase 13 · Lead delegation and team controls

**Objective.** Let one desktop objective reach real Superquinch workers. Keep membership, individual replies, routing, requested settings and provider observations understandable in a single chat.

**Approach and components.** [QNC-130 through QNC-136](backlog.md#phase-13--lead-delegation-and-team-controls) extend the Phase 12 desktop, harness protocol, adapters, daemon owner and chat journal. [ADR 0017](../decisions/0017-worker-delegation.md) limits a Codex assignment tool to approved profiles and one round of reports. A native Claude Code account gets an operator-controlled handoff.

**Acceptance and checks.** Demonstrate both existing workers and fresh sessions, two providers, reduced permissions, exact client requests and reports after queue pressure. Reject uncorrelated calls, forged posts, recursive assignments, unsupported settings, unsafe folders and incomplete evidence. Test restart, safe history rendering and connection to an older service. Run the shared contract, daemon, desktop, upgrade and packaging gates.

**Risk and exit.** The offline paths in QNC-130 through QNC-135 require live qualification under QNC-136. Experimental provider schemas, model availability, hidden account restrictions, costs and default settings may change. Uncertain delivery requires inspection. Keep automatic work unavailable for unsupported providers and keep subscription-only handoffs manual.
