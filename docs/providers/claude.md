# Claude Code adapter

**Experimental. Checked 2026-12-30.** The [parser](../../adapters/claude/src/lib.rs)
targets Claude Code 2.1.353. On Linux, an isolated home and disabled network
were used for `--version` and `--help`. The [offline transcripts](../../adapters/claude/tests/transcript.rs)
exercise the documented stream. An authenticated turn, exact flag combination
with a real account, native resume and isolation between accounts remain unverified.

## Desktop subscriptions

The [desktop](../desktop.md#personal-and-company-claude-accounts) opens the **unmodified Claude Code application** in a separate terminal on explicit request. The user handles sign-in, messages, approvals and session selection directly there. An eligible personal subscription or organization seat can be used subject to provider and administrator policy. Superquinch neither offers its own Claude.ai login nor routes subscription prompts. See [Anthropic’s credential rules](https://code.claude.com/docs/en/legal-and-compliance#authentication-and-credential-use).

- Each account gets an [independent configuration directory](https://code.claude.com/docs/en/authentication#log-in-with-multiple-accounts). The [launcher](../../crates/supervisor/src/program/claude.rs) sets `HOME` and `CLAUDE_CONFIG_DIR` and starts with a clean environment. Never copy credentials or change identity inside a profile.
- **Sign in with Claude Code** launches `claude auth login` in an interactive terminal. **Check sign-in** invokes [`claude auth status`](https://code.claude.com/docs/en/cli-reference) in the private directory. This can refresh access. A positive check requires a matched directory, successful exit, a logged-in report and the expected Claude.ai authentication method. It cannot confirm the plan, person or organization. The app exposes only a boolean and keeps no raw reply.
- **Open Claude Code** and **Resume session** check sign-in before opening `claude` or `claude --resume`. The user selects the account and optional working directory. The terminal is user-owned. Directory selection grants no additional sandboxing. Claude Code can use its own settings and tools. Superquinch cannot see or control the resulting conversation or account usage.
- The [setup boundary](../../apps/daemon/src/setup/accounts.rs) rechecks the pin and directory identities. Direct accounts have no daemon registration. A normal task, team assignment, CLI API configuration or provider event cannot turn them into automated workers. [Tests](../../apps/daemon/src/setup/tests/accounts.rs) use disposable accounts only.

### Manual team handoffs

As of 2026-12-31, the [desktop](../desktop.md#return-a-claude-code-report)
can display a brief for an approved interactive account. The user explicitly
launches Claude Code, copies the brief, chooses which text to send and returns
a report. No subscription prompt or return is automated. Check
[Anthropic's authentication rules](https://code.claude.com/docs/en/legal-and-compliance#authentication-and-credential-use)
and your organization's policy before sharing project material.

The launcher restricts [model aliases](https://code.claude.com/docs/en/model-config)
and [effort flags](https://code.claude.com/docs/en/cli-reference) to known
values. It can set [subagent defaults](https://code.claude.com/docs/en/env-vars)
or request that the Agent tool and workflows be disabled. [Agent-specific
configuration](https://code.claude.com/docs/en/sub-agents) and managed
settings may affect results. There is no automatic confirmation of the model
used by an interactive account or its children.

## Provide an API key

This section covers the **separate automated CLI adapter**. Desktop subscriptions never use it.

The daemon supplies an approved workspace and dedicated profile home. It sets
`CLAUDE_CONFIG_DIR` to that home. Choose one source for the operator's
Anthropic API key **before registration**.

- Set the absolute path of `anthropic-api-key.txt` in `claude_key_file`. Use a private
  folder outside repositories, workspaces, profile homes and daemon state.
  Use mode `0700` for the folder and `0600` for the file on Unix, or
  owner-only access on Windows. Use a regular file without links. It must
  contain a single printable ASCII key beginning with `sk-ant-`, without
  spaces, quotes or an environment assignment. The 1,024-byte limit
  includes an optional final LF or CRLF.
- Alternatively, run a foreground daemon with `ANTHROPIC_API_KEY` supplied privately by its operator.
  Omit `claude_key_file` for this configuration. Services started by the
  desktop or detached CLI do not inherit this value.

The [profile policy](../../apps/daemon/src/policy.rs) stores the file path
locally. The durable binding covers its identity. Setup checks the handle
without reading its contents. Replacing the file breaks the binding. Changing
the contents in place can change the paying identity undetectably. Never
switch accounts within a profile.

At an authorized turn launch the [supervisor](../../crates/supervisor/src/program.rs)
reads the validated handle and passes the key as `ANTHROPIC_API_KEY` to the
bare Claude process. A missing or invalid selected file fails without falling
back to the environment. No key value goes in the desktop form, policy,
prompt, CLI arguments or logs. The first actual turn can incur charges even
though registration never checked API access.

This print-mode integration accepts only an operator-provisioned API key. It offers no
Claude.ai login, OAuth proxy, cloud-provider fallback or stored subscription
token. Review [Anthropic's authentication and credential rules](https://code.claude.com/docs/en/legal-and-compliance)
and [settings precedence](https://code.claude.com/docs/en/settings) before use.
A real turn can send the prompt to Anthropic. [Offline setup tests](../../apps/daemon/src/setup/tests.rs)
exercise file handling with disposable data. They establish no account access.

## Authority and input

The [print-mode contract](https://code.claude.com/docs/en/headless) is one
plain UTF-8 prompt over stdin followed by EOF. Arguments contain fixed adapter
options and, on continuation, the bound session UUID. The adapter never uses
`--continue`, arbitrary transcript paths or named-session lookup.

| [CLI controls](https://code.claude.com/docs/en/cli-reference) | Purpose |
| --- | --- |
| `--bare --restricted --setting-sources ""` | Minimize discovery and exclude project, local and user settings. Managed policy still applies. |
| `--tools "" --disallowedTools "mcp__*" --strict-mcp-config --disable-slash-commands` | Disable built-ins, MCP tool use and slash commands. This adapter is text-only. |
| `--permission-mode manual --permission-prompts none --max-turns 1` | Deny interactive requests and bound a single invocation. |
| `--print --input-format text --output-format stream-json --verbose --include-partial-messages` | Deliver line-delimited typed events, including text deltas. |

The adapter never answers a request with an approval. An unexpected hook,
permission denial or tool request ends the attempt. A managed startup hook
could already have run before the first event. Only trust a binary, workspace
and administration policy you have reviewed. The flags are not an OS sandbox.

## Evidence on the wire

The [message schema](https://code.claude.com/docs/en/agent-sdk/typescript)
defines `system/init`, `stream_event` and `result`. The adapter requires a
matching working directory, API-key source, UUID, empty lists of tools, plugins
and MCP servers, and manual permission mode. It checks a resumed ID again.
These checks detect drift after process launch. The environment and launch
policy must constrain identity before any prompt is sent.

- Only top-level text deltas become provisional output. The [desktop](../desktop.md)
  can display a model from initialization or assistant messages, service tier
  from assistant usage and Fast state (`on`, `off` or `cooldown`) from
  initialization or the result. Effort stays unknown on this print adapter.
  These are reported values. The print adapter has no model picker or Fast switch.
- The [agent parser](../../adapters/claude/src/agents.rs) tracks up to 64
  non-ambient `local_agent` task starts and associates updates and terminal
  notifications with the observed run. Parent links require separate evidence.
  A message with only `parent_tool_use_id` can establish an observation,
  without proving start, completion or control. Nested assistant messages
  can report their own model and tier. The scripted cases do not establish
  that this tools-disabled launch will produce native subagents.
- A provisional answer never proves success. Exactly one successful result must
  identify the same session, one model turn, no denied or deferred calls, a
  normal stop and bounded text. The parser accepts trailing system notices,
  rejects duplicate results and waits for EOF. The host also checks process exit.
- The [usage fields](https://code.claude.com/docs/en/agent-sdk/cost-tracking)
  are the main loop's per-turn `input_tokens` and `output_tokens`. Input excludes
  separate cache counters. Absent values remain unknown. Assistant messages,
  cumulative model totals and estimated cost are never added together.
- Listing saved sessions, steering, in-turn approvals and native interrupt
  confirmation are unavailable through this port. Terminating a process cannot
  prove provider-side cancellation or rollback. No result acknowledges
  individual queued messages.

Run `cargo test --locked -p superquinch-claude` without credentials.
