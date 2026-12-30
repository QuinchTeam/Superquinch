# JetBrains AI Assistant with Superquinch

**Native IDE qualification is pending.** No JetBrains IDE with a verified AI Assistant build was available for this run. The independent [ACP client](../../examples/ide_contract.py) exercises the executable over stdio. It cannot establish which optional capabilities a particular IDE advertises, how the IDE reopens chats, or whether its UI displays every update.

## Client requirements

Official documentation was reviewed on 2026-12-30. JetBrains describes [manual ACP setup for 2025.3 IntelliJ-based IDEs](https://blog.jetbrains.com/ai/2026/02/koog-x-acp-connect-an-agent-to-your-ide-and-more/). Its [registry announcement](https://blog.jetbrains.com/ai/2026/01/acp-agent-registry/) gives a separate example with IDE 2025.3.2+ and JetBrains AI 253.30387.147. These are upstream availability references. This guide uses a custom executable and the [AI Assistant 2026.3 setup instructions](https://www.jetbrains.com/help/ai-assistant/acp.html). Superquinch has no published registry entry.

Use an IntelliJ-based IDE with AI Assistant installed and enabled on the same host as the daemon. This example targets native Linux and macOS. The AI Assistant guide excludes WSL. Managed JetBrains IDE Services or JetBrains Central policies can restrict custom agents. Respect those controls. [Custom ACP agents do not require a JetBrains AI subscription](https://www.jetbrains.com/help/ai-assistant/activation-scenarios.html). The fake profile uses no provider account, API key or paid request.

## Set up a disposable project

From the Superquinch source root after `cargo build --locked -p superquinch-cli`, run the following in a dedicated POSIX shell. The private policy names one project and authorizes only the fake profile. The daemon starts independently of the IDE. Keep this shell open for the shutdown command.

```sh
set -eu
umask 077
binary="$(pwd -P)/target/debug/superquinch"
test -x "$binary"
trial=$(mktemp -d /tmp/sq-jb.XXXXXXXX)
trial=$(cd "$trial" && pwd -P)
store="$trial/store"
mkdir "$store" "$trial/project" "$trial/trees"
cat > "$store/workspaces.json" <<EOF
{
  "repositories": [{
    "name": "demo",
    "root": "$trial/project",
    "managed_root": "$trial/trees",
    "trusted": true,
    "profiles": ["dev"],
    "checks": [],
    "max_corrections": 0,
    "elapsed_ms": 60000
  }]
}
EOF
"$binary" --data-dir "$store" daemon start
"$binary" --data-dir "$store" profile register dev
printf 'Executable  %s\nStore       %s\nProject     %s\n' "$binary" "$store" "$trial/project"
```

Keep the [workspaces policy](../architecture/workspaces.md) outside the project with mode 0600 and the store at mode 0700. Use the exact canonical project directory printed above. The count demonstration needs no Git history or linked checkout. Never grant trust to an unfamiliar repository just to make a request succeed.

## Configure a custom agent

1. Open the printed project directory. In the **AI Chat** tool window, open the upper-right menu and select **Add Custom Agent**. This opens `~/.jetbrains/acp.json` as described by [JetBrains](https://www.jetbrains.com/help/ai-assistant/acp.html).
2. Use [examples/jetbrains.json](../../examples/jetbrains.json) as a template. Replace the command and the store argument with the absolute paths printed above. Preserve other agent entries and unrelated settings. The example’s `default_mcp_settings` apply to **all** local agents. In an existing configuration, review the effective settings for Superquinch before merging its `agent_servers` entry. Disable both **Pass custom MCP servers** and **Pass IntelliJ MCP server** for this test. If a shared setting would disrupt other agents, use a separate test configuration.
3. Keep `env` empty. Do not paste credentials, session identifiers or provider configuration into the IDE. The owner chooses the profile and repository on the command line. JetBrains launches the bridge as a subprocess using separate arguments.
4. Select **Superquinch** in AI Chat. If it is missing, check JSON syntax, executable permissions, AI Assistant version, organization policy and the daemon’s status. The IDE’s custom MCP forwarding defaults to enabled. Unexpected MCP requests can be denied even if local profile registration succeeded.

## Manual qualification record

Record the OS, IDE edition and full build number from **Help → About**, AI Assistant plugin version from **Settings → Plugins**, Superquinch version, negotiated ACP version, available capabilities and observable outcomes. Omit usernames, absolute private paths, project contents, credentials and raw logs.

| Action | Required observation |
| --- | --- |
| Start a fresh plain-text chat with no attachments or added context. Send `hello café world`. | The deterministic response is `words=3 lines=1 bytes=17`. No provider login or approval prompt appears. |
| Close the project and reopen it. Check `"$binary" --data-dir "$store" session list` in the shell. | The daemon still owns the original session. Record whether AI Chat lists it and whether the IDE offers reopen. |
| Reopen the original conversation if available. Send `second turn`. | The first exchange appears at most once, the new answer is `words=2 lines=1 bytes=11`, and the same session is used. Record unavailable UI actions explicitly. |
| Open another empty directory outside the approved project and try a new chat. | The bridge refuses the mismatched working directory. No new authorized session or turn appears. |
| Close the trial chats, remove only the test agent entry and restore any test-only MCP settings. | Stop the private service with `"$binary" --data-dir "$store" daemon stop`. Review the disposable directory before removing it. |

If an editor adds context automatically, record that behavior and investigate the differing count. A failed test must remain a failure. Keep native qualification open until a versioned run demonstrates the requested behavior.

## Independent transport test

**Passed on 2026-12-30** with the Superquinch 0.1.0 development build on Linux x86_64 and Python 3.14.4. Both ordinary and optimized Python runs passed against the real local daemon, CLI and fake provider. Separate scripted peers confirmed that the client accepts fragmented responses and rejects incorrect counts, permission requests, unexpected output and nonzero process exits.

The test negotiates ACP v1 and requires `agentCapabilities.loadSession` plus `agentCapabilities.sessionCapabilities.list` and `.resume`. The client only requests those methods after verifying the matching capabilities. Loading replays the original user and agent messages. Resuming attaches without replay. Exiting the bridge closes the transport and leaves daemon state intact. The test makes no `session/close` request.

Run `python3 examples/ide_contract.py target/debug/superquinch` from the source root on Linux or macOS. The script creates an isolated temporary home, trusted project and private store, starts the daemon, registers the fake profile, then launches independent bridges for ordinary and team sessions. The team fixture runs two roles and verifies ordered results after a daemon restart. It requests daemon shutdown in a `finally` block. No IDE settings are read or written.

The client follows [ACP v1 initialization](https://agentclientprotocol.com/protocol/v1/initialization) with empty optional client capabilities and its own implementation name. It offers no editor filesystem, terminal, custom MCP or native child UI. It checks [session listing](https://agentclientprotocol.com/protocol/v1/session-list), [load versus resume](https://agentclientprotocol.com/protocol/v1/session-setup) and [prompt updates](https://agentclientprotocol.com/protocol/v1/prompt-turn) independently. It sends a split UTF-8 frame, verifies exact message history after bridge replacement and exercises unknown-method, invalid-path, unauthorized-root and denied-MCP errors. Unexpected server requests, extra stdout, malformed frames, timeouts or failed processes fail the run. See the [ACP design](../protocols/acp.md) for permission routing and cancellation.
