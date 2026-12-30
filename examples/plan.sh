#!/usr/bin/env bash
# From the workspace root, run cargo build -p superquinch-cli then bash examples/plan.sh.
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
left=$(local_agent session create example --parent "$lead" | jq -er .session)
right=$(local_agent session create example --parent "$lead" | jq -er .session)

# The fake workers count different inputs. Only the join requests their results.
local_agent message send "$lead" "$left" 'one two'
local_agent message send "$lead" "$right" 'three'
plan=$(jq -n --arg lead "$lead" --arg left "$left" --arg right "$right" '
    {limits: {parallel: 2, per_profile: 2}, tasks: [
        {label: "left", session: $left, instruction: "count"},
        {label: "right", session: $right, instruction: "count"},
        {label: "summary", session: $lead, instruction: "report",
         depends_on: ["left", "right"], include_results: true}
    ]}' | local_agent plan submit --paused - | jq -er .plan)
# Keep every input queued while the owner reviews the reserved plan. The
# revision prevents an old decision from releasing a more recent pause.
held=$(local_agent plan show "$plan")
jq -e '.view.control.paused and (.attempts | length == 0)' <<<"$held" >/dev/null
revision=$(jq -er '.view.control.revision' <<<"$held")
local_agent plan resume "$plan" --revision "$revision"
done_view=$(local_agent plan wait "$plan" --timeout 30)
jq -e '.view.done and (.attempts | length == 3)
       and all(.view.tasks[]; .state == "completed")' <<<"$done_view" >/dev/null
jq '.view.tasks[] | {label, state, attempts}' <<<"$done_view"
summary=$(jq -er '.attempts[] | select(.label == "summary") | .task' <<<"$done_view")
local_agent daemon stop

# Read the persisted result from a fresh daemon without rerunning the plan.
local_agent daemon start
report=$(local_agent task result "$summary" | jq -er .output)
[[ "$report" == *"words=2 lines=1 bytes=7"* && "$report" == *"words=1 lines=1 bytes=5"* ]]
printf '%s\n' "$report"
local_agent daemon stop
trap - EXIT
