#!/usr/bin/env bash
# In the container: the caller's browser places the call prepare.sh left it
# ready for, waits for it to be answered, and says how many audio packets
# it received from the other end over five seconds (`far_end_packets=<n>`;
# its stats' audio level reads 0 in a headless Chrome whatever is heard, so
# packets are what is counted).
#   ring.sh <1to1|group> [caller]
set -uo pipefail
KIND="$1"; CALLER="${2:-ask}"
click() { agent-browser --session "$CALLER" find role "$1" click --name "$2" >/dev/null 2>&1; }
has() { agent-browser --session "$CALLER" snapshot -i -c 2>/dev/null | grep -q -F "$1"; }
agent-browser --session "$CALLER" tab t1 >/dev/null 2>&1
if [ "$KIND" = group ]; then
  click button "More call options"; sleep 1
  click menuitem "Audio call"; sleep 2
  click button "Confirm"
else
  click button "Audio call"
fi
# Answered: the caller's roster names someone beside the caller.
answered=no
for _ in $(seq 1 40); do
  if has 'button "Leave"' && has 'menuitem "'; then answered=yes; break; fi
  sleep 1
done
echo "caller_sees_answer=$answered"
sleep 8
agent-browser --session "$CALLER" tab t2 >/dev/null 2>&1
OPEN='(() => { for (const d of document.querySelectorAll("details")) { const s = d.querySelector("summary"); if (s && /^inbound-rtp.*audio/.test(s.textContent.trim())) d.open = true; } return 0; })()'
COUNT='(() => { let most = 0; for (const d of document.querySelectorAll("details")) { const s = d.querySelector("summary"); if (!s || !/^inbound-rtp.*audio/.test(s.textContent.trim())) continue; for (const tr of d.querySelectorAll("tr")) { const c = tr.querySelectorAll("td"); if (c.length >= 2 && c[0].textContent.trim() === "packetsReceived") most = Math.max(most, Number(c[1].textContent.trim()) || 0); } } return most; })()'
agent-browser --session "$CALLER" eval "$OPEN" >/dev/null 2>&1
sleep 3
first="$(agent-browser --session "$CALLER" eval "$COUNT" 2>/dev/null | tail -1 | tr -dc 0-9)"
sleep 5
second="$(agent-browser --session "$CALLER" eval "$COUNT" 2>/dev/null | tail -1 | tr -dc 0-9)"
agent-browser --session "$CALLER" tab t1 >/dev/null 2>&1
echo "far_end_packets=$(( ${second:-0} - ${first:-0} ))"
