#!/usr/bin/env bash
# Run from the repository root after cargo build -p superquinch-cli.
set -euo pipefail

binary="${1:-target/debug/superquinch}"
command -v jq >/dev/null || { printf 'This example needs jq.\n' >&2; exit 1; }
[[ -x "$binary" ]] || { printf 'Build superquinch-cli first.\n' >&2; exit 1; }

directory=$(mktemp -d /tmp/sq.XXXXXXXX)
directory=$(cd "$directory" && pwd -P)
printf 'Private example store: %s\n' "$directory"
local_agent() { "$binary" --data-dir "$directory" --json "$@"; }

local_agent daemon start
trap 'local_agent daemon stop >/dev/null || true' EXIT
local_agent profile register example
lead=$(local_agent session create example | jq -er .session)
worker=$(local_agent session create example --parent "$lead" | jq -er .session)
for session in "$lead" "$worker"; do
    local_agent memory bind "$session" --project engine --workspace main
done

# A parent relationship grants no access to private facts.
fact=$(printf '%s' 'Use the cobalt message format.' |
    local_agent memory add "$lead" --kind contract --source QNC-050 | jq -er .fact)
local_agent memory search "$worker" cobalt | jq -e '.packet.ids == []' >/dev/null
local_agent memory grant "$lead" "$fact" "$worker" --ttl 300
packet=$(local_agent memory search "$worker" cobalt)
jq -e --arg fact "$fact" '.packet.ids == [$fact]' <<<"$packet" >/dev/null
bytes=$(jq -er '.packet.text | utf8bytelength' <<<"$packet")

# The reviewed reference survives a restart. Execution rechecks the grant.
task=$(local_agent task assign "$worker" count | jq -er .task)
local_agent memory attach "$worker" "$task" --fact "$fact"
local_agent daemon stop
local_agent daemon start
result=$(local_agent task execute "$worker" "$task")
jq -e --arg suffix "bytes=$bytes" '.output | endswith($suffix)' <<<"$result" >/dev/null
printf '%s\n' "$result"

local_agent memory revoke "$lead" "$fact" "$worker"
local_agent memory search "$worker" cobalt | jq -e '.packet.ids == []' >/dev/null
local_agent memory forget "$lead" "$fact"
local_agent memory reindex | jq -e '.facts == 0' >/dev/null
local_agent daemon stop
trap - EXIT
