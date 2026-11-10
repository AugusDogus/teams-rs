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
DPY=":97"

KARL='19:67b5363f-dc60-458b-83ab-f7a8063b8a7e_4f49b3d7-33bf-411d-b945-3c521eb05b76@unq.gbl.spaces'
APP_DEV_TEAM='19:01a8fc480f4367163d9b4d98ab84db71@thread.v2'
SCRUM='19:meeting_NjU4NWYyZjMtYzNlNy00Y2MyLWExNDQtNGY0MjNmNDcxM2Uz@thread.v2'
CHANNEL='19:JkKSV6jH6fg1ZE3EkmlVR8uMOrjTpKSGgMOyF0Az9vus@thread.tacv2'

# name|environment (space-separated VAR=value, values without spaces;
# underscores in TEAMS_DEBUG_TYPING stand for spaces)
SCENES=(
  "chat-typing|TEAMS_OPEN=$KARL TEAMS_DEBUG_TYPING=Julian_Ashford"
  "group-chat|TEAMS_OPEN=$APP_DEV_TEAM"
  "meeting-chat|TEAMS_OPEN=$SCRUM"
  "channel|TEAMS_OPEN=$CHANNEL"
  "calendar|TEAMS_VIEW=calendar"
  "calendar-event|TEAMS_VIEW=calendar TEAMS_DEBUG_EVENT=Interview"
  "activity|TEAMS_VIEW=activity"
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
  if env "${envs[@]}" TEAMS_SHOT_BIN="${TEAMS_SHOT_BIN:-$ROOT/target/release/teams-client}" TEAMS_SHOT_DISPLAY="$DPY" TEAMS_SHOT_DRAW_MOUSE=0 TEAMS_SHOT_POINTER=1080,50 "$ROOT/scripts/shot.sh" "$frame" 16 >/dev/null; then
    # The 1100x760 window, centred in the 1280x820 framebuffer.
    ffmpeg -loglevel error -y -i "$frame" -vf crop=1100:760:90:30 "$OUT/$name.png" && rm -f "$frame"
    # An event's invitation text holds its meeting link and passcode: a
    # reviewer gets the dialog with that card blanked. The card's place is
    # the dialog's at this window size; check the image if the dialog changes.
    if [ "$name" = calendar-event ]; then
      magick "$OUT/$name.png" -fill 'srgb(31,26,36)' -stroke 'srgb(60,52,66)' -draw 'roundrectangle 86,392 766,626 8,8' \
        -stroke none -fill 'srgb(150,142,158)' -font DejaVu-Sans -pointsize 13 \
        -annotate +104+424 'Invitation text (hidden in this capture: it holds the meeting link)' "$OUT/$name.png"
    fi
    echo "$name"
  else
    echo "$name: capture failed" >&2
  fi
done
