#!/bin/bash
set -euo pipefail
cd /bench
test -s meeting.link
if [ "${1:-}" = leave ]; then
    if [ "$CLIENT" = rs ]; then
        xdotool mousemove 760 772
        sleep .5
        xdotool click 1
    else
        /tools/agent-browser --session call find role button click --name Leave >leave.log 2>&1
    fi
    sleep 2
    exit
fi
w=$(xdotool search --onlyvisible --name '.*'|tail -1)
echo "$w" > wid
ht=820
if [ "$CLIENT" = web ];then ht=933;fi
xdotool windowmove "$w" 0 0 windowsize "$w" 1280 "$ht" windowfocus "$w"
sleep 1
if [ "$CLIENT" = rs ]; then
    python3 - <<'PY'
from PIL import ImageGrab
import subprocess
im=ImageGrab.grab(xdisplay=":87").crop((690,610,980,760)).convert("RGB").resize((870,450))
text=subprocess.check_output(["tesseract","stdin","stdout","--psm","6"],input=b"P6\n870 450\n255\n"+im.tobytes(),stderr=subprocess.DEVNULL)
assert b"join now" in text.lower(), "Test meeting pre-join not visible"
PY
    xdotool mousemove 839 695
    sleep .4
    xdotool click 1 mousemove 1240 5
else
    xdotool key Escape
    bash /scripts/join.sh
    # Let Chrome's short-lived startup helpers exit before timing the tree.
    if [ "$CLIENT" = web ]; then sleep 45; fi
fi
