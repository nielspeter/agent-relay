#!/bin/sh
# An isolated fixture. It never invokes a real agent or shell prompt.
set -eu
cd "$RELAY_FIXTURE"
case "$1 $2" in
  'agent list')
    printf '{"result":{"agents":[{"terminal_id":"t1","pane_id":"w1:p1","workspace_id":"w1","agent":"codex","name":"old-agent-name","agent_session":{"value":"live"},"agent_status":"%s","interactive_ready":true}]}}\n' "$(cat state)"
    ;;
  'workspace list')
    echo '{"result":{"workspaces":[{"workspace_id":"w2","label":"other"},{"workspace_id":"w1","label":"writer"}]}}'
    ;;
  'pane process-info')
    test "$3" = --pane && test "$4" = w1:p1
    printf '{"result":{"process_info":{"pane_id":"w1:p1","foreground_processes":[{"pid":%s,"name":"%s"}]}}}\n' "$(cat pid)" "$(cat foreground)"
    ;;
  'agent prompt')
    test "$#" -eq 4 && test "$3" = w1:p1
    printf '%s\n' "$4" >> prompts
    test ! -f fail
    echo '{"result":{"type":"agent_prompt"}}'
    ;;
  *) exit 2 ;;
esac
