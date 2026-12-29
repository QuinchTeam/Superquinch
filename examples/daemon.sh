#!/usr/bin/env bash
# Run from the workspace root after cargo build -p superquinch-cli.
set -euo pipefail

binary="${1:-target/debug/superquinch}"
command -v jq >/dev/null || { printf 'This example needs jq.\n' >&2; exit 1; }
[[ -x "$binary" ]] || { printf 'Build superquinch-cli first.\n' >&2; exit 1; }

# Canonicalize the freshly created private directory, including the macOS /tmp alias.
directory=$(mktemp -d /tmp/sq.XXXXXXXX)
directory=$(cd "$directory" && pwd -P)
printf 'Private example store: %s\n' "$directory"
local_agent() { "$binary" --data-dir "$directory" --json "$@"; }

local_agent daemon start
trap 'local_agent daemon stop >/dev/null || true' EXIT
local_agent profile register dev
lead=$(local_agent session create dev | jq -er .session)
worker=$(local_agent session create dev --parent "$lead" | jq -er .session)
message=$(local_agent message send "$lead" "$worker" 'Count these words.' | jq -er .message)
task=$(local_agent task assign "$worker" count | jq -er .task)

local_agent daemon stop
local_agent daemon start
local_agent session list
result=$(local_agent task execute "$worker" "$task")
jq -e --arg id "$message" '.acknowledged_through == $id and .output == "words=3 lines=1 bytes=18"' <<<"$result" >/dev/null
local_agent daemon stop
local_agent daemon start
saved=$(local_agent task result "$task")
[[ "$result" == "$saved" ]]
printf '%s\n' "$saved"
local_agent session history "$worker"
local_agent session cancel "$lead"
local_agent daemon stop
trap - EXIT
