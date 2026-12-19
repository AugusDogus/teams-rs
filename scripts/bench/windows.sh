#!/bin/bash
set -euo pipefail
prefix=${1:-}
for key in web tfl rs prior-rs; do
    name="$prefix$key"
    if [ "$key" = prior-rs ]; then
        APP=$PRIOR bash scripts/start.sh "$name"
    else
        bash scripts/start.sh "$name"
    fi
    if [ "$key" = web ]; then
        sleep 12
    else
        sleep 7
    fi
    docker exec "$T-$name" bash /scripts/chat.sh
    cmp web/group "$name/group"
done
