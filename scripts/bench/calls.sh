#!/bin/bash
# The harness meeting has no invitees. Its link is pinned only on the private host.
set -euo pipefail
export HOME="$PWD/profiler"
sha256sum --status -c "$PIN"
grep -Eq '^https://(teams.microsoft.com|teams.cloud.microsoft)/l/meetup-join/' "$STATE/meeting.link"
start() {
    local name=v-$1
    if [ "$1" = prior-rs ]; then
        APP=$PRIOR bash scripts/start.sh "$name"
    else
        bash scripts/start.sh "$name"
    fi
    sleep 12
    docker exec "$T-$name" bash /scripts/prepare-video.sh
}
sample() {
    local name=v-$1
    docker exec "$T-v-sender" bash /scripts/sender.sh >>"$name/fps" || return 1
    docker exec -w /bench "$T-$name" python3 -B /scripts/motion.py >>"$name/motion.jsonl"
}
series() {
    local key=$1 name=v-$1
    # A transient browser helper can exit during a Strobe sample. Retry the
    # whole series in the same meeting before restarting the browser.
    for _ in 1 2; do
        : >"$name/fps"
        : >"$name/motion.jsonl"
        sample "$key" || return 1
        if PREFIX=v- python3 -B scripts/measure.py "$key" >"$name/call.jsonl"; then
            sample "$key" || return 1
            return 0
        fi
        touch "$name/repeated"
    done
    return 1
}
leave() {
    if docker inspect "$T-v-$1" >/dev/null 2>&1; then
        docker exec "$T-v-$1" bash /scripts/prepare-video.sh leave || true
        docker stop --timeout 3 "$T-v-$1" >/dev/null || true
    fi
}
for key in rs prior-rs tfl web; do
    echo "test video $key"
    name=v-$key
    for attempt in 1 2 3; do
        # Bandwidth adaptation can outlast a receiver. Start each pair fresh.
        valid=false
        if start sender && start "$key"; then
            sleep 22
            if series "$key"; then valid=true; fi
        else
            echo "video call setup failed for $key (attempt $attempt/3)" >&2
            for d in v-sender "$name"; do
                if [ -s "$d/agent-err" ]; then echo "--- $d/agent-err ---" >&2; tail -n 10 "$d/agent-err" >&2; fi
                if [ -s "$d/log" ]; then echo "--- $d/log ---" >&2; tail -n 15 "$d/log" >&2; fi
            done
        fi
        leave "$key"
        leave sender
        rm -rf -- v-sender
        sleep 5
        if [ "$valid" = true ]; then
            if [ "$attempt" != 1 ]; then touch "$name/repeated"; fi
            break
        fi
        if [ "$attempt" = 3 ]; then exit 1; fi
        rm -rf -- "$name"
    done
done
