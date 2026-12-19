#!/bin/bash
set -eu
cd /bench
umask 077
export PATH=/tools:$PATH TEAMS_MCP_PORT=17325 TEAMS_MCP_STORE=/bench/mcp-auth.json TEAMS_NO_UPDATE=1
opts=(--no-sandbox --remote-debugging-port=9311 --remote-debugging-address=127.0.0.1 --ozone-platform=x11 --password-store=basic --use-fake-device-for-media-stream --use-fake-ui-for-media-stream --use-file-for-fake-audio-capture=/tools/voice.wav --disable-session-crashed-bubble --no-first-run --no-default-browser-check)
case "$CLIENT" in
rs) export LD_LIBRARY_PATH=/app TEAMS_RUNE_X11=1
    unset TEAMS_OFFLINE # The build image defaults to offline. Keep the read-only observer.
    if [ -f group ] && [ ! -f warm-start ]; then TEAMS_OPEN="$(cat group)"; export TEAMS_OPEN; fi
    cmd=(/app/teams --size 1280x820 --scale 1)
    if [ -s meeting.link ]; then
        # The windowed client requires the dedicated call role to receive video.
        test "$DISPLAY" = :87 && test "$HOME" = /bench/home && test "$XDG_CONFIG_HOME" = /bench/config
        test "$(pactl get-default-sink)" = speaker && test "$(pactl get-default-source)" = mic.monitor
        test ! -e /bench/config/teams-client/prefs.json
        unset TEAMS_OPEN TEAMS_OBSERVER TEAMS_NO_PERSIST
        export TEAMS_RUNE_LIVE=1
        cmd=(/app/teams "$(cat meeting.link)" --size 1280x820 --scale 1)
    fi;;
sender) cmd=(/browser/chrome "${opts[@]}" --use-file-for-fake-video-capture=/bench/pattern.y4m --user-data-dir=/bench/profile --app=https://teams.cloud.microsoft/);;
web) cmd=(/browser/chrome "${opts[@]}" --user-data-dir=/bench/profile "--window-position=0,0" "--window-size=1280,820" --app=https://teams.cloud.microsoft/);;
tfl) cmd=(/opt/teams-for-linux/teams-for-linux "${opts[@]}");;
*) exit 1;;
esac
echo $$ >client.pid
exec dbus-run-session -- "${cmd[@]}" >log 2>&1
