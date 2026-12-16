#!/usr/bin/env bash
# Screenshot the rune app in a real window: an Xvfb of this script's own on
# a free display, the app on it, one ffmpeg grab, then both stopped (only
# the processes this script started). It refuses a display already in use,
# so it never takes another session's.
#   scripts/rune-xshot.sh [out.png] [wait_secs] [-- teams args...]
# Env:
#   RUNE_XDISPLAY=:98         the display to start (default :98)
#   RUNE_PROFILE=release      the build to run (release or debug)
#   RUNE_XDO='mousemove 200 300 click 1'
#                             xdotool arguments run on the display after the
#                             grab, then a second grab beside the first
#                             (out-after.png). The window sits at 0,0 (there
#                             is no window manager), so the points of a
#                             --tree at scale 1 are screen coordinates.
#   RUNE_XDO_WAIT=2           seconds between those and the second grab
#   RUNE_RECORD=4             with RUNE_XDO: the display recorded for this
#                             many seconds from just before the input, 30
#                             frames a second (out-rec.mkv), to see what a
#                             single grab is too late for
#   RUNE_AGAIN=60             without RUNE_XDO: a second grab (out-after.png)
#                             this many seconds after the first, no input
#   RUNE_ONLINE=1             leave TEAMS_OFFLINE unset: the app reads the
#                             service as an observer beside the live app
#                             (the reason for the live-run lock)
#   RUNE_STRACE=/tmp/x/trace  run the app under strace -f, its file
#                             syscalls (%file) written there
# The app runs with WAYLAND_DISPLAY unset (winit and rune's GPU pick would
# otherwise reach the user's session) and TEAMS_NO_PERSIST=1, under the
# live-run lock the networked test instances share. The script runs itself
# again on a session bus of its own that activates nothing (no service
# directories) and a runtime directory of its own, /tmp/rune-xshot-N/run:
# rune reads the colour scheme over the XDG portal, and a bus that could
# start one, on the user's XDG_RUNTIME_DIR, took the user's document portal
# down (2026-11-08). It refuses to go on with the user's bus or runtime
# directory.
# Requires: Xvfb, ffmpeg, flock, dbus-run-session (and xdotool for
# RUNE_XDO, strace for RUNE_STRACE).
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ARGS=("$@")
DPY="${RUNE_XDISPLAY:-:98}"
GEOM="1280x820"
OUT=/tmp/rune-xshot/shot.png
WAIT=5
if [ $# -gt 0 ] && [ "$1" != -- ]; then OUT="$1"; shift; fi
if [ $# -gt 0 ] && [ "$1" != -- ]; then WAIT="$1"; shift; fi
if [ "${1:-}" = -- ]; then shift; fi
BIN="${RUNE_BIN:-$ROOT/ui-rune/target/${RUNE_PROFILE:-release}/teams}"
[ -x "$BIN" ] || { echo "rune-xshot: no $BIN; build it with scripts/remote-build.sh --rune" >&2; exit 1; }

N="${DPY#:}"
case "$N" in ''|*[!0-9]*) echo "rune-xshot: RUNE_XDISPLAY must look like :98, not $DPY" >&2; exit 2 ;; esac
for f in "/tmp/.X$N-lock" "/tmp/.X11-unix/X$N"; do
  if [ -e "$f" ]; then
    echo "rune-xshot: display $DPY is in use ($f exists); pick a free one with RUNE_XDISPLAY" >&2
    exit 1
  fi
done
if grep -qE "@/tmp/.X11-unix/X$N\$" /proc/net/unix 2>/dev/null; then
  echo "rune-xshot: display $DPY is in use (a server listens on its abstract socket); pick a free one with RUNE_XDISPLAY" >&2
  exit 1
fi

# The last run's logs on this display, Xvfb's and the app's.
LOGS="/tmp/rune-xshot-$N"
mkdir -p "$LOGS"

# Again on the private bus, under the private runtime directory.
if [ -z "${RUNE_XSHOT_BUS:-}" ]; then
  RUN="$LOGS/run"
  mkdir -p "$RUN/bus" && chmod 700 "$RUN" "$RUN/bus" || { echo "rune-xshot: can't make the runtime directory $RUN" >&2; exit 1; }
  cat >"$LOGS/bus.conf" <<CONF
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <keep_umask/>
  <listen>unix:path=$RUN/bus/socket</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
CONF
  exec env -u WAYLAND_DISPLAY -u WAYLAND_SOCKET XDG_RUNTIME_DIR="$RUN" RUNE_XSHOT_BUS=1 \
    dbus-run-session --config-file="$LOGS/bus.conf" -- "$0" "${ARGS[@]}"
fi
case "${DBUS_SESSION_BUS_ADDRESS:-}" in
  ''|*"/run/user/"*)
    echo "rune-xshot: not on a private bus (DBUS_SESSION_BUS_ADDRESS=${DBUS_SESSION_BUS_ADDRESS:-unset}); run it without RUNE_XSHOT_BUS so it starts its own" >&2
    exit 1 ;;
esac
case "${XDG_RUNTIME_DIR:-}" in
  ''|/run/user/*)
    echo "rune-xshot: not on a private runtime directory (XDG_RUNTIME_DIR=${XDG_RUNTIME_DIR:-unset}); run it without RUNE_XSHOT_BUS so it makes its own" >&2
    exit 1 ;;
esac
XVFB=""
APP=""
stop() {
  # Under strace, $APP is strace, which ignores the signal while it traces:
  # the app it runs is stopped instead, and strace ends with it.
  if [ -n "$APP" ] && [ -n "${RUNE_STRACE:-}" ]; then
    for child in $(cat "/proc/$APP/task/$APP/children" 2>/dev/null); do kill "$child" 2>/dev/null; done
    wait "$APP" 2>/dev/null
    APP=""
  fi
  [ -n "$APP" ] && kill "$APP" 2>/dev/null && wait "$APP" 2>/dev/null
  [ -n "$XVFB" ] && kill "$XVFB" 2>/dev/null && wait "$XVFB" 2>/dev/null
}
trap stop EXIT

Xvfb "$DPY" -screen 0 "${GEOM}x24" -nolisten tcp >"$LOGS/xvfb.log" 2>&1 &
XVFB=$!
# Ready once its socket is there; ours only while it runs (another server
# that took the display between the check and the start makes it exit).
for _ in $(seq 1 50); do
  [ -S "/tmp/.X11-unix/X$N" ] && break
  kill -0 "$XVFB" 2>/dev/null || break
  sleep 0.2
done
if ! kill -0 "$XVFB" 2>/dev/null || [ ! -S "/tmp/.X11-unix/X$N" ]; then
  echo "rune-xshot: Xvfb didn't start on $DPY; its log:" >&2
  tail -20 "$LOGS/xvfb.log" >&2
  exit 1
fi

# The lock is held on a descriptor the app inherits, so $APP is the app
# itself (env execs it) and the lock goes when it does.
exec 9>>/tmp/teams-live-run.lock
if ! flock -w 60 9; then
  echo "rune-xshot: another test instance has held /tmp/teams-live-run.lock for a minute; try again when it's done" >&2
  exit 1
fi
OFFLINE=(TEAMS_OFFLINE=1)
[ -n "${RUNE_ONLINE:-}" ] && OFFLINE=()
if [ "${TEAMS_VERIFY_FRAME:-}" = 1 ] || [ "${TEAMS_VERIFY_FRAME:-}" = surface ]; then
  # Run the actual package, including its launcher and shared library paths.
  # Exit only after Rune acknowledges a present of the requested fixture.
  timeout 45s env -u WAYLAND_DISPLAY -u WAYLAND_SOCKET DISPLAY="$DPY" \
    RUNE_DIRS_ROOT="$XDG_RUNTIME_DIR/profile" TEAMS_OFFLINE=1 TEAMS_OBSERVER=1 \
    TEAMS_NO_PERSIST=1 TEAMS_NO_NOTIFY=1 "$BIN" "$@" --scene chat 2>&1 | tee "$LOGS/app.log" || exit $?
  grep -Fxq 'Teams native frame verified after orderly exit' "$LOGS/app.log" || {
    echo "rune-xshot: Teams exited before its update and storage cleanup could run" >&2
    exit 1
  }
  exit 0
fi
WRAP=()
[ -n "${RUNE_STRACE:-}" ] && WRAP=(strace -f -qq --seccomp-bpf -e trace=%file -o "$RUNE_STRACE")
"${WRAP[@]}" env -u WAYLAND_DISPLAY -u WAYLAND_SOCKET DISPLAY="$DPY" \
  "${OFFLINE[@]}" TEAMS_NO_PERSIST=1 TEAMS_OBSERVER=1 TEAMS_NO_NOTIFY=1 \
  "$BIN" "$@" >"$LOGS/app.log" 2>&1 &
APP=$!
sleep "$WAIT"

if ! kill -0 "$APP" 2>/dev/null; then
  echo "rune-xshot: the app exited early; its log ($LOGS/app.log):" >&2
  tail -20 "$LOGS/app.log" >&2
  exit 1
fi

grab() {
  DISPLAY="$DPY" ffmpeg -loglevel error -f x11grab -draw_mouse 0 -video_size "$GEOM" \
    -i "$DPY" -frames:v 1 -y "$1" </dev/null
  [ -s "$1" ] && echo "wrote $1 (app log: $LOGS/app.log)" || { echo "rune-xshot: capture failed" >&2; exit 1; }
}
mkdir -p "$(dirname "$OUT")"
grab "$OUT"

if [ -n "${RUNE_XDO:-}" ]; then
  read -r -a XDO <<<"$RUNE_XDO"
  REC=""
  if [ -n "${RUNE_RECORD:-}" ]; then
    DISPLAY="$DPY" ffmpeg -loglevel error -f x11grab -draw_mouse 0 -framerate 30 -video_size "$GEOM" \
      -i "$DPY" -t "$RUNE_RECORD" -c:v ffv1 -y "${OUT%.png}-rec.mkv" </dev/null &
    REC=$!
    sleep 0.5
  fi
  DISPLAY="$DPY" xdotool "${XDO[@]}" || { echo "rune-xshot: xdotool ${XDO[*]} failed" >&2; exit 1; }
  [ -n "$REC" ] && wait "$REC" && echo "wrote ${OUT%.png}-rec.mkv"
  sleep "${RUNE_XDO_WAIT:-2}"
  if ! kill -0 "$APP" 2>/dev/null; then
    echo "rune-xshot: the app exited after xdotool ${XDO[*]}; its log ($LOGS/app.log):" >&2
    tail -20 "$LOGS/app.log" >&2
    exit 1
  fi
  grab "${OUT%.png}-after.png"
elif [ -n "${RUNE_AGAIN:-}" ]; then
  sleep "$RUNE_AGAIN"
  if ! kill -0 "$APP" 2>/dev/null; then
    echo "rune-xshot: the app exited before the second grab; its log ($LOGS/app.log):" >&2
    tail -20 "$LOGS/app.log" >&2
    exit 1
  fi
  grab "${OUT%.png}-after.png"
fi
