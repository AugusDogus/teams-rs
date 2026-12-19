#!/bin/bash
set -eu
cd /bench
test "$DISPLAY" = :87 && test "$XDG_RUNTIME_DIR" = /bench/run
mkdir -p run/pulse
exec pulseaudio --daemonize=no --exit-idle-time=-1 -n \
    --load="module-native-protocol-unix socket=/bench/run/pulse/native auth-anonymous=1" \
    --load="module-null-sink sink_name=speaker rate=48000" \
    --load="module-null-sink sink_name=mic rate=48000" >pulse.log 2>&1
