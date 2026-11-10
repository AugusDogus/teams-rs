#!/usr/bin/env bash
# The calendar's screenshots for a design review: one headless copy of the
# app (TEAMS_NO_PERSIST=1, the user's real data) driven through its views
# by the calendar's own keys, a frame grabbed after each, cropped to the
# window. The copy is an observer (TEAMS_OBSERVER=1), so it can write
# nothing. Keys only, after one press on a heading in the sidebar to give
# the window the keyboard: nothing on the grid is pressed, so no gesture
# can touch a real event, and the New event dialog is opened and closed
# without saving.
#
#   scripts/cal-shots.sh <out dir>
#
# Uses the release build and display :97, as council-shots.sh does.
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="${1:?usage: cal-shots.sh <out dir>}"
mkdir -p "$OUT"
D=":97"
BIN="${TEAMS_SHOT_BIN:-$ROOT/target/release/teams-client}"
[ -x "$BIN" ] || { echo "missing $BIN" >&2; exit 1; }

if ! DISPLAY="$D" xdotool getdisplaygeometry >/dev/null 2>&1; then
  rm -f /tmp/.X97-lock /tmp/.X11-unix/X97 2>/dev/null
  Xvfb "$D" -screen 0 1280x820x24 -nolisten tcp >/dev/null 2>&1 &
  for _ in $(seq 1 20); do DISPLAY="$D" xdotool getdisplaygeometry >/dev/null 2>&1 && break; sleep 0.2; done
fi

env -u WAYLAND_DISPLAY DISPLAY="$D" TEAMS_VIEW=calendar TEAMS_DEBUG_NOW=09:27 TEAMS_WINDOW_SIZE=1100x760 \
    TEAMS_NO_NOTIFY=1 TEAMS_NO_PERSIST=1 TEAMS_OBSERVER=1 "$BIN" >/tmp/teams_cal_shots.log 2>&1 &
APP=$!
sleep 2
python3 -I "$ROOT/scripts/xwarp.py" "$D" 1080 50
sleep 14
if ! kill -0 "$APP" 2>/dev/null; then echo "app exited early" >&2; tail -20 /tmp/teams_cal_shots.log >&2; exit 1; fi

grab() {
  DISPLAY="$D" ffmpeg -loglevel error -f x11grab -video_size 1280x820 -draw_mouse 0 -i "$D" -frames:v 1 -y "$OUT/.$1-full.png" </dev/null
  ffmpeg -loglevel error -y -i "$OUT/.$1-full.png" -vf "crop=1100:760:90:30" "$OUT/$1.png" && rm -f "$OUT/.$1-full.png"
  echo "$1"
}
key() { DISPLAY="$D" xdotool key "$1"; sleep 2.5; }

# The sidebar's "Waiting on you" heading (a label): the window takes the
# keyboard. Then the pointer back on the header, off every hover.
DISPLAY="$D" xdotool mousemove 210 352 click 1; sleep 0.5
python3 -I "$ROOT/scripts/xwarp.py" "$D" 1080 50; sleep 1

grab work-week
# The keyboard on an event (Down takes the first to come), then let go.
key Down; grab work-week-focus
key Escape
key question; grab shortcuts
key Escape
# The field for a date or a meeting's name, with a name typed, then with
# an event written in a line (not taken: nothing is made).
key g
DISPLAY="$D" xdotool type --delay 60 'scrum'; sleep 4
grab find
key Escape
key g
DISPLAY="$D" xdotool type --delay 60 'lunch with Sam tomorrow 1pm'; sleep 2
grab quick-add
key Escape
key a; grab work-week-agenda
key a
key d; grab day
key w; grab week
key m; grab month
key x
# The small sheet for a new event (c: at the next hour), then the whole
# dialog from the bar's New; neither is saved.
key c; grab new-event-quick
key Escape
DISPLAY="$D" xdotool mousemove $((90 + 906)) $((30 + 21)) click 1; sleep 2.5
python3 -I "$ROOT/scripts/xwarp.py" "$D" 1080 50; sleep 0.5
grab new-event
key Escape

kill "$APP" 2>/dev/null
wait "$APP" 2>/dev/null
