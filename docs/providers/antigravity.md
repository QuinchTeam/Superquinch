# Antigravity ACP client

**Experimental. Checked 2026-12-30.** The [adapter](../../adapters/antigravity/src/lib.rs)
targets `agy` 1.6.4. On Linux with a disposable home and networking disabled,
`--version`, `acp --help` and an ACP `initialize` exchange confirmed protocol
version 1 and advertised list, resume and close capabilities. No sign-in,
session, permission, model turn or cross-account test ran against the real
service. [Adapter transcripts](../../adapters/antigravity/tests/transcript.rs)
and [setup peers](../../apps/daemon/src/setup/tests/login.rs) exercise the
implemented wire exchanges with synthetic data.

## Launch and trust

The daemon launches the approved CLI with
`acp --process-per-session --sandbox --disable-telemetry`. It owns the working
directory and dedicated home. Superquinch acts as an ACP **client** here.
An editor's permissions, MCP servers, filesystem capabilities and session IDs
are separate. The adapter advertises no client-side terminal or filesystem
service. It passes an empty MCP server list and no additional workspace roots.

[Google's ACP guide](https://antigravity.google/docs/ide/extensions/acp/)
describes authentication reuse and supported CLI surfaces. During ordinary
turns and discovery, error `-32000` ends the attempt without sending
credentials, changing accounts or initiating login. Separate processes
do not prove independent credentials. A real turn can send data to Google and
consume the user's quota.

Check the approved home and workspace before launch. Native
[hooks](https://antigravity.google/docs/hooks/?tab=cli),
[MCP servers and plugins](https://antigravity.google/docs/mcp/), and
[permission rules](https://antigravity.google/docs/permissions/?tab=cli)
can affect behavior before Superquinch receives an event. Use a dedicated clean
profile. Never remove managed controls to pass a launch check. A terminal sandbox
does not confine every native operation.

## Desktop sign-in

After [desktop registration](setup.md#connect-from-the-desktop), **Sign in
with Google** starts a separate [ACP connection](../../apps/daemon/src/setup/login/antigravity.rs)
with the approved home and program. It never creates a session or sends a
prompt. An existing authorized profile can be used directly.

- If the server advertises `auth/status`, the app checks it first. An
  authenticated reply ends the check. An unauthenticated reply permits a
  login attempt and requires a second positive status after the exchange.
- Without that capability, the app requires advertised session listing. It
  requests a workspace-scoped `session/list`. Only a specific authentication
  error (`-32000`) permits a login attempt. A successful list leaves the
  account unconfirmed. The app stops to avoid replacing an existing login.
- The only supported method is a single advertised `oauth-personal` entry
  handled by the agent. [ACP defaults an omitted method type to `agent`](https://agentclientprotocol.com/protocol/v1/authentication#authentication-method-types).
  Antigravity opens its own browser and must return a
  matching successful `authenticate` reply. The app supplies no Google key,
  terminal, token, callback URL or fallback login method.

Only authorize a trusted program to access your graphical session. On Linux,
the supervisor can pass limited local display and runtime directory values
for this login. Browser launch, credential persistence, support for
`auth/status` on the pinned binary and the identity behind an authenticated
reply remain unverified. [ACP account status](https://agentclientprotocol.com/protocol/v1/authentication)
can report configured credentials without establishing their validity.
See the [upstream authentication evidence](desktop-evidence.md#antigravity-acp).
Cancellation stops the local exchange and cannot revoke a completed sign-in.

## Session contract

1. [Initialize](https://agentclientprotocol.com/protocol/v1/initialization)
   with ACP v1 over JSON-RPC 2.0 stdio. A different major version, missing
   capability for the operation or malformed response ends the exchange.
2. [List](https://agentclientprotocol.com/protocol/v1/session-list) only when
   advertised. Return up to 64 distinct IDs from the first page with an exact
   workspace match and no additional roots. The list covers CLI-accessible
   conversations. It does not establish liveness or grant authority to resume.
3. [Create or resume](https://agentclientprotocol.com/protocol/v1/session-setup)
   the bound conversation. Never substitute a load, history replay or new
   conversation if resume is unavailable. Reject conflicting session IDs.
4. Require `default` review mode before sending any prompt. Some accounts
   start in Auto mode. When `auto` or `accept-edits` is active and `default`
   appears in the [available modes](https://agentclientprotocol.com/protocol/v1/session-modes),
   request `session/set_mode` and wait for success. Reject missing, conflicting
   or unsupported mode evidence. A later switch away from review fails closed.
5. Send one [prompt](https://agentclientprotocol.com/protocol/v1/prompt-turn).
   The adapter rejects leading slashes on prompts and steers because the
   [CLI can treat them as commands](https://antigravity.google/docs/cli/reference/).
   To refer to an absolute path, write the task verb first.
   A deliberate steer sends a separate prompt on the same active session.
   Correlate its response independently. A steer response never completes the
   original turn. Cancellation uses `session/cancel` and invalidates outstanding
   approvals. Only a prompt result marked `cancelled` confirms interruption.
6. Require bounded root text and `end_turn` for success. When negotiated,
   request `session/close` before returning the outcome. ACP treats an already
   absent session as closed. A lost response is not proof of completion.

## Permissions and observations

The [permission handler](../../adapters/antigravity/src/permission.rs)
requires the active root session, explicit tool name, tool-call ID, structured
input and distinct one-time options. Only recognized English labels consistent
with [ACP option kinds](https://agentclientprotocol.com/protocol/v1/tool-calls)
are actionable. Ambiguous, localized, underspecified, concurrent and child
requests cannot be granted. A changed call while a decision is pending ends
the attempt. Remembered grants are never selected. Native rules may handle an
operation without issuing an ACP request.

The [desktop Team panel](../desktop.md) shows a selected `model` and
`thought_level` when reported in unambiguous ACP select options. Only an
explicit `speed` category supplies a speed value. Support on this pin is
unverified. An option name alone cannot establish Fast mode. There is no
service tier mapping or speed selector. Permission mode is checked independently.

On 2026-12-31 the desktop added model and thinking selection using
[Google's ACP options](https://antigravity.google/docs/ide/extensions/acp/#models-thinking-level-and-modes).
**Load models** opens an empty session in the trusted account's starting
directory after explicit confirmation. Discovery requests closure before
returning results. History can remain. Before a prompt, the [adapter](../../adapters/antigravity/src/options.rs)
checks advertised choices, applies the requested model, verifies refreshed
options and only then sets the thinking level. It rejects unsupported values,
changed selections and departures from default mode. A Codex lead can assign
work to these workers. Antigravity leads have manual routing.

Root text, sanitized tool status and [child reports](https://agentclientprotocol.com/protocol/v1/subagents)
remain separate. A known child can announce another child and report its
own settings. Reports give no control rights. An idle state alone cannot
prove successful completion. The adapter bounds parent associations at 64
and permission requests at 128 per turn.
Child text and internal reasoning never become the parent result. The ACP
`usage_update` fields `used` and `size` measure context occupancy. The observed
`_meta.antigravity.turnUsage` flag alone does not define input or output token
semantics. Those counters remain unknown.

Run `cargo test --locked -p superquinch-antigravity` without credentials.
