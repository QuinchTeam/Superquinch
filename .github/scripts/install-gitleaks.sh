#!/usr/bin/env bash
# For GitHub-hosted runners. Only expose the verified executable on PATH.
set -euo pipefail

version=8.30.1
case "$RUNNER_OS-$RUNNER_ARCH" in
  Linux-X64)
    asset=linux_x64.tar.gz
    checksum=551f6fc83ea457d62a0d98237cbad105af8d557003051f41f3e7ca7b3f2470eb ;;
  macOS-ARM64)
    asset=darwin_arm64.tar.gz
    checksum=b40ab0ae55c505963e365f271a8d3846efbc170aa17f2607f13df610a9aeb6a5 ;;
  macOS-X64)
    asset=darwin_x64.tar.gz
    checksum=dfe101a4db2255fc85120ac7f3d25e4342c3c20cf749f2c20a18081af1952709 ;;
  Windows-X64)
    asset=windows_x64.zip
    checksum=d29144deff3a68aa93ced33dddf84b7fdc26070add4aa0f4513094c8332afc4e ;;
  *) echo "Unsupported Gitleaks runner: $RUNNER_OS-$RUNNER_ARCH" >&2; exit 1 ;;
esac

dir="$RUNNER_TEMP/superquinch-gitleaks"
mkdir -p "$dir/bin"
cd "$dir"
archive="gitleaks_${version}_$asset"
curl --proto '=https' --proto-redir '=https' -fsSL --retry 3 \
  "https://github.com/gitleaks/gitleaks/releases/download/v$version/$archive" -o "$archive"
if command -v sha256sum >/dev/null; then
  printf '%s  %s\n' "$checksum" "$archive" | sha256sum -c -
else
  printf '%s  %s\n' "$checksum" "$archive" | shasum -a 256 -c -
fi
if [[ $RUNNER_OS == Windows ]]; then
  # Git Bash no longer bundles unzip. Windows ships bsdtar with ZIP support.
  "$SYSTEMROOT/System32/tar.exe" -xf "$archive" -C bin gitleaks.exe
  cygpath -aw bin >> "$GITHUB_PATH"
else
  tar -xzf "$archive" -C bin gitleaks
  printf '%s\n' "$dir/bin" >> "$GITHUB_PATH"
fi
