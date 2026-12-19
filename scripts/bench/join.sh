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
test "$(ui eval '["teams.cloud.microsoft","teams.microsoft.com"].includes(location.hostname)')" = true
want=false
if [ "$CLIENT" = sender ]; then want=true; fi
test "$(ui eval "(()=>{const x=[...document.querySelectorAll('input[role=switch]')];if(x.length!==2)return false; for(const s of x)if(s.checked!==$want)s.click();return true})()")" = true
sleep 1
test "$(ui eval "(()=>{const x=[...document.querySelectorAll('input[role=switch]')];return x.length===2&&x.every(s=>s.checked===$want)})()")" = true
ui find role button click --name 'Join now' >/dev/null
xdotool mousemove 1240 4
for _ in {1..45}; do
    if [ "$(ui eval '[...document.querySelectorAll("button")].some(x=>x.innerText==="Leave"||x.getAttribute("aria-label")==="Leave")')" = true ]; then exit; fi
    sleep 1
done
echo "Did not join test meeting" >&2
exit 1
