# Session lifecycle

## Current state machine

The coordinator allocates a session ID in `starting`. The temporary owner opens an adapter handle. The daemon creates a logical session and launches a fresh worker only on execution. The [domain transition table](../../crates/core/src/state.rs) rejects every edge absent from this diagram. Rejection leaves state unchanged.

```mermaid
stateDiagram-v2
    [*] --> Starting
    Starting --> Idle: opened
    Starting --> Failed: open failed
    Idle --> Assigned: reserve task
    Assigned --> Running: execute matching ID
    Running --> Idle: valid result or confirmed interruption
    Running --> Failed: turn failure or invalid receipt
    Running --> Disconnected: unknown outcome or unresolved restart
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

A result completes one task. A provider-confirmed interruption cancels only the task. Either leaves an idle session available for another assignment. `completed` describes a temporary session whose handle closed cleanly without pending work. Closing a session records [unconfirmed delivery](messaging.md) for remaining input. The temporary runtime takes snapshots between commands. The daemon exposes active reservations in `session list` and live observations in `session inspect`.

The coordinator assigns monotonic nonzero IDs with distinct session, task and message types. The console exposes those numbers for its lifetime. The daemon persists their mapping to opaque UUIDs valid only in that store. All IDs are references. The transport authenticates the OS account.

### Ownership and hierarchy

- A session belongs to one profile. The in-process owner holds one adapter handle per live session. The daemon owns each attempt independently of client connections.
- A child references an existing idle or assigned parent in the same profile. Parentage never changes, so a new edge cannot create a cycle. Roots have depth zero. Maximum depth is four. Provider-reported children are observations only. They do not become local sessions.
- Siblings and unrelated roots may execute together. The coordinator rejects concurrent execution of an ancestor and descendant. This prevents an ancestor failure from closing a running descendant.
- A [plan](scheduling.md) reserves its owners through graph completion. Use `plan cancel` to cancel a graph or a task branch. The graph state and session state can differ. A retriable pure worker can return to idle while a retry is pending. A stored running claim becomes uncertain on restart.
- Outside those reservations, `session cancel` acts only when the entire subtree has no running attempts. It closes descendants first. Repeating a cancellation is idempotent. A different terminal outcome stays intact and rejects direct cancellation. A failed turn cancels descendants and resolves its task as failed.
- Temporary runtime shutdown closes admission, drains accepted commands and closes open handles in reverse creation order. Outstanding assignments become cancelled. Failed closes do not prevent other close attempts. `ShutdownError::Cleanup` preserves the first cause and final snapshot, including all close failures and `stopped`.
- Daemon stop closes admission and drains the command queue. It drops outstanding approval authority, requests interruption of native turns and joins outstanding jobs, including fake workers. It closes SQLite and releases the endpoint before answering the stop request. Idle and assigned sessions stay available after restart.
- Dropping the temporary owner signals the task, but executor termination can preempt cleanup. Always await `shutdown`. An actor panic can yield `ShutdownError::RuntimeFailed` without a snapshot. The synchronous port admits only trusted, bounded Rust implementations.

### Desktop chat membership

A desktop chat uses the first local session UUID as its lead and stable room identity. Each member is an independent root session, even when several run under one profile. Membership does not establish a coordinator parent, tool grant or peer route. The same member cannot belong to two chats or be reassigned outside its chat. An added session can be idle with no native thread until it receives its first task.

A new desktop chat binds all members to one [session folder](../decisions/0016-desktop-accounts.md). Without a project selection the service uses a private directory for that chat. Members added later receive the same folder. Starting another chat can select another folder without changing the account. A terminal opened in Claude Code has its own lifecycle and no local orchestration session.

An existing CLI or ACP session keeps its original ownership. A failed or cancelled member stays visible for history. Cancelling the lead does not implicitly cancel the other root sessions. A provider-native child appears under its reporting member as evidence only. Its provider ID cannot be used as a local session UUID. Last observed states can outlive native activity.

### Native attempts

The daemon distinguishes a local UUID, a profile-scoped native conversation ID and a process for one attempt. The executable, workspace and policy come from [private setup](../providers/setup.md). The client cannot attach an arbitrary native ID.

1. `task execute` checks ownership and capacity. The owner commits a running reservation and pending receipt before the version probe or prompt. `running` can therefore include preflight, permission waits and cleanup. It does not prove a model request reached the service.
2. The adapter negotiates capabilities and reports a native ID. The owner rejects identity changes or reuse by another session in the same profile. It commits `native_bound` before the host continues. Codex and Antigravity report identity before the prompt. Claude print mode takes stdin before reporting initialization.
3. On a later assignment the daemon supplies the previously bound ID to the same profile. Resume requires compatible policy and provider support. A resume failure never silently starts a new conversation. Closing a process and ending a logical session are separate operations.
4. `session interrupt` targets the current session and task. A request acknowledgement alone has no terminal meaning. Confirmed interruption yields a cancelled task and an idle session. A normal completion may win the race. An unsupported or unconfirmed interruption can lead to forced cleanup and a disconnected session. The fake has no interrupt operation.
5. A refusal, rate limit, invalid profile or launch failure after reservation can end the session as failed. Lost responses, malformed streams, exceeded output bounds and uncertain cleanup can instead leave it disconnected. Check the [execution receipt](../protocols/local.md#errors-and-recovery) before starting new work.

### Recovery boundary

An in-process owner loses state at exit. A daemon reads the last committed projection and verifies its session tree, references and complete set of pending executions. [Startup replay](../decisions/0012-recovery.md) independently checks the task timeline, issued references, private memory digests, recorded outcomes and all pending fingerprints before any recovery write. A committed result remains readable after a lost reply. Each reservation without a committed result becomes `disconnected` exactly once. Its offered messages remain unconfirmed in history. Children are cancelled. The owner never signals a stored PID or redispatches uncertain work.

Only committed observations survive a crash. An ID may still be available after an interrupted attempt, but no pending approval, preview or in-memory command channel survives restart. A terminal session cannot be reopened merely because the provider retained its history. See the [original single-attempt design](../decisions/0005-local-daemon.md), [native host decision](../decisions/0006-provider-host.md) and [transaction interruption tests](../../apps/daemon/src/owner/tests.rs).

## Editor lifecycle and remaining recovery work

Future reconciliation should compare provider history, tool effects, workspace changes and acceptance evidence before offering reviewed recovery. Rate-limit waiting and suspending a live provider turn require separate state transitions and supported provider behavior. A [scheduling pause](scheduling.md#pause-and-resume) belongs to the plan and leaves session state intact. Never resubmit uncertain mutating work automatically.

An [ACP thread](../protocols/acp.md) is a dedicated root with an immutable workspace binding and a bounded transcript. Prompt admission durably binds the generated task to the execution. EOF removes only the client. A cancellation notification targets that active task. The bridge advertises load and resume independently and omits explicit close. Native subagents remain provider-owned unless a supported control path says otherwise.
