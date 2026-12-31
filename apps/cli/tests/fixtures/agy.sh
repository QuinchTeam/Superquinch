#!/bin/sh
# Scripted local ACP peer. Never interpret a prompt as a command.
set -eu
if [ "$1" = "--version" ]; then
    [ -z "${ANTHROPIC_API_KEY+x}" ]
    echo '1.6.4'
    exit 0
fi
[ "$1" = acp ]
[ "$2" = --process-per-session ]
[ "$3" = --sandbox ]
[ "$4" = --disable-telemetry ]
if [ -f "$HOME/expected-cwd" ]; then : > "$HOME/launched"; fi
[ -z "${ANTHROPIC_API_KEY-}" ]
[ -z "${CODEX_HOME+x}${CLAUDE_CONFIG_DIR+x}" ]
[ -z "${SUPERQUINCH_FIXTURE-}" ]
read_message() { IFS= read -r frame; }
emit() { printf '%s\n' "$1"; }
read_message
emit '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1,"agentInfo":{"name":"Antigravity ACP Server","version":"1.6.4"},"agentCapabilities":{"sessionCapabilities":{"list":{},"resume":{},"close":{}}}}}'
read_message
case "$frame" in
  *session/list*)
    # The scripted list response supports directly representable paths only.
    case "$PWD" in *[[:cntrl:]]*|*\"*|*\\*) exit 10 ;; esac
    printf '{"jsonrpc":"2.0","id":2,"result":{"sessions":[{"sessionId":"ag-1","cwd":"%s"},{"sessionId":"foreign","cwd":"other"}]}}\n' "$PWD"
    exit 0 ;;
  *session/resume*) state=resumed ;;
  *session/new*) state=created ;;
  *) exit 7 ;;
esac
setup=$frame
if [ -f "$HOME/choose-options" ]; then
    # A new model changes the valid thinking levels. No prompt is accepted
    # until both choices have been confirmed in separate ACP responses.
    choices() {
        emit "{\"jsonrpc\":\"2.0\",\"id\":$1,\"result\":{\"sessionId\":\"ag-1\",\"configOptions\":[{\"id\":\"mode\",\"type\":\"select\",\"currentValue\":\"default\",\"options\":[{\"value\":\"default\"}]},{\"id\":\"model\",\"type\":\"select\",\"currentValue\":\"$2\",\"options\":[{\"value\":\"base\"},{\"value\":\"selected\"}]},{\"id\":\"thought_level\",\"type\":\"select\",\"currentValue\":\"$3\",\"options\":$4}]}}"
    }
    choices 2 base Low '[{"value":"Low"}]'
    read_message
    case "$frame" in *'session/set_config_option'*'"configId":"model"'*'"value":"selected"'*) ;; *) exit 23 ;; esac
    choices 6 selected Low '[{"value":"Low"},{"value":"High"}]'
    read_message
    case "$frame" in *'session/set_config_option'*'"configId":"thought_level"'*'"value":"High"'*) ;; *) exit 24 ;; esac
    choices 7 selected High '[{"value":"Low"},{"value":"High"}]'
else
    emit '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"ag-1","modes":{"currentModeId":"default"}}}'
fi
read_message
case "$frame" in
  *fixturecwd*)
    # Compare paths locally. Never interpolate filesystem text into JSON.
    { IFS= read -r expected; IFS= read -r encoded; } < "$HOME/expected-cwd"
    case "$setup" in *'"cwd":'"$encoded"*) ;; *) exit 10 ;; esac
    [ "$PWD" = "$expected" ] || exit 10 ;;
  *malformed*) emit '{'; exit 0 ;;
  *teamcheckpoint*)
    # Confirm this role received its private brief and the untouched objective.
    case "$frame" in *'Find missing tests.\n\nteamcheckpoint'*) ;; *) exit 10 ;; esac
    printf 'invoked\n' >> "$HOME/invocations"
    printf '%s\n' "$state" >> "$HOME/operations"
    emit '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"ag-1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"ready"}}}}'
    IFS= read -r gate < "$HOME/release"
    [ "$gate" = proceed ] || exit 11
    state=released ;;
  *approval*|*changed*)
    message=$frame
    emit '{"jsonrpc":"2.0","id":55,"method":"session/request_permission","params":{"sessionId":"ag-1","toolCall":{"toolCallId":"t-one","name":"run","rawInput":{"command":"echo data"}},"options":[{"optionId":"yes","kind":"allow_once","name":"Allow once"},{"optionId":"no","kind":"reject_once","name":"Deny once"}]}}'
    case "$message" in
      *changed*)
        # The test releases this barrier only once the challenge is displayed.
        while [ ! -f "$HOME/release" ]; do :; done
        emit '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"ag-1","update":{"sessionUpdate":"tool_call_update","toolCallId":"t-one","rawInput":{"command":"different"}}}}';;
    esac
    read_message
    case "$frame" in
      *'"optionId":"yes"'*) state=allowed ;;
      *'"optionId":"no"'*) state=denied ;;
      *) exit 8 ;;
    esac ;;
  *hold*)
    emit '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"ag-1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"hold"}}}}'
    read_message
    case "$frame" in
      *session/cancel*) state=cancelled ;;
      *redirect*) state=steered; emit '{"jsonrpc":"2.0","id":6,"result":{"stopReason":"end_turn"}}' ;;
      *) exit 9 ;;
    esac ;;
esac
if [ "$state" = cancelled ]; then
    emit '{"jsonrpc":"2.0","id":3,"result":{"stopReason":"cancelled"}}'
else
    printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"ag-1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"%s"}}}}\n' "$state"
    emit '{"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}'
fi
read_message
emit '{"jsonrpc":"2.0","id":4,"result":{}}'
