# Native calling — scope and capture plan

Meeting links are recognized and routed to `open_meeting_window()` (a stub that
logs intent) instead of leaking to the system browser. Native calling is being
built as a tracer bullet; this doc is the plan and running status.

## Key finding: media is standard WebRTC

The captured offer keys media with **DTLS-SRTP** (`a=setup:actpass` +
`a=fingerprint:sha-256`), Opus/48000 audio, H264/AV1 video, trickle ICE. Despite
the `RTP/SAVP` profile label, this is textbook WebRTC — so `webrtc-rs` supplies
the entire media plane (ICE, DTLS-SRTP, RTP) and we don't hand-write one.
(Historical: this was first built on GStreamer's `webrtcbin`, then replaced by
the pure-Rust plane described below.) The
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

- [x] Join-call JSON envelope, typed + verified (`crates/call/src/call/join.rs`).
- [x] SDP transform webrtc⇄Teams, verified against the captured offer
  (`crates/call/src/call/sdp.rs`).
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
- [x] **Media controller accepts the offer and answers.** The wall here was the
  SDP *ports*: GStreamer emits port 9 on the BUNDLE-tag m-line and port 0 +
  `a=bundle-only` on the rest, but Teams' `RTP/SAVP` dialect wants the real RTP
  port on every bundled m-line (a port-0 m-line reads as *disabled* and
  contradicts the recvonly channels the join declares). Rewriting every m-line to
  the real host-candidate port + IP (`call::sdp::to_teams_offer`) turned the
  error from `301006 MediaCreationFailure` into a `call/acceptance` frame + a real
  **answer SDP** (Microsoft relay, `setup:passive`, Opus). Also required: the
  calling correlation headers (`x-microsoft-skype-chain-id` etc.) on epconv/join,
  a Trouter `3:::{status:200}` response to relayed POSTs (not a bare `6:::` ack),
  and dropping ULA/Tailscale IPv6 candidates.
- [x] **Answer applies to webrtcbin; ICE reaches Checking.** `from_teams_answer`
  sanitizes Teams' ICE candidates (strip the non-standard trailing `MTURNID <n>`
  off UDP relays, drop `tcp-pass` relays) or GStreamer's parser rejects them all.
  webrtcbin also needs each remote candidate fed via `add-ice-candidate`
  explicitly (it does not start ICE from candidates embedded in the remote SDP).
  With that, `set-remote-description` → `signaling-state=Stable` and ICE goes
  `New → Checking`.
- [x] **Answer applied; ICE + DTLS-SRTP connected.** The wall was `webrtcbin`
  rejecting Teams' answer in `set-remote-description` with "Cannot intersect
  dtls setup / direction attributes" — `webrtcbin` validates the answer strictly
  against *its own* offer, and Teams' NGC answer doesn't line up. Fix: build the
  answer from `webrtcbin`'s offer as a template and graft in only Teams'
  transport (remote ICE creds, DTLS fingerprint, relay address/candidates) plus
  Teams' `setup:passive` (our offer is `actpass`, and `actpass`+`actpass` is
  rejected as illegal). A pcap confirmed the diagnosis: with the raw answer,
  `set-remote-description` silently failed so libnice never got the remote
  credentials — it sat in `checking` sending zero packets while Teams' relay sent
  us correctly-credentialed binding requests we never answered. Note: the two
  webrtcbin error strings are swapped in the source (a setup failure prints
  "direction" and vice-versa). With the template answer the probe reaches
  **`ICE state: Completed`** and **peer-connection `connected`** (DTLS-SRTP up)
  against the live meeting.
- [x] **Joined as a real participant; send audio confirmed audible.** Media
  connecting wasn't enough — we also had to become a roster participant. Three
  post-join steps (each mapped from a fresh live-join HAR) got us there: a full
  endpoint registration in epconv (minimal one → `5704` "failure to resolve
  ownership"); a `callAcceptanceAcknowledgement` POST to the acceptance's
  `acknowledgement` link (missing → `10056` "timed out waiting for
  acknowledgement"); and `updateEndpointState` + `updateEndpointMetadata` right
  after join (missing → roster admits us `active` then drops us to `inactive`).
  With these, the probe shows up as "Augie Luebbers" in the meeting Participants
  and a 440 Hz test tone it sends is **heard live in the meeting**.
- [x] **Receive audio works.** Once media is up, `webrtcbin` fires a src pad for
  the conference mix, which `link_incoming_audio` wires to playback
  (`rtpopusdepay ! opusdec ! … ! autoaudiosink`). No extra signaling was needed —
  it arrives as soon as ICE completes. Two-way audio confirmed: probe sends a tone
  the meeting hears, and receives/plays the meeting's audio.

- [x] **Media plane rewritten in pure Rust (GStreamer removed).** `str0m`
  (ICE/DTLS-SRTP/RTP), `cpal` (mic/speaker), `audiopus` (libopus built
  in-crate), `nnnoiseless` (RNNoise ML denoise), all inside `cargo build`; no
  system media packages. Two Teams-specific findings on the way: (1) Teams'
  media servers use RSA certificates and negotiate `ECDHE_RSA`, which str0m's
  pure-Rust DTLS (`dimpl`, `ECDHE_ECDSA` only) can't do, so DTLS uses str0m's
  vendored-OpenSSL backend; (2) Teams' answer declares its send SSRC as
  `a=x-ssrc-range:N-N` (no `a=ssrc`) and its SFU never sets the `mid` RTP
  extension, so the SSRC must be declared as an expected rx stream explicitly or
  a standards-based stack drops every incoming packet. Send side matches the
  Electron client on the wire: mono VoIP/SILK Opus with FEC, RNNoise VAD gate
  with hangover so DTX engages, DTX frames not transmitted (silent → ~2.5 pkt/s,
  0 SFU→peer audio). Two-way audio + noise suppression confirmed live.

- [x] **Warm calling session.** `call::warm::CallingSession` keeps the Skype
  token, the calling Trouter connection (frames broadcast; each call filters by
  its callAgent guid) and the registrar registration alive across the app
  session, rebuilding when stale (45 min) or when the Trouter drops. A join is
  then epconv + offer + answer: **2.6s** measured, vs ~4s cold and ~6.5s
  originally. The app prewarms at startup.
- [x] **UI.** Pre-join screen (mic preview meter, mic toggle, PipeWire device
  pickers as popovers, Esc/Enter) and an in-call surface (titlebar header with
  window controls, timer, participant tiles from the join-response roster +
  merged deltas, local + remote speaking rings, icon control bar). Reviewed
  headlessly via Xvfb + ImageMagick + xdotool so iteration never touches the
  real desktop.

- [x] **Video.** Offer 1 `main-video` + 1 `applicationsharing-video` (Teams
  rejects extra main-video mids) with exactly PT 107/99 (Teams renumbers
  otherwise). Camera via nokhwa (V4L2) or a synthetic pattern
  (`TEAMS_DEBUG_CAMERA=test`), openh264 baseline, local preview tile, FIR
  keyframe requests honored. The SFU sends on undeclared SSRCs without a mid
  header ext, so incoming RTP is peeked and mapped to a video slot before
  str0m sees it. Turning video on/off also does the web client's signaling:
  `updateMediaDescriptions` (slot sendrecv + label) and
  `applyChannelParameters` (`maxVideoSendCapabilities`).
- [x] **Screen share.** `call::screen`: xdg-desktop-portal ScreenCast (ashpd,
  the desktop's own picker) feeding a PipeWire stream, BGRx/RGBx → RGB →
  openh264 `ScreenContentRealTime` on the share slot at 15 fps. The share flag
  follows the capture thread, so cancelling the picker resets the button and
  retracts the share signaling. Two things the SFU needs before it forwards a
  share: the share slot declared **`sendonly`** in `updateMediaDescriptions`
  (the web client's presenter check is `direction === "sendonly"`), and a
  fresh keyframe when the SFU's `controlVideoStreaming` notification says
  `control: 0` (start) for our source id (it sends no FIR for the share; the
  ids match our sections' `x-source-streamid`). Verified headlessly with
  `TEAMS_DEBUG_SHARE=test` (a synthetic screen instead of the portal) on a
  second endpoint (`call-probe` with `PROBE_SHARE=1`); the GUI subscribes
  to the share source and shows it on the stage.

- [x] **Being seen.** The SFU forwards a sender's camera to a viewer only
  when the stream fits what that viewer asked for (its `sr` fmtParams, a
  gallery tile's being as small as `max-fs=240`, 320x180), and it cannot
  scale; it relays the largest of its viewers' requests to the sender in the
  `controlVideoStreaming` notification's `fmtParams`
  (`KeyFrame=1;max-br=208;max-fps=1500;max-fs=240;...`, a new one whenever a
  viewer's tile changes). The web client's "vdclc" handling re-configures its
  encoder to that; the camera loop does the same, picking the largest 16:9
  size of the usual ladder that fits `max-fs`, capping the rate and bitrate,
  and remaking the encoder (a keyframe comes with it). Sending a single 720p
  layer regardless was why the official client showed our avatar while our
  own viewer (which asks for 720p) saw us fine. Verified with a viewer probe
  asking for 180p (`TEAMS_DEBUG_MAX_FS=240`).

- [x] **Receiving video.** The SFU routes a participant's camera onto one
  of our receive slots only on request. The web client's "source request"
  goes over its *media control plane*: a `main-channel` SCTP data channel
  (offered as Teams' `m=x-data ... RTP/SAVP 127 126` section, see
  `sdp::to_teams_offer`) carrying framed JSON (`call::mcp`, 11-byte header +
  `[1]` + JSON array). Handshake `syn`/`ack`, then
  `{"type":"sr","controlVideoStreaming":{"sequenceNumber","controlInfo":
  {"sourceId","streamMsid","fmtParams":[{"max-fs","max-mbps","max-fps"}]}}}`
  where `sourceId` is the participant's roster `mediaStreams[label=main-video
  && direction=send*].sourceId` and `streamMsid` is the (numeric)
  `a=x-source-streamid` of our slot in the SFU's answer. The SFU answers
  `sr_res` (`ok` / `parsing_error`: it wants numbers, and `fmtParams` as an
  array). The same request as HTTP `applyChannelParameters` is accepted (202)
  and ignored, so nothing is requested until the handshake is done. The SFU forwards at the downlink rate the receiver advertises
  with REMB (its packets carry no transport-cc extension), so the media
  plane sends REMB once a second per video SSRC; without it the SFU sent
  ~6 fps with dropped references. `dsh` messages on the same channel name the
  dominant speaker by audio source id, used for the speaking ring.
  Verified headlessly with a second endpoint of our own sending the test
  pattern (`TEAMS_DEBUG_ANY_SOURCE=1` lets the GUI subscribe to it).

- [x] **Camera picker.** Pre-join has a camera toggle and picker (V4L2
  nodes deduped by name: a UVC camera exposes a metadata node too); the
  choice carries into the call's Camera button. Camera/share signaling
  waits for media to be up: at acceptance the controller answered 504 after
  11s and, because the loop awaited it, the answer was applied late.

- [x] **Pre-join camera preview** (`media::CameraPreview`; dropping it joins
  the capture thread so the call can reopen the same device).

- [x] **In-call device switching.** A Devices popover on the call bar; the
  audio thread closes and reopens its cpal streams on request (the encode
  thread ends with its channel and a new one continues the RTP timeline).

- [x] **Echo cancellation.** WebRTC AEC3 (`webrtc-audio-processing`, built
  in-crate with meson/ninja; abseil via meson wrap) on 10 ms 48 kHz frames:
  the playback callback taps what it's about to play as the render stream,
  the mic chain runs AEC before RNNoise so the VAD never sees our speaker.

- [x] **Send timing / self view.** Camera and share RTP timestamps follow
  the wall clock at capture (a per-frame counter stamped frames too close
  together whenever capture or encode lagged the camera rate, and the far
  end then played them fast-forward). The sharer sees their own share on
  the stage (`LOCAL_SHARE`), the local camera preview is cleared by the
  capture thread on stop, and a subscription watchdog re-requests a source
  that stays silent for 6 s (the SFU answers with its cached keyframe).
  Test hooks: `PROBE_CAMERA_TOGGLE=<s>`, `TEAMS_DEBUG_SIGNAL_VIDEO_ONCE`.

- [x] **Cameras toggled mid-call; long calls.** Two findings from a live
  test with the web client toggling its camera: (1) the SFU only tells a
  sender to start on a *new* subscription, so a slot must be released
  (`sourceId: -1`, the web client's `MSI.unsubscribe`) when its source goes
  `recvonly` and subscribed again when it comes back; a plain re-request
  answers `ok` but nothing flows. (2) Trouter closes a socket after ~200 s
  without a client `ping` event (`5:N+::{"name":"ping"}`, every 40 s in the
  web client), which silently ended all call notifications four minutes in;
  both Trouter connections now ping every 30 s.

- [x] **Recording a call** (built 2026-10-15, `call::record`; Settings >
  Calls, off by default, nobody in the call is told). A writer thread
  takes what the media threads already have: the mixer's decoded audio
  (`others.wav`) and the mic as sent (`me.wav`, silence while muted), each
  mono 48 kHz WAV kept on the recording's clock (a gap in packets is
  written as silence, so the tracks and the video line up); the shared
  screen's H.264 access units, theirs or ours, as `share.mkv` (a minimal
  Matroska writer: unknown-size segment and clusters, avcC from the first
  keyframe's parameter sets, length-prefixed SimpleBlocks; ffprobe reads
  it, see the test); the dominant speaker changes as `speakers.jsonl`
  (`t_ms`, audio source id, name); `meta.json` with the title, thread,
  participants, start and end. One directory per call under the data
  directory's `recordings`, stamped and titled, with `share.png` (the
  first keyframe, refreshed every five minutes) for its card. The
  Recordings view (sidebar, under Calendar) lists them; opening one shows
  its transcript or makes it (`transcribe`: whisper.cpp through
  `whisper-rs` with Vulkan, the ggml small.en model fetched once into the
  data directory's `models`, speech found by energy first so silence is
  never fed to the model, the others' cues given the dominant speaker of
  the moment and ours our name, written as `transcript.vtt` with voice
  tags, which `parse_vtt` reads). MCP: `list_recordings`,
  `recording_transcript`, `recording_share_frame` (a PNG at a time, from
  our own reader of `share.mkv`). Verified headlessly with synthesized
  speech: one cue, every word right, the speaker named. Open question for
  speaker attribution: the audio packets' contributing sources are now logged when
  they change (`rtp csrc`); if the mixer names the talkers there, the
  timeline can come from that instead of the coarser dominant-speaker
  history.

- [ ] **Several cameras at once** (built 2026-10-14, not yet seen live).
  The offer had two video sections, one camera and the share, so only one
  remote camera showed and the newest source took the slot from whoever
  was on it. The official client offers a meeting eleven video sections
  (mids 1 to 10 `main-video`, 1 to 6 sendrecv, the rest recvonly; mid 11
  `applicationsharing-video`) and its join lists mids 1 to 6 and 11; a
  direct call gets one camera section and the share. Ours offered a
  meeting six camera sections and the share until 2026-11-30, and the
  server granted the first camera alone in every meeting; since then a
  meeting's offer has the official client's eleven (`media::VideoSlots`:
  nine cameras, the last three receive-only, the section that stands for
  eight more streams, the share), its six kinds of H264 and AV1 on each
  (`MEETING_H264`, `AV1_PT`; AV1 is decoded by dav1d, `call/av1.rs`, and a
  share that comes as AV1 is recorded as H264) and the whole offer
  written as its offer is, line for line (`sdp::to_meeting_offer`: we sign
  in and are configured as the web client, so the offer is to read as
  its does). What differs is three payload type numbers, its first
  camera's simulcast form, and Satin and redundant audio, which nothing
  here decodes. A join with it that fails before connecting sends the
  next one with the six-camera offer (`PLAIN_MEETING_OFFER`). A
  direct call offers one of each, an answered offer whatever the caller sent;
  the session subscribes each remote camera onto a camera slot of its own
  (newest sources first when there are more cameras than slots, a slot
  keeping its source while it stays wanted) and incoming video ssrcs are
  mapped to their slot by the answered section's `x-ssrc-range` (the
  SFU's ssrcs fall inside it: 1002 in 1001..1100) rather than by arrival
  order. A remote share is keyed `REMOTE_SHARE` whatever slot carried it.
  The first attempt at extra camera sections (before source requests went
  over the control plane) came back rejected; a slot the answer names no
  `x-source-streamid` for is left unused and the log says which slots the
  answer kept, so a live test tells whether the SFU takes them now.

- [x] **Meeting window + settings.** Preferences persist in
  `~/.cache/teams-client/prefs.json` (`ui::app::Prefs`: theme, "open meetings
  in a separate window", default on; theme System/Light/Dark) behind a
  settings page ported from Waku's layout (`ui::settings`: sidebar with
  Back, search and pages; content column of raised cards), opened from the
  sidebar gear. With the setting on, the pre-join and the call surface render
  in their own "Teams meeting" window (`ui::app::CallWindow`, a thin view that
  observes the app and calls its render functions); opening is deferred out
  of the app's own update, closing is deferred out of the window's own
  handlers, and the window's close button leaves the call.

Remaining:
- [ ] Multiple remote cameras at once. The SFU answers port 0 for every
  `main-video` section after the first, whatever we tried: 4 sections with
  all mids declared recvonly in `mediaDescriptions`, the web client's
  `pstnContent.platformName`, a 100-wide `x-ssrc-range` on the first section
  (that got even the first one rejected), keeping `a=rtcp-rsize`. The web
  client offers 10 and its roster still shows one `main-video` stream, so
  what unlocks more is still unknown. Until then one remote camera shows at
  a time (newest source; our own other endpoint as a fallback).
- [ ] Adaptive REMB from observed loss (fixed 6 Mbps today).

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

## Direct (1:1) calls, incoming calls, adding people (captured 2026-09-17)

Two HARs, one per account (`augie-call.har`, `ask-call.har` in the repo
root, git-ignored), each placing a call to the other and adding a third
person. Neither has Trouter frames (the socket predated the recording), so
the callback bodies below come from the calling library
(`calling-pluginless-*.js` in the Aug 27 HAR), which names them.

**Placing a call** is one `POST {flightproxy}/api/v2/epconv`: the usual
`conversationRequest` (roster and conversation callback links), `participants`
with `from` (us, our registrar endpoint id, a fresh participant id) and
`to: [{id, participantId}]`, `clientEndpointCapabilities` 47150826, and a
`callInvitation`: `callModalities ["Audio"]`, call links (`progress`,
`mediaAnswer`, `acceptance`, `redirection`, `end`, all under
`…/callAgent/<guid>/<link id>/call/<name>/`), `pstnContent.platformName`,
and `mediaContent` with our offer (`application/sdp-ngc-1.0`,
`requiredFeatures: nonByPass`, `clientLocation`, `applyChannelParameters`
seeding 600 kbit/s, a 32-hex `mediaLegId`). No join follows. The response is
the conversation controller with its links (`leave`, `add`, `mute`,
`subscribe` for the broker long-poll, …). Then, on our callbacks:
`callProgress {status: "ringing"}` from each of their clients; on answer,
`callAcceptance` with `acceptedBy`, `mediaContent.blob` (their SDP answer)
and links (`acknowledgement`, `mediaRenegotiation`, …), which we
acknowledge as for a meeting; `callEnd {code, phrase}` when declined (10),
unanswered (6), or hung up (0). Implemented in `session::epconv` for
`Target::Mri`; the surface shows Calling… then Ringing…. Verified: our
create was accepted and the other account's web client reported ringing.

**Receiving a call.** The push is a Trouter message with a numeric
`eventId` (107 `INCOMING_SKYPE_NGC_CALL`, 109 group, 111 PSTN, 126 TFL) whose
`body.gp` (JSON, possibly encoded) holds `callNotification` (`from`, `to`
with our `participantId`, `links.attach` and `links.redirection`,
`callType`, `mediaContent` when the offer rides along), `conversationInvitation`
(`conversationController`, `isMultiParty`, `isHostless`), `groupChat`,
`debugContent.callId`. The client then `POST`s `links.attach` with
`{attach: {requireMediaContent: <no offer yet>, links: {end}}, endpointCapabilities,
additionalActions: [{name: "join", url: <conversationController>,
input: {conversationRequest, participants: {from}}, waitForResponse: true}]}`.
The response carries `participants` (caller as `from`), `callInvitation.links`
(`progress`, `newOffer` = mediaOfferRequest, `mediaAnswer`, `acceptance`,
`callLeg` = reject, `subscribe`), the offer when not in the push, and the
roster as the join's `additionalActionResponses[0].output`. It posts
`progress {status: "ringing"}`, and on answer `POST …/accept` with
`callAcceptance {acceptedBy, acceptedCallModalities ["Audio"], links
(mediaRenegotiation, transfer, replacement, balanceUpdate, retargetCompletion,
controlVideoStreaming, updateMediaDescriptions), clientContentForMediaController,
mediaContent {blob: <SDP answer>, …}, pstnContent}`, answered with
`callAcceptanceAcknowledgement.links` (the active call leg's links) and
`callKeepAliveInterval`. Captured in full on 2026-09-17 (`answer-call.har`,
with the Trouter frames): the push is a `3:::` POST to the calling
registration's root path (`/v4/f/<id>/`, `Content-Type: text/xml`), body
`{"evt":107,"gp":"<base64 JSON>"}`, the JSON as above (`callNotification` with
`from`, `to.participantId`, `links.attach/progress/reject/udpTransport`,
`mediaContent.blob` = the caller's browser offer in the dialect, `udpKey`;
`conversationInvitation.conversationController`; `debugContent.callId`). It
goes to the registration made as `SkypeSpacesWeb`, not the sync worker's, so
the calling session registers as that. Implemented: `session::parse_incoming`,
`Target::Incoming` (attach + progress at once, `CallState::Ringing`, then
`accept`/`reject` on the handle), the media plane answering the offer
(`MediaOptions.remote_offer`, str0m `accept_offer`; the answer keeps the
caller's mids and payload types, `a=setup:active`), `sdp::from_teams_offer`
and `sdp::to_teams_answer`, the warm session's `watch_incoming`, and the ringing
card in the main window (ring tone `ring.mp3`, repeated). Reject is a `DELETE`
on the attach response's `callLeg` with `{callEnd: {code: 603, subCode: 0,
phrase: CallEndReasonLocalUserInitiated, resultCategories: [Success]}}`.

**Adding a person to a 1:1 call:** a people search (`mt/…/users/searchV2`),
a group chat thread for the three (`POST chatsvc …/threads` with the members
as Admin, `threadType: chat`; later adds `PUT …/threads/<id>/members`), then
`POST <controller>/add` with `participants {from, to: [{id, participantId}]}`,
`groupChat {threadId, messageId: null}`, `participantInvitationData {}` and the
`addParticipantSuccess`/`addParticipantFailure` links. The service moves the
call onto the mixer and sends every client a `mediaNegotiation` callback
(`links.mediaAnswer`, `links.rejection`, `callModalities`, `mediaContent`
offer); each answers at `links.mediaAnswer` with `mediaAnswer {callModalities,
sender, links {mediaAcknowledgement}, clientContentForMediaController,
mediaContent}` (twice in the capture: once with host candidates, again after
trickle with srflx). Implemented: `CallHandle::add_participant(mri, thread)`
posts the add (`session::CallControl::AddParticipant`); the UI's "Add people"
(participants pane, direct calls) opens the palette in `SearchMode::AddToCall`,
and `add_to_call` makes the group chat (`TeamsClient::create_group_chat`) or
extends the existing one (`add_members`) before the add. A `mediaNegotiation`
frame on our `mediaRenegotiation` link (`session::negotiation_from_frame`) is
answered by `renegotiate`: a fresh `RustMedia` answering the offer (same
devices, mute and camera), swapped in for the running one, and the answer
posted to `links.mediaAnswer`. A live `Rtc` cannot change its DTLS peer, so a
new session is used rather than a patched one. Not yet verified live: it
needs a call answered on Ask, then a third person added from either side.
The DTLS role is settled (captured 2026-09-22, `long teams.har`: an
incoming call answered, then two renegotiations after Ask added sentry):
the web client answers every offer from the calling service with
`a=setup:active`, and the mixer's offer is `actpass`. str0m takes the
passive role against `actpass` and inverts only a definite role, so
`from_teams_offer` gives the offer as `passive`; the answer then says
`active` and our DTLS engine opens the handshake. No str0m patch.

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
