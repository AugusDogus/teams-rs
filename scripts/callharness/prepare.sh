#!/usr/bin/env bash
# In the container, before a ring scenario: our client's session as the
# callee made fresh from its browser (which is then closed, so that only
# our client is rung), and the caller's browser on the chat the call is
# placed from, with chrome://webrtc-internals in a second tab. Prints
# `callee=<object id>` and `caller=<object id>`.
#   prepare.sh <1to1|group> [callee] [callee port] [caller] [caller port]
#   prepare.sh owner <address>     the caller's browser alone, on its chat
#                                  with that person (ring-owner.sh)
set -uo pipefail
KIND="$1"; CALLEE="${2:-coderabbit}"; CALLEE_PORT="${3:-9313}"; CALLER="${4:-ask}"; CALLER_PORT="${5:-9311}"
if [ "$KIND" = owner ]; then TARGET="${2:?an address}"; CALLER=ask; CALLER_PORT=9311; else TARGET="$CALLEE@${HARNESS_DOMAIN:?the test accounts' domain: set HARNESS_DOMAIN in .remote-build.env}"; fi
GROUP="${HARNESS_GROUP:-call harness}"
cd /harness
up() {  # <account> <port>: its browser, without the recorder
  curl -s -m 1 -o /dev/null "http://127.0.0.1:$2/json/version" && return
  setsid nohup ./browser.sh "$1" "$2" >/dev/null 2>&1 &
  for _ in $(seq 1 60); do curl -s -m 1 -o /dev/null "http://127.0.0.1:$2/json/version" && break; sleep 0.25; done
}
loaded() {  # <account>: wait until the web client has its sign-in in reach
  for _ in $(seq 1 45); do
    ./native-session.sh "$1" --id >/dev/null 2>&1 && return 0
    sleep 1
  done
  echo "prepare: Teams did not load signed in as $1 in 45s (sign it in again: README)" >&2; return 1
}
if [ "$KIND" != owner ]; then
  up "$CALLEE" "$CALLEE_PORT"
  agent-browser --session "$CALLEE" --cdp "$CALLEE_PORT" open https://teams.cloud.microsoft/ >/dev/null 2>&1
  loaded "$CALLEE" || exit 1
  ./native-session.sh "$CALLEE" >&2 || exit 1
  echo "callee=$(./native-session.sh "$CALLEE" --id)"
  pkill -TERM -f "user-data-dir=/state/profiles/$CALLEE( |\$)"; sleep 2
fi

up "$CALLER" "$CALLER_PORT"
agent-browser --session "$CALLER" --cdp "$CALLER_PORT" tab t1 >/dev/null 2>&1
agent-browser --session "$CALLER" open "https://teams.cloud.microsoft/l/chat/0/0?users=$TARGET" >/dev/null 2>&1
loaded "$CALLER" || exit 1
echo "caller=$(./native-session.sh "$CALLER" --id)"
wait_for() {  # <role> <name>: until the caller's page has it
  for _ in $(seq 1 30); do
    agent-browser --session "$CALLER" snapshot -i -c 2>/dev/null | grep -q -F "$1 \"$2\"" && return 0
    sleep 1
  done
  echo "prepare: the caller's page has no $1 \"$2\"" >&2; return 1
}
if [ "$KIND" = group ]; then
  wait_for treeitem "Group chat $GROUP" || exit 1
  # Until the page is the group's chat: the chat it came from has the same
  # call button, and a press that did not take left the call to be placed
  # there, one to one (2026-12-09).
  on_group=no
  for _ in $(seq 1 6); do
    agent-browser --session "$CALLER" find role treeitem click --name "Group chat $GROUP" >/dev/null 2>&1
    for _ in $(seq 1 5); do
      agent-browser --session "$CALLER" eval 'document.title' 2>/dev/null | grep -q -F "| $GROUP |" && { on_group=yes; break 2; }
      sleep 1
    done
  done
  [ "$on_group" = yes ] || { echo "prepare: the caller's page did not open the group chat \"$GROUP\"" >&2; exit 1; }
  wait_for button "More call options" || exit 1
else
  wait_for button "Audio call" || exit 1
fi
agent-browser --session "$CALLER" tab 2>/dev/null | grep -q 'chrome://webrtc-internals' || agent-browser --session "$CALLER" tab new chrome://webrtc-internals >/dev/null 2>&1
agent-browser --session "$CALLER" tab t1 >/dev/null 2>&1
