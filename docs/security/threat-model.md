# Threat model

Reviewed 2026-12-29 for the Phase 2 local runtime. Protect task inputs, results, history, local files and control of running processes. See the [daemon decision](../decisions/0005-local-daemon.md) and [local protocol](../protocols/local.md).

## Who can act

**The local OS account is the trust boundary.** Any process with the user's access, including extensions, build scripts and agents, can issue commands, name either endpoint of a permitted message, retrieve results and stop the daemon. Profile labels, session IDs and request keys confer no separate authority. Administrators, a compromised OS or same-user code can defeat local controls.

```mermaid
flowchart LR
    CLI["CLI or other same-user client"] <-->|"Local IPC"| Owner["Daemon and single writer"]
    Owner <-->|"Transactions"| DB["Private SQLite and sidecars"]
    Owner <-->|"Bounded stdio"| Worker["One fake worker per attempt"]
    Operator["Trusted stdin writer"] --> Console["Temporary console and in-process fake"]
```

The daemon exposes no TCP listener. The separate `demo` and `console` runtimes keep state in memory. A console writer controls all sessions in that invocation. No mode signs in to a provider, runs repository commands on request or sends usage telemetry. Building from source executes dependency code. Dependency downloads and security audits can use the network.

## Current defenses and limits

### Endpoint substitution and local file access

- **Linux and macOS.** Both ends check peer user IDs. The daemon locks the private `0700` directory, rejects symlink traversal and unsafe ancestors, and restricts the socket to `0600`. Recovery requires a refused connection and a matching owned socket. Linux uses [Unix socket credentials](https://man7.org/linux/man-pages/man7/unix.7.html) and procfs. File checks use ownership, mode bits and link count. Review additional filesystem ACLs separately.
- **Windows.** The first [named pipe](https://learn.microsoft.com/en-us/windows/win32/ipc/named-pipe-security-and-access-rights) instance is exclusive. The server rejects remote clients. Both ends check peer process SIDs. Directory handles pin the path and reject reparse points. The user must own the private directory and pipe. The database and sidecars must be regular, single-linked files. Each DACL must grant access solely to the user SID, including [inherited file access](https://learn.microsoft.com/en-us/windows/win32/secauthz/ace-inheritance-rules).

Windows can assign a [token's default owner](https://learn.microsoft.com/en-us/windows/win32/secauthz/owner-of-a-new-object) to new files. In addition to user ownership, SQLite files may have the [local Administrators group](https://learn.microsoft.com/en-us/windows/win32/secauthz/well-known-sids) as owner only when that group is the current token's default owner. The file's single access grant must still name the user. Administrators can change permissions. Use an unprivileged account consistently. A change in elevation can cause the daemon to refuse a previously created store.
- **Both.** Storage rejects orphan sidecars and databases with a different application ID, except empty unmarked databases. SQLite opens paths after preflight. A same-user writer can replace files between checks and use. Keep the installation, state path and ancestors outside untrusted control.

### Persistence and disclosure

`state.sqlite3` is unencrypted. The checkpoint holds profile and session state, queued message bodies and pending instructions. Receipts retain request fingerprints and responses, including task output. Event history omits bodies but exposes labels, relationships, IDs and outcomes. Append-only triggers and migration checks cannot prevent a database owner from tampering with records.

Stopping, cancelling and acknowledging messages do not securely erase data. Old bytes can survive in database pages, journals, backups or snapshots. There is no automatic expiry or per-record purge. Stop the daemon before copying or retiring the directory. Preserve the database and sidecars together because [SQLite WAL](https://sqlite.org/wal.html) can hold committed changes.

Foreground daemon diagnostics use fixed lifecycle messages and bounded error categories. Detached startup discards standard streams. The CLI suppresses argument echoes on parse errors, filters unsafe RPC fault text and escapes task output for human display. JSON and console results preserve the underlying text. Treat decoded output as untrusted data. Never execute it as a shell command or print it raw to a terminal. Arguments, crash dumps and redirected output can expose inputs.

### Misrouting, retries and resource abuse

The owner enforces active, same-profile direct parent and child routes, task ownership and explicit prefix acknowledgments. A client disconnect can lose the reply while admitted work continues. Reuse the same mutation key and parameters after an uncertain response. A fresh key can duplicate a send. Restart marks unresolved attempts disconnected without replaying them or signalling a stored PID. Cancellation runs between turns.

The server caps frames at 64 KiB, applies I/O deadlines and bounds connections and the command queue. One turn runs at a time. A client can exhaust capacity or delay shutdown.

The supervisor launches the current executable in fixed roles, clears the environment except Windows `SystemRoot` and sets the working directory to `/` or `SystemRoot`. Each fake attempt has bounded pipes and a five-second deadline. Only an unsuccessful worker exit permits one retry of this side-effect-free operation.

Unix process groups and [Windows Job Objects](https://learn.microsoft.com/en-us/windows/win32/procthread/job-objects) support cleanup. Linux also requests a parent-death signal. Cleanup can fail or miss escaped descendants. The worker retains the user's privileges. There is no filesystem or network sandbox, CPU quota or memory quota.

## Before extending access

1. Bind agents and reconnecting editors to authorized profiles, workspaces and sessions. Require explicit, expiring approvals for exact operations. Deny stale grants and untrusted repository, hook or MCP launch instructions.
2. Verify provider-managed identities and isolate organization and personal state. Enforce retention, redaction and scope checks before retrieval or export. Disclose which authorized data leaves the machine.
3. Test containment, escaped descendants and uncertain side effects before launching real harnesses. Protect unrelated files, verify changes independently and require explicit authorization to merge, push or publish.

Review each new client, adapter and storage change against these boundaries. Report suspected vulnerabilities [privately](../../SECURITY.md).
