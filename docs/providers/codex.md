# Codex App Server adapter

**Experimental, reviewed 2026-12-31 against codex-cli 0.169.0.** The
[adapter](../../adapters/codex/src/lib.rs) implements one App Server connection
per attempt. Only the host can start a process. A successful handshake reports
the operations this adapter implements for the pinned version. Account access,
enterprise eligibility, actual available tools and live model behavior remain
unverified. See [desktop setup](setup.md#connect-from-the-desktop) for the
connection steps and the [capability matrix](capability-matrix.md) for upstream
interfaces.

## Evidence

- The [App Server guide](https://developers.openai.com/codex/app-server/)
  documents stdio initialization, thread and turn operations, streamed items,
  approval requests, cumulative usage and interruption.
- The [configuration reference](https://developers.openai.com/codex/config-reference/)
  and [authentication guide](https://developers.openai.com/codex/auth/) describe
  configuration layering, approval policy, credential storage and native sign-in.
  The installed schema still lists `untrusted` as an approval enum. The reference
  retires it as an explicit setting. This integration chooses `on-request`.
- Generated the stable wire schemas with `codex app-server generate-json-schema`.
  The Linux x86-64 binary accepted the fixed arguments, initialized, listed an
  empty workspace and opened an idle thread in a separate **metadata-only probe**.
  Bubblewrap isolated the filesystem, home directories and network. The probe
  stopped before sending any prompt. The nested environment emitted a
  `configWarning` about Linux sandbox support. A prompt attempt through the
  adapter would reject that warning. No credential store, login, model request
  or billed operation was needed. Shutdown after the probe sometimes took
  longer than five seconds, so the host still needs bounded cleanup.
- A separate Linux x86-64 test used the pinned App Server with a disposable
  home and Git checkout. A test launcher selected a loopback-only model fixture
  that served synthetic Responses events. The daemon listed the saved thread,
  resumed it in a second process and resumed again after a daemon restart.
  Both later requests included the first user message and assistant reply.
  This tested native persistence and history, without vendor authentication
  or a hosted model. The launcher and endpoint are outside the product.

- On 2026-12-31 a network-isolated, empty-home check confirmed the built-in
  `model/list` field shapes and an unsolicited `remoteControl/status/changed`
  with status `disabled`. Login and model discovery accept that notification.
  They reject a server request in its place. The catalog was unauthenticated
  and provides no evidence about any user's available models.
- A separate loopback fixture exercised fresh tool calls, resumed reviews,
  a second assignment and legacy structured output. The test harness set
  aside the expected nested Linux sandbox warning. Production prompt launches
  still reject warnings. No hosted model or customer credential was used.
- On 2027-01-01, a Linux x86-64 loopback fixture reproduced a completed
  lead turn with no assignment. With `tool_mode: "code_mode_only"` and no
  `codex-code-mode-host`, the assignment was visible only inside `exec`,
  which failed before sending `item/tool/call`. Restoring the matching
  helper in the fixture worked. With [direct assignment](#desktop-delegation)
  and no helper, the adapter staged a Codex task and a manual Claude brief
  on fresh and resumed threads, including the thread with the earlier failure.
  The fixture also passed with `direct` and `code_mode` metadata. It used an
  empty home, a synthetic model and an isolated network. Only the fixture
  filtered the nested Bubblewrap startup warning.
- On 2027-01-01 a separate Linux loopback fixture ran two workers concurrently
  with scripted responses. Each started four native children on both fresh
  and resumed turns. Direct V1, Code Mode only V1 and Code Mode only V2 all
  reported four completions per worker. Off exposed no collaboration tools.
  The fixture used an empty home, no external network and no Code Mode helper.
  It filtered the same nested Bubblewrap warning. These checks establish wire
  behavior only. A hosted model may still skip a call or reach a provider limit.

### Stored and loaded threads

In 0.169.0, `thread/list` and `thread/read` can return `status.type: "notLoaded"`
with `environments: null`. An earlier adapter treated that as a workspace
mismatch. It hid stored threads and denied follow-ups with RPC `-32005`.
The [App Server guide](https://developers.openai.com/codex/app-server/)
distinguishes reading metadata from loading a thread. The pinned binary's
`app-server generate-json-schema --experimental` describes nullable
`Thread.environments`. The stable schema omits that extension.

Superquinch accepts an explicit null only for an unloaded, non-ephemeral
thread in the approved workspace, without a parent or attachment. If the
metadata included the field, `thread/resume` must return one local
environment in that same directory. Empty arrays and additional roots are
rejected. The adapter checks the bound ID, idle state, workspace and
permissions again before sending any prompt. It never falls back to starting
a different thread. See the [protocol cases](../../adapters/codex/src/tests.rs)
and [daemon restart tests](../../apps/cli/tests/daemon/providers/isolation.rs).

## Identity and launch policy

Use only an explicitly trusted executable and a clean, dedicated profile home.
The host pins the version and executable digest. It supplies `CODEX_HOME` and
`HOME` and validates workspace trust before launch. Authentication stays in
Codex. The adapter sets `cli_auth_credentials_store="file"`, disables analytics,
hooks, apps, plugins, automatic skill MCP dependency installation and web search.
It never imports a login or answers refresh requests. Protect the profile
directory as sensitive data. A different configuration label alone provides no
identity isolation.

In a synthetic configuration test, an empty `mcp_servers={}` command-line
override **retained** a lower-layer server. The daemon therefore rejects
automatic settings in the profile and workspace. Review managed system
configuration independently before qualifying a host. Native read-only mode
limits writing, but it does not confine every file read to the workspace.
The host account and the provider continue to be trust boundaries. Never
approve a command unless you understand its effects outside the sandbox.

## Desktop sign-in

After registration, **Sign in with ChatGPT** starts a separate, supervised
[App Server exchange](../../apps/daemon/src/setup/login/codex.rs) in the
approved home. The desktop checks the original binding and the program
version again. It opens no thread and sends no prompt. With
`account/read` and `refreshToken: false`, it requires `requiresOpenaiAuth`
and accepts an existing `chatgpt` account. Other account types stop setup.
The reported account type cannot identify a particular person.

If the account is absent, the desktop requests `chatgptDeviceCode`. Select
**Open sign-in page** and enter the displayed code only on the
[official device page](https://auth.openai.com/codex/device). Keep the
code private. The app opens only that fixed address for a pending challenge.
Codex must report a successful `account/login/completed` with the matching
login ID and confirm the account on a fresh read. Cancelling asks Codex to
cancel a pending login. A lost reply leaves the outcome uncertain.

Codex manages its own credential file, which can contain plaintext secrets.
The desktop never imports it. It does not offer the separate loopback browser
flow or an API-key form. See the [upstream login contracts and eligibility](desktop-evidence.md#codex-app-server).
[Scripted sign-in tests](../../apps/daemon/src/setup/tests/login.rs) cover
existing accounts, malformed challenges, cancellation and mismatched replies.
Live device login and credential persistence after login remain unverified.

OpenAI's [App Server authentication guide](https://learn.chatgpt.com/docs/app-server#auth-endpoints)
excludes commercial and hosted services, and recommends migrating local
and open-source integrations to Sign in with ChatGPT. Check eligibility
before relying on this experimental App Server path.

## Reported model and speed

The [desktop Team panel](../desktop.md) displays the model, reasoning effort
and service tier reported by thread start, resume or a settings update. An
explicit `priority` or `fast` tier maps to Fast on. `default` and `flex`
map to off. Other or absent values leave Fast unknown. On a model reroute
the adapter reports the destination model and clears earlier effort and
tier evidence.

As of 2026-12-31, **Load models** issues an explicit
[`model/list`](https://learn.chatgpt.com/docs/app-server#list-models-modellist)
for the verified profile without starting a thread. Requests may specify a
model, effort and `serviceTierForTurn` (`priority` or `default`) in
[turn start](https://raw.githubusercontent.com/openai/codex/rust-v0.169.0/codex-rs/app-server-protocol/schema/typescript/v2/TurnStartParams.ts).
An advertised option or requested preference cannot prove actual use.

A native child creation event may report a resolved model and effort.
Requested overrides in a collaboration call cannot establish a child's
actual settings. These mappings are covered by [offline transcripts](../../adapters/codex/src/tests.rs).
Actual routing, entitlement and billing remain unverified.

## Desktop delegation

The [team adapter](../../adapters/codex/src/team.rs) uses the pinned
[dynamic tool contract](https://raw.githubusercontent.com/openai/codex/rust-v0.169.0/codex-rs/app-server-protocol/schema/typescript/v2/DynamicToolSpec.ts)
on fresh coordinating threads. The only assignment tool is
`superquinch_assign`. It stages one batch and cannot execute shell commands.
The lead receives a fresh list of approved aliases per turn. Earlier threads
created without the tool use a strict output schema. The adapter correlates
requests with the open turn and rejects assignments during review.
[ADR 0017](../decisions/0017-worker-delegation.md) covers receipts and limits.

In 0.169.0, [model metadata takes precedence over feature flags](https://github.com/openai/codex/blob/rust-v0.169.0/codex-rs/core/src/tools/mod.rs#L66-L88).
Only tool-based lead turns request
`features.code_mode.direct_only_tool_namespaces=["functions"]` on both
start and resume. The [namespace setting](https://github.com/openai/codex/blob/rust-v0.169.0/codex-rs/features/src/feature_configs.rs#L53-L60)
keeps the existing unqualified function callable directly even for models
that normally route it through Code Mode. The setting applies to all
default-namespace functions. Only a correlated `superquinch_assign` can
stage jobs. Codex's experimental [strict third-party tool setting](https://github.com/openai/codex/blob/rust-v0.169.0/codex-rs/core/src/tools/spec_plan.rs#L635-L657)
can still defer the function. Superquinch leaves that setting alone.
Workers with subagents enabled request direct access to the `multi_agent_v1`
and `collaboration` namespaces on fresh and resumed turns. This leaves
account-level agent restrictions in place. Other tools may still need the
[helper bundled with Codex](https://github.com/openai/codex/blob/rust-v0.169.0/codex-rs/install-context/src/lib.rs#L175-L205).

Lead [configuration](https://raw.githubusercontent.com/openai/codex/rust-v0.169.0/codex-rs/core/config.schema.json)
disables native agents and shell features. Workers can use provider defaults,
override subagent model and effort defaults, require one to six new subagents
or request agents off. A worker's native descendants can report activity
but never gain routing rights.

The worker brief asks for direct native calls and waits for all requested
results. A wait can return a subset. The adapter correlates finalized
`subAgentActivity` events or successful `collabAgentToolCall` spawns and
subsequent states with the current turn. Only a child started in that attempt
can increase the completion count. The host reports aggregate counts to the
lead without copying native IDs, prompts or child messages.

## Protocol and limits

1. Send `initialize` with the stable client identifier, followed by
   `initialized`. Only a coordinating tool connection requests the experimental
   API. There is no automatic gateway OAuth.
   JSON frames use the App Server dialect without a `jsonrpc` field.
2. Discovery requests the first 16 non-archived, current-account CLI, editor,
   exec and App Server threads in the exact workspace. Return IDs only.
   Exclude other roots, child threads, attached threads and ephemeral entries.
   Discovery grants no right to resume.
3. Start a new thread or inspect the bound ID with metadata-only
   `thread/read` before `thread/resume`. Reject active, out-of-scope or
   mismatched threads. Check the reported sandbox, approval policy and reviewer
   before sending `turn/start`. Stop on a policy change or sandbox warning.
4. Correlate thread, turn, item and RPC identifiers. A steer uses
   `expectedTurnId` and needs a matching acknowledgement. Sending an interrupt
   only requests cancellation. The authoritative result comes from
   `turn/completed`. An unexpected EOF leaves no positive completion evidence.
5. Emit bounded assistant deltas and tool status. Never relay reasoning,
   diagnostic messages, raw tool output or subagent prompts. The answer comes
   from a completed final or unphased assistant item. Missing finals, unfinished
   tracked items and incomplete turns fail closed. Limit streamed and completed
   assistant text to 32 KiB each, tracked items to 1,024 and server requests to
   128 per connection.
6. Report native children only from observed activity or matching collaboration
   target states. They have no local control rights. Usage snapshots carry
   cumulative thread totals, including prior history on resumed threads.
   Never sum snapshots or infer missing counts.

## Approval behavior

Only an exact, previously observed local command can reach an operator.
The item, workspace, command, thread and turn must agree. The host binds its
one-use decision to this attempt and policy. A positive decision sends only
`accept` for the outstanding request. It can let that command run outside the
read-only sandbox. No session grant, policy amendment, network exception,
file edit, MCP elicitation or broad permission grant is supported. Missing
authority yields a refusal. Remote resolution invalidates an outstanding
decision. Cancellation declines a pending request before interrupting.

Run `cargo test --locked -p superquinch-codex` to exercise the
[synthetic transcripts](../../adapters/codex/src/tests.rs). Recheck the
official contracts, generated schemas and isolated startup before changing
the version pin. Authenticated host qualification requires separate approval.
