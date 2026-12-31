# Coding harness capability matrix

**Upstream evidence reviewed 2026-12-29. Desktop delegation and settings reviewed 2026-12-31.**
The ratings below describe upstream interfaces. For Superquinch, see the
[enabled subset and pinned versions](setup.md#check-the-integration-boundary)
and [desktop runtime reports](desktop-evidence.md#what-the-desktop-shows).
No authenticated turn, paid call or live account isolation test was performed.

The [desktop](../desktop.md) registers one automated profile each for
[Codex](codex.md#desktop-sign-in) and [Antigravity](antigravity.md#desktop-sign-in).
It separately opens up to eight individually configured
[Claude Code accounts](claude.md#desktop-subscriptions) in native terminals.
These accounts receive only user-operated handoffs. A Codex lead can assign
work to Codex and Antigravity sessions and review their reports. The [team
protocol](../decisions/0017-worker-delegation.md) has offline test coverage.
The separate CLI Claude print integration requires an operator-provisioned
API key. The desktop can request selected provider settings and display
reported values. Observed native children cannot be addressed as members.

## How to read the ratings

- **Supported** means the named interface documents the operation or advertises
  it in negotiation. Check local capabilities and policy before enabling it.
- **Partially supported** means only a subset of the requested guarantee is
  available, or an additional interface or control is needed.
- **Unsupported** means the specified interface explicitly excludes the operation.
- **Unverified** means the evidence does not establish a usable contract.
  Keep this capability disabled.

The columns cover [Codex App Server](https://developers.openai.com/codex/app-server/)
with optional [Codex hooks](https://developers.openai.com/codex/hooks/),
[Claude Code](https://code.claude.com/docs/en/headless) with the
[TypeScript Agent SDK](https://code.claude.com/docs/en/agent-sdk/typescript)
and [Claude hooks](https://code.claude.com/docs/en/hooks), and
[Antigravity ACP](https://antigravity.google/docs/ide/extensions/acp/) with
[headless CLI](https://antigravity.google/docs/cli/headless/) evidence where
specified. A feature on one surface does not imply parity on the others.

| Capability | Codex | Claude Code | Antigravity |
| --- | --- | --- | --- |
| Provider-managed authentication | Supported | Supported | Supported |
| Concurrent, independently signed-in profiles | Partially supported | Partially supported | Unverified |
| Session creation | Supported | Supported | Supported |
| Discovery of saved sessions | Supported | Supported via SDK | Supported for CLI sessions |
| Resume by native ID | Supported | Supported | Supported |
| Session persistence | Supported | Supported | Supported |
| Streaming events | Supported | Supported | Supported |
| Native subagent visibility | Partially supported | Partially supported | Partially supported via negotiated ACP updates or headless CLI |
| Subagent start and stop events | Supported via hooks | Supported via hooks | Unverified |
| Mid-turn communication | Supported | Supported via SDK | Supported via ACP |
| Non-interrupting next-turn message queue | Unverified | Partially supported via SDK | Partially supported via headless CLI |
| Turn cancellation | Supported | Supported via SDK | Supported via ACP |
| Pause and continue the same in-flight execution | Unverified | Unverified | Unverified |
| Permission requests | Supported | Supported | Supported via ACP |
| Tool execution visibility | Supported | Supported | Supported |
| Token and usage reporting | Supported | Supported | Supported |
| Isolated workspace with enforced ownership | Partially supported | Partially supported | Partially supported |
| Recovery after process failure | Partially supported | Partially supported | Partially supported |
| Eligible subscription sign-in in native harness | Supported | Supported | Supported |
| API authentication in native harness | Supported | Supported | Supported |

Session persistence means the provider can save a conversation. After a
crash, reconcile the native ID, workspace and tool effects before issuing
another prompt. No reviewed surface guarantees exact restoration of a live
process or exactly-once tool execution. A permission wait, interrupted turn,
or reopened conversation does not prove general pause support.

## Codex

**Local check.** `codex-cli 0.169.0` generated a nonexperimental schema with
`codex app-server generate-json-schema`. It contained steering, interruption,
listing, resumption, usage and approval interfaces. Schema presence establishes
message shapes only.

**Preferred integration.** Start a profile-bound App Server over stdio.
Its line-delimited bidirectional RPC omits the `jsonrpc` field. Keep that
difference inside the adapter. Complete `initialize` and `initialized` first.
Use `thread/start`, `thread/list`, `thread/read` and `thread/resume` for stored
conversations. `thread/loaded/list` identifies in-memory threads, which may
be idle. Ephemeral threads can lack saved history.
[App Server protocol](https://developers.openai.com/codex/app-server/)

- Start with `turn/start`. Target `turn/steer` with `expectedTurnId`.
  A successful steer indicates acceptance. Confirm cancellation from
  `turn/completed` with status `interrupted` after `turn/interrupt`.
  Retain next-turn messages in Superquinch until the current turn ends.
- Observe `item/started`, `item/completed`, deltas and
  `thread/tokenUsage/updated`. Route command, file and permission approval
  requests by thread, turn and item. Only grant the authorized subset.
  Use native working-directory and sandbox controls alongside worktree
  ownership. [App Server events and permissions](https://developers.openai.com/codex/app-server/)
- Thread source filters include subagent activity. Optional `SubagentStart`
  and `SubagentStop` hooks expose agent IDs and types. A hook can be missing
  after a crash, and a stop hook can request more work. Neither a complete
  live tree nor authority over every descendant follows from these signals.
  [Codex hooks](https://developers.openai.com/codex/hooks/)
- For bounded automation, [`codex exec --json`](https://developers.openai.com/codex/noninteractive/)
  streams events and `codex exec resume <SESSION_ID>` resumes saved work.
  The [TypeScript and Python SDKs](https://developers.openai.com/codex/sdk/)
  also start and resume threads. App Server gives the daemon a documented
  control channel without requiring a language bridge.

**Identity.** Codex supports eligible ChatGPT sign-in and OpenAI API keys,
with distinct entitlements and billing. Managed accounts can restrict login
methods. Prefer native sign-in and query account status only when required.
[`--profile`](https://developers.openai.com/codex/config-advanced/) selects
configuration overrides. [Codex authentication](https://learn.chatgpt.com/docs/auth)
documents file storage under `CODEX_HOME`, shared sign-in caches and OS
keyring options. Local administrator requirements take precedence over a
requested credential store. A dedicated state directory cannot establish
which user or organization pays for a request.

The [App Server authentication protocol](https://learn.chatgpt.com/docs/app-server)
illustrates `account/read` returning only a type for API keys and a nullable
email with a plan for ChatGPT. These fields cannot reliably bind a principal
to a resumed thread. The gateway flow requires a successful
`account/gatewayOAuth/read` on each connection before authenticated requests
when the client handles sign-in. Superquinch does not implement that flow.
Managed gateways remain outside the [qualified scope](setup.md#check-the-integration-boundary).

## Claude Code

**Local check.** Claude Code 2.1.353 was inspected with `--version` and `--help`.
The SDK observations below come from documentation.

**Preferred integration.** Use
[`claude -p --output-format stream-json --verbose --include-partial-messages`](https://code.claude.com/docs/en/headless)
for bounded work. Identify typed `result` messages even when later events
follow. Check `system/init` capabilities when present. In Manual mode a
required approval can be denied without a configured permission host.
Use a trusted `PermissionRequest` hook, a permission prompt tool or SDK
`canUseTool` callback only under explicit policy.

- Use the [Agent SDK session API](https://code.claude.com/docs/en/agent-sdk/sessions)
  for ID-based resume and fork, and [`listSessions()`](https://code.claude.com/docs/en/agent-sdk/typescript)
  for saved sessions. Persistence can be disabled. For background jobs,
  [`claude agents --json --all`](https://code.claude.com/docs/en/agent-view)
  exposes job state. Never parse internal supervisor files.
- [SDK streaming input](https://code.claude.com/docs/en/agent-sdk/streaming-vs-single-mode)
  provides `interrupt()`. The [TypeScript message contract](https://code.claude.com/docs/en/agent-sdk/typescript)
  supports `priority: "next"` at a tool boundary and `"later"` after the
  current turn. An interrupt can leave queued messages pending. Multiple
  messages can share a result. Correlate UUIDs when present and check for
  hook denial before inferring delivery. A successful result alone can
  include zero model turns.
- [CLI events](https://code.claude.com/docs/en/headless) associate subagent
  tool calls with `parent_tool_use_id`. Additional text forwarding is opt-in.
  [`SubagentStart` and `SubagentStop`](https://code.claude.com/docs/en/hooks)
  also cover resumed or internal activity. Some built-ins restrict hooks.
  Deduplicate by identity and invocation. [Usage reporting](https://code.claude.com/docs/en/agent-sdk/cost-tracking)
  distinguishes step, turn and model totals. Cost estimates are advisory.
- The [CLI](https://code.claude.com/docs/en/cli-reference) supports
  `--worktree`. Enforce file ownership separately. The SDK can opt into
  [interrupted-turn continuation](https://code.claude.com/docs/en/env-vars)
  after a restart. Reconcile outstanding actions first.

**Identity and distribution.** [Claude authentication](https://code.claude.com/docs/en/authentication)
documents separate `CLAUDE_CONFIG_DIR` values for concurrent native claude.ai
logins or API keys, each with its own settings and history. Keyless Console
sign-ins are stored outside these directories. Managed gateways and
credential precedence can also change which account is used. Native options
include eligible Claude plans, Console API keys and supported cloud providers
such as Bedrock, Google Cloud and Microsoft Foundry.

[Scripted bare mode](https://code.claude.com/docs/en/headless) ignores
claude.ai and Console logins and `CLAUDE_CODE_OAUTH_TOKEN`. Superquinch supplies
`ANTHROPIC_API_KEY` to that process from the operator-selected private file
or, for a profile without a file, the foreground daemon environment. A matching
`apiKeySource` reports the credential source without proving account identity.

Anthropic distinguishes users signing in to its unmodified binary from a
third-party application offering Claude.ai login or routing subscriber
credentials. Review the applicable commercial conditions before distribution.
For SDK integration, use authorized user-provisioned API or cloud access.
Do not offer subscriber login or plan allowances through Superquinch without
Anthropic approval. [Product and credential terms](https://code.claude.com/docs/en/legal-and-compliance)
and [Agent SDK guidance](https://code.claude.com/docs/en/agent-sdk/overview)

## Google Antigravity

**Local check.** In network-disabled Bubblewrap with an empty home and
telemetry disabled, `agy 1.6.4` running `agy acp --process-per-session`
answered ACP v1 initialization. It advertised `loadSession`, session load,
resume, close, list, additional directories, fork, `turnUsage`, and auth
methods `oauth-personal`, `gemini-api-key` and `agent-platform`. This check
ended before sign-in or session creation.

**Preferred integration.** Act as an ACP client of
[`agy acp --process-per-session`](https://antigravity.google/docs/ide/extensions/acp/)
over stdio. Negotiate features on each connection. A worker per session
separates processes. It does not isolate credentials or grant permission
to access additional directories.

- The server lists saved CLI conversations. Loading conversations from
  the separate Antigravity App or IDE is **Unsupported** on this surface.
  Resume omits history replay. A different working directory can redirect
  later commands, so validate the workspace again before reconnecting.
- ACP streams tool activity and edits, requests permissions subject to
  existing rules and supports cancellation. A prompt sent during a turn
  steers that turn. Hold ordinary follow-ups until the turn ends. Confirm
  usage support per connection. Treat missing counters as unknown.
  [ACP behavior](https://antigravity.google/docs/ide/extensions/acp/)
- [ACP subagent updates](https://agentclientprotocol.com/protocol/v1/subagents)
  can associate a child with a parent and carry further state changes.
  The adapter handles these reports in synthetic transcripts. Negotiation
  alone cannot establish whether the pinned CLI emits a complete tree.
- [Headless CLI](https://antigravity.google/docs/cli/headless/) accepts
  sequential prompts with `--input-format stream-json --output-format stream-json`.
  It emits a result per turn with cumulative usage. Spawn steps can expose
  `subagent_info`. This does not establish paired lifecycle notifications
  over ACP. Interactive approval and `control_request` / `control_response`
  messages are **Unsupported** in headless mode. A denied action can still
  leave the process exit code at zero.
- [Hooks](https://antigravity.google/docs/hooks/) can execute workspace
  commands. Validate workspace trust and permitted configuration before
  launch. Use explicit permission and sandbox settings. Do not auto-approve
  tools or forward editor-provided MCP servers without authorization.

**Identity.** The [ACP authentication contract](https://antigravity.google/docs/ide/extensions/acp/)
supports Google sign-in, a Gemini API key or Google Cloud Application Default
Credentials for Agent Platform. Terminal login depends on client support.
Eligible [Google AI plans](https://antigravity.google/docs/plans/) and
enterprise licenses have distinct limits. The [CLI sign-in guide](https://antigravity.google/docs/install/)
documents cached credentials and account switching. Concurrent independent
OAuth profiles under one OS identity remain unverified.

## Adapter admission

1. Bind the provider process and every native ID to an authorized profile,
   project and workspace. Never copy a login cache, collect a bearer token,
   switch accounts on rate limits or override managed policy.
2. Intersect the installed interface, negotiated capabilities and local
   policy. Unknown capabilities stay off. Keep secrets, raw tool arguments
   and transcript content out of diagnostic fixtures.
3. Exercise sanitized protocol fixtures for unsupported options, partial
   output, denied approvals, dropped connections, duplicate events, timeouts
   and recovery. Test each advertised operation against the shared adapter
   contract. Keep optional authenticated checks separate from default CI.
4. Recheck the linked references and record binary versions and results
   before enabling a real adapter. Never infer a running process, completed
   task or consumed message from persisted history or a successful write.
