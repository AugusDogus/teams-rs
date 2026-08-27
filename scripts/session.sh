#!/usr/bin/env bash
# Start a long-lived headless session (Xvfb + app) for interactive agent control.
# Launch via the harness `run_in_background` so it persists across tool calls:
#   scripts/session.sh
# Then drive it with scripts/xdo.sh (click/type/key) and scripts/shot.sh (grab).
# Env: TEAMS_OPEN, TEAMS_VIEW passthrough.
set -uo pipefail
DPY=":99"
GEOM="1280x820"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"

if ! DISPLAY="$DPY" xdpyinfo >/dev/null 2>&1; then
  Xvfb "$DPY" -screen 0 "${GEOM}x24" -nolisten tcp >/tmp/xvfb.log 2>&1 &
  for _ in $(seq 1 25); do DISPLAY="$DPY" xdpyinfo >/dev/null 2>&1 && break; sleep 0.2; done
fi
pkill -9 -f "target/debug/teams-client" 2>/dev/null || true
sleep 0.5
exec env -u WAYLAND_DISPLAY DISPLAY="$DPY" \
     TEAMS_OPEN="${TEAMS_OPEN:-}" TEAMS_VIEW="${TEAMS_VIEW:-}" \
     "$ROOT/target/debug/teams-client"
