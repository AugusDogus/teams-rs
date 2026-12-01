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
# Env (optional): TEAMS_SHOT_DISPLAY (default :99), TEAMS_SHOT_DRAW_MOUSE=0
# to leave the pointer out of the picture, TEAMS_SHOT_POINTER=<x>,<y> to put
# it somewhere first.
# Env passthrough (optional):
#   TEAMS_OPEN=<conversationId>   open a conversation on launch
#   TEAMS_VIEW=chat|calendar      initial view
#
# Requires: Xvfb, ffmpeg. Builds are expected to exist (target/debug/teams).
set -uo pipefail

DISPLAY_NUM="${TEAMS_SHOT_DISPLAY:-:99}"
GEOM="${TEAMS_SHOT_GEOM:-1280x820}"
OUT="${1:-/tmp/teams_shot.png}"
WAIT="${2:-13}"
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
# TEAMS_SHOT_BIN picks another build: a debug build made on another machine
# (scripts/remote-build.sh) reads gpui-component's icons from where it was
# built, so those icons come out blank here; a release build embeds them.
BIN="${TEAMS_SHOT_BIN:-$ROOT/target/debug/teams}"

[ -x "$BIN" ] || { echo "missing $BIN — run: cargo build" >&2; exit 1; }

# 1. Ensure a headless X server is up on :99.
if ! DISPLAY="$DISPLAY_NUM" xdotool getdisplaygeometry >/dev/null 2>&1; then
  N="${DISPLAY_NUM#:}"; rm -f "/tmp/.X$N-lock" "/tmp/.X11-unix/X$N" 2>/dev/null
  Xvfb "$DISPLAY_NUM" -screen 0 "${GEOM}x24" -nolisten tcp >/dev/null 2>&1 &
  for _ in $(seq 1 20); do
    DISPLAY="$DISPLAY_NUM" xdotool getdisplaygeometry >/dev/null 2>&1 && break
    sleep 0.2
  done
fi

# 2. Launch the app on the headless display (Vulkan on NVIDIA works here).
pkill -9 -f "DISPLAY=$DISPLAY_NUM.*target/(debug|release)/teams( |$)" 2>/dev/null
env -u WAYLAND_DISPLAY DISPLAY="$DISPLAY_NUM" \
    TEAMS_OPEN="${TEAMS_OPEN:-}" TEAMS_VIEW="${TEAMS_VIEW:-}" \
    TEAMS_NO_NOTIFY=1 TEAMS_NO_PERSIST=1 \
    "$BIN" >"/tmp/teams_shot_app${DISPLAY_NUM#:}.log" 2>&1 &
APP=$!

# The pointer where TEAMS_SHOT_POINTER=<x>,<y> says (off the window: no
# hover state in the picture), once the app is connected: Xvfb resets, the
# pointer back in the middle, when its last client goes.
if [ -n "${TEAMS_SHOT_POINTER:-}" ]; then
  sleep 2
  python3 -I "$ROOT/scripts/xwarp.py" "$DISPLAY_NUM" "${TEAMS_SHOT_POINTER%,*}" "${TEAMS_SHOT_POINTER#*,}"
fi

# 3. Give it time to authenticate, load, and render.
sleep "$WAIT"

if ! kill -0 "$APP" 2>/dev/null; then
  echo "app exited early; log tail:" >&2
  tail -20 /tmp/teams_shot_app.log >&2
  exit 1
fi

# 4. Grab one frame of the framebuffer.
DISPLAY="$DISPLAY_NUM" ffmpeg -loglevel error -f x11grab -video_size "$GEOM" \
    -draw_mouse "${TEAMS_SHOT_DRAW_MOUSE:-1}" -i "$DISPLAY_NUM" -frames:v 1 -y "$OUT" </dev/null

kill "$APP" 2>/dev/null
wait "$APP" 2>/dev/null

[ -s "$OUT" ] && echo "wrote $OUT" || { echo "capture failed" >&2; exit 1; }
