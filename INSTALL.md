# Install and remove Superquinch

**Pre-release.** Build from the [source repository](https://github.com/QuinchTeam/Superquinch) today. A passing source build does not imply a published, signed or supported release. Use a trusted checkout and review [SECURITY.md](SECURITY.md) first.

**Already using Superquinch?** Keep the old executable and its store together. A new daemon can migrate the default store and dispatch pending work at startup. Install the candidate separately, use a fresh directory for the [smoke test](#test-a-fresh-store) and follow [offline recovery](docs/implementation/recovery.md) before switching clients. Running `cargo install` against the previous installation root can replace the executable needed for rollback.

## Desktop

The desktop binary includes its local service. After building or extracting a trusted package, open the application directly. The CLI is optional for everyday chat. Keep the original binary and a backup before migrating existing state.

For a source build, install the pinned toolchain and [desktop prerequisites](CONTRIBUTING.md#local-setup). In the repository root, run the following once per checkout or upgrade.

```sh
cargo xtask setup
cargo xtask build
```

Open `target/desktop/release/superquinch-desktop` in your file manager. On Windows the filename ends in `.exe`. For a permanent installation, keep a copy in a dedicated, private, versioned directory outside source trees. Do not point a long-lived launcher at a build directory writable by untrusted code. No system service or login item is installed.

Use **Start local service**, **Harnesses** and **New session** in the [desktop walkthrough](docs/desktop.md). The default store is shared with the CLI. The optional `--data-dir` argument selects another private, absolute path. An idle older daemon can be replaced after confirmation. Keep all clients idle during that transition.

### Linux launcher and dock icon

GNOME matches the window to a desktop entry named `org.quinchteam.superquinch.desktop`. To install or update the launcher for your user, set `binary` to the absolute path of your installed copy. Run these commands from the matching source checkout with `desktop-file-utils` installed.

```sh
binary="$HOME/.local/opt/superquinch/VERSION/superquinch-desktop"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
test -x "$binary" &&
  install -Dm644 apps/desktop/src-tauri/icons/icon.png \
    "$data/icons/hicolor/256x256/apps/org.quinchteam.superquinch.png" &&
  desktop-file-install --dir="$data/applications" --set-key=Exec --set-value="\"$binary\"" \
    apps/desktop/linux/org.quinchteam.superquinch.desktop
```

Close any old windows and open **Superquinch** from the applications menu. If an older launcher is pinned separately, unpin it and pin the new window. To remove the launcher, delete the matching `.desktop` and `.png` files under `$data`.

## Install the CLI from source

Install Rust through [rustup](https://rust-lang.org/tools/install/) and the native compiler tools in [CONTRIBUTING.md](CONTRIBUTING.md). Start in the checkout root. Choose a trusted local installation directory outside repositories, provider homes and workspaces. On Linux and macOS this example creates a new private prefix under your home directory.

```sh
prefix=$(mktemp -d "$HOME/sq-cli.XXXXXXXX") &&
  cargo install --locked --path apps/cli --root "$prefix" &&
  NEW_CLI="$prefix/bin/superquinch" &&
  printf 'Installed %s\n' "$NEW_CLI"
```

On Windows, use PowerShell with a trusted local application directory.

```powershell
$prefix = Join-Path $env:LOCALAPPDATA ("sq-cli-" + [guid]::NewGuid())
New-Item -ItemType Directory -Path $prefix -ErrorAction Stop | Out-Null
cargo install --locked --path apps/cli --root $prefix
if (-not $?) { throw "Installation failed" }
$NewCli = Join-Path $prefix "bin\superquinch.exe"
$NewCli
```

Stop on any error. Keep the printed path and [test the installed CLI](#test-a-fresh-store) in the same shell. The CLI includes the daemon, ACP bridge, TUI and supervised fake worker. Source installation of the CLI requires no desktop toolkit, Node.js or provider account. To build the optional desktop application, install the [additional development prerequisites](CONTRIBUTING.md#local-setup) and run `cargo xtask setup` followed by `cargo xtask package`. Locate the ZIP and SHA-256 in the final output. Retain the exact digest separately if transferring the file.

## Portable ZIPs

The builder targets Linux x86-64 with glibc, Apple silicon macOS and x64 Windows with WebView2. Use a system with a compatible runtime and CPU. Linux desktop builds require GTK 3 and WebKitGTK 4.1, plus their runtime dependencies. Linux process checks require procfs. macOS desktop archives currently contain a command-line executable, without an app bundle or notarization. Windows executables do not carry an Authenticode signature. A GitHub attestation cannot replace OS signing. Follow local software approval policies. Never bypass OS security warnings.

### Authenticate before extraction

When a release exists, use its exact version, trusted full commit and platform archive. Download it and `SHA256SUMS` from the project's [Releases page](https://github.com/QuinchTeam/Superquinch/releases). Use a current [GitHub CLI](https://cli.github.com/manual/gh_attestation_verify) with attestation support. For a POSIX shell, set `ARCHIVE` to the ZIP filename, `COMMIT` to the approved 40-character revision and run the following commands in the download directory.

```sh
for file in SHA256SUMS "$ARCHIVE"; do
  gh attestation verify "$file" --repo QuinchTeam/Superquinch \
    --signer-workflow QuinchTeam/Superquinch/.github/workflows/release.yml \
    --source-ref refs/heads/main --source-digest "$COMMIT" --deny-self-hosted-runners || exit 1
done
shasum -a 256 "$ARCHIVE"
```

On PowerShell use the same `gh attestation verify` arguments on one line per file and `Get-FileHash -Algorithm SHA256 -LiteralPath $Archive`. Compare the full hash and filename with the exact entry in the verified `SHA256SUMS`. If any check fails or provenance is missing, stop. A checksum downloaded alongside an unverified archive cannot establish trust on its own.

A self-built local ZIP has no GitHub attestation. Review its inputs and compare it to your independently retained build digest. Keep its original `superquinch-VERSION-TARGET.zip` filename. On the matching host platform, set `ARCHIVE` to its absolute path and `EXPECTED_SHA256` to the retained digest. From a matching trusted source checkout run `python3 -I -B tools/verify_package.py "$ARCHIVE" --sha256 "$EXPECTED_SHA256"`. Use `python` and PowerShell variables on Windows. This offline check reads the manifest and files without running any package code.

### Install side by side

Extract only the authenticated archive into a **new, private, version-specific directory** outside the repository, provider homes and workspaces. Preserve executable bits on Unix. Do not reuse a directory containing an older build. Documentation links into source code or developer tools require the matching source checkout. In the extracted directory, set `NEW_CLI="$(pwd -P)/superquinch"` on Unix or `$NewCli = (Resolve-Path .\superquinch.exe -ErrorAction Stop).Path` in PowerShell.

## Test a fresh store

Use the absolute path from the source install or ZIP. Choose a short, local state path without symlinks outside all repositories. This test leaves the printed directory for inspection and stops only a daemon it successfully started. Keep that path for every command, including any manual cleanup.

```sh
(
  set -eu
  "$NEW_CLI" --version
  "$NEW_CLI" demo
  trial=$(mktemp -d "$HOME/sq-trial.XXXXXXXX")
  printf 'Trial store %s\n' "$trial"
  "$NEW_CLI" --data-dir "$trial" daemon start || exit 1
  trap '"$NEW_CLI" --data-dir "$trial" daemon stop || exit 1' EXIT
  "$NEW_CLI" --data-dir "$trial" tui --once
)
```

On Windows let the daemon create the new directory with a private access list. Run this block as a unit in PowerShell.

```powershell
& {
    & $NewCli --version
    if (-not $?) { throw "Version check failed" }
    & $NewCli demo
    if (-not $?) { throw "Demo failed" }
    $trial = Join-Path $env:LOCALAPPDATA ("sq-trial-" + [guid]::NewGuid())
    "Trial store $trial"
    & $NewCli --data-dir $trial daemon start
    if (-not $?) { throw "Startup failed" }
    try {
        & $NewCli --data-dir $trial tui --once
        if (-not $?) { throw "Dashboard check failed" }
    } finally {
        & $NewCli --data-dir $trial daemon stop
        if (-not $?) { throw "Shutdown failed" }
    }
}
```

Expect a version, a completed fake demo, an empty dashboard snapshot and a clean stop. No credentials are required. On Unix, with Bash and jq, run `bash examples/daemon.sh "$NEW_CLI"` from the matching source checkout for an additional offline restart and delivery check.

Use absolute paths until you decide which version to keep. Run the matching `superquinch-desktop --data-dir ABSOLUTE_PATH` to open that store. Review the start prompt if the service is offline. The [operator guide](docs/architecture/interfaces.md) covers safe intervention. [Zed setup](docs/providers/zed.md) uses the CLI executable. Recheck any absolute path in an editor after a version change.

## Upgrade, roll back or remove

Stop reconnecting clients and the old daemon. Use [offline recovery](docs/implementation/recovery.md) with the candidate executable. Keep the original binary and data directory together until the new store and external effects have been reviewed. To roll back, stop the candidate, reconcile changes and start the old executable with the preserved original state. Never open a migrated store in an older executable.

To uninstall, stop the matching daemon, close dashboards and remove the custom editor entry and personal PATH entry. Remove only the dedicated version directory you created, or use `cargo uninstall --root "$prefix" superquinch-cli` for the chosen side-by-side Cargo installation. Verify the prefix before uninstalling. Program removal preserves private state, policy files, provider logins, archives, Git branches and worktrees. Review them separately under your retention policy. Avoid deleting a store needed to reconcile pending work.
