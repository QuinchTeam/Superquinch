# Message routing and receipts

## Implemented contract

A trusted client supplies a sender ID, recipient ID and validated body. The client acts for both sessions under the OS owner's authority. The runtime assigns a unique message ID. The [coordinator](../../crates/orchestrator/src/coordinator.rs) snapshots envelopes in FIFO order at the next explicit `execute`. A message never starts a task on its own.

| Condition | Observable result |
| --- | --- |
| Unknown or terminal endpoint | Reject before mutating a queue |
| Either endpoint running | Reject with `InFlight` in the daemon. The offered batch stays fixed. |
| Different profile, self-send, sibling, independent root or indirect ancestor | Reject with `AccessDenied` |
| Direct parent and child in one profile | Continue only if the receiver advertises `NextTurn` |
| Unsupported capability | Reject with `UnsupportedMessages` |
| Eight pending messages | Reject the new envelope with `InboxFull`. Never evict older work. |
| Accepted send | Append `message_queued` and return the message ID |
| Successful receipt-capable turn with no receipt | Keep every offered message pending |
| Receipt naming an offered ID | Acknowledge that ID and its preceding FIFO prefix. Retain the suffix. |
| Receipt outside the offered batch | Fail the task and session. No message in that batch is acknowledged. |
| Native turn completes or confirms interruption | Record `message_unconfirmed` for every offered ID and remove the batch |
| Session closes with pending input | Record `message_unconfirmed` for each remaining ID and remove it from the inbox |

### What counts as delivery

The [synchronous port](../../crates/core/src/provider.rs) and built-in fake worker support a prefix receipt, exposed as `acknowledged_through`. A later turn may receive the unacknowledged suffix again. Acknowledgement proves the adapter reported acceptance. It cannot prove reasoning, downstream effects or durable consumption.

The [native host](../../apps/daemon/src/providers.rs) appends the offered bodies to the task instruction as a JSON array after an explicit untrusted-data warning. The model receives no authority from that warning or from text in the messages. Each compiled native adapter supports next-turn input, but none can confirm acceptance of individual envelopes. Even a successful `provider_completed` response leaves delivery unconfirmed. The owner checks the exact offered IDs and removes that batch to prevent automatic replay. A provider's retained conversation might still contain that input.

### Live controls

`session steer` sends an explicit operator instruction to a particular running task if the adapter currently permits it. It bypasses the inbox. A `steered` reply requires provider confirmation and creates no message ID or durable retry key. The host permits one outstanding request and one queued request per turn. Submission can fail if the queue is full or the turn ends. A lost reply leaves acceptance uncertain. Never resend steering automatically.

Tool approval uses a separate [one-use decision](../protocols/local.md#approval-watch-and-decision). Text in an inbox, provider response or steer cannot grant host permission.

### Event history

The event sequence orders facts within one runtime. Message IDs identify envelopes, and the receipt's task ID identifies the receiving turn. Events omit bodies. An example from two different points in the same timeline follows.

```jsonl
{"sequence":6,"type":"message_queued","message":1,"from":1,"to":2}
{"sequence":10,"type":"message_acknowledged","message":1,"task":1}
```

These numeric IDs belong to the temporary console. The daemon exposes UUIDs, `cursor` positions, and both route endpoints on message events. Its control mailbox is separate from recipient inboxes. Accepted commands run even if a caller drops the response.

The daemon persists the pending inbox with the enqueue event and a command receipt. Reusing the original [request key](../protocols/local.md#framing-and-retry) and body returns the original envelope ID. A new key or an in-process `send` creates new work. An uncertain turn becomes disconnected on restart and leaves delivery unconfirmed. Removing a message from the projection does not securely erase its prior database pages. Broadcast, cross-profile delivery, peer grants, independent retries and automatic background delivery remain planned.

## Planned broker extensions

- Scope IDs to the authenticated owner, project, profile and session. Derive the sender from the connection. Allow peer delivery only by an explicit, revocable grant. Resolve broadcast to a bounded recipient set and authorize each copy.
- Extend store-wide mutation keys with sender-scoped deduplication, stable correlation IDs, per-recipient sequence, enqueue time, expiry, attempt count and evidence type.
- Commit the acceptance event and outbox record together. Enforce per-message, per-recipient and aggregate byte limits. Issue expiring delivery leases. Preserve per-recipient order unless an explicit independent stream is authorized.
- Preserve the separation between next-turn delivery and steering. Add receipt evidence only for integrations that expose it. Persist the evidence before confirming a terminal delivery state.
- If the process dies after a write and before a receipt, record an uncertain outcome. Reconcile through the provider if possible. Retry only safe operations with a bounded policy. Exhausted or expired deliveries enter an inspectable failure state.
- Apply retention rules to message bodies, indexes and archived evidence. Prevent access across scopes even during retries, replay and diagnostic export.

Crash tests must cut the workflow before and after enqueue commit, lease acquisition, provider write and receipt commit. Check for duplicate visible effects and false acknowledgements at every cut.
