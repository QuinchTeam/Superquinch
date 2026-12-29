# Editor integration through ACP

**Planned for Phase 7.** Phase 1 runs a fake provider in process. It has no ACP endpoint,
background daemon, editor installation or registry entry. The evidence below comes from
official documentation reviewed on 2026-12-29. Editor interoperability still needs testing.

## Ownership

```mermaid
flowchart LR
    Editor["Editor (ACP client)"] <-->|"ACP v1 over stdio"| Bridge["Per-editor Superquinch bridge (ACP agent)"]
    Bridge <-->|"Private local IPC"| Daemon["Superquinch daemon"]
    Daemon --> Adapter["Provider adapter"]
    Adapter --> Harness["Local coding harness"]
```

The editor launches the bridge and owns its UI and open buffers. The daemon owns task
execution, policy, the event log and provider process lifetimes. A provider owns its
login, entitlements and native conversation state. An adapter speaking ACP downstream
acts as a **separate ACP client** with its own negotiation and request IDs. Never
forward one side's credentials, capabilities or approvals wholesale to the other.

Use an opaque editor session ID mapped to an authorized Superquinch session. Bind that
mapping to the local owner, workspace and profile. A native conversation ID, an
editor history entry or a matching working directory alone grants no access.

## Connection and turn rules

1. Follow the [ACP transport](https://agentclientprotocol.com/protocol/v1/transports).
   Exchange one UTF-8 JSON-RPC 2.0 message per line. Bound frame sizes and queues.
   Reserve stdout for ACP and send redacted diagnostics to stderr. Continue reading
   while requests are outstanding so approvals and cancellation cannot deadlock.
2. Complete [initialization](https://agentclientprotocol.com/protocol/v1/initialization)
   before opening a session. Select the requested major version if supported, otherwise
   return the highest supported major. The client should disconnect on incompatibility.
   Treat omitted optional capabilities as unavailable. Advertise only behavior the
   bridge and daemon can deliver. Use provider-managed sign-in when required.
3. For [session setup](https://agentclientprotocol.com/protocol/v1/session-setup),
   validate the supplied absolute `cwd` and any negotiated additional roots against
   trusted user policy. Recheck resolved paths at use. Root declarations alone cannot
   confine shell commands. ACP requires stdio MCP support. Before claiming conformance,
   implement policy-controlled MCP launches with approved executables, arguments and
   environments. Reject unauthorized servers and keep their secrets out of history.
4. Accept baseline text and resource links in `session/prompt`. A link grants no
   permission to fetch its target. Stream observed progress and tool events through
   `session/update`. Expose [child sessions](https://agentclientprotocol.com/protocol/v1/subagents)
   only when the editor advertises `subagents` and there is evidence of a child.
   Downstream ACP agents reveal support through an actual `subagent_update`.
5. Check daemon policy before asking the editor for
   [permission](https://agentclientprotocol.com/protocol/v1/tool-calls). Bind a
   decision to the owning session, turn, tool call and exact proposed action.
   Accept only a live, offered option ID. Start with one-time choices. Reject stale
   responses and deny actions if the approval channel disappears. A client decision
   cannot override a provider or organizational denial.
6. [Cancellation](https://agentclientprotocol.com/protocol/v1/prompt-turn) arrives
   as a `session/cancel` notification. Invalidate pending approvals, propagate
   cancellation and accept trailing updates. The ACP client answers outstanding
   permission requests with the cancelled outcome. Once work stops, finish the
   original prompt with stop reason `cancelled`. A notification alone proves
   neither completion nor rollback. Report unresolved process failure separately.

## Disconnect and recovery

An unexpected editor EOF detaches the bridge. The daemon may continue previously
authorized independent work under its budgets. Block actions that require absent
editor tools or approval. Recheck identity, roots and policy on every connection.
After a daemon restart, reconcile provider liveness before showing running work.
Never resubmit a prompt solely because the client lost its response.

Gate each optional operation independently under [ACP session setup](https://agentclientprotocol.com/protocol/v1/session-setup)
and [session listing](https://agentclientprotocol.com/protocol/v1/session-list).

| Method | Capability under `agentCapabilities` | Required behavior |
| --- | --- | --- |
| `session/list` | `sessionCapabilities.list` | Filter by authorization before pagination. Honor the optional directory filter. |
| `session/load` | `loadSession` | Replay the full user-visible conversation through updates before replying. Offer only with reliable replay. |
| `session/resume` | `sessionCapabilities.resume` | Restore context without replaying history. |
| `session/close` | `sessionCapabilities.close` | Cancel active session work and release resources idempotently. Treat explicit close differently from EOF. |

## Editor and distribution checks

- **[Zed](https://zed.dev/docs/ai/external-agents)**. Start with Add Custom Agent.
  Configure `agent_servers` with `type` set to `custom`, an absolute command path,
  arguments and a minimal environment. Test thread import and reopen separately.
- **[JetBrains AI Assistant](https://www.jetbrains.com/help/ai-assistant/acp.html)**.
  Test `agent_servers` in `~/.jetbrains/acp.json` and managed installation policies.
  The guide excludes WSL and enables custom MCP forwarding by default. Explicitly
  review forwarded servers in both editors.
- **[ACP Registry](https://github.com/agentclientprotocol/registry/blob/main/CONTRIBUTING.md)**.
  Prepare a matching ID directory, schema-validated `agent.json`, numeric semantic
  version, license URL and monochrome 16×16 SVG. Pin versioned release archives,
  commands and SHA-256 checksums. The current [authentication rules](https://github.com/agentclientprotocol/registry/blob/main/AUTHENTICATION.md)
  require agent or terminal authentication. Resolve eligibility for provider-managed
  sign-in before submitting. Never advertise a fictitious login. Keep custom installation
  available if the registry requirements remain unmet.

## Acceptance tests

Drive the bridge with a scripted duplex client and fake provider. Cover fragmented
frames, invalid versions, omitted capabilities, restricted roots, rejected MCP launches,
cross-profile session IDs, out-of-order responses and a slow reader. Race cancellation
against permission and tool completion. Assert one terminal response per accepted prompt
and no action after denial. Disconnect during work, reconnect through both history paths
and compare ordered events without executing the task twice. Record editor builds and
negotiated capabilities in separate Zed and JetBrains smoke tests before claiming support.
