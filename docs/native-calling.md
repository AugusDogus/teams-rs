# Native calling — scope and capture plan

Meeting links are recognized and routed to `open_meeting_window()` (a stub that
logs intent) instead of leaking to the system browser. Native calling is being
built as a tracer bullet; this doc is the plan and running status.

## Key finding: media is standard WebRTC

The captured offer keys media with **DTLS-SRTP** (`a=setup:actpass` +
`a=fingerprint:sha-256`), Opus/48000 audio, H264/AV1 video, trickle ICE. Despite
the `RTP/SAVP` profile label, this is textbook WebRTC — so `webrtc-rs` supplies
the entire media plane (ICE, DTLS-SRTP, RTP) and we don't hand-write one. The
work is signaling (reverse-engineered here) plus a thin SDP dialect shim.

## The signaling chain (fully mapped from the HAR)

1. **Skype token + calling endpoints** — `POST /api/authsvc/v1.0/authz` with an
   `api.spaces.skype.com` bearer (our `RES_MT`), empty body → `tokens.skypeToken`
   (the `x-skypetoken` header the call plane uses) and `regionGtms`
   (`calling_callControllerServiceUrl`). Built: `TeamsClient::authorize_calling`.
2. **Calling Trouter** — a Trouter connection with UA `SkypeSpaces` (chat uses
   `TeamsCDL`; calls want a second one), giving a surl `…/v4/f/<tok>/`.
3. **Registrar** — `POST /registrar/prod/V2/registrations` (ic3 bearer,
   `RES_CHATSVC`) with a self-generated `registrationId` and the Trouter surl as
   the `TROUTER` transport path. Registers our endpoint for calls.
4. **Callback links** — we mint a `callAgent` GUID and build the join's `links`
   as `<surl>callAgent/<guid>/<per-link-id>/conversation/<name>/`. The server
   POSTs call events (answer SDP, roster) back to these; they route through
   Trouter to us. No separate registration call.
5. **Join** — `POST <callController>/conv/<id>` (through flightproxy) with
   `x-skypetoken`, body = the [`JoinRequest`] envelope carrying the shaped SDP
   offer. The **answer SDP** arrives as a Trouter `conversationUpdate` frame.

## Progress

- [x] Join-call JSON envelope, typed + verified (`src/call/join.rs`).
- [x] SDP transform webrtc⇄Teams, verified against the captured offer
  (`src/call/sdp.rs`).
- [x] Skype token + calling endpoints (`TeamsClient::authorize_calling`).
- [x] `webrtc-rs` offer spike (`src/call/webrtc.rs`) — signaling validation only.
- [x] Calling Trouter connection (SkypeSpaces UA) + registrar POST.
- [x] `call-probe` binary: authz → trouter → register → epconv → offer → join.
  **Validated live against a self-meeting: join returns `200 OK`.** The join
  needs the full meeting context epconv resolves (`meetingInfo` organizer/tenant
  + `meetingData` code/*resolved* passcode + `groupChat`), not just the thread.
- [x] **Media library: GStreamer `webrtcbin`.** Real pipeline (mic→Opus→wb,
  wb→Opus→speaker) generates an offer Teams accepts (`src/call/gst.rs`).
- [x] Event delivery understood: after join, hit `links.subscribe` (broker
  long-poll). Events arrive as its response `message` field — **base64 gzip of a
  raw HTTP callback POST** (`POST …/conversationUpdate/ HTTP/1.1\r\n…\r\n\r\n<json>`),
  the same POST that would otherwise go to our Trouter callback. Decoded in the
  probe (`decode_event`).
- [x] Call modality activates **only when the meeting is live with a real
  participant** (a hostless scheduled meeting is inactive until then):
  `activeModalities` gains `call`, `isMeetingActivated: true`.
- [ ] **THE REMAINING BLOCKER — media controller rejects our SDP.** With
  everything above working, the leg ends with `conversationEnd subCode=5426
  "Did not receive valid response for JoinCall request from call modality
  controller."` Our GStreamer offer is standard WebRTC; Teams' NGC media
  controller wants its dialect. The captured Teams offer carries attributes ours
  lacks: `a=x-signaling-fb:* x-message app recv:dsh`, `a=x-ssrc-range:<n>-<n>`,
  session `b=CT`, and its own ssrc/candidate conventions. Next: shape the
  GStreamer offer to match Teams' NGC SDP (`tests/fixtures/offer.sdp` is the
  reference) until the media controller answers.
- [ ] Then: set the answer, ICE→Connected, real mic, video, screen share, UI.

Note: each probe run creates a call leg (a transient endpoint); it doesn't send
a leave, so a ghost participant may linger until it times out.

## First live checkpoint

Everything through "parse the answer" is verifiable headlessly. The first test
that needs a real call is **signaling round-trip**: POST a valid join and get a
`200` with an answer SDP. To run it, join a meeting from another device so
there's a live call to join; our client attempts to join as a second endpoint.
No mic/speaker needed for this checkpoint — it validates auth, registration, and
the envelope before any media flows.

## The two planes

A Teams call is two independent systems:

1. **Signaling** — HTTPS + a Trouter WebSocket. Sets up the call, negotiates
   codecs, carries roster/mute/hand-raise state. **This is fully in the HAR**
   and is reverse-engineerable the same way the rest of this client was.
2. **Media** — the actual audio/video. **SRTP over UDP** to a Microsoft media
   relay. **This is never in a HAR** (a HAR only records HTTP). Building it
   means a real WebRTC media stack.

## What the HAR already gives us (signaling)

Verified present in `teams.cloud.microsoft.har`:

- `POST registrar/prod/V2/registrations` — register the endpoint for calls.
- `GET wss://go.trouter.teams.microsoft.com/v4/c/…` — the Trouter WS (we already
  speak this for chat; calls reuse it for call events).
- `POST …/conv.skype.com/conv/<id>` — **join**. The body carries the client's
  **SDP offer** in `conversationRequest.mediaContent.blob`: a full SDP with
  `m=audio … RTP/SAVP` (SRTP), `opus/48000/2`, and trickle-ICE
  `a=candidate:` lines. Direction/mid layout is in `mediaDescriptions`.
- `POST …/cc.skype.com/cc/v1/mcProxy/<id>` — **media control**: channel
  parameters, `maxVideoSendCapabilities` (e.g. 1280×1280@30), mute state.
- Roster/answer/end callbacks are Trouter URLs handed to the server in the join
  body (`links.conversationUpdate`, `localParticipantUpdate`, …); the **answer
  SDP** and roster deltas arrive as **Trouter WS frames**, not HTTP responses.

A native **signaling** layer (register → trouter → POST /conv with an offer →
parse the answer → drive mute/roster) is buildable from this. It's real work
but it's the same shape as the existing client.

## The wall: media

Even with perfect signaling, audio/video needs, from scratch:

- ICE (STUN connectivity checks to the relay), DTLS-SRTP key exchange, SRTP.
- RTP send/recv + RTCP + bandwidth estimation.
- Opus encode/decode; a video codec (H.264/VP8) encode/decode.
- Mic/camera capture (PipeWire/ALSA, V4L2) and playback/render.
- Teams' NGC quirks on top of standard WebRTC (`x-signaling-fb`, `sdp-ngc-1.0`,
  their SSRC/mid conventions).

This is a multi-month effort — effectively reimplementing a WebRTC endpoint
tuned to Teams' media protocol. Realistic build: **str0m** (sans-IO Rust
WebRTC: ICE/DTLS-SRTP/RTP) or libwebrtc bindings for the media, driven by our
reverse-engineered signaling. Not something the HAR shortcuts.

## What to capture (answering "how do I record this for you?")

A **HAR will not help for media** — it can't see UDP. For the media plane,
most useful first:

1. **`chrome://webrtc-internals` dump** — open it before joining a Teams call in
   Chrome/Edge, join, toggle mic/camera, then "Create Dump". Gives the
   negotiated **answer SDP**, codecs, SSRCs, and ICE candidate pairs (the relay
   IP/port). This single artifact resolves most media-negotiation unknowns.
2. **A pcap** — `sudo tcpdump -i any -w call.pcap` (or Wireshark) for the whole
   join. Shows the real STUN/DTLS/RTP packets and relay endpoints on the wire.
3. **A fresh HAR *with WebSocket frames*** captured across a join — the current
   one has only a handful of WS entries. The Trouter frames during join carry
   the answer SDP + roster events we need for signaling. In Chrome DevTools:
   Network → check "record", ensure WS frames are retained, join, then export.

Order of value for going native: (1) proves media feasibility and gives the
codec/ICE picture, (3) fills in signaling, (2) is the ground-truth fallback.
