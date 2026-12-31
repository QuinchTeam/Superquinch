# Threat model

Reviewed 2026-12-30 for the local runtime and experimental adapters. Protect task inputs, results, history, local files and control of running processes. See the [daemon decision](../decisions/0005-local-daemon.md) and [local protocol](../protocols/local.md).

## Who can act

**The local OS account is the trust boundary.** Any process with the user's access, including extensions, build scripts and agents, can issue commands, name either endpoint of a permitted message, retrieve results and stop the daemon. Profile labels, session IDs and request keys confer no separate authority. Administrators, a compromised OS or same-user code can defeat local controls.

```mermaid
flowchart LR
    CLI["CLI or other same-user client"] <-->|"Local IPC"| Owner["Daemon and single writer"]
    Owner <-->|"Transactions"| DB["Private SQLite and sidecars"]
    Owner <-->|"Bounded stdio"| Worker["One fake worker per attempt"]
    Owner <-->|"Restricted stdio"| Provider["Pinned external provider"]
    Provider --> Cloud["Provider services and local tools"]
    Policy["Private provider policy"] --> Owner
    Operator["Trusted stdin writer"] --> Console["Temporary console and in-process fake"]
```

The daemon exposes no TCP listener. The separate `demo` and `console` runtimes keep state in memory. A console writer controls all sessions in that invocation. Superquinch has no central account or telemetry sender. The desktop can explicitly initiate provider-managed sign-in. An authorized provider can read files, send prompts, incur charges and execute tools. The provider may have its own telemetry. Building from source executes dependency code. Dependency downloads and security audits can use the network.

## Current defenses and limits

### Endpoint substitution and local file access

- **Linux and macOS.** Both ends check peer user IDs. The daemon locks the private `0700` directory, rejects symlink traversal and unsafe ancestors, and restricts the socket to `0600`. Recovery requires a refused connection and a matching owned socket. Linux uses [Unix socket credentials](https://man7.org/linux/man-pages/man7/unix.7.html) and procfs. File checks use ownership, mode bits and link count. Review additional filesystem ACLs separately.
- **Windows.** The first [named pipe](https://learn.microsoft.com/en-us/windows/win32/ipc/named-pipe-security-and-access-rights) instance is exclusive. The server rejects remote clients. Both ends check peer process SIDs. Directory handles pin the path and reject reparse points. The user must own the private directory and pipe. The database and sidecars must be regular, single-linked files. Each DACL must grant access solely to the user SID, including [inherited file access](https://learn.microsoft.com/en-us/windows/win32/secauthz/ace-inheritance-rules).

Windows can assign a [token's default owner](https://learn.microsoft.com/en-us/windows/win32/secauthz/owner-of-a-new-object) to new files. In addition to user ownership, SQLite files may have the [local Administrators group](https://learn.microsoft.com/en-us/windows/win32/secauthz/well-known-sids) as owner only when that group is the current token's default owner. The file's single access grant must still name the user. Administrators can change permissions. Use an unprivileged account consistently. A change in elevation can cause the daemon to refuse a previously created store.
- **Both.** Storage rejects orphan sidecars and databases with a different application ID, except empty unmarked databases. SQLite opens paths after preflight. A same-user writer can replace files between checks and use. Keep the installation, state path and ancestors outside untrusted control.

### Persistence and disclosure

`state.sqlite3` is unencrypted. The checkpoint holds profile and session state, queued message bodies, desktop posts and recipients, pending instructions and plan definitions including completed task instructions. Receipts retain request fingerprints and responses, including task output. Event history omits bodies but exposes labels, relationships, IDs and outcomes. Append-only triggers and migration checks cannot prevent a database owner from tampering with records.

Stopping, cancelling and acknowledging messages do not securely erase data. Old bytes can survive in database pages, journals, backups or snapshots. [Scoped facts](../architecture/memory.md) are stored separately from receipts in a plaintext FTS5-backed table. Explicit deletion, revocation and finite expiration control future retrieval. They cannot recall issued packets, provider output or prior copies. A restored historical backup can resurrect unexpired data and older grants. Reconcile all subsequent deletions and access changes before restoration. Ordinary task results and the event journal remain retained. Use the [offline snapshot command](../implementation/recovery.md) under exclusive ownership. It includes committed [SQLite WAL](https://sqlite.org/wal.html) frames, excludes external policy files and checks startup consistency on a disposable copy. A checksum cannot authenticate an untrusted sender. Never activate an archive directly. Restore requires a new private directory. Rehearsal files use a separate database name and a guard file. A failed operation can leave sensitive data on disk.

At startup the owner checks each saved memory body and independently replays metadata before reconciling pending operations. This detects accidental divergence, including valid-looking receipts issued to different sessions. It cannot reconstruct erased inputs or protect against a malicious same-user writer with access to the database and executable.

Foreground daemon diagnostics use fixed lifecycle messages and bounded error categories. Detached startup discards standard streams. The CLI suppresses argument echoes on parse errors, filters unsafe RPC fault text and escapes task output for human display. JSON and console results preserve the underlying text. Treat decoded output as untrusted data. Never execute it as a shell command or print it raw to a terminal. Arguments, crash dumps and redirected output can expose inputs.

### Misrouting, retries and resource abuse

The owner enforces active same-profile parent and child routes or an explicit directed grant. Crossing a profile requires a separate opt-in. The authenticated OS operator controls all local sessions and can deliberately send on their behalf. A provider cannot choose a sender. Forwarding derives the sender from an authenticated execution receipt and rechecks each grant at dispatch. Revoke prevents new offers. It cannot withdraw input that a provider already saw.

Treat plans as potentially executable instructions. Inspect them before submission. Ordinary submission authorizes unattended dispatch after client loss and daemon restart. Use [paused submission](../architecture/scheduling.md#pause-and-resume) to hold all initial claims. A later pause cannot suspend running costs or withdraw an issued approval. Every scheduling change targets a reviewed plan revision. Dashboard changes additionally require the original event cursor and session membership. Hard native spend limits fail closed when a safe maximum is unknown. No scheduling decision grants a tool permission. The owner checks task ownership and explicit prefix acknowledgments. A client disconnect can lose the reply while admitted work continues. Reuse the same mutation key and parameters after an uncertain response. A fresh key can duplicate a send. Restart marks unresolved attempts disconnected without replaying them or signalling a stored PID. Session cancellation runs between turns. Live interruption needs an exact task ID and final provider evidence.

The server caps frames at 64 KiB, applies I/O deadlines and bounds connections and the command queue. At most eight independent turns can hold reservations. A client can exhaust capacity or delay shutdown.

The supervisor launches the current executable in fixed roles, clears the environment except Windows `SystemRoot` and sets the working directory to `/` or `SystemRoot`. Each fake attempt has bounded pipes and a five-second deadline. Only an unsuccessful worker exit permits one retry of this side-effect-free operation.

Unix process groups and [Windows Job Objects](https://learn.microsoft.com/en-us/windows/win32/procthread/job-objects) support cleanup. Linux also requests a parent-death signal. Cleanup can fail or miss escaped descendants. The worker retains the user's privileges. There is no filesystem or network sandbox, CPU quota or memory quota.

### Provider policy and confused deputies

The [opt-in PATH inventory](../providers/setup.md#find-local-programs) treats installed names as untrusted. A misleading executable, a mount or a path change during enumeration can affect results. The shared CLI and desktop scanner limits entries, filters sensitive and confusing names and reports metadata only. Use a trusted PATH, avoid untrusted mounts and verify publishers independently. No candidate authorizes execution.

Only operator-selected programs from [a private policy](../providers/setup.md) may run. Pin executable bytes and active directory identities. Recheck on registration, use and approval. Reject conflicting homes, automated settings and unqualified versions. These controls mitigate project-controlled configuration. They cannot prove the safety of system policy, package dependencies, inherited OS access or a compromised trusted installation. See [the supervisor limits](../architecture/supervision.md).

Provider events are untrusted. The host rejects repeated JSON keys, excessive nesting and nonobject frames before dispatch. A typed protocol codec cannot spawn processes or read SQL. The daemon correlates native identity, task and turn. Only the exact bound challenge can receive a one-time approval through authenticated IPC. The host keeps processing updates while waiting. Without a listener, the default is denial. A recorded decision does not establish tool execution. Operators must review exact arguments, working directory and scope. Native provider rules can authorize actions without reporting a request to Superquinch.

The account is shared by all same-user processes. A malicious peer with the same OS privileges could impersonate an operator. Use a separate OS identity for each trust domain. Multiple real profiles for one provider are blocked. Provider account changes outside the daemon are not detectable. Never sign another account into an existing profile. The launcher passes a dedicated API key to Claude's bare print process. It comes from a foreground operator environment or a single private file bound to that profile. It can be read by that process and descendants.

The [credential screen](../../crates/core/src/values.rs) recognizes common markers. It cannot reliably catch all formats, encoded secrets or partial output. Never rely on it to protect a secret. Keep state and logs private, treat agent instructions as data and never forward unaudited tool output to another account.

### Editor and MCP boundaries

An editor controls its prompt, proposed roots, resource links and server descriptions. A project can influence any of them. [The bridge](../protocols/acp.md) accepts one approved root, inert resource links and exact, environment-free server selectors. The daemon checks workspace directory identities, profile policy and selected tool digests before dispatch and again on transcript access. It rejects ambiguous nested request fields. A generation of approval covers only the live operation. An editor can answer its own prompts, so **only connect a trusted editor with trusted extensions**. Compromised same-user software can bypass the bridge entirely.

[Local MCP tools](../protocols/mcp.md) require prior review, a pinned executable and schema, and a one-time prompt. The supervisor excludes known checkouts, state and provider directories from executable selection. A fresh home and reduced environment do not constrain filesystem or network access by a malicious executable. Even negotiation can run arbitrary installed code. A timeout after dispatch is uncertain and never automatically retried.

A [team prompt](../protocols/acp.md#team-threads) goes to every approved destination. A private policy binds each recipient, brief, workspace and budget. The prompt cannot change that list or route a reply to another role. The daemon rechecks authority when scheduling and reading a result. In-flight effects and locally retained copies can survive a policy change. Provider responses are untrusted text. Use plan and task IDs to verify a role's result independently of its rendered Markdown. Never rely on a model's claim that a check passed.

Treat editor text, MCP arguments and results as plaintext retained in the local store and possibly the editor's own history. A transcript can outlive a revoked policy. Revocation prevents ordinary replay. It cannot erase backups, external copies or recipient knowledge.

## Before extending access

1. Bind agents and reconnecting editors to authorized profiles, workspaces and sessions. Require explicit, expiring approvals for exact operations. Deny stale grants and untrusted repository, hook or MCP launch instructions.
2. Verify provider-managed identities and isolate organization and personal state. Enforce retention, redaction and scope checks before retrieval or export. Disclose which authorized data leaves the machine.
3. Test containment, escaped descendants and uncertain side effects before launching real harnesses. Protect unrelated files, verify changes independently and require explicit authorization to merge, push or publish.

Review each new client, adapter and storage change against these boundaries. Report suspected vulnerabilities [privately](../../SECURITY.md).

## Managed checkout and verification risks

The [workspace boundary](../architecture/workspaces.md) uses separate approved roots, a fixed Git command set, normalized claims, owned checkout identities and complete scans. Git configuration, worktree administrative data and nested repositories are inputs to validate. The daemon binds operator-approved criteria and exact fingerprints to each [supervised check](../architecture/verification.md). A review finding describes an operator-attributed source. No remote reviewer identity is attested.

External changes can happen between scans. Git metadata is shared. Same-account processes can race checks or edit private policy, cached state, executables and dependencies. File claims constrain reservations and expose violations. They cannot intercept arbitrary writes. Run only trusted builds in this environment. Supply a separate sandbox or OS user when stronger isolation is needed. A changed digest withholds a pass even when a check exited successfully.

The store contains claims, evidence, findings and some workspace paths in receipts. Diffs are on-demand and may contain secrets despite heuristic detection. Do not send them to untrusted terminals or issue trackers. Interrupted checks may have modified files or external systems. Review effects before reconciliation. Deleting the checkout leaves the branch in Git, including all committed content.

## Terminal and desktop

The [local dashboards](../architecture/interfaces.md) run as the operator. Treat anything originating in a provider, checkout or stored label as untrusted display data.

| Threat | Mitigation and evidence | Residual risk |
| --- | --- | --- |
| Terminal escape sequences, bidi overrides or HTML from a provider | Escape terminal controls and directional formatting, withhold common credential patterns, use text nodes and lint raw HTML. Refuse review if sanitization would change the operation. [Dashboard tests](../../apps/cli/tests/daemon/dashboard.rs) and [patch regression](../../apps/cli/tests/daemon/workspace.rs) cover rendering inputs. | Lookalike text and unrecognized secrets can survive. Verify identities independently. |
| Navigation, remote renderer or arbitrary native command | Bundled index only, incognito webview, explicit CSP, denial of additional windows, downloads and browser permissions. The generated [local capability](../../apps/desktop/src-tauri/capabilities/dashboard.json) lists all allowed dashboard, chat, connection, theme and service operations. [Mock runtime tests](../../apps/desktop/src-tauri/src/tests.rs) enforce origin, view and command. | A compromised allowed renderer can still send allowed gestures. Keep the OS, webview and bundle trusted. No remote UI is served. |
| A misleading program, workspace path or sign-in challenge | Resolve paths and fingerprints, display a native confirmation, pin approved versions and check registered bindings again. Keep provider credentials in dedicated homes. The Codex device opener permits one fixed site and requires an active challenge. Google sign-in is delegated to the approved CLI. | A trusted program runs with the user's privileges and browser access may expose local UI resources. Someone who sees a live one-time code may act on the wrong account. Never send a code to another person. |
| Another account receives a personal or work prompt | Separate dedicated directories. Claude direct profiles cannot register as workers. A native confirmation shows the account, executable and selected project. Only the provider’s own terminal accepts text. Status is an explicit, bounded check. | A label cannot prove identity. The same OS user can read other directories. A company administrator may restrict sign-in. Verify the active account before sharing work. |
| Folder substitution or stale approval | The picker retains a token and identity. Each grant binds the private store and the selected directory. Recheck for changed policy, replacement or missing grants before launch and intervention. | Directory identity cannot prevent edits within an approved tree. A user-operated terminal may run independently after launch. Avoid simultaneous writes and use trusted projects only. |
| Key supplied to an unintended process in manual API mode | A private owner-selected file is outside checkouts, workspaces, profiles and state. Validate its identity and open a bounded single line only for Claude API mode. No key is copied into the webview, database, arguments or policy. | Same-user access, provider descendants and a changed value in the same file remain risks. The path and file identity are retained. |
| Provider-generated instructions trigger work or cross-account disclosure | Grant only the reviewed roster and bounded task count per objective. Validate aliases, tool correlation and actual receipts. A lead review cannot delegate. Keep Claude subscriptions manual. Render replies as text and a limited set of Markdown elements without HTML, remote images or link navigation. | A permitted lead can include project files or earlier conversation content in briefs and use several paid turns. Treat returns as untrusted input. Review account boundaries before adding a worker or enabling access. Use manual planning for sensitive work. |
| Replacing a busy service or duplicating an uncertain request | Normal stop validates PID, cursor and work at the serialized owner. Legacy replacement needs confirmation and repeat idle checks over an authenticated endpoint. Never automatically retry a chat action. | Earlier daemon versions lack atomic idle shutdown. Other clients must remain idle. A stopped daemon cannot recall work already received by a provider. |
| Stale confirmation or competing approval receivers | The daemon restricts subscriptions and one-use approvals. Check the registration identity, active task, exact scope, current policy and expiry. Recheck cancellation cursor after receipt lookup. Re-read workspace status before diff. | Activity may change between polls. An interrupted request may have taken effect. Read actual state before any manual retry. |
| Slow renderer or excessive polling | Coalesce refreshes, admit only one active request per class per dashboard, bound the event window and limit the daemon mailbox and policy jobs. A dropped view abandons its pending listener. | An authorized local process can still consume shared quotas. IPC authenticates the user, not the integrity of the requesting application. |

Only the operator's explicit patch request brings diff bodies into the dashboard. Approval review includes tool, workspace and arguments. The views discard the approval digest before rendering. These precautions do not prevent photography, screenshots, swap or terminal scrollback. Protect the display accordingly.

## Build and distribution

Use a trusted checkout, toolchain, dependency cache, SDK and temporary directory. Compilation and package checks execute local code. Keep release runners separate from provider accounts, workspace data and production systems. The distribution boundary starts at reviewed source and ends at independent verification of exact downloads. See the [release procedure](../implementation/release.md).

| Threat | Controls | Remaining risk |
| --- | --- | --- |
| Stale or substituted executables | Build with locks, require both matching Cargo artifacts and version declarations, check native headers, reject redirected package paths and exercise installed binaries. | A compromised compiler, shared build host, malicious dependency or same-user process remains trusted. A matching digest alone does not identify the builder. |
| Unsafe unpacking or changed bytes | Authenticate the whole archive before inspection. Validate bounded paths, collisions, regular-file modes, canonical manifest and payload hashes. Install into a new directory. | External extractors can differ. Never open an unverified ZIP. Authenticated content may still contain logic errors. |
| Untrusted jobs influence a release | Standard workflows have read-only repository access and retain no release ZIP. The manual pipeline requires a reviewed commit and tag, existing protection rules and independently recorded approval over a fixed checksum set. Check provenance and redownload draft and published assets. | Repository administrators and workflow maintainers can change controls. Protect these roles and workflow definitions. Sigstore-backed provenance cannot replace platform signing or an independent code review. |
| Exposure of sensitive files during packaging | Fixed payload names and tracked Markdown only. Sensitive data and developer policy stay outside the repository and build roots. Review notices, symbols, embedded assets and docs before distribution. | Compiler paths, generated code, tests and public build logs may reveal details. Avoid personal build environments for public release. |
