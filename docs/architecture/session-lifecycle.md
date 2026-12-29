# Session lifecycle

## Current state machine

The engine allocates a session ID before observing the result of opening an adapter handle. The creation event denotes `starting`. The [domain transition table](../../crates/core/src/state.rs) rejects every edge absent from this diagram. Rejection leaves state unchanged.

```mermaid
stateDiagram-v2
    [*] --> Starting
    Starting --> Idle: opened
    Starting --> Failed: open failed
    Idle --> Assigned: reserve task
    Assigned --> Running: execute matching ID
    Running --> Idle: valid result
    Running --> Failed: turn failure or invalid receipt
    Assigned --> Cancelled: cancel or shutdown
    Assigned --> Failed: close failure
    Idle --> Completed: clean shutdown
    Idle --> Cancelled: cancel
    Idle --> Failed: close failure
    Completed --> [*]
    Cancelled --> [*]
    Failed --> [*]
```

A result completes one task. An idle session may accept another. `completed` describes a session whose handle closed cleanly without an outstanding assignment. Check message events separately. Unacknowledged envelopes can remain when a handle closes. Snapshots are taken between commands, so a synchronous turn's `running` state is visible in the timeline only.

The runtime assigns monotonically increasing, nonzero IDs. Session, task and message IDs are distinct types. Each numbering space restarts per runtime. Keep IDs with their issuing client. Numeric IDs are not authorization credentials.

### Ownership and hierarchy

- A registered adapter instance belongs to one profile. A session owns one handle. Opening another session creates another handle. Only the owner task can invoke a turn or consume a handle during close.
- A child references an existing active parent in the same profile. Parentage never changes, so a new edge cannot create a cycle. Roots have depth zero. Maximum depth is four.
- Cancelling a session closes descendants first. Repetition on a terminal session has no effect. A failed turn cancels descendants, resolves its task as failed and closes its handle. There is no mid-turn preemption.
- Shutdown closes admission, drains accepted commands and closes open handles in reverse creation order. Outstanding assignments become cancelled. Failed closes do not prevent other close attempts. `ShutdownError::Cleanup` preserves the first cause and final snapshot, including all close failures and `stopped`.
- Drop of the owner signals the task, but executor termination can preempt cleanup. Always await `shutdown`. An actor panic can yield `ShutdownError::RuntimeFailed` without a snapshot. Only trusted, bounded Rust fixtures are admitted today.

### Recovery boundary

Dropping and replacing a client while its owner runs retains state. A restart loses all state. No provider-native identifier or operating-system process is recorded today.

## Planned daemon and process lifecycle

Separate durable orchestration identity, native conversation identity and an ephemeral execution lease. A durable record includes owner, profile, workspace, parent, native ID if known, last committed event and attempt. A lease identifies the supervised process instance and generation. A PID alone is insufficient because the OS can reuse it.

1. Reserve the session, validate trusted launch configuration and commit the start intent. Acquire least-privilege OS supervision before making the harness available to clients.
2. Authenticate through the provider and negotiate the installed interface. Mark an attempt live only after handshake evidence. Map tool and approval waits, disconnection, rate limits and cancellation to distinct observed states as they are implemented.
3. On unexpected loss, persist the exit reason and unknown side effects. Stop dependent dispatch. Apply bounded restart only where explicitly safe. Never resubmit an uncertain mutating turn automatically.
4. On daemon restart, mark unresolved leases disconnected. Reconcile process identity, native history, acceptance receipts and workspace changes. Resume a conversation only if authorized and supported. Report ambiguous work for review.
5. On explicit shutdown, request cooperative cancellation, wait within a deadline, terminate the owned process tree if authorized, reap it and persist final evidence. Never signal an unrelated PID.

An editor detach only removes a client. An explicit ACP close has its own [cancellation and resource semantics](../protocols/acp.md). Native subagents remain provider-owned unless a supported control path says otherwise.
