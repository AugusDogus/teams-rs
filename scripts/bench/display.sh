#!/bin/bash
set -eu
cd /bench
umask 077
env -u DISPLAY weston --backend=headless --renderer=gl --width=1600 --height=1050 --idle-time=0 --no-config --socket=wayland-0 >weston.log 2>&1 &
for _ in {1..80}; do [ -S /bench/run/wayland-0 ] && break; sleep .1; done
Xwayland :87 -geometry 1440x960 -nolisten tcp -noreset >x.log 2>&1 &
for _ in {1..80}; do if xdotool getdisplaygeometry >display 2>/dev/null; then break; fi; sleep .1; done
test "$(cat display)" = '1440 960'
glxinfo -B >gl.txt
grep -q "${BENCH_GL_PATTERN:-OpenGL renderer.*NVIDIA L4}" gl.txt
touch ready
exec sleep 14400
