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
# Stand-in messages for the formatting scenes (TEAMS_DEBUG_MESSAGES), kept
# outside the repo: one of them mentions the user by name.
FIXTURES="${COUNCIL_FIXTURES:-$HOME/.cache/teams-council/fixtures}"
# Every scene is an observer (it writes nothing to the service) and starts
# from the same settings whatever the user's are (one column of messages,
# the team strip, no members panel); a scene's own variables come after
# these and win.
BASE=(TEAMS_OBSERVER=1 TEAMS_DEBUG_BUBBLES=0 TEAMS_DEBUG_TEAM_LIST=0 TEAMS_DEBUG_MEMBERS=0)

# name|environment (space-separated VAR=value, values without spaces;
# underscores in TEAMS_DEBUG_TYPING stand for spaces)
SCENES=(
  "chat-typing|TEAMS_OPEN=$KARL TEAMS_DEBUG_TYPING=Julian_Ashford"
  "group-chat|TEAMS_OPEN=$APP_DEV_TEAM"
  "meeting-chat|TEAMS_OPEN=$SCRUM TEAMS_DEBUG_NOW=09:20 TEAMS_DEBUG_LIVE=17"
  "channel|TEAMS_OPEN=$CHANNEL"
  "calendar|TEAMS_VIEW=calendar TEAMS_DEBUG_NOW=09:20"
  "calendar-event|TEAMS_VIEW=calendar TEAMS_DEBUG_NOW=09:20 TEAMS_DEBUG_EVENT=Interview_Schedule"
  "activity|TEAMS_VIEW=activity TEAMS_DEBUG_UNREAD=3"
  "recordings|TEAMS_VIEW=recordings"
  "settings-general|TEAMS_VIEW=settings-general"
  "settings-appearance|TEAMS_VIEW=settings-appearance"
  "settings-keybindings|TEAMS_VIEW=settings-keybindings"
  "settings-calls|TEAMS_VIEW=settings-calls"
  "settings-agents|TEAMS_VIEW=settings-agents TEAMS_MCP_PORT=17325 TEAMS_MCP_STORE=/tmp/teams-council-mcp/mcp-auth.json"
  "chat-bubbles|TEAMS_OPEN=$KARL TEAMS_DEBUG_BUBBLES=1"
  "group-chat-bubbles|TEAMS_OPEN=$APP_DEV_TEAM TEAMS_DEBUG_BUBBLES=1"
  "group-chat-members|TEAMS_OPEN=$APP_DEV_TEAM TEAMS_DEBUG_MEMBERS=1"
  "group-chat-light|TEAMS_OPEN=$APP_DEV_TEAM TEAMS_DEBUG_APPEARANCE=light"
  "team-list|TEAMS_OPEN=$CHANNEL TEAMS_DEBUG_TEAM_LIST=1"
  "formatting|TEAMS_OPEN=48:notes TEAMS_DEBUG_MESSAGES=$FIXTURES/formatting.json"
  "formatting-bubbles|TEAMS_OPEN=48:notes TEAMS_DEBUG_MESSAGES=$FIXTURES/formatting.json TEAMS_DEBUG_BUBBLES=1"
  "formatting-blocks|TEAMS_OPEN=48:notes TEAMS_DEBUG_MESSAGES=$FIXTURES/formatting-blocks.json"
  "formatting-blocks-bubbles|TEAMS_OPEN=48:notes TEAMS_DEBUG_MESSAGES=$FIXTURES/formatting-blocks.json TEAMS_DEBUG_BUBBLES=1"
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
  if env "${BASE[@]}" "${envs[@]}" TEAMS_WINDOW_SIZE="$WIN" TEAMS_SHOT_GEOM="${FB_W}x${FB_H}" TEAMS_SHOT_BIN="${TEAMS_SHOT_BIN:-$ROOT/target/release/teams-client}" TEAMS_SHOT_DISPLAY="$DPY" TEAMS_SHOT_DRAW_MOUSE=0 TEAMS_SHOT_POINTER=$((WIN_W - 20)),50 "$ROOT/scripts/shot.sh" "$frame" 16 >/dev/null; then
    # The window, where it is put in the framebuffer: 92 across, measured
    # (a crop from 90 showed two columns of the display's black down the
    # left and lost the window's last two, which read as a narrower
    # right-hand gutter in every scene).
    ffmpeg -loglevel error -y -i "$frame" -vf "crop=$WIN_W:$WIN_H:92:30" "$OUT/$name.png" && rm -f "$frame"
    echo "$name"
  else
    echo "$name: capture failed" >&2
  fi
done
