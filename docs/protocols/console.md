# Local development console

`superquinch console` owns a fresh fake runtime. It accepts UTF-8 JSON objects, one per input line, and flushes one JSON response per successful command. This format is experimental, single-user and process-local. It has no sockets, replay, authentication, shell expansion, JSON-RPC or ACP compatibility.

Each input line may occupy at most 8,192 bytes including its line ending. Unknown operations, extra fields, zero IDs, malformed input and policy violations fail closed. Errors go to stderr with a line number where available. The CLI attempts shutdown and exits unsuccessfully. It preserves any earlier stdout responses. Do not retry a whole sequence against a live owner after an uncertain operation.

Use [the executable example](../../examples/console.jsonl) for the exact command spelling. Methods use a string `op` field plus the following fields.

| Operation | Additional fields | Result |
| --- | --- | --- |
| `register` | `profile` | A separate fake instance and its capabilities. Labels accept 1–64 ASCII letters, digits, hyphens and underscores. |
| `create` | `profile`, optional `parent` | New `session` ID in the registered profile |
| `list` | None | Session views, including terminal sessions |
| `send` | `from`, `to`, `body` | `queued` message ID. Only direct parent/child routes in one profile are authorized. |
| `assign` | `session`, `instruction` | Reserved `task` ID |
| `execute` | `session`, `task` | `output` and optional `acknowledged_through` message ID |
| `cancel` | `session` | Idempotent cancellation request for the subtree. Use a snapshot to inspect the resulting state. |
| `snapshot` | None | Profile capabilities, sessions and ordered metadata events |
| `stop` | None | Final snapshot and `stopped` flag. EOF has the same effect. |

Session, task and message IDs are positive numbers with separate counters. They are valid only for this console run. Use the returned values. A profile is a local label, never a credential. Any writer to stdin acts as the trusted runtime owner.

Both fake instructions require at least one offered message. `count` totals Unicode whitespace-delimited words, Rust text lines and UTF-8 bytes across messages. `report` combines messages in order with sender labels. Combined output must fit 4,096 bytes. Empty input, oversized reports or an unsupported instruction fail the turn. A report can contain the supplied text. Do not use real secrets.

For task, message and memory limits, see [orchestration](../architecture/orchestration.md). The CLI integration tests execute the checked-in example and compare explicit stop with EOF.
