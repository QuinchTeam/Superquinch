# Install and remove Superquinch

**Pre-release.** Build from the [source repository](https://github.com/QuinchTeam/Superquinch) today. A passing source build does not imply a published, signed or supported release. Use a trusted checkout and review [SECURITY.md](SECURITY.md) first.

## Install the CLI from source

Install Rust through [rustup](https://rust-lang.org/tools/install/) and the native compiler tools in [CONTRIBUTING.md](CONTRIBUTING.md). From the checkout root, run the following commands.

```sh
cargo install --locked --path apps/cli
superquinch --version
superquinch demo
```

Cargo normally installs in the user's Cargo binary directory. The CLI includes the daemon, ACP bridge, TUI and supervised fake worker. Source installation of the CLI requires no desktop toolkit, Node.js or provider account. To build the optional desktop application, install the [additional development prerequisites](CONTRIBUTING.md#local-setup) and run `cargo xtask setup` followed by `cargo xtask package`. Locate the ZIP and SHA-256 in the final output. Retain the exact digest separately if transferring the file.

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

A self-built local ZIP has no GitHub attestation. Review its inputs and compare it to your independently retained build digest. As an additional structural check from a matching trusted source checkout, run `python3 -I -B tools/verify_package.py /absolute/path/to/archive.zip --sha256 EXPECTED_DIGEST`. Use `python` on Windows. The check reads the manifest and files without running any package code.

### Install side by side

Extract only the authenticated archive into a **new, private, version-specific directory** outside the repository, provider homes and workspaces. Preserve executable bits on Unix. Do not reuse a directory containing an older build. The binaries are at the archive root. Documentation links into source code or developer tools require the matching source checkout. Use their absolute paths or add that directory to your personal PATH.

```sh
./superquinch --version
./superquinch demo
./superquinch daemon start
./superquinch tui --once
./superquinch daemon stop
```

On Windows use `.\superquinch.exe`. Run `superquinch-desktop` while the daemon is running to open the optional dashboard. The [operator guide](docs/architecture/interfaces.md) covers safe intervention. [Zed setup](docs/providers/zed.md) uses the CLI executable. Recheck any absolute path in an editor after a version change.

## Upgrade, roll back or remove

Stop reconnecting clients and the old daemon. Use [offline recovery](docs/implementation/recovery.md) with the candidate executable. Keep the original binary and data directory together until the new store and external effects have been reviewed. To roll back, stop the candidate, reconcile changes and start the old executable with the preserved original state. Never open a migrated store in an older executable.

To uninstall, stop the matching daemon, close dashboards and remove the custom editor entry and personal PATH entry. Remove only the dedicated version directory you created, or run `cargo uninstall superquinch-cli` for a Cargo install. Program removal preserves private state, policy files, provider logins, archives, Git branches and worktrees. Review them separately under your retention policy. Avoid deleting a store needed to reconcile pending work.
