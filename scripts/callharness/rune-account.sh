#!/usr/bin/env bash
# The Rune app as a test account, the live copy, on this computer, where
# nothing of the desktop's is in reach: to see and press the app's own call
# screens against the harness (README: "The app itself").
#   rune-account.sh start [account]   (run it in the background: it stays up)
#   rune-account.sh grab <out.png>    one frame of its display
#   rune-account.sh xdo <xdotool arguments>
#   rune-account.sh stop
# What it is given, all under its own directory, $TMPDIR/callharness-rune:
# - the account's session, copied from the server (prepare.sh makes it
#   there) and removed again by `stop`;
# - config, data, cache and home of its own, so not one file of the
#   person's whose computer this is;
# - a display (Xvfb, RUNE_XDISPLAY, :97), a session bus that activates
#   nothing (no service directories) and a runtime directory;
# - the null device for every sound (ALSA_CONFIG_PATH): with only a
#   private runtime directory ALSA still reached a sound card directly;
# - its MCP server on a port and a store of its own.
# The camera and the screen share are the desktop's own, so neither is
# pressed there. The window sits at 0,0 with no window manager: a point of
# a grab is a point for xdo.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"; ROOT="$(cd "$HERE/../.." && pwd)"
D="${TMPDIR:-/tmp}/callharness-rune"; DPY="${RUNE_XDISPLAY:-:97}"; N="${DPY#:}"
case "${1:-}" in
  grab) exec ffmpeg -loglevel error -f x11grab -video_size 1280x820 -i "$DPY" -frames:v 1 -y "${2:?a file}" </dev/null ;;
  xdo) shift; DISPLAY="$DPY" exec xdotool "$@" ;;
  stop)
    for name in app xvfb; do [ -f "$D/$name.pid" ] && kill "$(cat "$D/$name.pid")" 2>/dev/null; done
    sleep 1; rm -rf "$D"; echo "stopped, $D removed"; exit 0 ;;
  start) ;;
  *) sed -n '2,8p' "$0" >&2; exit 2 ;;
esac
ACCOUNT="${2:-coderabbit}"
BIN="$ROOT/ui-rune/target/release/teams-rune"
[ -x "$BIN" ] || { echo "rune-account: no $BIN; build it with scripts/remote-build.sh --rune" >&2; exit 1; }
if [ -z "${RUNE_ACCOUNT_BUS:-}" ]; then
  for f in "/tmp/.X$N-lock" "/tmp/.X11-unix/X$N"; do [ -e "$f" ] && { echo "rune-account: display $DPY is in use" >&2; exit 1; }; done
  (umask 077; mkdir -p "$D/run/bus" "$D/home" "$D/data" "$D/cache" "$D/config/teams-client")
  . "$ROOT/.remote-build.env"
  STATE="${TEAMS_HARNESS_DIR:-$(dirname "$TEAMS_BUILD_DIR")/teams-harness}/state/native/$ACCOUNT/config/teams-client/session.json"
  (umask 077; ssh "$TEAMS_BUILD_HOST" "cat '$STATE'" >"$D/config/teams-client/session.json") && [ -s "$D/config/teams-client/session.json" ] \
    || { echo "rune-account: no session for $ACCOUNT on the server (harness.sh run prepare.sh makes one)" >&2; exit 1; }
  printf 'pcm.!default { type null }\npcm.null { type null }\n' >"$D/asound.conf"
  cat >"$D/bus.conf" <<CONF
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <keep_umask/>
  <listen>unix:path=$D/run/bus/socket</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
CONF
  exec env -u WAYLAND_DISPLAY -u WAYLAND_SOCKET -u PULSE_SERVER -u PIPEWIRE_REMOTE -u PIPEWIRE_RUNTIME_DIR XDG_RUNTIME_DIR="$D/run" RUNE_ACCOUNT_BUS=1 \
    dbus-run-session --config-file="$D/bus.conf" -- "$0" "$@"
fi
case "${DBUS_SESSION_BUS_ADDRESS:-}" in ''|*"/run/user/"*) echo "rune-account: not on a private bus" >&2; exit 1 ;; esac
case "${XDG_RUNTIME_DIR:-}" in ''|/run/user/*) echo "rune-account: not on a private runtime directory" >&2; exit 1 ;; esac
Xvfb "$DPY" -screen 0 1280x820x24 -nolisten tcp >"$D/xvfb.log" 2>&1 &
echo $! >"$D/xvfb.pid"
for _ in $(seq 1 50); do [ -S "/tmp/.X11-unix/X$N" ] && break; sleep 0.2; done
echo $$ >"$D/app.pid"
exec env DISPLAY="$DPY" HOME="$D/home" XDG_CONFIG_HOME="$D/config" XDG_DATA_HOME="$D/data" XDG_CACHE_HOME="$D/cache" \
  ALSA_CONFIG_PATH="$D/asound.conf" TEAMS_RUNE_LIVE=1 TEAMS_NO_NOTIFY=1 TEAMS_MCP_PORT=17325 TEAMS_MCP_STORE="$D/mcp-auth.json" \
  RUST_LOG="${RUST_LOG:-info}" "$BIN" >"$D/app.log" 2>&1
