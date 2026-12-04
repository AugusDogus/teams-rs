#!/usr/bin/env bash
# In the container: the caller leaves the call, if it is still in one.
#   hangup.sh [caller]
CALLER="${1:-ask}"
agent-browser --session "$CALLER" tab t1 >/dev/null 2>&1
agent-browser --session "$CALLER" find role button click --name "Leave" >/dev/null 2>&1 && echo "caller left" || echo "caller was not in a call"
