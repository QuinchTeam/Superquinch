#!/bin/sh
set -eu
[ -z "${OPENAI_API_KEY+x}${CODEX_ACCESS_TOKEN+x}${ANTHROPIC_API_KEY+x}${DBUS_SESSION_BUS_ADDRESS+x}" ]
if [ "$1" = --version ]; then echo 'codex-cli 0.169.0'; exit 0; fi
[ -z "${CLAUDE_CONFIG_DIR+x}" ]
[ "$1" = app-server ] && [ "$2" = --stdio ] || exit 2
[ "$CODEX_HOME" = "$HOME" ] && [ "$HOME" = "${PWD%/*}/home" ] || exit 3
case " $* " in *' -c cli_auth_credentials_store="file" '*) ;; *) exit 6 ;; esac
read_frame() { IFS= read -r frame; case "$frame" in *'"method":"'"$1"'"'*) ;; *) exit 4 ;; esac; }
read_frame initialize
echo '{"id":1,"result":{"userAgent":"fixture"}}'
read_frame initialized
IFS= read -r frame
case "$frame" in
  *'"method":"thread/start"'*) op=start ;;
  *'"method":"thread/read"'*)
    case "$frame" in *'"threadId":"same-thread"'*) ;; *) exit 7 ;; esac
    cat "$HOME/inspect"
    read_frame thread/resume
    op=resume ;;
  *) exit 5 ;;
esac
cat "$HOME/$op"
read_frame turn/start
case "$frame" in
  *'"text":"Check behavior.\n\nteamcheckpoint"'*) printf '%s\n' "$op" >> "$HOME/invocations" ;;
  *'"text":"report"'*) ;; # Same-named profile isolation test.
  *) exit 8 ;;
esac
cat "$HOME/answer-$op"
