//! WebRTC offer generation via `webrtc-rs` — **a signaling-validation spike.**
//!
//! Its only job is to produce a valid SDP offer so we can prove the
//! reverse-engineered join handshake (register → skypetoken → POST join → 200 +
//! answer). That goal is media-library-agnostic; the production media plane
//! (codecs, capture, sustained transport) is a deliberate later decision
//! (GStreamer/libwebrtc/webrtc-rs) per docs/native-calling.md. Because this is a
//! throwaway probe, but it uses the real patterns (gathering-complete event via
//! a handler, no polling) so it can graduate into the call path if webrtc-rs is
//! the media library we keep.

use std::sync::Arc;

use anyhow::{Context, Result};
use std::time::Duration;

use rtc::interceptor::Registry;
use rtc::peer_connection::configuration::interceptor_registry::register_default_interceptors;
use rtc::peer_connection::configuration::media_engine::MediaEngine;
use rtc::peer_connection::configuration::RTCConfigurationBuilder;
use rtc::rtp_transceiver::rtp_sender::RtpCodecKind;
use rtc::rtp_transceiver::{RTCRtpTransceiverDirection, RTCRtpTransceiverInit};
use webrtc::peer_connection::{
    PeerConnection, PeerConnectionBuilder, PeerConnectionEventHandler, RTCIceGatheringState,
};
use webrtc::runtime::{channel, default_runtime, Sender};

/// A generated offer plus the peer connection it belongs to (kept alive so the
/// gathered UDP sockets stay open for the call).
pub struct Offer {
    pub sdp: String,
    pub pc: Arc<dyn PeerConnection>,
}

/// Signals ICE-gathering completion. The trait uses `#[async_trait]`, so the
/// impl must too (a plain `async fn` won't match the boxed-future signature).
struct GatherHandler {
    done: Sender<()>,
}

#[async_trait::async_trait]
impl PeerConnectionEventHandler for GatherHandler {
    async fn on_ice_gathering_state_change(&self, state: RTCIceGatheringState) {
        if state == RTCIceGatheringState::Complete {
            let _ = self.done.try_send(());
        }
    }
}

/// Best-effort primary LAN IP for the UDP bind address. Falls back to
/// all-interfaces if it can't be determined.
fn local_ip() -> String {
    // Connecting a UDP socket doesn't send anything; it just picks the routable
    // source address for that destination.
    std::net::UdpSocket::bind("0.0.0.0:0")
        .and_then(|s| {
            s.connect("8.8.8.8:80")?;
            s.local_addr()
        })
        .map(|a| a.ip().to_string())
        .unwrap_or_else(|_| "0.0.0.0".to_string())
}

/// Build a WebRTC offer with a `sendrecv` audio transceiver (plus `recvonly`
/// video when `with_video`), gather ICE, and return the finished SDP.
pub async fn build_offer(with_video: bool) -> Result<Offer> {
    let runtime = default_runtime().context("no webrtc runtime available")?;

    let mut media_engine = MediaEngine::default();
    media_engine
        .register_default_codecs()
        .context("registering default codecs")?;
    let registry = register_default_interceptors(Registry::new(), &mut media_engine)
        .context("registering interceptors")?;

    // No external ICE servers: Teams supplies its relay's candidates in the
    // answer; our offer just needs locally gathered host candidates.
    let config = RTCConfigurationBuilder::new().build();

    let (gather_tx, mut gather_rx) = channel::<()>(1);
    let pc: Arc<dyn PeerConnection> = Arc::new(
        PeerConnectionBuilder::new()
            .with_configuration(config)
            .with_media_engine(media_engine)
            .with_interceptor_registry(registry)
            .with_handler(
                Arc::new(GatherHandler { done: gather_tx }) as Arc<dyn PeerConnectionEventHandler>
            )
            .with_runtime(runtime)
            .with_udp_addrs(vec![format!("{}:0", local_ip())])
            .build()
            .await
            .context("building peer connection")?,
    );

    // Recvonly needs no local track — enough to prove signaling. Real two-way
    // audio (sendrecv + a mic track) comes with the media pipeline decision.
    pc.add_transceiver_from_kind(
        RtpCodecKind::Audio,
        Some(RTCRtpTransceiverInit {
            direction: RTCRtpTransceiverDirection::Recvonly,
            ..Default::default()
        }),
    )
    .await
    .context("adding audio transceiver")?;

    if with_video {
        pc.add_transceiver_from_kind(
            RtpCodecKind::Video,
            Some(RTCRtpTransceiverInit {
                direction: RTCRtpTransceiverDirection::Recvonly,
                ..Default::default()
            }),
        )
        .await
        .context("adding video transceiver")?;
    }

    let offer = pc.create_offer(None).await.context("create_offer")?;
    pc.set_local_description(offer)
        .await
        .context("set_local_description")?;

    // Non-trickle: wait for gathering to complete so candidates are inline
    // (like the captured Teams offer), with a timeout backstop.
    let _ = tokio::time::timeout(Duration::from_secs(5), gather_rx.recv()).await;
    let sdp = pc
        .local_description()
        .await
        .context("local description empty after gathering")?
        .sdp;
    if !sdp.contains("a=candidate") {
        anyhow::bail!("no ICE candidates gathered for the offer");
    }
    Ok(Offer { sdp, pc })
}
