# Local process supervision

The [supervisor](../../crates/supervisor/src/lib.rs) owns child creation. The daemon owns turn authorization, provider arguments and interpretation of results. The desktop host uses the daemon's separate setup path for explicit probes and sign-in. An installed program executes with the operator's OS privileges. **A digest is a change detector. It cannot establish that a program is safe.** Verify the installation and its origin before allowing even a version probe.

## Trust and discovery

The shared CLI and desktop [PATH inventory](../providers/setup.md#find-local-programs) reports unverified names to the operator. It has no launch authority or connection to private policy.

[Program](../../crates/supervisor/src/program.rs) resolves configured absolute paths. It never searches a repository or the operator's PATH for an executable. The caller must trust the workspace and supply all other protected roots through `check_excluding` for tools or `check_harness` for providers. The daemon uses its [private policy](../../apps/daemon/src/policy.rs) to supply these exclusions.

- Require an existing workspace below the filesystem root. Treat every enclosing `.git` marker as a repository boundary. Never read its contents during discovery.
- Keep launchers and interpreters outside Git checkouts and all protected roots, including other configured workspaces without Git metadata. Reject parent traversal in supplied paths. Recheck paths, executable bytes and interpreter identity before probe and launch.
- On Unix, walk symlink hops, check root or effective-user ownership and reject group or world write on files. Non-sticky directories follow the same rule with one Linux exception below. Reject set-ID programs and multiply linked non-root executables. Check the workspace device and inode again before starting the process.
- On Windows, require a local drive path to a native `.exe`. Reject reparse points, device paths, alternate streams and [batch files](https://doc.rust-lang.org/std/process/index.html#batch-file-special-handling). Keep ACLs on install paths restricted to trusted writers.
- Prefer a standalone vendor binary in a protected installation directory. A package manager installed inside a Git checkout, a group-writable shim directory or an interpreter in another project will be refused. Choose a separate official installation and configure its absolute path. Do not weaken checks, change a shared installation's permissions or copy a login cache to make discovery work.

**Private Linux installations.** A user can have a private `~/.local` (0700) and a group-writable `bin` (0775) underneath it. Other regular users lack [search permission](https://man7.org/linux/man-pages/man7/path_resolution.7.html) on that ancestor. For native harnesses only, the supervisor accepts such a directory if it belongs to the effective user and group, denies world write and has a same-user 0700 ancestor. All intervening directories must belong to that user. This applies independently to each directory on the launcher and target paths.

The supervisor opens the directory without following links, checks its device and inode and walks parent handles without crossing mounts using [openat2](https://man7.org/linux/man-pages/man2/openat2.2.html). If it cannot establish the private ancestor, including on older kernels, it refuses the exception. It repeats these checks before launch. This rule never applies to executable files, scripts, interpreters, MCP servers or verification programs. It assumes a trusted local filesystem without alternate shared access to the same subtree.

The maximum file size is 1 GiB. For a native image, the pin is SHA-256 of its exact bytes. For a Unix script, the supervisor recognizes only `#!/bin/sh`, `#!/usr/bin/python3` and `#!/usr/bin/env node`. It resolves Node beside the configured launcher and starts the checked interpreter directly with the script path as an argument. It never interpolates prompts into shell text. Script pins hash the concatenation of the ASCII bytes `superquinch-script-v1`, one zero byte, the 32-byte script SHA-256 and the 32-byte interpreter SHA-256.

A pin covers neither shared libraries nor programs loaded by a wrapper. An npm launcher can invoke a different native program after an update. Keep the entire package trusted. Treat any digest or version mismatch as a new installation review. Filesystem checks cannot exclude replacement between authorization and use by a same-user writer. See the [threat model](../security/threat-model.md).

## Environment and credentials

The [launcher](../../crates/supervisor/src/lib.rs) clears the inherited environment. Version probes run exactly `--version` under a fresh temporary working directory, using it for home, configuration and temporary paths. Unix creates that directory with mode 0700. The probe accepts one successful, control-free UTF-8 line of up to 256 bytes, with or without a final newline. It receives no provider credentials from the supervisor.

Real launches set the checked workspace as the current directory. Only the following environment choices are available to the adapter host.

| Purpose | Values |
| --- | --- |
| Profile directories | Existing absolute paths for `HOME`, `USERPROFILE`, `APPDATA`, `LOCALAPPDATA`, `CODEX_HOME` and `CLAUDE_CONFIG_DIR`. Repeated names are rejected. |
| System commands | Fixed `/usr/bin:/bin` on Unix. Windows retains `SystemRoot`, uses its System32 and Windows directories for PATH, and sets `NoDefaultCurrentDirectoryInExePath=1`. |
| Output and privacy | `NO_COLOR=1` and `DO_NOT_TRACK=1`. Version probes and the explicit Claude API mode also set `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1`. These settings cannot enforce network isolation. |
| Claude API mode | Only the restricted bare print invocation can receive `ANTHROPIC_API_KEY`. A foreground operator supplies the environment source or a dedicated private file is explicitly bound to that profile. The file path and filesystem identity are checked before launch. The launcher accepts one bounded API key and never falls back to another source. Detached startup clears the ambient variable. |
| Browser authorization | The separate Antigravity sign-in process may receive validated local display hints on Linux. Remote displays, arbitrary opener commands, X11 authorization files and session bus addresses are excluded. Ordinary turns do not inherit those hints. |

[Desktop setup](../../apps/daemon/src/setup.rs) delegates fixed version checks and short-lived sign-in exchanges to the same supervisor. The native desktop executable also supports the fixed daemon and offline worker roles before constructing a webview. The service survives a window exit. The initiating window owns the Codex and Antigravity sign-in exchanges.

[Claude subscription launches](../../crates/supervisor/src/program/claude.rs) have a different lifetime. After confirmation the supervisor hands a fixed operation to a user-owned terminal. It does not forward input, monitor output, schedule turns or terminate the terminal when the app closes. The private account directory supplies the home and Claude configuration. An explicit status check uses bounded output and verifies the method, exit status and reported directory. Only a sign-in result or a fixed error crosses the desktop boundary. A new or resumed session requires a fresh check.

On Linux the launcher chooses a supported system terminal and resets the environment and working directory inside it using fixed arguments to `/usr/bin/env`. Ptyxis needs a working user runtime on systemd hosts. Windows requests a new console. macOS terminal launch is unavailable. A successful launch cannot establish that a login or session has completed.

A child and its descendants can read their own environment. Use only trusted executables, approved arguments and an authorized account. An installed program may access OS services such as a keychain independently. Empty profiles cannot establish identity isolation. Superquinch does not confine network or filesystem access.

## Transport and cleanup

[LineProcess](../../crates/supervisor/src/lines.rs) owns a bounded Tokio task per child. A single owner handles stdin, stdout, stderr, timeout and cancellation concurrently. A pending write cannot block output collection. Cancelling a receive preserves the pending frame and completion status. A write confirms transport only. An interrupted write has an unknown outcome.

| Resource | Limit or behavior |
| --- | --- |
| Worker slots | Eight per process shared with the deterministic fake. Refuse admission when full. |
| Argument vector | 256 trusted arguments and 64 KiB total payload. Use stdin for prompt text. |
| Input | One queued write, up to 1 MiB per chunk or line and 8 MiB total including delimiters. |
| Output | 1 MiB per line before the LF or CRLF terminator. At most 32,768 lines and 16 MiB total including delimiters. An unterminated final protocol frame fails the attempt. |
| Diagnostics | Discard stderr up to 1 MiB, then fail. Never include its contents in errors. |
| Lifetime | Eight seconds for a probe. Caller-selected process deadline of at most one hour. Two seconds for forced cleanup. No automatic retries of external programs. |

Closing input signals EOF after queued writes. A clean end requires drained pipes and exit code zero. Use `finish` or `terminate` to observe the final status. Dropping the handle requests forced cleanup while the runtime remains alive. The [fake worker](../../crates/supervisor/src/worker.rs) retains its separate, smaller exchange limits and one retry after an unsuccessful exit.

On Unix an ordinary successful exit can still leave a grandchild alive with redirected streams. After output EOF, [waitid with WNOWAIT](https://man7.org/linux/man-pages/man2/waitpid.2.html) observes leader exit before reaping. The unreaped leader keeps the process group ID reserved while the supervisor signals remaining members. The supervisor then waits for the leader and checks the original status. Darwin also [supports WNOWAIT](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/kern/kern_exit.c). The [existing signal error checks](../decisions/0005-local-daemon.md) remain in force. Windows uses a [Job Object](https://learn.microsoft.com/en-us/windows/win32/procthread/job-objects) assigned before the process resumes.

These controls do not guarantee cleanup of deliberately escaped descendants or children surviving a daemon crash. Do not retry an uncertain external effect automatically. Never signal a PID recovered from durable history.

## Evidence

On 2026-12-30, Linux x86-64 probes of isolated native executables returned `codex-cli 0.169.0`, `2.1.353 (Claude Code)` and `1.6.4` for Antigravity. The check used a network-disabled Bubblewrap namespace with a cleared environment, no mounted user home and a temporary private copy of the native Codex binary outside its package manager's checkout. It verified version discovery only. No harness turn, login, account qualification or provider compatibility claim follows from these results.

Run `cargo test --locked -p superquinch-supervisor` to exercise [path and policy fixtures](../../crates/supervisor/src/program/tests.rs), [duplex transport failures](../../crates/supervisor/src/lines/tests.rs) and [tree cleanup](../../crates/supervisor/src/worker/tests.rs) without a provider installation.
