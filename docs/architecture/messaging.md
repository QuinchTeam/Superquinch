# Message routing and receipts

## Implemented contract

A trusted client supplies a sender ID, recipient ID and validated body. The runtime assigns a unique message ID. The [provider port](../../crates/core/src/provider.rs) passes immutable envelopes in FIFO order at the next explicit `execute`. A message never starts a task on its own.

| Condition | Observable result |
| --- | --- |
| Unknown or terminal endpoint | Reject before mutating a queue |
| Different profile, self-send, sibling, independent root or indirect ancestor | Reject with `AccessDenied` |
| Direct parent and child in one profile | Continue only if the receiver advertises `NextTurn` |
| Unsupported capability | Reject with `UnsupportedMessages` |
| Eight pending messages | Reject the new envelope with `InboxFull`. Never evict older work. |
| Accepted send | Append `message_queued` and return the message ID |
| Successful turn with no receipt | Keep every offered message pending |
| Receipt naming an offered ID | Acknowledge that ID and its preceding FIFO prefix. Retain the suffix. |
| Receipt outside the offered batch | Fail the task and session. No message in that batch is acknowledged. |
| Session closes with pending input | Record `message_unconfirmed` for each remaining ID. Discard bodies. |

The runtime can present an unacknowledged message more than once. An acknowledgement proves the adapter reported acceptance. It cannot prove reasoning, downstream effects or durable consumption. A successful turn, OS pipe write or return code is insufficient evidence.

The event sequence orders facts within one runtime. Message IDs identify envelopes, and the receipt's task ID identifies the receiving turn. Events omit bodies. An example from two different points in the same timeline follows.

```jsonl
{"sequence":5,"type":"message_queued","message":1,"from":1,"to":2}
{"sequence":9,"type":"message_acknowledged","message":1,"task":1}
```

The control mailbox is separate from recipient inboxes. Accepted commands run even if a caller drops the response. A retry of `send` allocates a new envelope. There is no persistence, broadcast, peer grant, background delivery or duplicate-send protection in this slice.

## Planned durable broker

- Scope IDs to the authenticated owner, project, profile and session. Derive the sender from the connection. Allow peer delivery only by an explicit, revocable grant. Resolve broadcast to a bounded recipient set and authorize each copy.
- Add a caller-supplied idempotency key scoped to the sender, stable correlation ID, per-recipient sequence, enqueue time, expiry, attempt count and evidence type. Reject reuse of an idempotency key with a different payload.
- Commit the acceptance event and outbox record together. Enforce per-message, per-recipient and aggregate byte limits. Issue expiring delivery leases. Preserve per-recipient order unless an explicit independent stream is authorized.
- Negotiate next-turn delivery separately from steering. Mid-turn input can interrupt or change the current task. Require explicit steering intent. Persist receipt evidence before confirming a terminal delivery state.
- If the process dies after a write and before a receipt, record an uncertain outcome. Reconcile through the provider if possible. Retry only safe operations with a bounded policy. Exhausted or expired deliveries enter an inspectable failure state.
- Apply retention rules to message bodies, indexes and archived evidence. Prevent access across scopes even during retries, replay and diagnostic export.

Crash tests must cut the workflow before and after enqueue commit, lease acquisition, provider write and receipt commit. Check for duplicate visible effects and false acknowledgements at every cut.
