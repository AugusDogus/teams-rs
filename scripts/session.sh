#!/usr/bin/env bash
# Long-lived headless session (Xvfb + app) for interactive agent control.
# Launch via the harness `run_in_background` so the app (this script's exec
# target) is kept alive across tool calls. Then drive with scripts/xdo.sh and
# scripts/grab.sh.
#   run_in_background: scripts/session.sh
# Env: TEAMS_OPEN, TEAMS_VIEW passthrough.
set -uo pipefail
DPY=":99"
GEOM="1280x820"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"

if ! DISPLAY="$DPY" xdotool getdisplaygeometry >/dev/null 2>&1; then
  rm -f /tmp/.X99-lock /tmp/.X11-unix/X99 2>/dev/null
  Xvfb "$DPY" -screen 0 "${GEOM}x24" -nolisten tcp >/tmp/xvfb.log 2>&1 &
  for _ in $(seq 1 40); do DISPLAY="$DPY" xdotool getdisplaygeometry >/dev/null 2>&1 && break; sleep 0.2; done
fi

pkill -9 -f "target/debug/teams-client" 2>/dev/null || true
sleep 0.5
exec env -u WAYLAND_DISPLAY DISPLAY="$DPY" \
     TEAMS_OPEN="${TEAMS_OPEN:-}" TEAMS_VIEW="${TEAMS_VIEW:-}" \
     TEAMS_NO_NOTIFY=1 TEAMS_NO_PERSIST=1 \
     "$ROOT/target/debug/teams-client"
