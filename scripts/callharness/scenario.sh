#!/usr/bin/env bash
# An incoming call to our own client, start to finish, among the test
# accounts: the official web client as `ask` rings `coderabbit`, which is
# our client (call-probe answer) on a session of its own. Exits 0 when the
# ring came, the answer connected, the call held, audio came in and went
# out (our client's five checks), the caller's page showed the answer and
# the caller's browser received our audio.
#   scenario.sh 1to1     ask calls coderabbit: rung by ask's client
#   scenario.sh group    ask calls the "call harness" group: rung by the
#                        conference server
#   scenario.sh place    our client calls ask, whose web client answers
# More words add more to the call and to what is checked:
#   video   our client sends its test pattern as a camera and the caller
#           turns its camera on: each end must be decoding the other's
#   share   our client shares its (synthetic) screen 28 s in: the caller
#           must be decoding it (a second stream, beside a camera's)
#   watch   the browser shares its screen 24 s in: our client must be
#           decoding it (not with `share`: one screen is shared at a time)
#   mute    our client mutes 44 s in (after the share): it must send
#           nothing from then, and the caller's roster must say it is muted
# as in `scenario.sh group video share mute`.
# HOLD=<secs> keeps the call that long (30, or 60 with any of those). Needs the harness built and
# started and a call-probe built there (scripts/remote-build.sh --bin
# call-probe). The probe's log, which has the call's SDPs, stays in a
# directory of this run under $TMPDIR and is named at the end.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
KIND="${1:?1to1 or group}"; shift
case "$KIND" in 1to1|group|place) ;; *) echo "scenario: 1to1, group or place" >&2; exit 2 ;; esac
WANT=" $* "; EXTRA=()
for word in "$@"; do
  case "$word" in
    video) EXTRA+=(PROBE_CAMERA=test PROBE_EXPECT_VIDEO=1) ;;
    share) EXTRA+=(PROBE_SHARE_AFTER=28 TEAMS_DEBUG_SHARE=test) ;;
    mute) EXTRA+=(PROBE_MUTE_AFTER=44) ;;
    watch) EXTRA+=(PROBE_EXPECT_SHARE=1) ;;
    *) echo "scenario: video, share, watch or mute, not $word" >&2; exit 2 ;;
  esac
done
[ $# -gt 0 ] && HOLD="${HOLD:-60}" || HOLD="${HOLD:-30}"
RUN="$(mktemp -d "${TMPDIR:-/tmp}/callharness-$KIND-XXXXXX")"
# (A placed call is prepared as a one to one ring is: our client's session,
# and the web client's browser up on Teams.)
ids="$("$HERE/harness.sh" run prepare.sh "$([ "$KIND" = place ] && echo 1to1 || echo "$KIND")")" || { echo "$ids"; echo "RESULT: FAIL (not prepared)"; exit 1; }
callee="$(sed -n 's/^callee=//p' <<<"$ids")"; caller="$(sed -n 's/^caller=//p' <<<"$ids")"
[ -n "$callee" ] && [ -n "$caller" ] || { echo "scenario: no account ids from prepare.sh"; echo "RESULT: FAIL (not prepared)"; exit 1; }
if [ "$KIND" = place ]; then
  # The browser waits for the ring first; then our client calls it.
  "$HERE/harness.sh" run ring.sh place ask "$@" >"$RUN/far.out" 2>&1 &
  browser=$!
  sleep 4
  RUST_LOG="${RUST_LOG:-info}" "$HERE/harness.sh" native coderabbit place "PROBE_ACCOUNT=$callee" "PROBE_TO=$caller" "PROBE_HOLD=$HOLD" "${EXTRA[@]}" >"$RUN/probe.log" 2>&1
  ours=$?
  wait "$browser"; far="$(cat "$RUN/far.out")"
else
  RUST_LOG="${RUST_LOG:-info}" "$HERE/harness.sh" native coderabbit "PROBE_ACCOUNT=$callee" "PROBE_FROM=$caller" "PROBE_HOLD=$HOLD" PROBE_RING_WAIT=90 "${EXTRA[@]}" >"$RUN/probe.log" 2>&1 &
  probe=$!
  for _ in $(seq 1 40); do grep -q 'waiting up to' "$RUN/probe.log" 2>/dev/null && break; sleep 1; done
  sleep 6   # its registration for calls, before anything rings
  far="$("$HERE/harness.sh" run ring.sh "$KIND" ask "$@")"
  wait "$probe"; ours=$?
fi
"$HERE/harness.sh" run hangup.sh >/dev/null 2>&1
grep -E '^(PASS|FAIL) ' "$RUN/probe.log"
ok=0
# The ring was the kind asked for: a person's client's, or the server's.
if grep -q '^PASS ring' "$RUN/probe.log"; then
  case "$KIND" in
    group) grep -q '^PASS ring: .*conference server' "$RUN/probe.log" || { echo "FAIL kind: the ring was not the conference server's (the call was placed one to one)"; ok=1; } ;;
    1to1) grep -q '^PASS ring: .*one to one' "$RUN/probe.log" || { echo "FAIL kind: the ring was not a person's client's"; ok=1; } ;;
  esac
fi
seen="$(sed -n 's/^caller_sees_answer=//p' <<<"$far")"; packets="$(sed -n 's/^far_end_packets=//p' <<<"$far")"
[ "$seen" = yes ] && echo "PASS the browser's page: shows the call answered" || { echo "FAIL the browser's page: never showed the call answered"; ok=1; }
# Fifty packets a second are sent; three fifths of five seconds' worth.
[ "${packets:-0}" -ge 150 ] && echo "PASS far end: the caller's browser received $packets audio packets in 5s" || { echo "FAIL far end: the caller's browser received ${packets:-0} audio packets in 5s"; ok=1; }
# A stream that gains frames at five a second or more over four seconds.
streams() { sed -n "s/^far_end_$1=//p" <<<"$far" | awk '{print $1 + 0}'; }
frames() { sed -n "s/^far_end_$1=//p" <<<"$far" | awk '{print $2 + 0}'; }
case "$WANT" in *" video "*)
  [ "$(streams video)" -ge 1 ] && [ "$(frames video)" -ge 20 ] && echo "PASS far end video: the caller's browser decoded $(frames video) frames of our camera in 4s" || { echo "FAIL far end video: the caller's browser decoded $(frames video) frames on $(streams video) streams in 4s"; ok=1; } ;;
esac
case "$WANT" in *" share "*)
  need=1; case "$WANT" in *" video "*) need=2 ;; esac
  [ "$(streams share)" -ge "$need" ] && [ "$(frames share)" -ge 4 ] && echo "PASS far end share: the caller's browser was decoding $(streams share) of our streams once the screen was shared" || { echo "FAIL far end share: the caller's browser was decoding $(streams share) of our streams once the screen was shared, of $need"; ok=1; } ;;
esac
case "$WANT" in *" watch "*)
  [ "$(sed -n 's/^browser_shares=//p' <<<"$far")" = yes ] && echo "PASS the browser: is sharing its screen" || { echo "FAIL the browser: did not start sharing its screen"; ok=1; } ;;
esac
case "$WANT" in *" mute "*)
  [ "$(sed -n 's/^caller_sees_mute=//p' <<<"$far")" = yes ] && echo "PASS caller's page: shows our client muted" || { echo "FAIL caller's page: never showed our client muted"; ok=1; } ;;
esac
[ "$ours" -eq 0 ] && [ "$ok" -eq 0 ] && verdict=PASS || verdict=FAIL
echo "RESULT: $verdict ($KIND$( [ $# -gt 0 ] && echo " $*"); log: $RUN/probe.log)"
[ "$verdict" = PASS ]
