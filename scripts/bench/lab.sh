#!/bin/bash
# Private Linux benchmark installation, invoked once for each signed feed promotion.
set -euo pipefail
umask 077
export T=teams-release-bench IMG="${BENCH_IMG:-teams-bench-nvidia:2}" BENCH_GPU="${BENCH_GPU:-nvidia}"
export BENCH_GL_PATTERN="${BENCH_GL_PATTERN:-OpenGL renderer.*NVIDIA L4}"
export STATE="${BENCH_STATE:-/var/lib/teams-bench/state}"
export APP=$PWD/current/teams/bin PRIOR=$PWD/previous/teams/bin HOME="$PWD/profiler"
mkdir profiler
cleanup() {
    local ids
    if [[ -n ${memory:-} ]]; then kill "$memory" 2>/dev/null || true; fi
    ids=$(docker ps -q --filter "label=teams.bench=$PWD")
    if [[ -n "$ids" ]]; then
        docker stop --timeout 3 $ids >/dev/null
    fi
    if [[ ${BENCH_GPU:-nvidia} = nvidia ]]; then
        nvidia-smi -rgc >/dev/null 2>&1 || true
    fi
}
trap cleanup EXIT
trap 'exit 1' TERM INT
quiet() {
    for _ in {1..120}; do
        if awk '$1 < 4 && $2 < 5 {exit 0} {exit 1}' /proc/loadavg &&
            ! grep -q '^teams-harness' < <(docker ps --format '{{.Image}}') &&
            flock -n /tmp/strobe-bench-v1.lock true; then return; fi
        sleep 15
    done
    echo 'No quiet benchmark window' >&2
    exit 1
}
quiet
if [[ ${BENCH_GPU:-nvidia} = nvidia ]]; then
    # Pin L4 graphics clock to P0 so NVML process utilization does not stall in P8 or alias across P-states.
    nvidia-smi -pm 1 >/dev/null
    nvidia-smi -lgc "${BENCH_GPU_CLOCK:-1005},${BENCH_GPU_CLOCK:-1005}" >/dev/null
fi
bash scripts/windows.sh
python3 -B - <<'CHECK'
import os,json
from pathlib import Path
relative = "native/coderabbit/config/teams-client/session.json"
known = json.loads((Path(os.environ["STATE"]) / relative).read_bytes())
signed_in = json.loads((Path("web") / relative).read_bytes())
if any(known[k] != signed_in[k] for k in ("user_id","tenant_id")):
    raise SystemExit("Wrong benchmark identity")
CHECK
sleep 90
quiet
date -u +%FT%TZ >growth.started
python3 -B scripts/measure.py growth >growth.jsonl &
memory=$!
if ! python3 -B scripts/measure.py >idle.jsonl; then
    quiet
    touch idle-repeated
    python3 -B scripts/measure.py >idle.jsonl
fi
quiet
bash scripts/offline.sh
bash scripts/windows.sh a-
quiet
bash scripts/drive.sh input
bash scripts/drive.sh scrolling
bash scripts/drive.sh navigation
bash scripts/recheck.sh
bash scripts/drive.sh launch
for key in rs prior-rs web tfl; do docker stop --timeout 3 "$T-a-$key" >/dev/null; done
wait "$memory"
unset memory
for key in rs prior-rs web tfl; do docker stop --timeout 3 "$T-$key" >/dev/null; done
quiet
bash scripts/calls.sh
python3 -B scripts/collect.py >result.json
