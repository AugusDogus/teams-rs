#!/usr/bin/env bash
# Start an account's browser (if it is not up) and its recorder.
#   up.sh <account> <port>
NAME="$1"; PORT="$2"
cd /harness
if ! curl -s -m 1 -o /dev/null "http://127.0.0.1:$PORT/json/version"; then
  setsid nohup ./browser.sh "$NAME" "$PORT" >/dev/null 2>&1 &
  for i in $(seq 1 60); do curl -s -m 1 -o /dev/null "http://127.0.0.1:$PORT/json/version" && break; sleep 0.25; done
fi
if ! pgrep -f "record.mjs --port $PORT" >/dev/null; then
  mkdir -p /state/captures
  setsid nohup node record.mjs --port "$PORT" --out "/state/captures/$NAME-$(date +%Y%m%d-%H%M%S).har" >"/state/logs/rec-$NAME.log" 2>&1 &
fi
curl -s "http://127.0.0.1:$PORT/json/version" | jq -r '.Browser'
