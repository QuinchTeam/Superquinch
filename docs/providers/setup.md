# Configure an experimental provider

Superquinch uses one installation and a dedicated home per approved provider profile. No real provider is enabled by default. The desktop hides the development fake. A real provider may send code and prompts off-device, run tools and bill an account. Use only trusted software, an approved workspace and your own authorized identity. Never copy tokens or sign-in caches.

## Connect from the desktop

The [desktop app](../desktop.md) can start the local service and register an **already installed** command-line harness. Check the [version table](#check-the-integration-boundary) first. The app does not install or update providers.

1. Open **Harnesses** and choose **Connect** for a provider. For a new configuration the app suggests the first [local candidate](#find-local-programs), if any. Verify the publisher independently. Use **Browse** to choose the intended executable if necessary. The desktop and your shell can have different search paths.
2. Choose a profile name and a trusted **Project folder**. Leave **Profile home** blank to create an owner-only directory beside the service data directory, or choose an existing dedicated private home. Keep it outside repositories and separate from workspaces, provider installations, key directories and daemon state. Never select your normal home or personal harness configuration. For Claude Code, select the [private API key file](claude.md#provide-an-api-key) or an already provisioned foreground service.
3. Choose **Review connection**. The app checks paths and hashes the program without running it. Compare the resolved executable, any selected link, workspace, home, key file path if present, required version, digest and tool approval setting. A digest identifies bytes. It cannot authenticate the publisher or all dependencies.
4. Choose **Trust and connect** and confirm the native dialog. This authorizes a version probe, saving the approved configuration in private `providers.json` and registering the profile. The probe runs code with a temporary home and neutral working directory. It sends no objective. A stale review or changed configuration requires a new review. If registration cannot be confirmed after saving, refresh and review the existing entry before continuing.
5. **Registered** confirms a local binding. Check the account separately using the provider instructions below. Use **Manage** to review the same installation again. Keep its original account, workspace and executable.

| Harness | After registration |
| --- | --- |
| [Codex](codex.md#desktop-sign-in) | Select **Sign in with ChatGPT**. If Codex requests a device code, choose **Open sign-in page** and enter the displayed code yourself. Device login must be permitted for your account. |
| [Claude Code](claude.md#provide-an-api-key) | The first turn uses the configured API key. Registration cannot confirm API access. There is no subscription login. |
| [Antigravity](antigravity.md#desktop-sign-in) | Select **Sign in with Google**. The CLI can open its browser flow when it reports that authentication is required and advertises the supported method. |

An already authorized dedicated home can be reused. Sign-in can involve network access. Keep device codes private. After cancellation or timeout, check the provider before trying again. A provider may have completed the request. Superquinch cannot verify which person, organization or plan will pay for a turn.

Choose **New session** or **Use as lead** when ready. An empty chat starts no turn. With multiple members, **Everyone** sends the objective to each member separately. **Lead plans first** sends it only to the lead and lets you review proposed assignments. Sending or queuing work can incur charges for each recipient. The [Team panel](desktop-evidence.md#what-the-desktop-shows) reports available runtime details. Model and speed selection remain with the harness.

## Find local programs

Run `superquinch providers` to list compiled adapters. To look for local programs without starting them, use an ordinary shell with a trusted PATH.

```sh
superquinch providers --installed
superquinch providers --installed --json
```

The [shared CLI and desktop inventory](../../crates/client/src/inventory.rs) checks the documented command names [codex](https://learn.chatgpt.com/docs/codex/cli), [claude](https://code.claude.com/docs/en/setup) and [agy](https://antigravity.google/docs/getting-started/?app=antigravity&tab=cli) (reviewed 2026-12-30). It ignores the Antigravity IDE launcher. On Unix a `file` has at least one execute bit. A `link` is a final symlink whose target was never read. It could be broken. Windows checks local fixed-drive `.exe` files only and omits reparse points, batch and PowerShell shims.

Treat every path as **unverified**. The scan reads filesystem metadata, including on mounted PATH directories. It never opens program contents, checks sign-in, reads private policies, registers a profile or connects to a daemon. The desktop reads existing configuration separately. The output may reveal personal paths. Keep it private.

The JSON object contains `providers` with ordered `candidates` (`path` and `kind`), `checked_directories`, `skipped_entries` and `truncated`. The scan considers the first 256 entries and retains up to eight matches per provider. Either limit can set `truncated`. A missing candidate only describes the directories checked.

The scan skips duplicate directories, relative entries, parent traversal, directory links, checkouts with a `.git` marker, unreadable entries, paths longer than 2,048 UTF-8 bytes and names that fail display or credential checks. A tool installed under a Git-based version manager may be excluded. Use a trusted standalone installation outside any checkout. The separate `profile discover` step below **executes** the configured program.

## Check the integration boundary

| Provider | Accepted version output | Invocation and authentication | Offline evidence on 2026-12-30 |
| --- | --- | --- | --- |
| [Codex](codex.md) | `codex-cli 0.169.0` | App Server stdio. Dedicated `HOME` and `CODEX_HOME`. Provider-managed file storage and optional ChatGPT device login. No shared keyring, gateway sign-in or API environment fallback. | Linux schemas, native thread listing and three turns against a local model fixture, including resume after restart. Scripted device login and runtime reports. |
| [Claude Code](claude.md) | `2.1.353 (Claude Code)` | Text-only print mode. Dedicated `HOME` and `CLAUDE_CONFIG_DIR`. Operator-provided API key from a private file or a foreground daemon environment. | Isolated Linux help and version. Scripted key handling, print streams and agent reports. |
| [Antigravity](antigravity.md) | `1.6.4` | ACP v1 client. Dedicated `HOME`, sandbox flag and provider-managed browser login when available. No environment key fallback. Requires evidence of default permission mode before prompting. | Isolated Linux initialization. Scripted authentication, prompts, permissions, steering, cancellation, runtime reports and native continuation. |

These are strict compatibility gates. Live desktop sign-in, authenticated turns, paid behavior, complete sandbox coverage and separation of two real accounts under one OS user remain **unverified on all platforms**. No external adapter has release support. [Setup tests](../../apps/daemon/src/setup/tests.rs) and [login tests](../../apps/daemon/src/setup/tests/login.rs) use disposable files and scripted programs. A [Unix team test](../../apps/cli/tests/daemon/ide/team/harnesses.rs) runs all three adapters together against disposable local executables. It checks native IDs, independent continuation, workspace contention and partial results through a full daemon restart. All three parsers and the shared contract run without providers on all CI targets. Native probes elsewhere remain unverified. Follow [qualification requirements](../implementation/backlog.md) before changing any gate.

### What the profile boundary guarantees

Each real provider may appear once per policy and once per store. You can register multiple fake profiles. Every profile has a unique label and can own multiple sessions. Changing a profile's executable pin, home, workspace identity, settings or approval policy invalidates its binding. Replacing the policy or restarting the daemon does not free a provider for another account. Restore the original trusted policy to continue existing sessions.

A binding identifies local configuration. Superquinch cannot detect a sign-in change inside the same provider home, a different key in the same file or a changed environment key after restart. Never switch an existing profile to another account. Keep separate trust domains under separate OS identities and private stores. There is no automatic account switching after rate limits.

- **Codex** requests `cli_auth_credentials_store="file"`. Confirm that managed settings permit this and that no gateway sign-in is required. Preserve administrative policy. If either condition is uncertain, keep the adapter disabled. Check the [App Server authentication restrictions](desktop-evidence.md#codex-app-server) before considering distribution or hosted use.
- **Claude Code** uses one key source in bare mode. A file-backed profile binds the file identity. Replacing the file invalidates the binding. A second home cannot select another key. See the [authentication evidence](capability-matrix.md#claude-code).
- **Antigravity** owns the browser flow and any cached Google sign-in. An authenticated ACP status can identify configured access without proving that credentials are still valid. Never use login to switch accounts for an existing profile.

The [offline isolation tests](../../apps/cli/tests/daemon/providers/isolation.rs) reject two distinct labels and homes for the same provider and repeat registration after policy replacement and restart. Two separate test stores use one scripted Codex peer, identical labels, native IDs and request keys. Each resumes from its own home and rejects the other's task ID. This establishes local routing only. Run `cargo test --locked -p superquinch-cli --test daemon providers::isolation::` on Unix to reproduce the checks.

Qualifying independent accounts still requires authorized, version-specific checks of effective identity, managed settings and credential fallback on each target OS.

## Bind a profile

These are the manual CLI steps. Skip them for a profile registered from the desktop.

1. Confirm the daemon data location with [the local protocol guide](../protocols/local.md). Create a separate, empty profile home with mode `0700` on Unix or an owner-only ACL on Windows. Keep it outside repositories and separate from the data directory and every workspace. Use absolute paths with no symlink aliases. On macOS use the resolved path under `/private` for temporary directories.
2. Independently verify the executable and publisher. Prefer an official standalone native binary in an owner-controlled, non-writable-by-others installation outside any checkout. Review [the supervisor rules](../architecture/supervision.md) for interpreters and path restrictions. Never select an executable from an untrusted project or from a recommendation in tool output.
3. If necessary, use the vendor's own supported authentication in the dedicated environment outside Superquinch. Match the intended home variables and storage policy above. Preserve managed controls. Do not disable a required policy, substitute credentials, or repoint a profile at another account. A provider configuration that requires unverified startup hooks or account fallback is ineligible.
4. Create `providers.json` directly inside the daemon data directory. Use a single regular file owned by you, mode `0600` on Unix or the same private DACL as the data store on Windows. Keep the file out of Git. This example needs your real paths.

```json
{
  "profiles": [
    {
      "name": "review",
      "provider": "codex",
      "binary": "/opt/trusted/bin/codex",
      "workspace": "/home/developer/src/review",
      "home": "/home/developer/.local/share/review-home",
      "trusted": true,
      "approvals": false
    }
  ]
}
```

5. Run `superquinch daemon start` followed by `superquinch --json profile discover review`. **Discovery executes the specified program with `--version`.** It uses a fresh home and neutral working directory. There is no PATH search. Compare the version and digest with the installation you independently approved. A script pin binds script and interpreter bytes, with package dependencies still under your control. Discovery alone is no proof of publisher identity.
6. Add `"sha256"` to the same profile object, with the reported 64 lowercase hex digits as its value. Run discovery again and check `pinned`. Register once with `superquinch profile register review --provider codex`. Registration verifies the digest and exact version again. The store retains the adapter name, profile label and a policy digest including directory identities. It does not retain provider credentials or the paths from this file.
7. Run `superquinch session create review`. Use the returned session ID for `task assign` and `task execute` as in [the CLI guide](../protocols/local.md). Execution is when a turn can incur charges. `profile sessions review` starts a separate discovery exchange on supported providers. It returns the first bounded page of native IDs matching this workspace. No third-party session import or prompt replay is implied.

For Claude Code, set `"provider": "claude"` and supply the absolute `claude_key_file` path in the profile before registration, or omit it and run `superquinch daemon run` in a private operator session provisioned with `ANTHROPIC_API_KEY`. Both the desktop and detached CLI launchers clear the environment. Use the matching provider name for registration. See [API key requirements](claude.md#provide-an-api-key). A profile home may contain vendor-managed secrets. Never commit or share it.

## Permissions and intervention

New desktop profiles disable tool approvals. Reviewing a preconfigured profile preserves its policy. To enable one-use approvals for supported providers, explicitly set `"approvals": true` **before registration** in the manual policy. This controls requests received from the provider. Providers may have their own built-in rules. An app-level denial cannot sandbox a process. Do not start a harness in an untrusted workspace.

In the desktop **Team** panel, open **Session details** and choose **Listen for approval** when available. Stay on that session. Only the active listener can **Review** a request. For a supported live turn, **Redirect** sends a steer and **Interrupt turn** requests cancellation. An ordinary chat follow-up [queues a separate turn](desktop-evidence.md#queue-and-recovery).

From the CLI, start `superquinch approval watch SESSION` before the turn from another terminal. The listener waits for one request for 30 seconds. Inspect the exact tool, arguments and workspace. An accepted command may escape a read-only provider sandbox. Only approve a specific action you understand. Respond with `approval allow SESSION ID DIGEST` or `approval deny SESSION ID DIGEST` within the challenge's 30-second lifetime. A new action needs another watch. Missing authority, expiry, replay, cancellation, changed scope and failed checks do not grant access. A decision receipt records a decision, never proof of tool execution.

Use `session inspect SESSION` for current evidence. A live preview is bounded and may omit earlier text. A saved native ID means history may be resumable. It proves no process is alive. `session steer SESSION TASK TEXT` requires a supported live turn. `session interrupt SESSION TASK` requests cancellation. Read `task result TASK` to distinguish completion, confirmed interruption and unknown outcome. Never repeat uncertain controls blindly.

## Troubleshooting

- **A Codex follow-up failed with `-32005`.** Check `superquinch task result TASK` for the recorded failure. Older daemons rejected [unloaded threads](codex.md#stored-and-loaded-threads) before sending a prompt. Update the CLI and restart the daemon when no work is running. Keep the registered profile and permissions unchanged. A failed session stays terminal. Create a new session and use that same session ID for both turns. Each execution may incur charges.
- **Unsafe profile** can indicate links, bad modes, overlapping homes, a replaced directory or automatic provider settings. Inspect [the exact exclusions](../../apps/daemon/src/policy.rs). Keep managed controls intact. Use a clean approved workspace or the fake when incompatible.
- **Unexpected version** requires new versioned fixtures and review. Do not edit version text to masquerade as another binary.
- **Disconnected** leaves effects uncertain. Check provider history, source changes and logs before deciding how to proceed. Output exceeding the wire budget fails closed. No provider turn is automatically retried.
- **No sign-in prompt.** Registration and normal turns never start login. Use **Manage**, review and confirm the existing profile, then choose the provider's sign-in button. Codex can report an existing ChatGPT account. Antigravity can decline a new login when account status is uncertain. Claude Code uses only the selected API key source. The [capability matrix](capability-matrix.md) describes additional upstream options.
