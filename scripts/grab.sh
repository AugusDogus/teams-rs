#!/usr/bin/env bash
# Grab one frame of the running headless session (started by scripts/session.sh).
# Usage: scripts/grab.sh [out.png]
set -uo pipefail
OUT="${1:-/tmp/teams_shot.png}"
DISPLAY=:99 ffmpeg -loglevel error -f x11grab -video_size 1280x820 -i :99 \
    -frames:v 1 -y "$OUT" </dev/null
[ -s "$OUT" ] && echo "wrote $OUT" || { echo "grab failed (is the session running?)" >&2; exit 1; }
