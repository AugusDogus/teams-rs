//! GStreamer `webrtcbin` media pipeline for Teams calls.
//!
//! This is the real media plane (chosen over webrtc-rs): `webrtcbin` handles
//! ICE, DTLS-SRTP, and RTP; GStreamer elements handle capture, Opus, and
//! playback. We drive it with the reverse-engineered Teams signaling — generate
//! an offer, shape it for Teams (`call::sdp`), POST the join, feed the answer
//! back via `set-remote-description`.
//!
//! Audio only to start: `pipewiresrc → opusenc → webrtcbin` out, and
//! `webrtcbin → opusdec → autoaudiosink` in.

use std::str::FromStr as _;
use std::sync::mpsc;
use std::sync::Mutex;

use anyhow::{Context, Result};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_sdp as gst_sdp;
use gstreamer_webrtc as gst_webrtc;

/// A live call's media pipeline. Keep it alive for the duration of the call.
pub struct GstCall {
    pipeline: gst::Pipeline,
    webrtcbin: gst::Element,
    gather_done: mpsc::Receiver<()>,
    /// `volume` element in the mic branch; muting it actually stops outgoing
    /// audio (the roster mute state alone doesn't).
    mic_volume: Option<gst::Element>,
}

impl GstCall {
    /// Build the audio pipeline and start it. `mic` is a GStreamer source
    /// description for the send branch (e.g. `"pipewiresrc"` for a real mic, or
    /// `"audiotestsrc is-live=true wave=silence"` to probe without one); `None`
    /// is receive-only.
    pub fn new(mic: Option<&str>) -> Result<Self> {
        gst::init().context("gst::init")?;

        let pipeline = gst::Pipeline::new();
        // No STUN server: like the real Teams client, we offer only our host
        // candidate and let Teams' relay handle NAT traversal (we connect to it
        // outbound; it learns our address peer-reflexively). Gathering then
        // completes instantly instead of waiting on a STUN round-trip, which is
        // most of the join latency.
        let webrtcbin = gst::ElementFactory::make("webrtcbin")
            .name("wb")
            .property_from_str("bundle-policy", "max-bundle")
            .build()
            .context("creating webrtcbin")?;
        pipeline.add(&webrtcbin).context("adding webrtcbin")?;

        let mut mic_volume = None;
        if let Some(mic) = mic {
            // Mic → Opus → webrtcbin. The explicit RTP caps are what tell
            // webrtcbin this is an Opus audio m-line (without them it builds no
            // transceiver and the offer is empty). An explicit ssrc makes
            // webrtcbin emit `a=ssrc`/`a=msid` in the offer (without it the send
            // stream has no identifier and Teams' media controller rejects the
            // JoinCall).
            //
            // `webrtcdsp` is the WebRTC audio front-end real clients use (noise
            // suppression, high-pass, VAD); echo cancellation is off since it
            // needs a `webrtcechoprobe` on the playback side. `volume` is a real,
            // immediate mute.
            //
            // Teams' speaking indicator is driven by what the SFU forwards: it
            // decodes each participant's Opus and, if it hears audio, mixes it
            // out to everyone attributed to that participant's CSRC — and the
            // receiving client shows activity for any CSRC it gets audio for.
            // Two things had to match the Electron client for silence to read
            // as silence (each verified by packet capture, counting SFU→peer
            // audio packets: 271 for us vs 0 for Electron, now 0 for us too):
            //  - Real DTX on the wire: `opusenc dtx=true` alone still emits a
            //    1-byte DTX frame every 20ms and the payloader sends each one,
            //    so `rtpopuspay dtx=true` is required to stop transmitting.
            //  - Opus mode (below): in the default generic/CELT mode the
            //    periodic DTX refresh frames are real audio frames the SFU
            //    decodes and forwards; mono VoIP-mode SILK frames with inband
            //    FEC are recognized as comfort noise and dropped.
            // The leaky queue drops audio that piles up before ICE connects,
            // which otherwise flushes as a ~4s burst at connect.
            //
            let desc = format!(
                "{mic} ! audioconvert ! audioresample ! \
                 webrtcdsp echo-cancel=false noise-suppression=true \
                 noise-suppression-level=high voice-detection=true \
                 high-pass-filter=true gain-control=false ! \
                 audiodynamic mode=expander characteristics=hard-knee \
                 ratio=0.0 threshold=0.04 ! \
                 volume name=micvol ! \
                 queue leaky=downstream max-size-time=200000000 \
                 max-size-buffers=0 max-size-bytes=0 ! \
                 audioconvert ! audio/x-raw,channels=1,rate=48000 ! \
                 opusenc audio-type=voice bitrate=32000 bitrate-type=vbr \
                 inband-fec=true dtx=true frame-size=20 bandwidth=wideband ! \
                 rtpopuspay dtx=true pt=111 ssrc=1122334455"
            );
            let src = gst::parse::bin_from_description(&desc, true)
                .context("building mic capture branch")?;
            mic_volume = src.by_name("micvol");
            pipeline.add(&src).context("adding mic branch")?;
            let caps = gst::Caps::from_str(
                "application/x-rtp,media=audio,encoding-name=OPUS,payload=111,clock-rate=48000,encoding-params=(string)2",
            )
            .context("audio rtp caps")?;
            let capsfilter = gst::ElementFactory::make("capsfilter")
                .property("caps", &caps)
                .build()
                .context("creating capsfilter")?;
            pipeline.add(&capsfilter).context("adding capsfilter")?;
            src.link(&capsfilter).context("linking mic to capsfilter")?;
            let sink_pad = webrtcbin
                .request_pad_simple("sink_%u")
                .context("requesting webrtcbin sink pad")?;
            capsfilter
                .static_pad("src")
                .context("capsfilter has no src pad")?
                .link(&sink_pad)
                .context("linking capsfilter to webrtcbin")?;
        }

        // Teams' NGC media controller expects a multi-channel offer (one audio
        // send + several video-receive channels), not a single stream. Add
        // recvonly video transceivers so the m-line structure matches; we don't
        // decode video yet, we just need the channels present to negotiate.
        {
            let video_caps = gst::Caps::from_str(
                "application/x-rtp,media=video,encoding-name=H264,clock-rate=90000,payload=102",
            )
            .context("video rtp caps")?;
            // Audio-only by default: recvonly video channels get accepted but
            // Teams' answer marks them rejected without mids, and
            // `from_teams_answer` only templates the audio m-line, so extra video
            // m-lines break `set-remote-description`. Video is future work.
            let n_video: usize = std::env::var("PROBE_VIDEO_CHANNELS")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0);
            for _ in 0..n_video {
                let _tr: gst_webrtc::WebRTCRTPTransceiver = webrtcbin.emit_by_name(
                    "add-transceiver",
                    &[
                        &gst_webrtc::WebRTCRTPTransceiverDirection::Recvonly,
                        &video_caps,
                    ],
                );
            }
        }

        // Incoming audio: webrtcbin adds a src pad when the remote track arrives.
        {
            let pipeline_weak = pipeline.downgrade();
            webrtcbin.connect_pad_added(move |_wb, pad| {
                if pad.direction() != gst::PadDirection::Src {
                    return;
                }
                let Some(pipeline) = pipeline_weak.upgrade() else {
                    return;
                };
                log::info!("remote media pad {} arrived — wiring playback", pad.name());
                match link_incoming_audio(&pipeline, pad) {
                    Ok(()) => log::info!("incoming audio wired to speaker"),
                    Err(e) => log::warn!("failed to wire incoming audio: {e:#}"),
                }
            });
        }

        // Signal when ICE gathering completes so we can read the full offer
        // (webrtcbin accumulates the gathered candidates into local-description).
        let (gather_tx, gather_done) = mpsc::channel();
        {
            let gather_tx = Mutex::new(Some(gather_tx));
            webrtcbin.connect_notify(Some("ice-gathering-state"), move |wb, _| {
                let state = wb.property::<gst_webrtc::WebRTCICEGatheringState>("ice-gathering-state");
                if state == gst_webrtc::WebRTCICEGatheringState::Complete {
                    if let Some(tx) = gather_tx.lock().unwrap().take() {
                        let _ = tx.send(());
                    }
                }
            });
        }

        pipeline
            .set_state(gst::State::Playing)
            .context("setting pipeline to Playing")?;

        Ok(Self {
            pipeline,
            webrtcbin,
            gather_done,
            mic_volume,
        })
    }

    /// Create the SDP offer, wait for ICE gathering, and return the SDP text
    /// with candidates inline (ready for `call::sdp::to_teams_offer`).
    pub fn create_offer(&self) -> Result<String> {
        // Let the send stream flow briefly so webrtcbin has allocated the
        // sender's ssrc/msid before it serializes the offer.
        std::thread::sleep(std::time::Duration::from_millis(300));
        let (tx, rx) = mpsc::channel();
        let promise = gst::Promise::with_change_func(move |reply| {
            let sdp = reply
                .ok()
                .flatten()
                .and_then(|r| r.value("offer").ok())
                .and_then(|v| v.get::<gst_webrtc::WebRTCSessionDescription>().ok());
            let _ = tx.send(sdp);
        });
        self.webrtcbin
            .emit_by_name::<()>("create-offer", &[&None::<gst::Structure>, &promise]);
        let offer = rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .context("create-offer timed out")?
            .context("create-offer returned no description")?;
        let offer_text = offer.sdp().as_text().unwrap_or_default();
        log::info!(
            "create-offer produced {} bytes, {} m-lines",
            offer_text.len(),
            offer_text.matches("\nm=").count()
        );

        // Set it locally — this starts ICE gathering.
        let set_promise = gst::Promise::new();
        self.webrtcbin
            .emit_by_name::<()>("set-local-description", &[&offer, &set_promise]);

        // Wait for gathering to finish, then read the local description, which
        // now carries the gathered candidates.
        let _ = self
            .gather_done
            .recv_timeout(std::time::Duration::from_secs(8));
        let local = self
            .webrtcbin
            .property::<gst_webrtc::WebRTCSessionDescription>("local-description");
        let sdp = local.sdp().as_text().context("serializing local SDP")?;
        if !sdp.contains("a=candidate") {
            log::warn!("offer has no inline candidates; ICE may still be gathering");
        }
        Ok(sdp)
    }

    /// Feed the Teams answer back into the pipeline.
    pub fn set_answer(&self, answer_sdp: &str) -> Result<()> {
        let msg = gst_sdp::SDPMessage::parse_buffer(answer_sdp.as_bytes())
            .context("parsing answer SDP")?;
        let answer = gst_webrtc::WebRTCSessionDescription::new(
            gst_webrtc::WebRTCSDPType::Answer,
            msg,
        );
        // Wait on the promise so a rejected answer surfaces instead of silently
        // leaving ICE in `New`.
        let promise = gst::Promise::new();
        self.webrtcbin
            .emit_by_name::<()>("set-remote-description", &[&answer, &promise]);
        let result = promise.wait();
        match result {
            gst::PromiseResult::Replied => {
                let signaling =
                    self.webrtcbin
                        .property::<gst_webrtc::WebRTCSignalingState>("signaling-state");
                log::info!("set-remote-description applied; signaling-state={signaling:?}");
                if signaling != gst_webrtc::WebRTCSignalingState::Stable {
                    anyhow::bail!(
                        "answer applied but signaling-state is {signaling:?}, not Stable"
                    );
                }
                // webrtcbin negotiated in trickle mode, so it does not always
                // start ICE from candidates embedded in the remote SDP. Feed each
                // answer candidate explicitly (all on m-line 0 — the bundled
                // audio transport) and mark the end so the agent begins checks.
                let mut n = 0;
                for cand in answer_sdp.lines().filter_map(|l| l.strip_prefix("a=")) {
                    if cand.starts_with("candidate:") {
                        self.webrtcbin
                            .emit_by_name::<()>("add-ice-candidate", &[&0u32, &cand]);
                        n += 1;
                    }
                }
                log::info!("fed {n} remote ICE candidates to webrtcbin");
                Ok(())
            }
            other => anyhow::bail!("set-remote-description promise: {other:?}"),
        }
    }

    /// Current ICE connection state, for progress reporting.
    pub fn ice_connection_state(&self) -> gst_webrtc::WebRTCICEConnectionState {
        self.webrtcbin
            .property::<gst_webrtc::WebRTCICEConnectionState>("ice-connection-state")
    }

    /// Mute or unmute the outgoing mic audio at the pipeline level.
    pub fn set_muted(&self, muted: bool) {
        if let Some(vol) = &self.mic_volume {
            vol.set_property("mute", muted);
        }
    }

    /// Whether the ICE transport has come up (connected or completed) — i.e.
    /// media can flow.
    pub fn is_connected(&self) -> bool {
        matches!(
            self.ice_connection_state(),
            gst_webrtc::WebRTCICEConnectionState::Connected
                | gst_webrtc::WebRTCICEConnectionState::Completed
        )
    }
}

impl Drop for GstCall {
    fn drop(&mut self) {
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

/// Wire a freshly-arrived remote audio pad to Opus decode + playback.
fn link_incoming_audio(pipeline: &gst::Pipeline, pad: &gst::Pad) -> Result<()> {
    let sink = gst::parse::bin_from_description(
        "rtpopusdepay ! opusdec ! audioconvert ! audioresample ! autoaudiosink",
        true,
    )
    .context("building playback branch")?;
    pipeline.add(&sink).context("adding playback branch")?;
    sink.sync_state_with_parent().ok();
    let sink_pad = sink.static_pad("sink").context("playback branch sink pad")?;
    pad.link(&sink_pad).context("linking incoming audio")?;
    Ok(())
}

