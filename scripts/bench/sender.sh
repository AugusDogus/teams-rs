#!/bin/bash
set -eu
cd /bench
test "$CLIENT" = sender
ui() { /tools/agent-browser --session call "$@" 2>agent-err; }
ui tab t2 >/dev/null
trap 'ui tab t1 >/dev/null' EXIT
# Let the newly visible stats tab refresh before reading the one-second rate.
sleep 1.5
# Require a live outbound stream at the target resolution, allowing sampling jitter.
ui eval 'JSON.stringify([...document.querySelectorAll("table")].map(t=>Object.fromEntries(
  [...t.querySelectorAll("tr")].map(x=>[...x.cells].map(n=>n.textContent.trim()))
  .filter(x=>/^(?:framesEncoded|frameWidth|frameHeight|framesPerSecond)$/.test(x[0])&&/^[0-9.]+$/.test(x[1]))
  .map(x=>x.slice(0,2)))).filter(x=>Number(x.framesEncoded)>0))' |
python3 -c 'import json,sys
stats=json.load(sys.stdin)
if isinstance(stats,str): stats=json.loads(stats)
fps=[float(v.get("framesPerSecond",0)) for v in stats if v.get("frameWidth")=="640" and v.get("frameHeight")=="360"]
if not any(16<=n<=24 for n in fps): sys.exit("Missing outgoing 640 x 360 test stream")
print(max(n for n in fps if 16<=n<=24))'
