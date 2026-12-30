# Zed with Superquinch

[Zed custom agents](https://zed.dev/docs/ai/external-agents) can run the [ACP bridge](../protocols/acp.md) over stdio. These instructions use a disposable directory, the deterministic fake and no editor-provided tools. Use a private test project with no secrets. Check organizational policy before adding custom agents.

## Start the daemon

In the Superquinch source root on Linux or macOS, use a dedicated shell. Keep the printed paths for the next steps. Use short, canonical paths on macOS.

```sh
set -eu
cargo build --locked -p superquinch-cli
umask 077
binary="$(pwd -P)/target/debug/superquinch"
trial=$(mktemp -d /tmp/sq-zed.XXXXXXXX)
trial=$(cd "$trial" && pwd -P)
store="$trial/store"
mkdir "$trial/project" "$trial/trees" "$store"
cat > "$store/workspaces.json" <<EOF
{"repositories":[{
  "name":"demo","root":"$trial/project","managed_root":"$trial/trees",
  "profiles":["dev"],"trusted":true,"checks":[],
  "max_corrections":0,"elapsed_ms":60000
}]}
EOF
"$binary" --data-dir "$store" daemon start
"$binary" --data-dir "$store" profile register dev
printf 'Binary %s\nStore %s\nOpen %s\n' "$binary" "$store" "$trial/project"
```

## Connect and reopen

1. Merge the `superquinch` entry from [zed.json](../../examples/zed.json) into the user settings under `agent_servers`. Set `command` to the printed binary and the argument after `--data-dir` to the store. Keep existing settings. Do not put this in a repository. Disable forwarding unrelated MCP servers for the trial.
2. Open exactly the printed project directory. Open the Agent panel, choose the **+** menu and select **superquinch** under External Agents. A different root, additional directories or an unmatched server proposal will fail closed.
3. Enter `Review the local plan`. Expect `words=4 lines=1 bytes=21`. Record the session ID from `"$binary" --data-dir "$store" session list`.
4. Quit and restart Zed. Reopen the existing thread. If testing daemon recovery, stop and restart it between editor runs with `daemon stop` and `daemon start` using the same store. The original question and reply should survive. Enter `Continue this saved session` and expect `words=4 lines=1 bytes=27` in the same session. Starting a new thread creates another session.
5. Remove the custom entry when finished. Stop the daemon with `"$binary" --data-dir "$store" daemon stop`. Inspect the private directory before deleting it. The daemon and Zed can both retain transcript data.

The fake counts prompt text. It cannot edit the project. To try a reviewed harness later, follow [provider setup](setup.md), align the authorized workspace and profile in both policies, and change the bridge arguments. Approval requires an enabled profile and a live listener. Always inspect **View Raw Input** before deciding. For [MCP](../protocols/mcp.md), use a dedicated reviewed Git repository.

## Qualification

On 2026-12-30, Zed 1.33.0 (3b41dc2) on Linux x86-64 ran the development build in a separate X11 display with a disposable home. The custom agent completed the two prompts above with the same daemon session across editor and daemon restart. A separate run used the [scripted ACP provider](../../apps/cli/tests/fixtures/agy.sh) with no vendor login. The native UI showed both one-time permission choices, delivered rejection and acceptance separately, stopped the held turn and resumed on the next prompt. The fixture reports the choice without executing the displayed operation.

The [compiled integration tests](../../apps/cli/tests/daemon/ide.rs) cover lost clients, changed policy and late permissions. Real accounts, live MCP installations, other Zed builds and native macOS or Windows UI remain unqualified. The [independent contract](../../examples/ide_contract.py) runs without Zed.
