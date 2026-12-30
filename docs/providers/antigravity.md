# Antigravity ACP client

**Experimental. Checked 2026-12-30.** The [adapter](../../adapters/antigravity/src/lib.rs)
targets `agy` 1.6.4. On Linux with a disposable home and networking disabled,
`--version`, `acp --help` and an ACP `initialize` exchange confirmed protocol
version 1 and advertised list, resume and close capabilities. No sign-in,
session, permission, model turn or cross-account test ran against the real
service. The [scripted peer](../../adapters/antigravity/tests/transcript.rs)
covers those wire exchanges with synthetic data.

## Launch and trust

The daemon launches the approved CLI with
`acp --process-per-session --sandbox --disable-telemetry`. It owns the working
directory and dedicated home. Superquinch acts as an ACP **client** here.
An editor's permissions, MCP servers, filesystem capabilities and session IDs
are separate. The adapter advertises no client-side terminal or filesystem
service. It passes an empty MCP server list and no additional workspace roots.

[Google's ACP guide](https://antigravity.google/docs/ide/extensions/acp/)
describes authentication reuse and supported CLI surfaces. An already authorized
native profile must own its sign-in. Error `-32000` ends the attempt without
sending credentials, changing accounts or initiating login. Separate processes
do not prove independent credentials. A real turn can send data to Google and
consume the user's quota.

Check the approved home and workspace before launch. Native
[hooks](https://antigravity.google/docs/hooks/?tab=cli),
[MCP servers and plugins](https://antigravity.google/docs/mcp/), and
[permission rules](https://antigravity.google/docs/permissions/?tab=cli)
can affect behavior before Superquinch receives an event. Use a dedicated clean
profile. Never remove managed controls to pass a launch check. A terminal sandbox
does not confine every native operation.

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

Root text, sanitized tool status and [direct child reports](https://agentclientprotocol.com/protocol/v1/subagents)
remain separate. Child reports are observations without controls. The adapter
bounds parent associations at 64 and permission requests at 128 per turn.
Child text and internal reasoning never become the parent result. The ACP
`usage_update` fields `used` and `size` measure context occupancy. The observed
`_meta.antigravity.turnUsage` flag alone does not define input or output token
semantics. Those counters remain unknown.

Run `cargo test --locked -p superquinch-antigravity` without credentials.
