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
# HOLD=<secs> keeps the call that long (30). Needs the harness built and
# started and a call-probe built there (scripts/remote-build.sh --bin
# call-probe). The probe's log, which has the call's SDPs, stays in a
# directory of this run under $TMPDIR and is named at the end.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
KIND="${1:?1to1 or group}"; HOLD="${HOLD:-30}"
case "$KIND" in 1to1|group) ;; *) echo "scenario: 1to1 or group" >&2; exit 2 ;; esac
RUN="$(mktemp -d "${TMPDIR:-/tmp}/callharness-$KIND-XXXXXX")"
ids="$("$HERE/harness.sh" run prepare.sh "$KIND")" || { echo "$ids"; echo "RESULT: FAIL (not prepared)"; exit 1; }
callee="$(sed -n 's/^callee=//p' <<<"$ids")"; caller="$(sed -n 's/^caller=//p' <<<"$ids")"
[ -n "$callee" ] && [ -n "$caller" ] || { echo "scenario: no account ids from prepare.sh"; echo "RESULT: FAIL (not prepared)"; exit 1; }
RUST_LOG="${RUST_LOG:-info}" "$HERE/harness.sh" native coderabbit "PROBE_ACCOUNT=$callee" "PROBE_FROM=$caller" "PROBE_HOLD=$HOLD" PROBE_RING_WAIT=90 >"$RUN/probe.log" 2>&1 &
probe=$!
for _ in $(seq 1 40); do grep -q 'waiting up to' "$RUN/probe.log" 2>/dev/null && break; sleep 1; done
sleep 6   # its registration for calls, before anything rings
far="$("$HERE/harness.sh" run ring.sh "$KIND")"
wait "$probe"; ours=$?
"$HERE/harness.sh" run hangup.sh >/dev/null 2>&1
grep -E '^(PASS|FAIL) ' "$RUN/probe.log"
seen="$(sed -n 's/^caller_sees_answer=//p' <<<"$far")"; packets="$(sed -n 's/^far_end_packets=//p' <<<"$far")"
ok=0
[ "$seen" = yes ] && echo "PASS caller's page: shows the call answered" || { echo "FAIL caller's page: never showed the call answered"; ok=1; }
# Fifty packets a second are sent; three fifths of five seconds' worth.
[ "${packets:-0}" -ge 150 ] && echo "PASS far end: the caller's browser received $packets audio packets in 5s" || { echo "FAIL far end: the caller's browser received ${packets:-0} audio packets in 5s"; ok=1; }
[ "$ours" -eq 0 ] && [ "$ok" -eq 0 ] && verdict=PASS || verdict=FAIL
echo "RESULT: $verdict ($KIND; log: $RUN/probe.log)"
[ "$verdict" = PASS ]
