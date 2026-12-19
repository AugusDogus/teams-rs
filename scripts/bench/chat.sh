#!/bin/bash
# Select only the dedicated group. Never log titles, IDs, or profile data.
set -euo pipefail
cd /bench
umask 077
export PATH=/tools:$PATH
w=$(xdotool search --onlyvisible --name '.*'|tail -1)
echo "$w" > wid
ht=820
if [ "$CLIENT" = web ];then ht=933;fi
xdotool windowmove "$w" 0 0 windowsize "$w" 1280 "$ht" windowfocus "$w"
if [ "$CLIENT" = rs ]; then
    sleep 1
    python3 -B /scripts/input.py check
    exit
fi
benchui() { agent-browser --session coderabbit "$@" 2>agent-err; }
benchui --cdp 9311 eval 'true' >/dev/null
valid='location.hostname==="teams.cloud.microsoft" && innerWidth===1280 && innerHeight===820 &&
    document.title.toLowerCase().includes("| call harness |") &&
    document.querySelectorAll("[data-tid=chat-pane-item]").length>5 &&
    document.querySelectorAll("[contenteditable=true]").length===1'
for _ in {1..45}; do
    if [ "$(benchui eval "$valid")" = true ]; then break; fi
    if [ "$(benchui eval 'location.hostname==="teams.cloud.microsoft" && !!document.querySelector("input[type=search]")')" = true ]; then
        benchui press Escape >/dev/null
        benchui eval 'document.querySelector("button[aria-label=Chat],[role=tab][aria-label=Chat]")?.click()' >/dev/null
        sleep 1
        if [ "$(benchui eval "$valid")" = true ]; then break; fi
        benchui fill 'input[type=search]' 'call harness' >/dev/null
        sleep 2
        benchui eval '(()=>{const g=[...document.querySelectorAll("[role=option]")].filter(x=>x.innerText.split("\n")[0].trim().toLowerCase()==="call harness"); if(g.length===1)g[0].click()})()' >/dev/null
        sleep 2
        benchui press Escape >/dev/null
    fi
    sleep 1
done
test "$(benchui eval "$valid")" = true
benchui eval '(()=>{
    const items=[...document.querySelectorAll("[role=treeitem]")].filter(el=>el.tabIndex===0);
    if(items.length!==1 || items[0].innerText.trim().toLowerCase()!=="call harness") return "";
    const value=items[0].getAttribute("data-fui-tree-item-value") || "";
    return value.includes("meeting") ? "" : value.match(/19:[a-zA-Z0-9._-]+@thread[.]v2/)?.[0] || "";
})()' |
    python3 -c 'import json,re,sys
s=json.load(sys.stdin)
if not re.fullmatch(r"19:[a-zA-Z0-9._-]+@thread[.]v2",s): sys.exit("Missing test chat")
open("group","w").write(s)'
if [ "$CLIENT" = web ] && [ ! -e /state ]; then
    ln -s /bench /state
    bash /scripts/native-session.sh coderabbit >/dev/null
fi
