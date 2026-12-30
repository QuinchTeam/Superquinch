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

## Connection and single-session turns

1. The [ACP transport](https://agentclientprotocol.com/protocol/v1/transports) uses newline-delimited UTF-8 JSON-RPC 2.0. The [server](../../crates/acp/src/server.rs) reserves stdout for protocol frames. It limits frames to 64 KiB, active operations to 16 and open sessions to 256 per connection. Use unique request IDs. Reconnect after 16,384 accepted IDs. The bounded output channel and ten-second write deadline protect other clients from a blocked reader.
2. Complete [initialization](https://agentclientprotocol.com/protocol/v1/initialization) once. A positive requested major receives version 1. Disconnect if incompatible. Sign in independently through the approved harness.
3. For [session setup](https://agentclientprotocol.com/protocol/v1/session-setup), supply the exact approved absolute `cwd` and `mcpServers` array. Additional roots and nonempty server environments are denied. Stdio server selectors must match [private MCP policy](mcp.md) exactly. An empty array needs no MCP policy.
4. Submit one active prompt per open session. Text and labeled resource links fit a combined 4,096 UTF-8 bytes. Links become inert text. The bridge never fetches them or invokes editor file and terminal APIs. The fake counts the input. An explicit `/mcp notes {"text":"checkpoint"}` requests the selected tool with a fresh authorization check.
5. The bridge reads observed activity and emits `session/update` with metadata or a marked text observation. Clients declaring [subagents](https://agentclientprotocol.com/protocol/v1/subagents) can see native child IDs and reported status. Others see a parent-level status without the ID. Current adapters cannot prove all relationships and roots required for `subagent_update`. Final output may be split into text chunks. Token-level streaming and progress percentages remain unavailable.
6. A live approval listener registers before dispatch. For a [permission request](https://agentclientprotocol.com/protocol/v1/tool-calls), inspect the exact arguments. Only the offered one-time selection on the outstanding request can authorize it. The bridge waits up to 25 seconds within the daemon's 30-second window. Missing, ambiguous and late decisions cannot grant an action. Policy, task, operation digest and approval identity remain mandatory.
7. Send [cancellation](https://agentclientprotocol.com/protocol/v1/prompt-turn) as a `session/cancel` notification. The bridge withdraws pending consent and requests interruption only for its own active task. Expect trailing updates. The prompt ends with a stop reason or an error. Inspect an unknown external outcome before continuing. Cancellation cannot roll back external effects.

## Team threads

Add `--team review` to the launch arguments to select the [two-role example](../providers/zed.md#run-a-team). The owner installs [teams.json](../../examples/editor-team.json) in the private daemon directory, outside repositories. Use an owner-only file as for [providers.json](../providers/setup.md#bind-a-profile). Omitting `--team` leaves single-session behavior unchanged. No prompt can select a team or change its policy.

- Define up to 16 teams, each unique by `repository` and `name`. Use 2–4 ordered roles. Each needs a unique `label`, a registered `profile` in the approved workspace and a nonblank `brief` of at most 512 UTF-8 bytes. Names are 1–64 ASCII letters, digits, hyphens or underscores. The first profile must match `--profile`. Multiple roles may use the same profile.
- Set `parallel` from 1 to the role count and `elapsed_ms` from 1 to 300,000. Each role gets one scheduled attempt. At most two roles run concurrently per profile and at most one native role runs in the shared workspace. An all-fake plan has zero token and cost ceilings. **Use `allow_unmetered: false` for the offline example.**
- Every role receives its brief, two line feeds and the complete objective. Each combined input must fit 4,096 UTF-8 bytes. Explicitly authorize every destination. A native role requires `allow_unmetered: true` because its cost and token ceiling cannot be guaranteed. The role must have interactive approvals disabled. Incoming permission requests are denied. Providers can still have their own execution policies. Use only trusted, isolated projects.
- Send an empty `mcpServers` list. Team threads refuse `/mcp` operations, memory bindings, peer grants, regular assignments and child creation. Each role gets its own root session and may retain native history. No role's output is included in another role's prompt.

The lead UUID is the only editor-visible session. The owner can inspect every role in the dashboard or with `plan show ID`. The [bridge](../../apps/cli/src/bridge/team.rs) reports the plan ID, changed status snapshots and labeled results in policy order. Short-lived states may not appear. A final `end_turn` ends the report. Check each role for actual success, failure or uncertainty. Explicit cancellation targets that plan and waits for settlement. Detaching preserves accepted work. Reloading returns the latest snapshot without another dispatch.

The owner can [pause new attempts](../architecture/scheduling.md#pause-and-resume) from another client. The bridge reports a hold alongside the current role states. Reloading shows any completed reports and remaining roles. Only the local owner controls scheduling. No ACP pause extension or provider process suspension is advertised.

Each prompt consumes one of **16 plan slots per store**, shared with CLI plans and retained across restarts. Each new team also consumes one of the 64 session slots for every role. Capacity errors use `-31004`. Reopening cannot free slots. If a role closes or its outcome becomes uncertain, old results remain available under current policy. Review effects and start a new team thread before requesting new work. See [ADR 0014](../decisions/0014-editor-teams.md).

## Disconnect and recovery

EOF detaches this client. Accepted work stays with the daemon. A lost approval listener cannot authorize new actions. On restart, each unsettled reservation becomes disconnected exactly once. Reconnect with the same profile, root and tool selection. A new ACP prompt is a new request, even with the same text. Never repeat a prompt merely because its reply was lost.

The [local RPC](local.md) stores up to 64 turns per single-session thread, including prompt text and explicit MCP arguments in plaintext. Each single-session turn refers to one task receipt. Each team objective refers to a durable plan. A running, cancelled, failed or uncertain attempt gets an explicit marker. Live notices and approval UI are transient. Recovery never repeats tool calls.

| Method | Capability | Behavior |
| --- | --- | --- |
| [session/list](https://agentclientprotocol.com/protocol/v1/session-list) | `sessionCapabilities.list` | Filter by current policy before paging, up to 16 IDs. A matching ID still needs opening. |
| `session/load` | `loadSession` | Recheck policy and replay visible text in order before returning. |
| `session/resume` | `sessionCapabilities.resume` | Reattach without replay. |
| `session/close` | Unadvertised | Unsupported. Use the CLI to cancel a session between turns. |

## Verification and distribution

Run `cargo test --locked -p superquinch-acp -p superquinch-mcp`. On Unix run `cargo test --locked -p superquinch-cli --test daemon ide::` and `python3 examples/ide_contract.py target/debug/superquinch` after building the CLI. See [testing](../testing/strategy.md) and [ADR 0010](../decisions/0010-editor-bridge.md).

Distribution uses manual configuration. Before a [registry submission](https://github.com/agentclientprotocol/registry/blob/main/CONTRIBUTING.md), confirm [authentication eligibility](https://github.com/agentclientprotocol/registry/blob/main/AUTHENTICATION.md) for provider-managed sign-in. The server advertises no embedded authentication method.
