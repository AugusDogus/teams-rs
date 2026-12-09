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

Accounts: `ask@larkspur.example` (port 9311) and `coderabbit@larkspur.example` (9313) work.
`sentry@larkspur.example` signs in but Teams answers "You don't have the required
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

Where those stand (2026-12-09):
- `group video share mute` passes, all fourteen lines.
- `1to1 mute` passes. `1to1 video`: the caller's browser decodes our
  camera; our share does not reach it, and the caller's camera does not
  reach us: in a call between two people each side adds video by an offer
  of its own, and ours makes none. Not built.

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
the client, so it asked for nobody's camera.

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

One fault found there and not explained: after a call ended by Leave,
with the pointer left where Leave was, the next ring's Accept did not
answer when the pointer was put straight on it (one move, then the press:
four presses over ten seconds, twice over), and did when the pointer came
by way of another point of the card first, or when a ring had gone
unanswered in between. A button elsewhere in the window took its first
press in the same state. Whether a hand's own movement always clears it
has not been shown.

Not built yet: the caller as our client (a ring placed natively), video
added to a call between two people, a third live client (`sentry` cannot
be one), and the app's screens as a check that passes or fails by itself.
