#!/usr/bin/env bash
# Run from the workspace root after cargo build -p superquinch-cli.
# Git only touches the fixture created below. The example leaves it for inspection.
set -euo pipefail
umask 077
binary="${1:-target/debug/superquinch}"
command -v jq >/dev/null || { printf 'This example needs jq.\n' >&2; exit 1; }
[[ -x "$binary" ]] || { printf 'Build superquinch-cli first.\n' >&2; exit 1; }
[[ -x /usr/bin/git ]] || { printf 'System Git 2.38 or newer is required.\n' >&2; exit 1; }

directory=$(mktemp -d /tmp/sq.XXXXXXXX)
directory=$(cd "$directory" && pwd -P)
printf 'Private example directory: %s\n' "$directory"
root="$directory/original"
managed="$directory/worktrees"
data="$directory/state"
mkdir "$root" "$managed" "$data" "$root/src"

fixture_git() {
    env -i PATH=/usr/bin:/bin HOME="$directory" GIT_CONFIG_NOSYSTEM=1 \
        GIT_CONFIG_GLOBAL=/dev/null GIT_TERMINAL_PROMPT=0 GIT_ALLOW_PROTOCOL='' \
        /usr/bin/git -C "$root" -c core.hooksPath=/dev/null -c init.defaultBranch=main \
        -c user.name=Fixture -c user.email=fixture@example.invalid "$@"
}
fixture_git init --quiet --template=
printf 'baseline\n' > "$root/src/main.txt"
fixture_git add -- src/main.txt
fixture_git commit --quiet -m 'Seed the temporary example repository'

# Pin a system executable that verifies the example source exists and is nonempty.
test_binary=/usr/bin/test
[[ -x "$test_binary" ]] || test_binary=/bin/test
if command -v sha256sum >/dev/null; then
    digest=$(sha256sum "$test_binary")
else
    digest=$(shasum -a 256 "$test_binary")
fi
jq -n --arg root "$root" --arg managed "$managed" --arg binary "$test_binary" \
    --arg sha256 "${digest%% *}" '
    {repositories: [{
        name: "demo", root: $root, managed_root: $managed, profiles: ["dev"],
        trusted: true, max_corrections: 2, elapsed_ms: 900000, checks: [{
            name: "source", kind: "test", binary: $binary, sha256: $sha256,
            args: ["-s", "src/main.txt"], files: [], timeout_ms: 5000,
            constraint: "The example source must be nonempty",
            remediation: "Supply a line of source text"
        }]
    }]}' > "$data/workspaces.json"

local_agent() { "$binary" --data-dir "$data" --json "$@"; }
local_agent daemon start
trap 'local_agent daemon stop >/dev/null || true' EXIT
local_agent profile register dev
session=$(local_agent session create dev | jq -er .session)
task=$(local_agent task assign "$session" count | jq -er .task)
base=$(local_agent workspace repo demo | jq -er .head)
local_agent workspace reserve demo "$session" "$task" --base "$base" --claim src
checkout=$(local_agent workspace create "$task" | jq -er .workspace.path)
[[ "${checkout%/*}" == "$managed" && ! -L "$checkout" && ! -L "$checkout/src" ]]
[[ -f "$checkout/.git" && ! -L "$checkout/src/main.txt" ]]
printf 'worker draft\n' > "$checkout/src/main.txt"
local_agent workspace diff "$task" | jq -ac '{unstaged, truncated}'
dirty=$(local_agent workspace inspect "$task" | jq -er .report.fingerprint)
if result=$(local_agent workspace retire "$task" --revision "$dirty" 2>&1); then
    printf 'A dirty checkout was unexpectedly retired.\n' >&2
    exit 1
fi
jq -e '.code == -32032' <<<"$result" >/dev/null
printf 'The dirty checkout was preserved.\n'

# Restore just the fixture edit, then verify and retire the clean checkout.
printf 'baseline\n' > "$checkout/src/main.txt"
revision=$(local_agent workspace inspect "$task" | jq -er .report.fingerprint)
local_agent workspace check "$task" source --revision "$revision"
review=$(local_agent workspace integration "$task")
jq -e --arg base "$base" '.ready and (.conflicted | not)
    and .source == $base and .destination == $base' <<<"$review" >/dev/null
printf '%s\n' "$review"
local_agent workspace retire "$task" --revision "$revision"
[[ ! -e "$checkout" && $(fixture_git rev-parse HEAD) == "$base" ]]
local_agent daemon stop
trap - EXIT
