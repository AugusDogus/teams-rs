#!/usr/bin/env bash
# Start one account's browser in the harness container: its own profile, a
# DevTools port for agent-browser and the recorder, fake microphone and camera.
#   browser.sh <account> <port>
set -euo pipefail
NAME="$1"; PORT="$2"
CHROME="$(find /root/.agent-browser/browsers -type f -name chrome 2>/dev/null | head -1)"
[ -x "$CHROME" ] || { echo "no Chrome found" >&2; exit 1; }
mkdir -p "/state/profiles/$NAME" /state/logs
UA="$("$CHROME" --version | sed -E 's/.* ([0-9]+)\..*/\1/')"
exec "$CHROME" --headless=new --no-sandbox --disable-dev-shm-usage \
  --user-data-dir="/state/profiles/$NAME" \
  --remote-debugging-port="$PORT" --remote-debugging-address=127.0.0.1 \
  --use-fake-device-for-media-stream --use-fake-ui-for-media-stream \
  --use-file-for-fake-audio-capture=/opt/voice.wav \
  --user-agent="Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/${UA}.0.0.0 Safari/537.36" \
  --window-size=1400,900 --no-first-run --no-default-browser-check \
  about:blank >"/state/logs/chrome-$NAME.log" 2>&1
