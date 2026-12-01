#!/usr/bin/env bash
# In the container: after the password, answer "Stay signed in?" and wait for Teams.
#   signin-finish.sh <account>
NAME="$1"
agent-browser --session "$NAME" wait 5000 >/dev/null 2>&1
agent-browser --session "$NAME" snapshot -i 2>&1 | grep -i -E 'heading' | head -3 | cut -c1-120
agent-browser --session "$NAME" click '#idSIButton9' 2>&1 | tail -1
agent-browser --session "$NAME" wait 15000 >/dev/null 2>&1
agent-browser --session "$NAME" get url 2>&1 | sed -E 's/\?.*/?…/; s/#.*/#…/' | tail -1
agent-browser --session "$NAME" get title 2>&1 | tail -1
