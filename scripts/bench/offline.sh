#!/bin/bash
set -euo pipefail
gpu_args=()
if [[ ${BENCH_GPU:-nvidia} = nvidia ]]; then
    gpu_args=(
        --gpus all
        -e NVIDIA_DRIVER_CAPABILITIES=all
        -v /usr/share/vulkan/icd.d/nvidia_icd.json:/usr/share/vulkan/icd.d/nvidia_icd.json:ro
    )
fi
flock -w 120 /tmp/strobe-bench-v1.lock docker run --rm --network none "${gpu_args[@]}" \
    -v "$PWD/scripts:/scripts:ro" -v "$APP:/new:ro" -v "$PRIOR:/old:ro" \
    "$IMG" python3 -B /scripts/bench-rune.py /old/teams /new/teams >offline.json
