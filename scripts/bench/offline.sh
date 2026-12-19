#!/bin/bash
set -euo pipefail
flock -w 120 /tmp/strobe-bench-v1.lock docker run --rm --network none \
    -v "$PWD/scripts:/scripts:ro" -v "$APP:/new:ro" -v "$PRIOR:/old:ro" \
    "$IMG" python3 -B /scripts/bench-rune.py /old/teams /new/teams >offline.json
