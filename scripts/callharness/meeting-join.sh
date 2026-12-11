#!/usr/bin/env bash
# In the harness's container: the official web client as a test account
# joins the meeting at a join link (its pre-join screen, then "Join now"),
# and optionally turns its camera on and shares its screen. Run through
# `harness.sh run`; meeting.sh uses it.
#   meeting-join.sh <join link> [account, default ask] [share]
set -uo pipefail
LINK="${1:?the join link of a meeting}"; WHO="${2:-ask}"; WANT="${3:-}"
click() { agent-browser --session "$WHO" find role "$1" click --name "$2" >/dev/null 2>&1; }
has() { agent-browser --session "$WHO" snapshot -i -c 2>/dev/null | grep -q -F "$1"; }
agent-browser --session "$WHO" tab t1 >/dev/null 2>&1
if [ "$WANT" != share ]; then
  click button "Leave"; sleep 2
  agent-browser --session "$WHO" open "$LINK" >/dev/null 2>&1
  for _ in $(seq 1 30); do has 'button "Join now"' && break; sleep 1; done
  click button "Join now"
  joined=no
  for _ in $(seq 1 30); do has 'button "Leave"' && { joined=yes; break; }; sleep 1; done
  echo "browser_in_meeting=$joined"
else
  click button "Turn camera on"; sleep 3
  click button "Share"; sleep 2; click button "Share a screen, window, or tab"; sleep 6
  has 'button "Stop sharing"' && echo "browser_shares=yes" || echo "browser_shares=no"
fi
