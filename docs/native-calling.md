# Native calling — scope and capture plan

Status: **not implemented.** Meeting links are recognized and routed to
`open_meeting_window()` (a stub that logs intent) instead of leaking to the
system browser. This doc records what native calling actually requires so we
don't rediscover it each time.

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
