#!/bin/sh
# Local print-mode peer. Only the test daemon supplies this literal marker.
set -eu
[ -z "${OPENAI_API_KEY+x}${DBUS_SESSION_BUS_ADDRESS+x}" ]
if [ "$1" = --version ]; then
    [ -z "${ANTHROPIC_API_KEY+x}" ]
    [ "$CODEX_HOME" = "$PWD" ] && [ "$CLAUDE_CONFIG_DIR" = "$PWD" ] || exit 7
    echo '2.1.353 (Claude Code)'
    exit 0
fi
[ -z "${CODEX_HOME+x}" ]
[ "$HOME" = "${PWD%/*}/claude-home" ] && [ "$CLAUDE_CONFIG_DIR" = "$HOME" ] || exit 2
[ "$ANTHROPIC_API_KEY" = offline ] && [ "$CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC" = 1 ] || exit 3
[ "$1" = --print ] && [ "$2" = --bare ] && [ "$3" = --restricted ] || exit 4
case " $* " in
    *teamcheckpoint*) exit 5 ;;
    *' --resume aaaaaaaa-1122-4799-9111-bbbbbbbbbbbb '*) op=resume ;;
    *' --resume '*) exit 6 ;;
    *) op=start ;;
esac
# The adapter writes the raw role brief and objective through stdin, then closes it.
[ "$(cat)" = 'Read the guide.

teamcheckpoint' ]
printf '%s\n' "$op" >> "$HOME/invocations"
cat "$HOME/init"
printf '\n'
printf '{"type":"result","subtype":"success","session_id":"aaaaaaaa-1122-4799-9111-bbbbbbbbbbbb","num_turns":1,"is_error":false,"permission_denials":[],"result":"guide-%s","stop_reason":"end_turn","usage":{"input_tokens":4,"output_tokens":7}}\n' "$op"
