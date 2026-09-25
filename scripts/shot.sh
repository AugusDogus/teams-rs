#!/usr/bin/env bash
# Capture a screenshot of the app for agentic development.
#
# The app needs a GPU (Vulkan) but this box's real session is Wayland, which
# blocks headless screen grabs. The trick: run the app in a throwaway Xvfb
# (a real, non-rootless framebuffer that NVIDIA Vulkan can still present to),
# then grab that framebuffer with ffmpeg. Fully isolated from the compositor.
#
# Usage:
#   scripts/shot.sh [output.png] [wait_secs]
# Env passthrough (optional):
#   TEAMS_OPEN=<conversationId>   open a conversation on launch
#   TEAMS_VIEW=chat|calendar      initial view
#
# Requires: Xvfb, ffmpeg. Builds are expected to exist (target/debug/teams-client).
set -uo pipefail

DISPLAY_NUM=":99"
GEOM="1280x820"
OUT="${1:-/tmp/teams_shot.png}"
WAIT="${2:-13}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BIN="$ROOT/target/debug/teams-client"

[ -x "$BIN" ] || { echo "missing $BIN — run: cargo build" >&2; exit 1; }

# 1. Ensure a headless X server is up on :99.
if ! DISPLAY="$DISPLAY_NUM" xdpyinfo >/dev/null 2>&1; then
  rm -f /tmp/.X99-lock /tmp/.X11-unix/X99 2>/dev/null
  Xvfb "$DISPLAY_NUM" -screen 0 "${GEOM}x24" -nolisten tcp >/dev/null 2>&1 &
  for _ in $(seq 1 20); do
    DISPLAY="$DISPLAY_NUM" xdpyinfo >/dev/null 2>&1 && break
    sleep 0.2
  done
fi

# 2. Launch the app on the headless display (Vulkan on NVIDIA works here).
pkill -9 -f "DISPLAY=$DISPLAY_NUM.*teams-client" 2>/dev/null
env -u WAYLAND_DISPLAY DISPLAY="$DISPLAY_NUM" \
    TEAMS_OPEN="${TEAMS_OPEN:-}" TEAMS_VIEW="${TEAMS_VIEW:-}" \
    TEAMS_NO_NOTIFY=1 TEAMS_NO_PERSIST=1 \
    "$BIN" >/tmp/teams_shot_app.log 2>&1 &
APP=$!

# 3. Give it time to authenticate, load, and render.
sleep "$WAIT"

if ! kill -0 "$APP" 2>/dev/null; then
  echo "app exited early; log tail:" >&2
  tail -20 /tmp/teams_shot_app.log >&2
  exit 1
fi

# 4. Grab one frame of the framebuffer.
DISPLAY="$DISPLAY_NUM" ffmpeg -loglevel error -f x11grab -video_size "$GEOM" \
    -i "$DISPLAY_NUM" -frames:v 1 -y "$OUT" </dev/null

kill "$APP" 2>/dev/null
wait "$APP" 2>/dev/null

[ -s "$OUT" ] && echo "wrote $OUT" || { echo "capture failed" >&2; exit 1; }
