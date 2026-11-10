#!/usr/bin/env bash
# The set of screenshots a design review (the council) scores: one headless
# copy of the app per scene through scripts/shot.sh (TEAMS_NO_PERSIST=1, the
# user's real data), each cropped to the window.
#
#   scripts/council-shots.sh <out dir> [scene ...]    # default: every scene
#
# Scenes are named in SCENES below; a review compares the same names across
# rounds. Uses the release build (target/release/teams-client), which embeds
# every icon; a remotely built debug build draws some of them blank.
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="${1:?usage: council-shots.sh <out dir> [scene ...]}"
shift
mkdir -p "$OUT"
# A display of its own, so another session's shots on :99 don't collide.
# COUNCIL_WINDOW=<w>x<h> shoots a window of that size (default 1100x760) on
# a display of its own size.
WIN="${COUNCIL_WINDOW:-1100x760}"
WIN_W="${WIN%x*}"; WIN_H="${WIN#*x}"
if [ "$WIN" = 1100x760 ]; then DPY=":97"; else DPY=":96"; fi
FB_W=$((WIN_W + 180)); FB_H=$((WIN_H + 60))

KARL='19:67b5363f-dc60-458b-83ab-f7a8063b8a7e_4f49b3d7-33bf-411d-b945-3c521eb05b76@unq.gbl.spaces'
APP_DEV_TEAM='19:01a8fc480f4367163d9b4d98ab84db71@thread.v2'
SCRUM='19:meeting_NjU4NWYyZjMtYzNlNy00Y2MyLWExNDQtNGY0MjNmNDcxM2Uz@thread.v2'
CHANNEL='19:JkKSV6jH6fg1ZE3EkmlVR8uMOrjTpKSGgMOyF0Az9vus@thread.tacv2'

# name|environment (space-separated VAR=value, values without spaces;
# underscores in TEAMS_DEBUG_TYPING stand for spaces)
SCENES=(
  "chat-typing|TEAMS_OPEN=$KARL TEAMS_DEBUG_TYPING=Julian_Ashford"
  "group-chat|TEAMS_OPEN=$APP_DEV_TEAM"
  "meeting-chat|TEAMS_OPEN=$SCRUM TEAMS_DEBUG_NOW=09:20 TEAMS_DEBUG_LIVE=17"
  "channel|TEAMS_OPEN=$CHANNEL"
  "calendar|TEAMS_VIEW=calendar TEAMS_DEBUG_NOW=09:20"
  "calendar-event|TEAMS_VIEW=calendar TEAMS_DEBUG_NOW=09:20 TEAMS_DEBUG_EVENT=Interview_Schedule"
  "activity|TEAMS_VIEW=activity TEAMS_DEBUG_ACTIVITY=what_user_story TEAMS_DEBUG_UNREAD=3"
  "settings-general|TEAMS_VIEW=settings-general"
  "settings-appearance|TEAMS_VIEW=settings-appearance"
  "settings-calls|TEAMS_VIEW=settings-calls"
  "settings-agents|TEAMS_VIEW=settings-agents TEAMS_MCP_PORT=17325 TEAMS_MCP_STORE=/tmp/teams-council-mcp/mcp-auth.json"
)

want=("$@")
for scene in "${SCENES[@]}"; do
  name="${scene%%|*}"
  vars="${scene#*|}"
  if [ ${#want[@]} -gt 0 ] && [[ ! " ${want[*]} " == *" $name "* ]]; then continue; fi
  envs=()
  for v in $vars; do
    case "$v" in TEAMS_DEBUG_TYPING=*) v="${v//_/ }"; v="TEAMS_DEBUG_TYPING=${v#TEAMS DEBUG TYPING=}" ;; esac
    envs+=("$v")
  done
  frame="$OUT/.$name-full.png"
  # The pointer on an empty stretch of the header, so nothing shows a hover
  # state (one warped off the window leaves the last hover drawn).
  if env "${envs[@]}" TEAMS_WINDOW_SIZE="$WIN" TEAMS_SHOT_GEOM="${FB_W}x${FB_H}" TEAMS_SHOT_BIN="${TEAMS_SHOT_BIN:-$ROOT/target/release/teams-client}" TEAMS_SHOT_DISPLAY="$DPY" TEAMS_SHOT_DRAW_MOUSE=0 TEAMS_SHOT_POINTER=$((WIN_W - 20)),50 "$ROOT/scripts/shot.sh" "$frame" 16 >/dev/null; then
    # The window, centred in the framebuffer.
    ffmpeg -loglevel error -y -i "$frame" -vf "crop=$WIN_W:$WIN_H:90:30" "$OUT/$name.png" && rm -f "$frame"
    echo "$name"
  else
    echo "$name: capture failed" >&2
  fi
done
