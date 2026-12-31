# Message routing and receipts

The [coordinator](../../crates/orchestrator/src/coordinator/routing.rs) owns routing policy, queues and delivery leases. The [daemon](../../apps/daemon/src/projection/messages.rs) authenticates the local OS account through IPC, resolves opaque session IDs and commits queue changes, delivery metadata, events and the command receipt together. A message alone never starts a turn.

## Who can send

An authenticated operator acts for sessions in the local store and explicitly selects the source. Every process running as that OS user is inside this trust boundary. For a plan that forwards a dependency result, the owner derives the source from the recorded predecessor assignment. Text in a tool response, prompt or envelope cannot select a sender, grant permission or bypass the route check. See the [threat model](../security/threat-model.md).

| Route | Authorization |
| --- | --- |
| Direct parent and child in the same profile | Built in, in both directions |
| Other distinct sessions in one profile | A live directed grant from the sender to the recipient |
| Different profiles | A live directed grant with explicit `--cross-profile` approval |
| Self, unknown or terminal endpoint | Denied |
| Recipient without `NextTurn` support | Denied even with a grant |

The operator can hold 128 peer grants. The cross-profile flag must match the actual relationship. Granting the reverse direction requires a separate decision. Renewal before expiry changes the route deadline. An expired or revoked grant cannot restore withdrawn messages. Family routes cannot be replaced or withdrawn through the peer grant API.

For example, let `$LEAD` and `$PEER` be independent sessions in one profile and `$CHILD` a direct child of the lead. Use the UUIDs from `superquinch session list`. The broadcast response gives one message ID per recipient, in argument order.

```sh
superquinch message grant "$LEAD" "$PEER" --ttl 600
superquinch message grants
superquinch message broadcast "$LEAD" --to "$PEER" --to "$CHILD" --ttl 300 "Review the parser contract"
superquinch message status "$MESSAGE"
superquinch message revoke "$LEAD" "$PEER"
```

Grant and broadcast lifetimes are 1–86,400 seconds, defaulting to one hour. A daemon `message send` queues one copy with a one-hour lifetime. The in-process console retains untimed direct family sends. Avoid secrets in arguments and bodies.

## Desktop updates

A [desktop post](../protocols/local.md#desktop-chat-and-service-rpc) can come from an authenticated user or from a bounded, user-authorized [delegation round](../decisions/0017-worker-delegation.md). It uses a per-member FIFO in the daemon. It has different delivery evidence from a peer envelope. The daemon accepts the complete recipient set or rejects the whole post. An unavailable member, duplicate recipient or full queue cannot leave a partial team. An idle session gets a turn when capacity permits. An active session finishes before the follow-up. This path never sends a native steer request.

A commit records each post and intended recipient. A live queue entry projects as `queued`. The checkpoint stores that pending slot as `unsent`. This preserves the operator's words without granting a future daemon authority to spend. A dispatch records the exact post offset, room, member and issued task. Replay ties that event to the execution request and rejects swapped slots even if both belong to the same session. Withdrawal is per recipient and never revokes an already dispatched task.

Window closure does not stop the service. Service loss, termination of a member or exhaustion of a dispatch limit can leave an undispatched slot unsent. An accepted but unresolved execution uses ordinary disconnected recovery. Inspect its receipt before deciding to retry. The app only restores a draft on request.

Workers receive their own briefs. The daemon never forwards the entire transcript automatically. An approved lead can include context in a brief and receive a bounded batch of reports. Each assignment is a separate post, so a later refusal can leave an admitted subset. Manual handoffs keep the brief local until the user copies it. The user chooses which text to send back. A queue write establishes neither consumption nor access to a particular subscription. Live review authority expires on service loss.

## Atomic admission and backpressure

Every broadcast has 1–16 distinct recipients. The owner checks every route, the validity window, each inbox and the lifetime budget before making any change. One denied route or full inbox rejects all copies. Each inbox holds eight envelopes including leased input. Bodies must contain non-whitespace text and fit in 4,096 UTF-8 bytes. At most 64 sessions can retain 2 MiB of raw message bodies together. The store issues at most 1,024 message IDs over its lifetime.

Each copy has a distinct ID and increasing store-wide sequence. Copies from a broadcast share a request key for correlation. The daemon fingerprints mutation parameters. After losing a reply, retry with the original key and parameters to retrieve the original outcome. Changed parameters under the same key are rejected. A new key creates new work. See the [wire contract](../protocols/local.md).

## Offers, expiry and receipts

`begin_at` checks the assignment and concurrency limit, reaps expired input and leases the exact FIFO prefix to one task. The owner persists that reservation before dispatch. Either endpoint may be running when a later copy arrives. It joins the tail and cannot appear in the running task's receipt. `queued_routes()` includes both leased and waiting copies. `lease(message)` identifies the current task, if any.

Deadlines are exclusive Unix seconds. The daemon uses `next_expiry()` to wake for the earliest grant or message, including leased messages. `expire(now)` removes expired, unleased copies. Closing a peer sender or revoking its grant withdraws the affected queue entries. A leased copy stays in the immutable batch. Expiry or revocation marks it ineligible for a future offer and removes it from the timer. A provider may already have seen the input, so no operation promises recall.

| Evidence | Outcome |
| --- | --- |
| Enqueue succeeds | `queued`, awaiting an assignment |
| Assignment starts | `leased` to one task, attempt count advances |
| Explicit receipt naming an offered ID | `acknowledged` for the prefix through that ID, inclusive |
| Receipt-capable result with no receipt or only a partial one | Return the eligible suffix to the queue in order. Evict withdrawn copies with the first observed reason. |
| Receipt naming a late, foreign or unknown ID | Fail the turn and session without acknowledging any copy |
| Offer ends through native completion or confirmed interruption | Mark the exact offered batch `unconfirmed`. Keep later messages queued. |
| Queued copy expires or loses authorization | `expired` or `revoked`, with no receipt |
| Recipient closes or restart discovers a lost attempt | `unconfirmed` for unresolved input. Never infer process liveness or automatically retry an uncertain effect. |

The [fake provider](../../adapters/fake) returns explicit prefix receipts. A receipt proves that the adapter reported acceptance. It cannot prove downstream effects. The [native host](../../apps/daemon/src/providers.rs) appends message bodies as untrusted JSON data. Current native adapters cannot attest to individual copy acceptance. Provider-managed history may retain that data even after the local queue is drained.

Only a proven safe, unstarted reservation can use `release_unstarted`. It records a failed task, releases eligible copies and returns the session to idle. A bounded [scheduler](orchestration.md) retry must allocate a fresh task ID. A stale assignment, completed task or disconnected attempt cannot release another task's lease.

The owner can use `withdraw(id)` to retire a plan's forwarded input when a safe retry expires or is cancelled. This records one `revoked` copy and leaves other recipients, messages and grants intact. The operation rejects a leased copy. `queued_expiry(id)` exposes the original deadline of each live timed copy for checkpoint validation, including offers awaiting an outcome.

## Observation and recovery

`message status` exposes the route, correlation key, sequence, deadline, state, latest task and offer count. Events contain IDs and outcomes without bodies. Pre-upgrade records can have unknown delivery evidence. Old running checkpoints allowed no late writes, so their entire inbox belonged to the pending task. Recovery validates ordered prefixes, task ownership, grant scope and expiry metadata before reconciling interrupted attempts. Removing input from the active projection does not securely erase previous SQLite pages.

Steering and [tool approval](../protocols/local.md#approval-watch-and-decision) use separate channels. A confirmed `session steer` has no durable message ID or replay key. Never automatically resend it after transport loss.

The [routing suite](../../crates/orchestrator/tests/routing.rs) exercises atomic rejection, grant renewal and revocation, saturation, late receipts, restart, legacy checkpoints and deterministic interleavings. Per-application principals within one OS account, provider-side recall and secure archive erasure remain outside this contract.
