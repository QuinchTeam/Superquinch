# Claude Code adapter

**Experimental. Checked 2026-12-30.** The [parser](../../adapters/claude/src/lib.rs)
targets Claude Code 2.1.353. On Linux, an isolated home and disabled network
were used for `--version` and `--help`. The [offline transcripts](../../adapters/claude/tests/transcript.rs)
exercise the documented stream. An authenticated turn, exact flag combination
with a real account, native resume and isolation between accounts remain unverified.

## Authority and input

The daemon supplies an approved workspace and dedicated profile home. It sets
`CLAUDE_CONFIG_DIR` to that home. Only the authorized profile may receive
`ANTHROPIC_API_KEY` from the foreground daemon environment. Keep the environment
private. Never put a key in a profile, repository, prompt, CLI argument or log.
Do not repoint the same profile at another account. A different identity needs
a separate store and an independently isolated environment.

This integration accepts only an operator-provisioned API key. It offers no
Claude.ai login, OAuth proxy, cloud-provider fallback or stored subscription
token. Review [Anthropic's authentication and credential rules](https://code.claude.com/docs/en/legal-and-compliance)
and [settings precedence](https://code.claude.com/docs/en/settings) before use.
A real turn can send the prompt to Anthropic and incur charges.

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

- Only top-level text deltas become provisional output. A message with
  `parent_tool_use_id` provides evidence of a child observation. It cannot
  establish child start, completion, ownership or authority.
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
