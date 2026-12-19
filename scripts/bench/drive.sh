#!/bin/bash
# Separate windows for interaction workloads. Leave the memory series untouched.
set -euo pipefail
umask 077
export HOME="$PWD/profiler"
keys=(rs prior-rs tfl web)
case "$1" in
input)
    exec 8>/tmp/strobe-bench-v1.lock
    flock -w 120 8
    for task in typing wheel bursts; do
        for key in "${keys[@]}"; do
            echo "$task $key"
            if ! docker exec -w /bench "$T-a-$key" python3 -B /scripts/input.py "$task" >"a-$key/$task.json"; then
                # Discard the whole series when the transcript did not settle.
                test "$task" = bursts
                sleep 2
                touch "a-$key/bursts-repeated"
                docker exec -w /bench "$T-a-$key" python3 -B /scripts/input.py "$task" >"a-$key/$task.json"
            fi
        done
        keys=("${keys[@]:1}" "${keys[0]}")
    done;;
navigation)
    exec 8>/tmp/strobe-bench-v1.lock
    flock -w 120 8
    for key in "${keys[@]}"; do
        docker exec -w /bench "$T-a-$key" python3 -B /scripts/navigation.py reference
        docker exec -w /bench "$T-a-$key" python3 -B /scripts/navigation.py switch >"a-$key/switch.json"
    done;;
launch)
    exec 8>/tmp/strobe-bench-v1.lock
    flock -w 120 8
    for key in "${keys[@]}"; do
        docker exec -w /bench "$T-a-$key" python3 -B /scripts/navigation.py tabs
        touch "a-$key/warm-start"
        : >"a-$key/launch.jsonl"
    done
    for round in {1..5}; do
        for key in "${keys[@]}"; do
            echo "launch $key $round"
            docker exec -w /bench "$T-a-$key" python3 -B /scripts/navigation.py launch >>"a-$key/launch.jsonl"
        done
        keys=("${keys[@]:1}" "${keys[0]}")
    done;;
scrolling)
    shift
    if (( $# )); then keys=("$@"); fi
    for key in "${keys[@]}"; do
        name=a-$key
        echo "scrolling $key"
        flock -w 120 /tmp/strobe-bench-v1.lock true
        rm -f "$name/moving" "$name/end-input"
        docker exec -w /bench "$T-$name" python3 -B /scripts/input.py scrolling >"$name/motion.json" &
        helper=$!
        for _ in {1..80}; do test ! -f "$name/moving" || break; sleep .1; done
        test -f "$name/moving"
        status=0
        PREFIX=a- python3 -B scripts/measure.py "$key" >"$name/scrolling.jsonl" || status=$?
        touch "$name/end-input"
        wait "$helper"
        test "$status" = 0
    done;;
*) exit 1;;
esac
