#!/usr/bin/env bash
# In the container: open Teams in an account's browser, give its address and stop at the password.
#   signin-open.sh <account> <port> <email>
NAME="$1"; PORT="$2"; EMAIL="$3"
/harness/up.sh "$NAME" "$PORT" >/dev/null
agent-browser --session "$NAME" --cdp "$PORT" open https://teams.cloud.microsoft/ >/dev/null 2>&1
agent-browser --session "$NAME" wait 'input[name=loginfmt]' >/dev/null 2>&1
agent-browser --session "$NAME" fill 'input[name=loginfmt]' "$EMAIL" 2>&1 | tail -1
agent-browser --session "$NAME" click '#idSIButton9' 2>&1 | tail -1
agent-browser --session "$NAME" wait 'input[name=passwd]' 2>&1 | tail -1
agent-browser --session "$NAME" snapshot -i 2>&1 | grep -i -E 'heading|textbox' | cut -c1-120
