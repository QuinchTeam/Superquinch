# Session lifecycle

## Current state machine

The coordinator allocates a session ID in `starting`. The temporary owner opens an adapter handle. The daemon creates a logical fake session and launches a fresh worker only when executing a turn. The [domain transition table](../../crates/core/src/state.rs) rejects every edge absent from this diagram. Rejection leaves state unchanged.

```mermaid
stateDiagram-v2
    [*] --> Starting
    Starting --> Idle: opened
    Starting --> Failed: open failed
    Idle --> Assigned: reserve task
    Assigned --> Running: execute matching ID
    Running --> Idle: valid result
    Running --> Failed: turn failure or invalid receipt
    Running --> Disconnected: unresolved reservation on restart
    Assigned --> Cancelled: cancel or shutdown
    Assigned --> Failed: close failure
    Idle --> Completed: clean shutdown
    Idle --> Cancelled: cancel
    Idle --> Failed: close failure
    Completed --> [*]
    Cancelled --> [*]
    Failed --> [*]
    Disconnected --> [*]
```

A result completes one task. An idle session may accept another. `completed` describes a session whose handle closed cleanly without an outstanding assignment. Check message events separately. Unacknowledged envelopes can remain when a handle closes. Snapshots are taken between commands, so a synchronous turn's `running` state is visible in the timeline only.

The coordinator assigns monotonic nonzero IDs with distinct session, task and message types. The console exposes those numbers for its lifetime. The daemon persists their mapping to opaque UUIDs valid only in that store. All IDs are references. The transport authenticates the OS account.

### Ownership and hierarchy

- A session belongs to one profile. The in-process owner holds one adapter handle per live session. The daemon supervises one stateless fake process per dispatched turn. No persistent provider conversation exists.
- A child references an existing active parent in the same profile. Parentage never changes, so a new edge cannot create a cycle. Roots have depth zero. Maximum depth is four.
- Cancelling a session closes active descendants first. Repeating a cancellation is idempotent. A different terminal outcome stays intact and rejects direct cancellation. A failed turn cancels descendants, resolves its task as failed and closes its handle. There is no mid-turn preemption.
- Temporary runtime shutdown closes admission, drains accepted commands and closes open handles in reverse creation order. Outstanding assignments become cancelled. Failed closes do not prevent other close attempts. `ShutdownError::Cleanup` preserves the first cause and final snapshot, including all close failures and `stopped`.
- Daemon stop closes admission, drains accepted work, closes SQLite and releases the endpoint. Idle and assigned sessions stay available after restart. The daemon never equates client disconnect with session cancellation.
- Drop of the owner signals the task, but executor termination can preempt cleanup. Always await `shutdown`. An actor panic can yield `ShutdownError::RuntimeFailed` without a snapshot. Only trusted, bounded Rust fixtures are admitted today.

### Recovery boundary

An in-process owner loses state at exit. A daemon reads the last committed projection and verifies its session tree, references and pending execution. A committed result remains readable after a lost reply. A surviving attempt without a committed result becomes `disconnected` exactly once. Its offered messages remain unconfirmed in history. Children are cancelled. The owner never uses a stored PID or redispatches uncertain work. See [ADR 0005](../decisions/0005-local-daemon.md) and the [transaction interruption tests](../../apps/daemon/src/owner/tests.rs).

## Planned provider-native lifecycle

Separate durable orchestration identity, native conversation identity and an ephemeral execution lease. A durable record includes owner, profile, workspace, parent, native ID if known, last committed event and attempt. A lease identifies the supervised process instance and generation. A PID alone is insufficient because the OS can reuse it.

1. Reserve the session, validate trusted launch configuration and commit the start intent. Acquire least-privilege OS supervision before making the harness available to clients.
2. Authenticate through the provider and negotiate the installed interface. Mark an attempt live only after handshake evidence. Map tool and approval waits, disconnection, rate limits and cancellation to distinct observed states as they are implemented.
3. On unexpected loss, persist the exit reason and unknown side effects. Stop dependent dispatch. Apply bounded restart only where explicitly safe. Never resubmit an uncertain mutating turn automatically.
4. On daemon restart, mark unresolved leases disconnected. Reconcile process identity, native history, acceptance receipts and workspace changes. Resume a conversation only if authorized and supported. Report ambiguous work for review.
5. On explicit shutdown, request cooperative cancellation, wait within a deadline, terminate the owned process tree if authorized, reap it and persist final evidence. Never signal an unrelated PID.

An editor detach only removes a client. An explicit ACP close has its own [cancellation and resource semantics](../protocols/acp.md). Native subagents remain provider-owned unless a supported control path says otherwise.
