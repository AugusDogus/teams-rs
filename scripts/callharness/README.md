# Call harness

The official web client as test accounts, to ring our client, be rung by it,
and show what the official client sends in the same place. First run
2026-12-01.

Where: a container on the build server (`.remote-build.env`), nothing on the
desktop. Each account is one headless Chrome with its own profile under
`state/profiles/<account>` (the sign-in lives there), a DevTools port, and
Chrome's fake microphone and camera. `agent-browser` (Vercel Labs) drives a
browser through that port, one `--session` an account; `record.mjs` (the
Teams for Linux capture recorder) listens on the same port and writes a HAR
with websocket frames to `state/captures`.

Accounts: `ask` (port 9311) and `coderabbit` (9313) work, at the domain
named by `HARNESS_DOMAIN` in `.remote-build.env` (git-ignored, beside
`HARNESS_OWNER`). `sentry` signs in but Teams answers "You don't have the required
permissions to access this org": it can be a member of a chat, never a client.
None has MFA. Calls are placed only among these accounts, in the group chat
"call harness" (ask, coderabbit, sentry) or one to one, never in a chat a
person is in ("Augie and sentry" has Augie).

```sh
scripts/callharness/harness.sh build && scripts/callharness/harness.sh start
# in a script given to `harness.sh sh`:
/harness/up.sh ask 9311                       # the browser and its recorder
agent-browser --session ask --cdp 9311 open https://teams.cloud.microsoft/
agent-browser --session ask snapshot -i -c    # what is on the page, with refs
agent-browser --session ask find role button click --name "Audio call"
agent-browser --session coderabbit find role button click --name "Accept with audio"
pkill -TERM -f 'record.mjs --port'            # the recorders write their HARs
```

What to know:

- Signing in: `signin-open.sh`, then the password with `harness.sh fill
  <account> 'input[name=passwd]' '#idSIButton9' <secret file>`, then
  `signin-finish.sh`. Stop the recorder first: a capture of a sign-in holds
  the password.
- A recorder sees only the sockets opened after it attached: load Teams
  again (`open`) once it is up, or the ring's frames are not in the HAR.
- Whether media flows: open `chrome://webrtc-internals` in a second tab of a
  browser in the call (`tab new`), read it with `eval`, close it, and go back
  to the first tab (`tab t1`) before the next click.
- A chat opens by link: `/l/chat/0/0?users=<address>[,<address>]`. A group's
  "Audio call" asks "call everyone in the group?" (Confirm), and rings from
  the conference server: the ring our client failed on 2026-12-01.
- The captures hold the accounts' live tokens, and are large (the web
  client's scripts): they stay on the server, in `state`, which only root
  reads.
- A minute's HAR is over 100 MB. Read it there, with a script, for shapes.

Seen so far, both in `state/ref` on the server: the conference server's ring
of a group call and the official client's acceptance of it (thirteen
sections, each `a=setup:active`, cameras 10 to 13 `recvonly`).

Our client as one of the accounts (2026-12-04): `scenario.sh 1to1` and
`scenario.sh group` run an incoming call start to finish and exit 0 or 1.
The official web client as `ask` rings `coderabbit`, which is our client:
`call-probe answer` on a session of its own. A line a check: the ring, the
answer, the connection kept for `HOLD` seconds (30), audio in and audio out
(our client's five, from 20 ms frames decoded from and written to the
connection, `media::audio_counts`), the caller's page showing the call
answered, and the caller's browser receiving our audio (`ring.sh` reads
`packetsReceived` twice, five seconds apart, in `chrome://webrtc-internals`).
`1to1` is rung by ask's client; `group` by the conference server, from the
"call harness" group. Both passed that day, several times each.

The web caller offers separate camera and screen channels. A desktop
caller can offer just `main-video` and already be sending pictures when
we answer. Run `scripts/remote-build.sh --rune test --locked -p teams-call --lib`
after the Rune workspace tests for the offline checks that cover this case.
Build Teams runs both. The call tests replay the desktop offers in
`tests/fixtures/renegotiation`, toggle our camera, and check that the
stream stays bidirectional. Two in-memory WebRTC peers also exchange
changing H.264 pictures across the toggles. The remote camera belongs on
the caller's tile. Only a screen channel goes to the recording's share track.

The meeting test leaves cloud recording off. For a dedicated recording test,
`PROBE_TEAMS_RECORD=1` on a native join requests a real Teams recording with
transcription where allowed. Use only the isolated organizer's empty test
meeting. The probe checks that `PROBE_ACCOUNT` matches the signed-in user and
the meeting organizer, and requires `PROBE_MIC=tone`. It never falls back to
disk. Check for `[recording] Teams` after connection.

How it is put together:

- `prepare.sh` makes our client's session from the callee's browser
  (`native-session.sh`: the web client's refresh token for the client id
  ours signs in with, read from the profile's sign-in cache, plain or in
  its encrypted form, and written as `session.json` under
  `state/native/<account>`, never printed), closes that browser so that
  only our client is rung, and leaves the caller's browser on the chat.
  The web client's token lasts a day, so this is done before every run.
- `harness.sh native <account> NAME=value ...` runs the probe in the build
  image on the server, the account's directory its config, data and cache.
  The probe is the one the last `scripts/remote-build.sh --bin call-probe`
  left there. It answers only as the account `PROBE_ACCOUNT` names and only
  a ring from `PROBE_FROM`; any other ring is left ringing.
- The probe sends a tone made in the engine (`MicSource::Tone`); the
  server has no microphone, and no speaker (the call goes on without).
- The browsers' fake microphone is a spoken sentence (`/opt/voice.wav`,
  made by espeak-ng in the image): a group call's server forwards nobody
  who is silent, and Chrome's own fake microphone reached our client as a
  few packets a second one to one and as none in a group.
- A headless Chrome's stats give `audioLevel` and `totalAudioEnergy` as 0
  whatever arrives (the official client on both ends reads the same), so
  the far end is judged by packets.

More words add to the call and to what is checked, as in `scenario.sh
group video share mute`: our client sends its test pattern as a camera and
the caller turns its own on (each end must decode the other's), shares its
synthetic screen 28 s in (the caller must then be decoding two of our
streams), and mutes 44 s in (it must send nothing from then, and the
caller's roster must come to say "muted"). `ring.sh` reads the caller's
`framesDecoded` in `chrome://webrtc-internals`.

`meeting.sh` is a meeting joined by our client (2026-12-11), which the
scenarios above never did: `ask`'s web client joins a test meeting by its
link, turns its camera on and shares its screen, and our client joins the
same meeting as the app joins one (`harness.sh native coderabbit join
<link>`). A line a check: the browser in the meeting, our client
connected, the meeting's audio heard, the browser sharing, and both the
camera and the shared screen decoding in our client. The meeting is on
coderabbit's own calendar with nobody invited (`api-probe meeting-create`,
run as coderabbit with `PROBE_ACCOUNT=coderabbit`); its join link is kept
in `state/meeting.link` on the server, not in the repository. Run it
after any change to a join, to the endpoint's state or to the meeting's
offer: from 2026-12-04 to 2026-12-11 every meeting we joined connected
and carried no media either way, since our endpoint's state no longer
took it out of preheat (`session::Entered`), and nothing here joined a
meeting to say so. What the other end hears of us is not among its
checks; that day it was read from the packets on the server (about fifty
a second each way).

`scenario.sh place` is a call the other way: our client calls `ask`
(`call-probe place`, which calls the one account `PROBE_TO` names), whose
browser accepts it, and the same is checked. `watch` has the browser share
its screen 24 s in, which our client must be decoding (not with `share`:
one screen is shared at a time).

All of these pass, every line (2026-12-09): `1to1`, `group` and `place`,
each with `video share mute` and each with `watch`. The caller's camera is pressed about 17 s in: pressed
as the call is answered, a call between two people did not take it.

Found by these runs and fixed in `crates/call`: the conference server's
ring ended 410 SdpParsingFailure on the stack's own answer, and is now
answered in the web client's form (`sdp::as_the_web_client_answers`); a
speaker that could not be opened ended the microphone too; and a one to
one call sat "connecting" ten seconds after the answer, its media up,
while the call's loop waited on `updateEndpointState`, which such a call
answered 500. That request is posted off the loop now, and the 500 was
ours: the state went with `endpointProperties.preheatProperties`, which
the web client does not send there and such a call refuses; in the web
client's form it is taken, and the caller's roster shows our mute. And a
call we answered was never told our camera or share: the links for that
come in the answer to our acceptance, which was thrown away, and the
sections go by the offerer's mids (2, 5 to 13 and 3), not ours. Nor did it
open the control plane's data channel, which the server's ring leaves to
the client, so it asked for nobody's camera. And in a call between two
people the web client's offer with its camera on went unanswered (its
rejected share section broke our reading of it), and we never offered
our share (AGENTS.md, "Answering a call"). A call we placed to a
person was not heard at the other end at all, and refused every offer of
theirs after the first: the engine's names for its sections are not the
ones our offer is sent with (the same section of AGENTS.md).

## The app itself

`rune-account.sh start` runs the Rune app (`ui-rune/target/release`,
`scripts/remote-build.sh --rune`) as a test account on this computer, the
live copy, with nothing of the desktop's in reach: the account's session
copied from the server into a directory of its own (config, data, cache,
home), a display, a session bus that activates nothing and a runtime
directory of its own, and the null device for every sound. `grab` takes a
frame, `xdo` presses, `stop` ends it and removes the directory. With
`prepare.sh` and `ring.sh` run by hand (`harness.sh run ...`) the app is
rung and its own screens pressed.

Seen 2026-12-09, as coderabbit, rung by ask's web client: the ring's card
(the caller's face and name, Decline, Accept); Accept, and the call in its
own window with both tiles, the clock and the bar; the microphone button,
and "coderabbit, muted" on the caller's roster; Leave, the window gone and
the caller's call over; and the same for the group's ring (the conference
server's), with the caller's camera drawn in its tile. Not pressed: the
camera and the share, which would be the desktop's own.

One thing that looks like a fault of the app's and is winit's, on X11
alone: put straight back on the point of its last move in a window
(`xdo mousemove 677 48` twice, another window having covered the first in
between), the pointer's move is not reported, and a press lands where the
window last heard of the pointer. winit's X11 backend reports a move only
where it differs from the last one it reported for that window
(`cursor_pos`, `xinput2_mouse_motion`), and neither a leave nor an enter
clears that, while the enter itself reports where the pointer came in. So
after a call's window has closed, Accept pressed at the very point it was
pressed at before does nothing. A hand never does this (its last sample
is a point away at most, which is still on the button); a script does, so
a script comes to a button by way of another point. Shown both ways on
2026-12-09: the same point, no answer; any other, answered. winit is
rune's own copy (`vendor/winit` there), so the fix is rune's to take:
clear `cursor_pos` on `XI_Leave`. Wayland's backend has no such cache.

## The person's own app, by hand

`ring-owner.sh --go [video] [mute]` has `ask` ring the person whose
computer this is, who answers in the app they run: the one check of their
own account, microphone and speaker. It rings the address in
`HARNESS_OWNER` (`.remote-build.env`, theirs to set) and no other, and
only with `--go`, said when they are there: it rings their every device.
Its preparation was run against a test account (2026-12-09); no person
has been rung by it.

Not built yet: a third live client (`sentry` cannot be one), and the
app's screens as a check that passes or fails by itself.
