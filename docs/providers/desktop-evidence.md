# Desktop provider evidence

Reviewed 2026-12-31. [Desktop setup](setup.md#connect-from-the-desktop)
describes how to connect. The following table covers the implementation.
The provider sections compare it with upstream interfaces. The
[qualification record](../testing/qualification.md) covers tested environments.
This review used source code, published documentation, tagged schemas and
offline fixtures. It did not access a real profile, sign in or send a hosted
model request.

## What the desktop shows

| Pinned interface | Desktop authentication | Runtime reports when present | Active input |
| --- | --- | --- | --- |
| [Codex 0.169.0](codex.md#desktop-sign-in) | Check an existing ChatGPT account or request a device code | Thread model, effort, service tier and Fast status derived from an explicit tier | Steer an exact turn |
| [Claude Code 2.1.353](claude.md#desktop-subscriptions) | User signs in directly in Claude Code. Check reports only subscription sign-in status | No streaming or session telemetry in the desktop from this path | Direct terminal input only |
| [Antigravity 1.6.4](antigravity.md#desktop-sign-in) | Agent-handled Google browser sign-in when offered and needed | Selected model, thinking level and any explicit speed selection. No verified speed report from this pin | A separate ACP prompt can steer the current turn |

The [desktop](../desktop.md) separates controlled workers from observations
of provider-native children. The [Team panel](../../apps/desktop/src/Team.svelte)
distinguishes live turns from last reported details. Missing parent links and
settings stay unknown. A reported child is read-only and may already have
stopped. The [shared runtime values](../../crates/harness/src/lib.rs) use short
identifiers. A new settings snapshot replaces the old one. The [preference controls](../desktop.md#work-as-a-team)
request supported choices separately. Reports cannot establish
price, entitlement or which settings will apply on the next turn.

The [host](../../apps/desktop-host/src/connect.rs) retains a review for ten
minutes and checks it again after native confirmation. A successful connection
starts a fresh ten-minute window to request login. The separate
[sign-in exchange](../../apps/daemon/src/setup/login.rs) allows up to 15 minutes,
128 incoming frames and 64 KiB per frame. It does not open a coding session.
Only the initiating review can retrieve its temporary challenge. Cancellation
and timeout do not establish provider-side rollback.

[Scripted login peers](../../apps/daemon/src/setup/tests/login.rs) exercise
challenge validation, existing-account checks, mismatched replies and
cancellation. [Setup fixtures](../../apps/daemon/src/setup/tests.rs) exercise
file and installation policy. Runtime evidence comes from adapter transcripts.
Real browser handoff, successful vendor authentication, account isolation,
model availability and billing remain unverified.

## Reading upstream capabilities

1. Keep installation, verified executable, profile binding, authentication and
   a running turn separate. A PATH entry establishes only a candidate. A
   version probe executes code. Sign-in can contact a provider. A successful
   sign-in alone cannot establish model access, account isolation or billing.
2. Keep each trusted profile in its own dedicated home. Check the
   executable pin, workspace and launch policy before starting a provider.
   Preserve administrator restrictions. Never import an existing login cache.
3. Keep credentials under provider or operator control. Initiate login only
   on explicit request. Keep browser links, one-time codes and login IDs
   scoped to that pending connection. Exclude them from history, logs, command
   arguments and replay. A provider message must never open an arbitrary URL.
4. Treat documented options as possible future controls. Verify the negotiated
   interface and local policy before exposing them. Faster service can change
   usage or cost.

## Codex App Server

The [App Server authentication guide](https://learn.chatgpt.com/docs/app-server#auth-endpoints)
describes continued use by existing local or open-source integrations and
excludes commercial or hosted services. OpenAI recommends
[Sign in with ChatGPT](https://developers.openai.com/siwc). Its
[open-source app example](https://developers.openai.com/cookbook/articles/sign-in-with-chatgpt)
uses a separate SDK and the Responses API. That example does not establish a
way to authenticate a Codex process from an application-owned token.

### Sign-in and status

The [desktop exchange](codex.md#desktop-sign-in) uses only the device-code
branch of the upstream contract below. The standard browser redirect and
application-owned tokens are outside the integration.

Start a pinned stdio connection and complete `initialize` and `initialized`.
The [authentication guide](https://learn.chatgpt.com/docs/auth#credential-storage)
describes `cli_auth_credentials_store="file"` under a dedicated `CODEX_HOME`.
The file contains plaintext credentials. Codex owns it. Managed requirements
can override the requested store. Shared keyrings, issuer overrides and
gateway sign-in are outside the [profile boundary](setup.md#what-the-profile-boundary-guarantees).

1. Send `account/read` with `refreshToken` false. The pinned
   [response](https://raw.githubusercontent.com/openai/codex/rust-v0.169.0/codex-rs/app-server-protocol/schema/typescript/v2/GetAccountResponse.ts)
   and [account variants](https://raw.githubusercontent.com/openai/codex/rust-v0.169.0/codex-rs/app-server-protocol/schema/typescript/v2/Account.ts)
   allow a null account. Check `requiresOpenaiAuth` separately. An API-key
   account supplies only its type. ChatGPT can include a plan and nullable
   identity fields. A connection badge needs no email, workspace name or user ID.
2. Use `account/login/start` with the selected managed
   [login type](https://raw.githubusercontent.com/openai/codex/rust-v0.169.0/codex-rs/app-server-protocol/schema/typescript/v2/LoginAccountParams.ts).
   Both [responses](https://raw.githubusercontent.com/openai/codex/rust-v0.169.0/codex-rs/app-server-protocol/schema/typescript/v2/LoginAccountResponse.ts)
   supply a `loginId`. For `chatgpt`, open the validated `authUrl` in the
   system browser. Codex handles the loopback callback. For
   `chatgptDeviceCode`, display `verificationUrl` and `userCode` transiently.
   Device login can require explicit user or workspace enablement.
3. Wait for `account/login/completed` with the same ID and a successful
   outcome. Re-read the account. Refresh status on `account/updated`.
   Use `account/login/cancel` with the pending ID to cancel. After a timeout,
   conflicting event or disconnect, discard the challenge and recheck state
   before another attempt. Never supply access tokens to refresh a login.

In the [0.169.0 account processor](https://raw.githubusercontent.com/openai/codex/rust-v0.169.0/codex-rs/app-server/src/request_processors/account_processor.rs),
the client opens the browser and the browser flow times out after ten minutes.
The default [browser endpoint](https://raw.githubusercontent.com/openai/codex/rust-v0.169.0/codex-rs/login/src/server.rs)
uses `https://auth.openai.com/oauth/authorize` with a loopback callback.
The [device flow](https://raw.githubusercontent.com/openai/codex/rust-v0.169.0/codex-rs/login/src/device_code_auth.rs)
uses `https://auth.openai.com/codex/device` and polls for up to 15 minutes.
These are implementation details of the pin. Keep the full query private.

### Runtime evidence

The [implemented reports](codex.md#reported-model-and-speed) come from thread
and turn events. On 2026-12-31 the desktop added explicit model discovery
and per-member preferences. See [the adapter boundary](codex.md#desktop-delegation)
for the implemented subset.

- Page through [`model/list`](https://learn.chatgpt.com/docs/app-server#list-models-modellist)
  with a bounded limit and `includeHidden` false. Use the opaque `nextCursor`.
  The [pinned model schema](https://raw.githubusercontent.com/openai/codex/rust-v0.169.0/codex-rs/app-server-protocol/schema/typescript/v2/Model.ts)
  supplies `model`, `displayName`, `supportedReasoningEfforts`,
  `defaultReasoningEffort`, `serviceTiers` and `defaultServiceTier`.
  Respect the returned [tier IDs and labels](https://raw.githubusercontent.com/openai/codex/rust-v0.169.0/codex-rs/app-server-protocol/schema/typescript/v2/ModelServiceTier.ts).
  The [pinned tier mapping](https://raw.githubusercontent.com/openai/codex/rust-v0.169.0/codex-rs/protocol/src/config_types.rs)
  sends `priority` for Fast. The [model support check](https://raw.githubusercontent.com/openai/codex/rust-v0.169.0/codex-rs/protocol/src/openai_models.rs)
  also recognizes `fast` in the deprecated `additionalSpeedTiers` list.
  [Fast mode](https://learn.chatgpt.com/docs/agent-configuration/speed) varies
  by model and access method.
- The pinned [`turn/start` parameters](https://raw.githubusercontent.com/openai/codex/rust-v0.169.0/codex-rs/app-server-protocol/schema/typescript/v2/TurnStartParams.ts)
  make `model`, `effort` and `serviceTier` apply to later turns as well.
  `serviceTierForTurn` changes only a new turn. Use `default` for standard
  speed or omit it to inherit. A steer cannot change these settings.
- [Start](https://raw.githubusercontent.com/openai/codex/rust-v0.169.0/codex-rs/app-server-protocol/schema/typescript/v2/ThreadStartResponse.ts)
  and [resume](https://raw.githubusercontent.com/openai/codex/rust-v0.169.0/codex-rs/app-server-protocol/schema/typescript/v2/ThreadResumeResponse.ts)
  report `reasoningEffort`. Later [thread settings](https://raw.githubusercontent.com/openai/codex/rust-v0.169.0/codex-rs/app-server-protocol/schema/typescript/v2/ThreadSettings.ts)
  use `effort`. A [reroute event](https://raw.githubusercontent.com/openai/codex/rust-v0.169.0/codex-rs/app-server-protocol/schema/typescript/v2/ModelReroutedNotification.ts)
  identifies the destination model for that turn. Its effort and tier may be unknown.
- [Thread items](https://raw.githubusercontent.com/openai/codex/rust-v0.169.0/codex-rs/app-server-protocol/schema/typescript/v2/ThreadItem.ts)
  distinguish `subAgentActivity` with an agent thread ID and
  [activity kind](https://raw.githubusercontent.com/openai/codex/rust-v0.169.0/codex-rs/app-server-protocol/schema/typescript/v2/SubAgentActivityKind.ts)
  from `collabAgentToolCall` with a sender, recipients and last-known
  `agentsStates`. Creation can report resolved settings. A collaboration call
  carries requested settings. A successful wait or send does not prove a
  child completed. Keep child prompts and messages out of parent output.
- Use [`turn/steer` and `turn/interrupt`](https://learn.chatgpt.com/docs/app-server)
  with the active thread and turn. Match `expectedTurnId` to the accepted
  `turnId`. Confirm interruption only from `turn/completed` with `interrupted`.

## Claude Code subscriptions

[Anthropic’s account instructions](https://code.claude.com/docs/en/authentication#log-in-with-multiple-accounts)
document personal and work sign-ins in independent directories. The desktop
[opens a native terminal](claude.md#desktop-subscriptions). Separate labels
never grant cross-account chat routing. This path performs no acquisition,
inspection or forwarding of OAuth credentials. Effective entitlements and
company policy remain with Anthropic and the operator.

## Claude Code print mode

The [2.1.353 release](https://github.com/anthropics/claude-code/releases/tag/v2.1.353)
and [existing checks](claude.md) identify the pin. Anthropic's
[credential rules](https://code.claude.com/docs/en/legal-and-compliance#authentication-and-credential-use)
allow users to sign in to the unmodified binary. They prohibit third-party
applications from offering Claude.ai login or handling subscriber credentials.
[Bare mode](https://code.claude.com/docs/en/headless#start-faster-with-bare-mode)
ignores Claude.ai and Console logins and `CLAUDE_CODE_OAUTH_TOKEN`.
The adapter requires an operator-provisioned `ANTHROPIC_API_KEY` from a
[validated file or the foreground daemon environment](claude.md#provide-an-api-key).
The native `claude auth login` and `claude auth status` commands cannot
establish readiness for print mode. It is unavailable in desktop setup.

- The [CLI reference](https://code.claude.com/docs/en/cli-reference) documents
  `--model` and model-dependent `--effort`. [Managed caps](https://code.claude.com/docs/en/model-config)
  can reduce effort without an on-screen warning for JSON output.
  [Fast mode](https://code.claude.com/docs/en/fast-mode) uses an eligible model
  and `fastMode` in `--settings` for noninteractive use. It can affect model
  choice, cost and fallback. The exact combination with the pinned restricted
  adapter remains unqualified.
- [Print mode](https://code.claude.com/docs/en/headless) streams JSON lines
  with `--output-format stream-json --verbose --include-partial-messages`.
  This controls event framing. `--json-schema` separately constrains the final
  output. The [adapter](../../adapters/claude/src/lib.rs) requires a matching
  `system/init`, one valid terminal result, EOF and a successful process exit
  at the host. Keep partial text provisional.
- The [message reference](https://code.claude.com/docs/en/agent-sdk/typescript)
  documents `model` and `fast_mode_state` on initialization. It limits the
  optional `effort` field to Remote Control clients. The print adapter leaves
  reasoning effort unknown.
  Results can report `on`, `off` or `cooldown`. A state alone cannot establish
  billed speed. `parent_tool_use_id` associates nested messages with a tool
  invocation. It cannot establish a complete child lifecycle.
- The SDK's `task_started` can describe a shell command or a subagent. Check
  `task_type` for `local_agent`. SDK 0.3.292 and later can associate
  `task_notification` with a specific `run_id` and identify a parent via
  `parent_task_id`. Resuming can reuse a `task_id` across runs.
- SDK `supportedModels()` and streaming input priorities `next` (a tool
  boundary) and `later` (the next turn) are separate capabilities. The
  one-turn text adapter disables tools and hooks, closes stdin and has no
  live steer or confirmed native interrupt. Ending the process leaves
  provider-side effects uncertain.

## Antigravity ACP

The [1.6.4 offline initialization](capability-matrix.md#google-antigravity)
advertised `oauth-personal`, `gemini-api-key` and `agent-platform`. It stopped
before signing in or creating a session. Google's
[ACP authentication guide](https://antigravity.google/docs/ide/extensions/acp/#authentication)
describes cached CLI sign-in and a Google browser flow. For an advertised
agent-handled `oauth-personal` method, [ACP authentication](https://agentclientprotocol.com/protocol/v1/authentication)
uses `authenticate` with that `methodId`. The agent handles the browser.
`agy acp --login` requires a terminal. `auth/status` requires the optional
`agentCapabilities.auth.status`, unverified on this pin. Treat `-32000` as
authentication required. Never silently fall back to another method.

- Google's [session options](https://antigravity.google/docs/ide/extensions/acp/#models-thinking-level-and-modes)
  identify `model`, optional `thought_level` and `mode`. Read the available
  values from [`configOptions`](https://agentclientprotocol.com/protocol/v1/session-config-options).
  After `session/set_config_option`, inspect the returned options and
  `currentValue` before choosing effort. A model change can invalidate an
  earlier choice. Handle `config_option_update` and preserve the adapter's
  required `default` permission mode. ACP defines an optional
  [speed category](https://agentclientprotocol.com/protocol/v1/session-config-options#speed-options)
  for select and boolean options. The [adapter](../../adapters/antigravity/src/lib.rs)
  reads only unambiguous select values. On 2026-12-31 it added validated
  model and thinking changes before prompting. Discovery requires an
  operator-confirmed empty session. No speed change is requested. This review found no evidence that `agy` 1.6.4 emits a speed
  option.
- [Google's turn behavior](https://antigravity.google/docs/ide/extensions/acp/#work-with-the-agent)
  makes another active `session/prompt` a steer. Correlate its reply separately.
  After `session/cancel`, look for `cancelled` on the
  [original prompt](https://agentclientprotocol.com/protocol/v1/prompt-turn).
- With the client [subagents capability](https://agentclientprotocol.com/protocol/v1/subagents),
  a parent `subagent_update` announces a child session. Later updates patch
  the same child. Missing state means no new evidence. An idle child can
  have stopped for many reasons. Native child exposure is optional.

## Queue and recovery

The [desktop chat queue](../../apps/daemon/src/projection/chat.rs) holds a
separate pending turn for each chosen recipient. Sending or queuing authorizes
dispatch when that session becomes idle and the service can run it. Withdraw a
pending turn before dispatch to prevent the launch. Closing the window leaves
the service running. Restarting the service drops pending launch authority.
Undispatched text survives as unsent history and can be restored as a draft.
An explicit steer targets a live turn and is never automatically replayed.

The separate [inter-session message queue](../architecture/messaging.md)
records offers and acknowledgements. Enqueuing an envelope there starts no
turn. None of these three adapters can confirm consumption of an individual
envelope. Never infer continuing work from a saved conversation.
