#!/bin/sh
# Deterministic MCP peer installed in a private test directory. The independent
# journal proves whether launch or tool execution actually occurred.
set -eu
journal=$(dirname "$0")/mcp-events
printf 'started\n' >> "$journal"
[ "$#" = 1 ] && [ "$1" = --stdio ]
[ "$HOME" != "$PWD" ] && [ -d "$HOME" ]
[ -d .git ]
read_method() {
    IFS= read -r frame
    case "$frame" in
        *'"method":"'"$1"'"'*) ;;
        *) exit 9 ;;
    esac
}
emit() { printf '%s\n' "$1"; }
read_method server/discover
emit '{"jsonrpc":"2.0","id":1,"result":{"resultType":"complete","supportedVersions":["2026-07-28"],"capabilities":{"tools":{}},"ttlMs":0,"cacheScope":"private"}}'
read_method tools/list
emit '{"jsonrpc":"2.0","id":2,"result":{"resultType":"complete","tools":[{"name":"find.note","inputSchema":{"type":"object","properties":{"text":{"type":"string"}},"required":["text"]}}]}}'
read_method tools/call
case "$frame" in *'"name":"find.note"'*) ;; *) exit 10 ;; esac
case "$frame" in
    *'"arguments":{"text":"needle"}'*) failed=false ;;
    *'"arguments":{"text":"error"}'*) failed=true ;;
    *) exit 11 ;;
esac
printf 'called\n' >> "$journal"
emit '{"jsonrpc":"2.0","id":3,"result":{"resultType":"complete","isError":'"$failed"',"content":[{"type":"text","text":"fixture reply"}]}}'
if IFS= read -r frame; then
    printf 'extra request\n' >> "$journal"
    exit 12
fi
