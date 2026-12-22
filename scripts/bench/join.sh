#!/bin/bash
# Only a fake-media browser on its own display, in the pinned private test meeting.
set -euo pipefail
cd /bench
export PATH=/tools:$PATH
test -s meeting.link
ui() { agent-browser --session call "$@" 2>agent-err; }
ui --cdp 9311 eval 'true' >/dev/null
if [ "$CLIENT" = sender ]; then
    ui tab new chrome://webrtc-internals >/dev/null
    ui tab t1 >/dev/null
fi
ui open "$(cat meeting.link)" >/dev/null
for _ in {1..50}; do
    if [ "$(ui eval '[...document.querySelectorAll("button")].some(x=>x.innerText==="Join now")')" = true ]; then break; fi
    sleep 1
done
if [ "$(ui eval '["teams.cloud.microsoft","teams.microsoft.com"].includes(location.hostname)')" != true ]; then
    echo "Unexpected hostname during meeting join ($CLIENT): $(ui eval 'location.hostname' || true)" >&2
    exit 1
fi
want=false
if [ "$CLIENT" = sender ]; then want=true; fi
if [ "$(ui eval "(()=>{const x=[...document.querySelectorAll('input[role=switch]')];if(x.length!==2)return false; for(const s of x)if(s.checked!==$want)s.click();return true})()")" != true ]; then
    echo "Pre-join switches not ready ($CLIENT)" >&2
    exit 1
fi
sleep 1
if [ "$(ui eval "(()=>{const x=[...document.querySelectorAll('input[role=switch]')];return x.length===2&&x.every(s=>s.checked===$want)})()")" != true ]; then
    echo "Pre-join switches did not settle to $want ($CLIENT)" >&2
    exit 1
fi
ui find role button click --name 'Join now' >/dev/null
xdotool mousemove 1240 4
for _ in {1..45}; do
    if [ "$(ui eval '[...document.querySelectorAll("button")].some(x=>x.innerText==="Leave"||x.getAttribute("aria-label")==="Leave")')" = true ]; then exit; fi
    sleep 1
done
echo "Did not join test meeting" >&2
exit 1
