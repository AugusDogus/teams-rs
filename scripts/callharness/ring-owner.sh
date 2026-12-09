#!/usr/bin/env bash
# The last check, by hand: the official web client as `ask` rings the
# person whose computer this is, who answers in the app they run, on their
# own account, microphone and speaker. What the harness cannot show.
#   ring-owner.sh --go [video] [mute]
# It rings one address and no other: HARNESS_OWNER in .remote-build.env,
# which that person sets. It rings a real person's every device, so it is
# run only when they have said to, while they are there (`--go`).
# What to do once it rings: answer; listen for the spoken sentence (the
# caller's microphone is a recording); say something; with `video`, look
# for the caller's test picture and turn your own camera on; with `mute`,
# mute about half a minute in. It hangs up after HOLD seconds (75) and
# says what the caller's browser saw.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
. "$HERE/../../.remote-build.env"
OWNER="${HARNESS_OWNER:-}"
[ -n "$OWNER" ] || { echo "ring-owner: set HARNESS_OWNER=<your address> in .remote-build.env; nothing was rung" >&2; exit 2; }
[ "${1:-}" = --go ] || { echo "ring-owner: this rings $OWNER on every device. Run it with --go when they have said to; nothing was rung" >&2; exit 2; }
shift
for word in "$@"; do case "$word" in video|mute) ;; *) echo "ring-owner: video or mute, not $word" >&2; exit 2 ;; esac; done
HOLD="${HOLD:-75}"
"$HERE/harness.sh" run prepare.sh owner "$OWNER" || { echo "RESULT: not rung (the caller's browser was not ready)"; exit 1; }
started=$(date +%s)
echo "ringing $OWNER now"
far="$("$HERE/harness.sh" run ring.sh 1to1 ask "$@")"
left=$(( started + HOLD - $(date +%s) )); [ "$left" -gt 0 ] && sleep "$left"
"$HERE/harness.sh" run hangup.sh >/dev/null 2>&1
said() { sed -n "s/^$1=//p" <<<"$far"; }
echo "answered, as the caller's page saw it: $(said caller_sees_answer)"
echo "audio packets the caller received from you in 5 s (250 is all of them): $(said far_end_packets)"
case " $* " in *" video "*) echo "your camera at the caller (streams decoding, frames in 4 s): $(said far_end_video)" ;; esac
case " $* " in *" mute "*) echo "the caller's roster showed you muted: $(said caller_sees_mute)" ;; esac
