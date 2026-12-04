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

Our client as one of the accounts: `call-probe answer` (2026-12-04) waits
for a ring, answers it, keeps the call and exits 0 or 1 with a line a check:
the ring, the answer, the connection kept for `PROBE_HOLD` seconds, audio in
and audio out (20 ms frames decoded from and written to the connection,
`media::audio_counts`). It sends a tone made in the engine
(`MicSource::Tone`), so the machine needs no microphone; what the other end
heard is for the browser's `chrome://webrtc-internals` to say. It answers
only as the account `PROBE_ACCOUNT` names (an object id, held against the
session's) and only a ring from `PROBE_FROM`; any other ring is left
ringing. The session is the one under `XDG_CONFIG_HOME`, so a test
account's lives in a directory of its own, apart from anyone's real one.
While it is the one rung, the same account's browser stays closed, or both
ring.

Not built yet: a test account's session for it (no account has been signed
in natively), and the scenarios that place the ring from a browser and read
both ends. The answer mode has been run only as far as its refusals: no ring
has reached it.
