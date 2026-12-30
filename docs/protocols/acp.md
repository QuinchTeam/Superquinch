# Editor integration through ACP

**Experimental.** Start the [local daemon](local.md) and approve a profile and root. The editor starts `superquinch --data-dir /absolute/store acp --profile dev --repository demo`. Follow [Zed setup](../providers/zed.md) or the [JetBrains guide](../providers/jetbrains.md). References reviewed 2026-12-30. No registry installation is required.

## Ownership

```mermaid
flowchart LR
    Editor["Editor client"] <-->|"ACP v1 stdio"| Bridge["Disposable ACP agent"]
    Bridge <-->|"Authenticated local IPC"| Daemon["Superquinch daemon"]
    Daemon --> Adapter["Provider adapter"]
    Adapter --> Harness["Coding harness"]
    Daemon --> Gate["Approved local MCP operation"]
```

The daemon owns policy, tasks, processes and recovery. A harness owns its login and native conversation. Downstream ACP uses separate negotiation and request IDs. The local session UUID identifies one editor thread. It binds the local owner, profile, canonical project, workspace policy digest and selected MCP tool digests. Only a root session created for the editor can be opened here. A native conversation ID or matching directory alone grants no access. The [daemon](../../apps/daemon/src/projection/editor.rs) rejects regular assignments, child creation and peer grants for these sessions.

## Connection and turn rules

1. The [ACP transport](https://agentclientprotocol.com/protocol/v1/transports) uses newline-delimited UTF-8 JSON-RPC 2.0. The [server](../../crates/acp/src/server.rs) reserves stdout for protocol frames. It limits frames to 64 KiB, active operations to 16 and open sessions to 256 per connection. Use unique request IDs. Reconnect after 16,384 accepted IDs. The bounded output channel and ten-second write deadline protect other clients from a blocked reader.
2. Complete [initialization](https://agentclientprotocol.com/protocol/v1/initialization) once. A positive requested major receives version 1. Disconnect if incompatible. Sign in independently through the approved harness.
3. For [session setup](https://agentclientprotocol.com/protocol/v1/session-setup), supply the exact approved absolute `cwd` and `mcpServers` array. Additional roots and nonempty server environments are denied. Stdio server selectors must match [private MCP policy](mcp.md) exactly. An empty array needs no MCP policy.
4. Submit one active prompt per open session. Text and labeled resource links fit a combined 4,096 UTF-8 bytes. Links become inert text. The bridge never fetches them or invokes editor file and terminal APIs. The fake counts the input. An explicit `/mcp notes {"text":"checkpoint"}` requests the selected tool with a fresh authorization check.
5. The bridge reads observed activity and emits `session/update` with metadata or a marked text observation. Clients declaring [subagents](https://agentclientprotocol.com/protocol/v1/subagents) can see native child IDs and reported status. Others see a parent-level status without the ID. Current adapters cannot prove all relationships and roots required for `subagent_update`. Final output may be split into text chunks. Token-level streaming and progress percentages remain unavailable.
6. A live approval listener registers before dispatch. For a [permission request](https://agentclientprotocol.com/protocol/v1/tool-calls), inspect the exact arguments. Only the offered one-time selection on the outstanding request can authorize it. The bridge waits up to 25 seconds within the daemon's 30-second window. Missing, ambiguous and late decisions cannot grant an action. Policy, task, operation digest and approval identity remain mandatory.
7. Send [cancellation](https://agentclientprotocol.com/protocol/v1/prompt-turn) as a `session/cancel` notification. The bridge withdraws pending consent and requests interruption only for its own active task. Expect trailing updates. The prompt ends with a stop reason or an error. Inspect an unknown external outcome before continuing. Cancellation cannot roll back external effects.

## Disconnect and recovery

EOF detaches this client. Accepted work stays with the daemon. A lost approval listener cannot authorize new actions. On restart, each unsettled reservation becomes disconnected exactly once. Reconnect with the same profile, root and tool selection. A new ACP prompt is a new request, even with the same text. Never repeat a prompt merely because its reply was lost.

The [local RPC](local.md) stores up to 64 turns per thread, including prompt text and explicit MCP arguments in plaintext. Each turn refers to one task receipt. A running, cancelled, failed or uncertain attempt gets an explicit marker. Live notices and approval UI are transient. Recovery never repeats tool calls.

| Method | Capability | Behavior |
| --- | --- | --- |
| [session/list](https://agentclientprotocol.com/protocol/v1/session-list) | `sessionCapabilities.list` | Filter by current policy before paging, up to 16 IDs. A matching ID still needs opening. |
| `session/load` | `loadSession` | Recheck policy and replay visible text in order before returning. |
| `session/resume` | `sessionCapabilities.resume` | Reattach without replay. |
| `session/close` | Unadvertised | Unsupported. Use the CLI to cancel a session between turns. |

## Verification and distribution

Run `cargo test --locked -p superquinch-acp -p superquinch-mcp`. On Unix run `cargo test --locked -p superquinch-cli --test daemon ide::` and `python3 examples/ide_contract.py target/debug/superquinch` after building the CLI. See [testing](../testing/strategy.md) and [ADR 0010](../decisions/0010-editor-bridge.md).

Distribution uses manual configuration. Before a [registry submission](https://github.com/agentclientprotocol/registry/blob/main/CONTRIBUTING.md), confirm [authentication eligibility](https://github.com/agentclientprotocol/registry/blob/main/AUTHENTICATION.md) for provider-managed sign-in. The server advertises no embedded authentication method.
