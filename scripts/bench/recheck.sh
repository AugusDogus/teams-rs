#!/bin/bash
# The 15-trial series can miss sporadic stalls. Pool 45 native switches for p95.
set -euo pipefail
exec 8>/tmp/strobe-bench-v1.lock
flock -w 120 8
for key in rs prior-rs; do : >"a-$key/recheck.jsonl"; done
for key in prior-rs rs rs prior-rs; do
    docker exec -w /bench "$T-a-$key" python3 -B /scripts/navigation.py switch >>"a-$key/recheck.jsonl"
done
