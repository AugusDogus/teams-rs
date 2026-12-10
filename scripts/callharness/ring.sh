#!/usr/bin/env bash
# In the container: the caller's browser places the call prepare.sh left it
# ready for, waits for it to be answered, and says how many audio packets
# it received from the other end over five seconds (`far_end_packets=<n>`;
# its stats' audio level reads 0 in a headless Chrome whatever is heard, so
# packets are what is counted). With more words, more is done and said, on
# the clock scenario.sh gives our client (seconds from the answer):
#   video   the caller's camera goes on about 17 s in; at about 20 s, how many
#           video streams it is decoding and the most frames one gained in
#           four seconds (`far_end_video=<streams> <frames>`)
#   share   the same again at about 36 s, once our client shares its screen
#           (`far_end_share=<streams> <frames>`)
#   watch   the browser shares its screen about 24 s in (`browser_shares=`)
#   mute    whether its roster comes to say our client is muted
#           (`caller_sees_mute=yes|no`), looked for until about 60 s
# `place` is the other way round: the browser waits for our client's ring
# and accepts it, then looks and counts as above.
#   ring.sh <1to1|group|place> <caller> [video] [share] [watch] [mute]
set -uo pipefail
KIND="$1"; CALLER="${2:-ask}"; shift; shift || true
WANT=" $* "
click() { agent-browser --session "$CALLER" find role "$1" click --name "$2" >/dev/null 2>&1; }
has() { agent-browser --session "$CALLER" snapshot -i -c 2>/dev/null | grep -q -i -F "$1"; }
stats() { agent-browser --session "$CALLER" eval "$1" 2>/dev/null | tail -1 | tr -d '"'; }
agent-browser --session "$CALLER" tab t1 >/dev/null 2>&1
if [ "$KIND" = group ]; then
  click button "More call options"; sleep 1
  click menuitem "Audio call"; sleep 2
  click button "Confirm"
elif [ "$KIND" = place ]; then
  rung=no
  for _ in $(seq 1 60); do
    if has 'button "Accept with audio"'; then rung=yes; break; fi
    sleep 1
  done
  echo "browser_was_rung=$rung"
  [ "$rung" = yes ] && click button "Accept with audio"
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
T0=$(date +%s)
until_at() { local left=$(( T0 + $1 - $(date +%s) )); [ "$left" -gt 0 ] && sleep "$left"; }
until_at 8
agent-browser --session "$CALLER" tab t2 >/dev/null 2>&1
OPEN='(() => { for (const d of document.querySelectorAll("details")) { const s = d.querySelector("summary"); if (s && /^inbound-rtp/.test(s.textContent.trim())) d.open = true; } return 0; })()'
COUNT='(() => { let most = 0; for (const d of document.querySelectorAll("details")) { const s = d.querySelector("summary"); if (!s || !/^inbound-rtp.*audio/.test(s.textContent.trim())) continue; for (const tr of d.querySelectorAll("tr")) { const c = tr.querySelectorAll("td"); if (c.length >= 2 && c[0].textContent.trim() === "packetsReceived") most = Math.max(most, Number(c[1].textContent.trim()) || 0); } } return most; })()'
# The video streams being decoded: how many gained frames over four
# seconds, and the most one gained.
VIDEO='(async () => { const read = () => { const out = {}; for (const d of document.querySelectorAll("details")) { const s = d.querySelector("summary"); if (!s || !/^inbound-rtp.*video/.test(s.textContent.trim())) continue; d.open = true; for (const tr of d.querySelectorAll("tr")) { const c = tr.querySelectorAll("td"); if (c.length >= 2 && c[0].textContent.trim() === "framesDecoded") out[s.textContent.trim().slice(0, 90)] = Number(c[1].textContent.trim()) || 0; } } return out; }; read(); await new Promise(r => setTimeout(r, 2000)); const a = read(); await new Promise(r => setTimeout(r, 4000)); const b = read(); const gained = Object.keys(b).map(k => b[k] - (a[k] || 0)).filter(n => n > 0); return gained.length + " " + (gained.length ? Math.max(...gained) : 0); })()'
agent-browser --session "$CALLER" eval "$OPEN" >/dev/null 2>&1
sleep 3
first="$(stats "$COUNT" | tr -dc 0-9)"
sleep 5
second="$(stats "$COUNT" | tr -dc 0-9)"
echo "far_end_packets=$(( ${second:-0} - ${first:-0} ))"
# The caller's camera, once the call has settled: pressed as it is answered,
# a call between two people did not take it.
case "$WANT" in *" video "*) agent-browser --session "$CALLER" tab t1 >/dev/null 2>&1; click button "Turn camera on"; agent-browser --session "$CALLER" tab t2 >/dev/null 2>&1 ;; esac
case "$WANT" in *" video "*) until_at 20; echo "far_end_video=$(stats "$VIDEO")" ;; esac
case "$WANT" in *" watch "*)
  until_at 24; agent-browser --session "$CALLER" tab t1 >/dev/null 2>&1
  click button "Share"; sleep 2; click button "Share a screen, window, or tab"; sleep 6
  has 'button "Stop sharing"' && echo "browser_shares=yes" || echo "browser_shares=no"
  agent-browser --session "$CALLER" tab t2 >/dev/null 2>&1 ;;
esac
case "$WANT" in *" share "*) until_at 36; echo "far_end_share=$(stats "$VIDEO")" ;; esac
agent-browser --session "$CALLER" tab t1 >/dev/null 2>&1
case "$WANT" in *" mute "*)
  seen=no
  while [ $(( $(date +%s) - T0 )) -lt 60 ]; do
    if agent-browser --session "$CALLER" snapshot -i -c 2>/dev/null | grep -q -i -E 'menuitem "[^"]*muted'; then seen=yes; break; fi
    sleep 2
  done
  echo "caller_sees_mute=$seen" ;;
esac
