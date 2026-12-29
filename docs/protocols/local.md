# Local daemon protocol v1

The CLI and daemon ship in the same executable. This is an experimental, same-user subset of [JSON-RPC 2.0](https://www.jsonrpc.org/specification). Its contract is defined in [protocol](../../crates/protocol/src/lib.rs) and [wire fixtures](../../crates/protocol/tests/fixtures/). It is separate from the [in-process console](console.md) and the [planned ACP bridge](acp.md).

## Try a restart

From the repository root on Linux or macOS, run the following. Only [this example script](../../examples/daemon.sh) needs Bash and jq. It creates and prints a new private temporary directory, starts a daemon, queues a parent’s message, assigns child work and stops the service. It checks both delivery and persisted output through two restarts. The final daemon stops. The example directory remains available for inspection.

```sh
cargo build --locked -p superquinch-cli
bash examples/daemon.sh
```

The built-in fake returns `words=3 lines=1 bytes=18` for the supplied text. The acknowledged message ID must match the queued envelope. Each execution receipt can be read without repeating the turn.

## Startup and state

Use `superquinch daemon start` for an independent process or `superquinch daemon run` for foreground logs. The launcher waits for an authenticated status response with its child's PID. A duplicate start fails. A failed launcher can signal only its own retained child. There is no service installer or automatic launch at login.

Use the same global `--data-dir ABSOLUTE_PATH` on each command to select an isolated store. The directory must be private, local and outside untrusted workspaces. The application validates filesystem protections. It cannot determine whether the operator trusts the directory. Keep paths short on macOS. Use canonical paths without symlink components. On Windows choose a new leaf under an existing trusted local directory.

| System | Default directory | Endpoint |
| --- | --- | --- |
| Linux | Absolute `$XDG_STATE_HOME/superquinch` or `~/.local/state/superquinch` | `rpc.sock` in that directory. Requires procfs. |
| macOS | `~/Library/Application Support/superquinch` | `rpc.sock` under the platform socket path limit |
| Windows | `%LOCALAPPDATA%\superquinch` | Local named pipe bound to user and directory identity |

The listener is exclusive per state directory. Every authorized local client acts as the owner of **all** profiles in that store. A UUID identifies work and conveys no authority. Do not give a model access to the endpoint or the CLI under your OS account.

The daemon persists plaintext in `state.sqlite3` with SQLite-managed sidecars. There is no automatic expiration or per-record deletion. Use non-sensitive input. Store limits apply across restarts. To retire a store, stop its daemon, confirm the exact private directory, then archive or remove only your own dedicated data according to local policy. Never delete a live WAL or copy just a live database file. See [threat model](../security/threat-model.md).

## CLI and methods

Run `superquinch --help` and each command's `--help` for arguments. Success with `--json` prints the result object to stdout. RPC errors exit unsuccessfully with a code and message on stderr. Clap may report command syntax errors before an RPC exists.

Every RPC method below has the literal prefix `v1/`. Parameters are JSON objects. Each row marked **key** requires a UUID field named `key`. The CLI creates one by default. For scripts, generate and save one UUID per logical mutation and pass `--key UUID` when making the first call and any retry.

| CLI after `superquinch` | Method | Parameters | Result |
| --- | --- | --- | --- |
| `daemon start` or `daemon run` | Local launch | No RPC invocation for creation | Status after readiness or foreground process |
| `daemon status` | `daemon.status` | `{}` | Live PID, session and profile counts, last cursor |
| `daemon stop` | `daemon.stop` | `{}` | `stopping` after admission closes, queued work drains and the store closes |
| `profile register NAME [--provider fake]` | `profile.register` | **key**, profile, provider | Registered profile |
| `profile list` | `profile.list` | `{}` | Local labels and fake adapter name |
| `session create PROFILE [--parent ID]` | `session.create` | **key**, profile, optional parent | Session UUID |
| `session list` | `session.list` | `{}` | Sessions, parents, states, assignment IDs and queue sizes |
| `session cancel ID` | `session.cancel` | **key**, session | Cancelled subtree. Repeat cancellation is safe. Other terminal states reject direct cancellation. |
| `session history [ID] [--after N] [--limit N]` | `session.history` | Optional session, after, limit | Events, next cursor and current head |
| `message send FROM TO BODY` | `message.send` | **key**, from, to, body | Envelope UUID, queued only |
| `task assign SESSION INSTRUCTION` | `task.assign` | **key**, session, instruction | Task UUID |
| `task execute SESSION TASK` | `task.execute` | **key**, session, task | Output and optional acknowledged prefix, or a recorded error |
| `task result TASK` | `task.result` | task | Previously committed execution outcome |

Only the fake instructions `count` and `report` are supported. Both require messages. A rejected turn can close the session and cancel descendants. The fake's report may contain user text and runtime-local sender labels. Address subsequent commands using the returned UUIDs. One turn runs at a time. Cancellation operates between turns.

## Framing and retry

Open one authenticated stream for one request. Write compact UTF-8 JSON followed by LF, up to 65,536 bytes excluding LF. A partial frame, invalid UTF-8, timeout or overrun closes that connection. Only individual requests are supported. The server never dispatches notifications as commands and sends no notification response. Arrays and batches are unsupported. The client reads one frame, checks its correlation ID and closes. On Windows the server allows a bounded interval for the peer to consume the final write.

```json
{"jsonrpc":"2.0","id":7,"method":"v1/session.create","params":{"key":"11111111-1111-4111-8111-111111111111","profile":"local","parent":null}}
```

```json
{"jsonrpc":"2.0","id":7,"result":{"type":"created","session":"c081cd28-61ff-4d67-af3f-b6ea658dfa0a"}}
```

The request ID can be an unsigned 64-bit integer or 1–64 UTF-8 bytes of non-control text. It correlates one transport response. The mutation key identifies one accepted command within the store across connections and restarts. The server hashes a canonical typed request and stores the digest with its receipt. Retrying the same request returns the committed outcome under the new transport ID. Reuse with different parameters fails. A policy rejection before admission leaves the key unused. A lost reply does not revoke admission. Retry an uncertain mutation with its original key. A new key can create new work.

Start history at `after=0`. The limit is 1–128, with a CLI default of 128. The cursor is exclusive. Use `next` until it reaches `head`. A filtered page scans at most 1,024 rows, so `next` may advance with zero matches. Events omit input and output bodies. They cover profile binding, session creation and transitions, assignment and outcome, message enqueue and receipt, unconfirmed delivery and sanitized failures. They cannot reconstruct deleted inputs or prove that any process is alive.

## Errors and recovery

| Code | Meaning and response |
| --- | --- |
| -32700, -32600, -32601, -32602 | Check JSON, request shape, method and arguments, respectively |
| -32603 | Internal failure. Check the owner, reconnect and retry with the original mutation key |
| -32001 | Use a compatible protocol version |
| -32002, -32003, -32004 | Check references, existing profile name or current assignment |
| -32005, -32006, -32007 | Route denied, budget reached or capability unavailable |
| -32008 | Worker failed. Check instructions, offered messages and the session history |
| -32009 | Owner unavailable for this operation |
| -32010 | Key belongs to a different request. Inspect prior work before deciding on a new request |
| -32011 | Unresolved execution found at restart. Review the uncertain outcome before assigning any new work |
| -32090 to -32094 | Client-side connection, deadline, response, directory or startup failure |

After a crash use `daemon start`, then inspect `session list`, `session history` and `task result`. For startup diagnostics run `daemon run` in the foreground. The daemon never replays an unresolved execution or signals a persisted PID. A restarted owner keeps pending assignments and unoffered messages. For an uncertain turn it records a disconnected task and session, leaves queued input unconfirmed and cancels descendants. See [the commit and recovery decision](../decisions/0005-local-daemon.md).
