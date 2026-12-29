# ADR 0005. One executable, separate daemon and worker lifetimes

**Accepted 2026-12-29 for the local fake runtime.** This implements the Phase 2 portion of [ADR 0001](0001-local-runtime.md) and [ADR 0003](0003-storage.md).

## Context

A user must be able to close a client, retry after a lost reply and inspect the original outcome. A stale PID, a message written to a pipe or a saved running state cannot prove completion. The first supervised worker must be safe to exercise in CI without secrets, provider accounts or repository access.

## Decision

Ship one executable with three roles. The CLI controls a separately running `daemon run` instance. The daemon dispatches each pure fake turn to a fixed `__worker` process. Using the installed executable keeps source installation simple and avoids sibling binary discovery via an untrusted working directory. The daemon is a library under `apps/daemon` composed by the binary, with no application dependency in the domain. The temporary demo and console retain their joined in-process lifetime.

### Transport and authentication

The [local protocol](../protocols/local.md) is a versioned [JSON-RPC 2.0](https://www.jsonrpc.org/specification) profile, one bounded request and response per authenticated stream. The server admits up to 32 connection tasks while one owner serializes durable operations. Closing a connection after admission cannot recall work. A client can read state again by cursor. No TCP endpoint, HTTP listener, token or telemetry exporter is needed.

On Unix, protect the directory with mode 0700 and the socket with 0600. Verify the kernel-reported peer UID at both ends using [Unix peer credentials](https://man7.org/linux/man-pages/man7/unix.7.html) or [getpeereid](https://developer.apple.com/library/archive/documentation/System/Conceptual/ManPages_iPhoneOS/man3/getpeereid.3.html). A directory [lock](https://doc.rust-lang.org/std/fs/struct.File.html#method.try_lock) serializes bind and stale recovery. Require explicit connection refusal and an unchanged inode before removing a stale socket.

On Windows, use [local-only named pipes](https://docs.rs/tokio/latest/tokio/net/windows/named_pipe/struct.ServerOptions.html), a first-instance claim, an explicit [owner-only DACL](https://learn.microsoft.com/en-us/windows/win32/ipc/named-pipe-security-and-access-rights) and peer token SID checks. Revalidate private storage before opening SQLite. The Win32 token and ACL calls require a narrowly isolated unsafe module. Workspace code denies unsafe by default, other production roots forbid it and xtask checks the exception structurally. The server keeps the executor alive for a bounded peer close after writing because [pending pipe data can be discarded](https://learn.microsoft.com/en-us/windows/win32/ipc/named-pipe-operations).

The Windows launcher [disables handle inheritance](https://learn.microsoft.com/en-us/windows/win32/procthread/inheritance) for the detached daemon. Otherwise a caller capturing CLI output can wait for EOF until the daemon stops. Supervised workers need their standard pipes. For SQLite files the [owner and access checks](../security/threat-model.md) are independent because an elevated token can assign group ownership while the access grant still names only the current user.

The OS account authorizes its operator. This does not distinguish a trusted human from another process already running under the same identity. Do not expose this endpoint directly to harnesses or use a repository as a state directory.

### Atomic changes and execution uncertainty

Keep durable UUIDs separate from session-local numeric IDs. Convert at the daemon boundary. A validated coordinator checkpoint holds logical state and pending input, never an adapter handle or PID. Store versioned JSON bytes through SQLx. Apply embedded ordered migrations with [checksum verification](https://docs.rs/sqlx/0.9.1/sqlx/migrate/struct.Migrator.html) and a bounded writer wait. Use SQLite [WAL](https://www.sqlite.org/wal.html) only on a private local filesystem.

1. Look up the logical request key. A matching SHA-256 digest of the typed command returns the recorded outcome. A different digest rejects key reuse. RPC IDs are excluded.
2. Apply the operation to a bounded candidate state. A policy rejection cannot change the active state. Commit its accepted receipt, ordered metadata events and replacement projection in one transaction using the expected revision. Publish the candidate only after commit.
3. For execution, the first transaction reserves the exact owner and task, appends the running transition and leaves a pending receipt. Only then dispatch the worker, outside the database transaction.
4. Validate the result and any FIFO receipt. The second transaction resolves the pending receipt, updates the projection and records outcomes. A failed or ambiguous database commit stops the owner. Recover from committed evidence on reopen.
5. On restart verify the projection, references, queued routes and pending key and digest. Reconcile a surviving reservation to a disconnected session and task. No work is redispatched. A lost post-commit reply can be obtained with the same key or `task result`.
6. On result lookup reconstruct the original execution from its key, session and task. Check its fingerprint and the response shape, including any echoed task ID. The daemon and CLI share the same reply check. An inconsistent receipt stops the owner before it can return unrelated output.

This is a checkpoint plus an append-only metadata journal. It cannot rebuild payloads by replaying events. The current design rewrites the bounded projection on each mutation and retains final receipts. Per-record erasure, compaction, backup policy and multi-writer operation require separate design. The event history omits payload bodies. Instructions, queued messages and output receipts can still be sensitive plaintext.

### Process boundaries

[Tokio](https://docs.rs/tokio/latest/tokio/process/struct.Child.html) drives bounded pipes and deadlines. [process-wrap](https://docs.rs/process-wrap/latest/process_wrap/) provides Unix groups and sessions, and [Windows job objects](https://learn.microsoft.com/en-us/windows/win32/procthread/job-objects). Launch only fixed roles with a cleared environment, except for Windows SystemRoot. Pass structured work via stdin. Capture bounded output, discard bounded diagnostics and log only local lifecycle facts and sanitized categories.

One restart after a nonzero worker exit is safe only for this pure fake. No automatic restart follows an uncertain durable attempt. A child group is cleanup machinery. It does not confine hostile code. Linux additionally uses procfs and a parent-thread-death signal for the direct worker. CLI detach is intentional. New provider integrations must establish their own supervision, capability and permission contracts before handling real work.

On Unix the last process can exit before the supervisor signals its group. If [`killpg` reports `ESRCH`](https://developer.apple.com/library/archive/documentation/System/Conceptual/ManPages_iPhoneOS/man2/killpg.2.html), the supervisor still requires a successful wait for the child. [Darwin's group signal path](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/kern/kern_sig.c) can also return `EPERM` when only zombies remain. In that case, after reaping the worker, the supervisor [probes the original group without sending a signal](https://docs.rs/rustix/latest/rustix/process/fn.test_kill_process_group.html). Only `ESRCH` confirms its absence. A live or inaccessible group, any other error, a failed wait or a timeout still fails cleanup.

## Consequences

Startup needs a trusted state directory and a platform C toolchain at build time for bundled SQLite. The runtime needs no database service. The serialized owner can delay subsequent status or cancellation requests until the current turn completes. True in-turn intervention and multiple overlapping provider effects require QNC-031 and the Phase 4 scheduler. Native macOS and Windows behavior must be tested on those systems before claiming support.
