#!/usr/bin/env bash
# A meeting joined by our own client, start to finish, among the test
# accounts: the official web client as `ask` joins a test meeting, turns
# its camera on and shares its screen; our client (call-probe, as
# `coderabbit`) joins the same meeting by its link, as the app joins one.
# Exits 0 when our client connected, heard the meeting's audio, and was
# decoding both the camera and the shared screen.
#
# This is the check that was missing from 2026-12-04 to 2026-12-11, when
# every meeting we joined connected and carried no media either way (our
# endpoint was never taken out of preheat: `session::Entered`). The other
# scenarios ring, answer and place calls; none joined a meeting.
#
# The meeting is one on coderabbit's own calendar with nobody invited; its
# join link is kept in the harness's state on the build server
# (state/meeting.link). Make one with `api-probe meeting-create` run as
# coderabbit (PROBE_ACCOUNT=coderabbit) and put its link there.
#   meeting.sh           HOLD=70 seconds by default
# Build first: scripts/remote-build.sh --bin call-probe
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
. "$HERE/../../.remote-build.env"
STATE="${TEAMS_HARNESS_DIR:-$(dirname "${TEAMS_BUILD_DIR:?set TEAMS_BUILD_DIR}")/teams-harness}/state"
HOLD="${HOLD:-70}"
RUN="$(mktemp -d "${TMPDIR:-/tmp}/callharness-meeting-XXXXXX")"
LINK="$(ssh "${TEAMS_BUILD_HOST:?set TEAMS_BUILD_HOST}" "cat '$STATE/meeting.link' 2>/dev/null")"
[ -n "$LINK" ] || { echo "meeting: no join link at state/meeting.link on the build server (see this script's head)"; echo "RESULT: FAIL (not prepared)"; exit 1; }
"$HERE/harness.sh" run prepare.sh 1to1 >/dev/null 2>&1 || { echo "RESULT: FAIL (not prepared: the accounts' sessions)"; exit 1; }
far="$("$HERE/harness.sh" run meeting-join.sh "$LINK")"
RUST_LOG="${RUST_LOG:-info}" "$HERE/harness.sh" native coderabbit join "$LINK" PROBE_MIC=tone "PROBE_HOLD=$HOLD" >"$RUN/probe.log" 2>&1 &
probe=$!
sleep 16
shares="$("$HERE/harness.sh" run meeting-join.sh "$LINK" ask share)"
wait "$probe"
"$HERE/harness.sh" run hangup.sh >/dev/null 2>&1
ok=0
check() { if [ "$1" = yes ]; then echo "PASS $2"; else echo "FAIL $3"; ok=1; fi; }
count() { grep -c "$1" "$RUN/probe.log"; }
check "$(sed -n 's/^browser_in_meeting=//p' <<<"$far")" "the browser: is in the meeting" "the browser: did not join the meeting"
check "$([ "$(count 'call connected')" -ge 1 ] && echo yes)" "join: our client connected" "join: our client did not connect"
heard="$(count 'rx: .* audio pkts')"
check "$([ "$heard" -ge 5 ] && echo yes)" "audio in: about $(( (heard - 1) * 100 )) packets of the meeting's audio" "audio in: no audio came from the meeting ($heard lines); is our endpoint still preheated?"
check "$(sed -n 's/^browser_shares=//p' <<<"$shares")" "the browser: is sharing its screen" "the browser: did not start sharing"
slots="$(grep '^\[video\] slot' "$RUN/probe.log" | grep -v '(+0 in 2s)' | awk '{print $3}' | sort -u | wc -l)"
check "$([ "$slots" -ge 2 ] && echo yes)" "video in: decoding the camera and the shared screen" "video in: decoding $slots of the two streams (the camera and the shared screen)"
[ "$ok" -eq 0 ] && verdict=PASS || verdict=FAIL
echo "RESULT: $verdict (meeting; log: $RUN/probe.log)"
[ "$verdict" = PASS ]
