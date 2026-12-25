//! Pure-Rust media plane for Teams calls: `str0m` (ICE/DTLS-SRTP/RTP),
//! `cpal` (mic + speaker), `audiopus` (Opus, libopus built in-crate),
//! `nnnoiseless` (RNNoise ML denoise). No system media libraries needed;
//! `cargo build` is the whole story.
//!
//! Shape: three threads and a couple of channels.
//! - **net**: owns the `Rtc` and the UDP socket, and is the only thing that
//!   mutates the engine (str0m's single-mutation invariant). Sends encoded mic
//!   frames it receives over a channel, decodes incoming Opus into the
//!   playback ring, and hands incoming H.264 to the **video decode** thread
//!   (a picture takes far longer to decode than a packet to read, and while
//!   nothing reads the socket its buffer fills and datagrams are dropped).
//! - **capture**: cpal input callback pushes raw samples to the **encode**
//!   thread, which downmixes/resamples to 48 kHz mono, denoises (RNNoise),
//!   Opus-encodes (mono VoIP/SILK wideband, FEC, DTX) and forwards packets to
//!   `net`. DTX frames (≤2 bytes) are not sent, matching the Electron
//!   client's wire behaviour that Teams' SFU uses to decide "talking".
//! - **playback**: cpal output callback drains the ring.
//!
//! Wire contract with Teams (all learned the hard way against the real SFU):
//! host-only ICE candidate, our offer goes through `sdp::to_teams_offer`,
//! Teams' answer comes back through `sdp::from_teams_answer` templated on our
//! own offer, mono SILK Opus with real DTX.

use std::collections::VecDeque;
use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use str0m::change::SdpOffer;
use str0m::change::SdpAnswer;
use str0m::channel::ChannelId;
use str0m::format::Codec;
use str0m::media::{Direction, Frequency, KeyframeRequestKind, MediaKind, MediaTime, Mid, Pt};
use str0m::net::Receive;
use str0m::bwe::Bitrate;
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc};
use teams_model::call::{SlotFrame, VideoPixels};

use crate::call::video_caps::VideoCaps;

/// Everything runs at 48 kHz mono internally (Opus' native rate).
pub const SAMPLE_RATE: u32 = 48_000;

/// Others are talking while their sound is louder than this (dBFS, over a
/// 20 ms frame), held for `SPEECH_HOLD_FRAMES` frames after so the call's
/// indicator doesn't flicker; a recording's playback lights it the same way.
pub(crate) const SPEECH_DB: f32 = -45.0;
pub(crate) const SPEECH_HOLD_FRAMES: u8 = 15;
/// RNNoise frame: 10 ms.
const DENOISE_FRAME: usize = 480;
/// Opus frame: 20 ms.
const OPUS_FRAME: usize = 960;
/// Opus payload type we offer (Teams' answer keeps it).
/// Downlink capacity we advertise to the SFU (REMB); comfortably above one
/// 720p camera plus a screen share.
const REMB_BITRATE: Bitrate = Bitrate::mbps(6);
const OPUS_PT: u8 = 111;
/// H.264 payload type Teams' SFU uses (constrained baseline, pm=1); RTX is 99.
const H264_PT: u8 = 107;
/// RNNoise voice probability above which a 10 ms frame counts as speech.
const VAD_THRESHOLD: f32 = 0.5;
/// Frames (10 ms each) to keep transmitting after speech stops.
const VAD_HANGOVER_FRAMES: u32 = 30;
/// Voiced frames in a row before the gate opens: one frame of residual
/// echo or a click lit the mic and sent it.
const VAD_ONSET_FRAMES: u32 = 3;
/// The echo canceller's residual-echo likelihood above which a voiced frame
/// is taken for the speaker's leftovers rather than speech, while the
/// speaker has played something in the last `RENDER_HOT_FRAMES`: with
/// nothing playing there is no echo to be left over, whatever the
/// canceller's estimate says.
const RESIDUAL_ECHO_LIKELY: f64 = 0.5;
const RENDER_HOT_FRAMES: u32 = 50;
/// Mean square of a 10 ms playback frame above which it counts as sound
/// (about -50 dBFS).
const RENDER_HOT_ENERGY: f32 = 1e-5;
/// How often the send side reports what the mic gate has been doing.
const MIC_REPORT_EVERY: Duration = Duration::from_secs(10);
/// Video channels we negotiate: a Teams slot is the 1-based mid of one of
/// the offer's video sections, in its order. Mid 1 (label `main-video`)
/// carries our camera out and a remote camera in, the sections after it
/// more remote cameras, and the last (label `applicationsharing-video`)
/// the screen share; how many there are is the call's [`VideoSlots`].
pub const CAMERA_SLOT: usize = 1;
/// Local camera preview is published under this key in [`VideoState`].
pub const LOCAL_PREVIEW: usize = 0;
/// A remote screen share, decoded, under this key: whichever slot it came
/// in on, so a viewer need not know the call's layout.
pub const REMOTE_SHARE: usize = usize::MAX - 1;
/// Our own screen share, as sent, under this key (so the sharer sees it too).
pub const LOCAL_SHARE: usize = usize::MAX;

/// The video sections of a call's offer, as the official client lays them
/// out (its joins of 2026-10-01 to 2026-11-30): the cameras first, the
/// share last. A meeting's are the web client's eleven: six camera sections
/// that send and receive, three that only receive, one more that stands for
/// eight further streams (`a=x-multi-stream`, which nothing of ours is put
/// on), and the share. A direct call can omit the share entirely. A slot
/// the answer gives no `x-source-streamid` is never subscribed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VideoSlots {
    /// The camera sections a remote camera can be put on.
    pub cameras: usize,
    /// How many of them, the last ones, only receive.
    pub receive_only: usize,
    /// Sections between the cameras and the share that nothing is put on.
    pub spare: usize,
    /// The final slot, if the offer includes a screen channel.
    pub(super) share: Option<usize>,
}

impl VideoSlots {
    pub const MEETING: VideoSlots = Self::with_share(9, 3, 1);
    /// What every meeting was joined with through 2026-11-30, and the
    /// server took (granting one camera of the six): the layout a join
    /// falls back to after one with [`VideoSlots::MEETING`] failed.
    pub const PLAIN_MEETING: VideoSlots = Self::with_share(6, 0, 0);
    pub const DIRECT: VideoSlots = Self::with_share(1, 0, 0);

    const fn with_share(cameras: usize, receive_only: usize, spare: usize) -> Self {
        Self { cameras, receive_only, spare, share: Some(cameras + spare + 1) }
    }

    /// Desktop callers can offer just main-video. Treating that as a
    /// share would switch off the camera when we stop (or omit) sharing.
    pub fn of_sections(sections: usize) -> Self {
        match sections {
            0 | 1 => Self { cameras: sections, receive_only: 0, spare: 0, share: None },
            n if n == Self::MEETING.count() => Self::MEETING,
            n => Self::with_share(n - 1, 0, 0),
        }
    }

    /// Use the caller's label before conversion to standard SDP strips it.
    /// Rejected sections without a mid do not have a slot in the engine.
    pub(super) fn from_offer(offer: &str) -> Self {
        let videos = offer.split("\nm=").filter(|s| s.starts_with("video ") && s.lines().any(|l| l.starts_with("a=mid:")));
        let (mut n, mut label) = (0, None);
        for section in videos {
            n += 1;
            label = section.lines().find_map(|l| l.strip_prefix("a=label:"));
        }
        match label {
            Some("main-video") => Self { cameras: n, receive_only: 0, spare: 0, share: None },
            Some("applicationsharing-video") if n == 1 => Self::with_share(0, 0, 0),
            _ => Self::of_sections(n),
        }
    }

    pub fn count(self) -> usize {
        self.share.unwrap_or(self.cameras)
    }

    pub(super) fn frame_key(self, slot: usize) -> usize {
        if self.share == Some(slot) { REMOTE_SHARE } else { slot }
    }

    /// The camera slots, [`CAMERA_SLOT`] first.
    pub fn cameras(self) -> std::ops::RangeInclusive<usize> {
        1..=self.cameras
    }

    /// Every slot, cameras then the share.
    pub fn all(self) -> std::ops::RangeInclusive<usize> {
        1..=self.count()
    }

    /// Whether `slot`'s section is offered to receive only.
    pub fn receives_only(self, slot: usize) -> bool {
        self.share != Some(slot) && slot > self.cameras - self.receive_only
    }

    /// The slots a join's media descriptions name, as the web client's
    /// do: the sections that send as well, which leaves out those that
    /// only receive.
    pub fn described(self) -> impl Iterator<Item = usize> {
        self.all().filter(move |slot| !self.receives_only(*slot))
    }

    /// The mid of `slot`'s section in the offer. A slot's number, but for
    /// a meeting's last two video sections: the web client's mids leave
    /// room after the cameras for the streams its multi-stream section
    /// stands for (9, then 17 for that section and 18 for the share).
    pub fn mid(self, slot: usize) -> usize {
        match self.for_meeting() && slot > self.cameras {
            true => slot + crate::call::sdp::MULTI_STREAMS - 1,
            false => slot,
        }
    }

    /// Whether this is a meeting's layout, offered to the meeting server.
    pub fn for_meeting(self) -> bool {
        self.spare > 0
    }
}

impl Default for VideoSlots {
    fn default() -> Self {
        VideoSlots::MEETING
    }
}

/// How to feed the send side.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MicSource {
    /// The selected (or default) input device.
    #[default]
    Default,
    /// Send nothing (headless probing without a mic).
    Silence,
    /// Send a steady tone made here, past the noise removal and the voice
    /// gate (which would shut on it): for a check on a machine with no
    /// microphone that the other end hears us (`call-probe answer`).
    Tone,
}

/// Audio frames written to a call's connection and audio packets decoded
/// from one, since the process started: what a check reads twice to see
/// that sound is going each way ([`audio_counts`]).
static AUDIO_SENT: AtomicU64 = AtomicU64::new(0);
static AUDIO_RECEIVED: AtomicU64 = AtomicU64::new(0);

/// How much audio has gone out and come in, in 20 ms frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioCounts {
    pub sent: u64,
    pub received: u64,
}

pub fn audio_counts() -> AudioCounts {
    AudioCounts { sent: AUDIO_SENT.load(Ordering::Relaxed), received: AUDIO_RECEIVED.load(Ordering::Relaxed) }
}

enum Cmd {
    Answer { sdp: String, ranges: Vec<(u32, u32)> },
    /// A new offer from the peer the session is talking to, answered in
    /// place: the transport and its keys stay.
    Offer { sdp: String, ranges: Vec<(u32, u32)>, reply: tokio::sync::oneshot::Sender<Result<String>> },
    /// An offer of our own on the running session, for our camera to be
    /// sent and our share to be sent or not: the offer, or none where
    /// nothing of that would change.
    Reoffer { camera: bool, share: bool, reply: tokio::sync::oneshot::Sender<Option<String>> },
    /// A framed message for the media control plane data channel.
    Mcp(Vec<u8>),
    Stop,
}

/// What happens on the media control plane channel (see [`crate::call::mcp`]).
#[derive(Debug)]
pub enum McpEvent {
    /// The data channel opened; the session should send the handshake.
    Open,
    Closed,
    /// Messages from the SFU.
    Messages(Vec<serde_json::Value>),
}

/// An encoded Opus frame with its RTP timestamp (48 kHz units).
struct Frame {
    rtp_ts: u32,
    data: Vec<u8>,
}

/// A packed BGRA frame for the camera preview or video player.
#[derive(Clone)]
pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    pub bgra: Arc<Vec<u8>>,
    /// Monotonic per-slot counter so a UI can tell a new frame from a repaint.
    pub seq: u64,
}

impl From<VideoFrame> for SlotFrame {
    fn from(f: VideoFrame) -> Self {
        Self { width: f.width, height: f.height, seq: f.seq, pixels: VideoPixels::Bgra(f.bgra) }
    }
}

/// Latest frame per slot: Teams video mid (1..=5) for remote streams, and
/// [`LOCAL_PREVIEW`] for our own camera.
#[derive(Default)]
pub struct VideoState {
    pub frames: std::collections::HashMap<usize, SlotFrame>,
    /// The call's one display pump, only while its thread is running.
    pump: std::sync::Weak<std::thread::Thread>,
}

impl VideoState {
    pub(super) fn watch(&mut self, pump: &Arc<std::thread::Thread>) {
        self.pump = Arc::downgrade(pump);
    }

    fn publish(&mut self, slot: usize, frame: SlotFrame) {
        self.frames.insert(slot, frame);
        self.wake();
    }

    pub(super) fn remove(&mut self, slot: usize) {
        if self.frames.remove(&slot).is_some() {
            self.wake();
        }
    }

    fn wake(&self) {
        if let Some(pump) = self.pump.upgrade() {
            pump.unpark();
        }
    }
}

/// An encoded H.264 access unit (Annex B) to send on a video slot.
struct VideoOut {
    slot: usize,
    rtp_ts: u32,
    data: Vec<u8>,
}

/// A capture or playback device as presented in the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioDevice {
    /// Stable backend id (pass back as `mic_device`/`speaker_device`).
    pub id: String,
    pub name: String,
}

/// Enumerate audio devices as `(inputs, outputs)`.
pub fn list_devices() -> (Vec<AudioDevice>, Vec<AudioDevice>) {
    let host = cpal::default_host();
    fn describe(devs: impl Iterator<Item = cpal::Device>) -> Vec<AudioDevice> {
        devs.filter_map(|d| {
            let id = d.id().ok()?.id().to_string();
            let name = d
                .description()
                .ok()
                .map(|x| x.name().to_string())
                .unwrap_or_else(|| d.to_string());
            Some(AudioDevice { id, name })
        })
        .collect()
    }
    // PipeWire lists pseudo-nodes (`default_*`, `speech-dispatcher-dummy`) and,
    // under inputs, every sink's monitor. Offer only real capture/playback nodes;
    // "System default" is a separate choice in the UI.
    let is_pseudo = |d: &AudioDevice| {
        d.id.starts_with("sink_default")
            || d.id.starts_with("input_default")
            || d.id.starts_with("output_default")
            || d.id.contains("dummy")
            || d.name == "unknown"
    };
    let mut inputs: Vec<AudioDevice> = host.input_devices().map(describe).unwrap_or_default();
    inputs.retain(|d| !is_pseudo(d) && !d.id.starts_with("alsa_output."));
    let mut outputs: Vec<AudioDevice> = host.output_devices().map(describe).unwrap_or_default();
    outputs.retain(|d| !is_pseudo(d) && !d.id.starts_with("alsa_input."));
    (inputs, outputs)
}

/// How to set up the audio side of a call.
#[derive(Debug, Clone, Default)]
pub struct MediaOptions {
    /// Who the media goes to: how long a relayed address is waited for.
    pub peer: Peer,
    pub mic: MicSource,
    /// Input device id from [`list_devices`]; `None` = system default.
    pub mic_device: Option<String>,
    /// Output device id from [`list_devices`]; `None` = system default.
    pub speaker_device: Option<String>,
    /// Start with the mic muted.
    pub muted: bool,
    /// Answer this offer (standard WebRTC SDP, see `sdp::from_teams_offer`)
    /// instead of making one: the session's mids and codecs are the
    /// offerer's, and `local_sdp` is our answer.
    pub remote_offer: Option<String>,
    /// The video sections to offer, or the caller's layout when answering.
    pub slots: VideoSlots,
    /// The ssrcs the offerer says each of its sections sends on, by
    /// section (`sdp::ssrc_ranges` of the offer in the dialect, which the
    /// standard SDP in `remote_offer` no longer has): how a server's
    /// stream is told to be one section's and not another's.
    pub remote_ranges: Vec<(u32, u32)>,
    /// Record the call through this (see `call::record`), when set.
    pub recorder: Option<crate::call::record::Recorder>,
}

/// Who a session's media goes to, which says how long it waits for a
/// relayed address of its own before it offers or answers. The official
/// client's rule (calling-pluginless, 2026-11-12): a session that is not
/// a meeting's holds its offer or answer until it has its first relay
/// candidate, for up to `webrtcIceGatheringTimeoutMs` (20 s); a meeting's
/// (`iceHostCandidateOnly`) waits for none.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Peer {
    /// A meeting's media server, which anything reaches: the addresses
    /// are asked for once.
    #[default]
    Server,
    /// Another person's client, behind a network of its own: without a
    /// relayed address the call may have no way through, so it is asked
    /// for again until `RELAY_WAIT` is up.
    Person,
}

/// How long a call between two people waits for its relayed address.
const RELAY_WAIT: Duration = Duration::from_secs(20);

/// The addresses a media socket was given beside its own.
struct Gathered {
    /// The socket as the internet sees it.
    reflexive: Option<SocketAddr>,
    /// An allocation on the Teams media relay.
    relay: Option<crate::call::turn::Relay>,
}

/// Ask for the socket's public and relayed addresses: once for a
/// meeting, and for a call between two people again and again until the
/// relay gives one or `RELAY_WAIT` is up (an asking the relay refused is
/// not repeated). On 2026-11-12, in a Microsoft outage, a call was
/// answered after one asking that got nothing, with a LAN address alone;
/// the official client, a minute later, had its relay candidate.
fn gather(socket: &UdpSocket, peer: Peer) -> Gathered {
    use crate::call::turn::{credentials, Relay};
    /// A round that had nobody to ask (no name resolved) is not followed
    /// by the next at once.
    const ROUND_AT_LEAST: Duration = Duration::from_secs(1);
    let started = Instant::now();
    let credentials = credentials();
    if credentials.is_none() {
        log::warn!("ice: no relayed address (no media relay credentials yet)");
    }
    let mut reflexive = None;
    loop {
        let round = Instant::now();
        let (gateways, stun_servers) = gathering_servers();
        if reflexive.is_none() {
            reflexive = stun_reflexive(socket, &stun_servers);
            if reflexive.is_none() {
                log::warn!("ice: no server-reflexive address ({} STUN server(s) asked, none answered)", stun_servers.len());
            }
        }
        let Some(credentials) = &credentials else { return Gathered { reflexive, relay: None } };
        match Relay::allocate(socket, credentials, &gateways) {
            Ok(relay) => return Gathered { reflexive, relay: Some(relay) },
            Err(e) if peer == Peer::Person && e.may_pass() && started.elapsed() < RELAY_WAIT => {
                log::warn!("ice: no relayed address yet, {:.0}s in: {e}; asking again", started.elapsed().as_secs_f32());
                std::thread::sleep(ROUND_AT_LEAST.saturating_sub(round.elapsed()));
            }
            Err(e) => {
                log::warn!("ice: no relayed address: {e}");
                return Gathered { reflexive, relay: None };
            }
        }
    }
}

/// The audio mid and the video mids an offer names, in its order.
fn offered_mids(offer: &str) -> (Option<Mid>, Vec<Mid>) {
    let mut audio = None;
    let mut videos = Vec::new();
    let mut kind = "";
    for line in offer.lines() {
        if let Some(rest) = line.strip_prefix("m=") {
            kind = rest.split_whitespace().next().unwrap_or("");
        } else if let Some(m) = line.strip_prefix("a=mid:") {
            match kind {
                "audio" if audio.is_none() => audio = Some(Mid::from(m.trim())),
                "video" => videos.push(Mid::from(m.trim())),
                _ => {}
            }
        }
    }
    (audio, videos)
}

/// A live media session. Drop to stop everything.
/// The calls whose media is up now.
static IN_CALL: AtomicUsize = AtomicUsize::new(0);

/// Whether a call is on: one placed, joined or answered, from its media
/// starting until it ends. Work that can wait (a recording's transcript)
/// waits it out, so nothing competes with a call for the machine.
pub fn in_call() -> bool {
    IN_CALL.load(Ordering::Relaxed) > 0
}

/// A call's hold on [`in_call`], let go when it is dropped.
#[derive(Debug)]
pub struct InCall(());

impl InCall {
    pub fn begin() -> InCall {
        IN_CALL.fetch_add(1, Ordering::Relaxed);
        // After the count: a transcript that clears its stop and then
        // looks for a call finds this one either way.
        crate::transcribe::stop_for_call();
        InCall(())
    }
}

impl Drop for InCall {
    fn drop(&mut self) {
        IN_CALL.fetch_sub(1, Ordering::Relaxed);
    }
}

pub struct RustMedia {
    /// This call, for what waits a call out.
    _in_call: InCall,
    offer: String,
    /// The video sections as negotiated.
    slots: VideoSlots,
    /// The video sections' mids, by slot, where they are an offerer's (an
    /// offer we answered): ours are `VideoSlots::mid`'s.
    answered_mids: Option<Vec<String>>,
    /// Every section's mid as the engine has it, in the description's order.
    section_mids: Vec<String>,
    /// And as the wire has it: the offerer's where we answered, which the
    /// engine took for its own; the numbers our offer is sent with where
    /// we placed the call (`sdp::with_section_mids`); and whatever the
    /// peer has since named a section (the web client gives its share's
    /// a new one each time it shares).
    wire_mids: Mutex<Vec<String>>,

    recorder: Option<crate::call::record::Recorder>,
    cmd_tx: mpsc::Sender<Cmd>,
    /// The DTLS fingerprint of the peer (see [`crate::call::sdp::fingerprint`]),
    /// once its offer or answer is in.
    peer: Mutex<Option<String>>,
    connected: Arc<AtomicBool>,
    muted: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    speaking: Arc<AtomicBool>,
    level: Arc<AtomicU32>,
    remote_speaking: Arc<AtomicBool>,
    video: Arc<Mutex<VideoState>>,
    video_tx: mpsc::Sender<VideoOut>,
    /// The running camera capture, if any: its stop flag and its thread
    /// (each capture gets its own flag, so a quick off/on can't leave two
    /// threads racing; the thread is joined before the device is reopened,
    /// or the next capture finds it busy).
    camera_stop: Mutex<Option<(Arc<AtomicBool>, std::thread::JoinHandle<()>)>>,
    /// Bumped on every camera start/stop; a capture publishes and cleans up
    /// the preview only while it's the current generation.
    camera_gen: Arc<std::sync::atomic::AtomicU64>,
    /// Shared 90 kHz RTP clock across camera off/on toggles so the remote
    /// jitter buffer sees monotonic timestamps on the same SSRC.
    camera_rtp_ts: Arc<AtomicU32>,
    /// The camera's background effect, read by the capture each frame so
    /// it can change without the camera restarting.
    background: Arc<Mutex<crate::call::background::Background>>,
    /// What the SFU asks of the camera's encoding (none until it has).
    camera_caps: Arc<Mutex<Option<VideoCaps>>>,
    /// Stop flag of the running screen-share attempt (each attempt gets its own
    /// flag so a still-open OS picker cannot race with a later start/stop).
    screen_stop: Mutex<Option<Arc<AtomicBool>>>,
    /// Bumped on every screen-share start/stop; only the current generation
    /// flips `sharing` or cleans up the local preview.
    screen_gen: Arc<std::sync::atomic::AtomicU64>,
    /// True only once the user has chosen a source and capture is active.
    sharing: Arc<AtomicBool>,
    /// Wakes the session loop as soon as `sharing` flips.
    share_notify: Arc<tokio::sync::Notify>,
    /// Keyframe requests from the SFU, consumed by the camera encoder.
    keyframe_wanted: Arc<AtomicBool>,
    /// Same for the screen-share encoder.
    share_keyframe_wanted: Arc<AtomicBool>,
    /// Media-control-plane events for the session (taken once).
    mcp_rx: Mutex<Option<tokio::sync::mpsc::UnboundedReceiver<McpEvent>>>,
    /// Mic/speaker switch requests for the audio thread.
    devices_tx: mpsc::Sender<(Option<String>, Option<String>)>,
    mcp_packetizer: Mutex<crate::call::mcp::Packetizer>,
}

/// The kinds of H264 a meeting's video sections offer to receive, as the
/// web client's do (its join of 2026-11-30, in its order): payload type,
/// its retransmission's, whether a picture may be split over packets
/// (packetization-mode 1), and the profile. High first, the profile the web
/// client prefers and other web clients send. The decoder (OpenH264 2.6)
/// takes all three profiles, and a stream is taken on whichever of these
/// payload types it comes on.
///
/// The numbers are ours: the web client's change from build to build (107
/// was a kind of H264 in October and a retransmission in November), and the
/// server answers with its own whatever is offered, [`H264_PT`] and 99,
/// which is what it wants ours sent on. The first kind has those, so what
/// we send and what we say we receive there are one payload type, which is
/// all the engine can do.
/// AV1's payload type in a meeting's sections and its retransmission's
/// (Chrome's own numbers for it).
const AV1_PT: (u8, u8) = (45, 46);

const MEETING_H264: [(u8, u8, bool, u32); 6] = [
    (H264_PT, 99, true, 0x64001f),
    (102, 103, true, 0x42001f),
    (104, 105, false, 0x42001f),
    (114, 115, false, 0x42e01f),
    (116, 117, true, 0x4d001f),
    (39, 40, false, 0x4d001f),
];

/// The WebRTC engine a session runs on. Codecs: Opus, H264 and AV1. A call
/// between two people offers one kind of H264, on the payload types Teams
/// answers with (107 and 99 for its retransmission); a meeting's sections
/// offer what the web client's do ([`MEETING_H264`], then AV1).
fn new_rtc(meeting: bool) -> Rtc {
    // Hold back 8 video frames instead of str0m's 30-frame default: with RTX
    // and NACK active, repairs arrive within a couple frames, while a 30-frame
    // hold-back stalls a 1-2 fps screen share or slow camera for 15-30 seconds
    // on a single unrecovered packet.
    let mut cfg = Rtc::builder().clear_codecs().enable_opus(true).set_ice_lite(false).set_reordering_size_video(8);
    if meeting {
        for (pt, rtx, split, profile) in MEETING_H264 {
            cfg.codec_config().add_h264(Pt::from(pt), Some(Pt::from(rtx)), split, profile);
        }
        // And AV1 after them, as the web client's sections have it. The
        // server takes it for the share, so a share may come as AV1.
        cfg.codec_config().add_config(Pt::from(AV1_PT.0), Some(Pt::from(AV1_PT.1)), Codec::Av1, Frequency::NINETY_KHZ, None, Default::default());
    } else {
        cfg.codec_config().add_h264(Pt::from(H264_PT), Some(Pt::from(99u8)), true, 0x42e01f);
    }
    cfg.build(Instant::now())
}

/// Add an offer's sections to `rtc`: the audio, each video section of
/// `slots` (sending and receiving, or receiving only), and the media
/// control plane's data channel. Returns the audio mid, the video mids in
/// slot order and the channel.
fn offer_sections(change: &mut str0m::change::SdpApi<'_>, slots: VideoSlots) -> (Mid, Vec<Mid>, ChannelId) {
    let mid = change.add_media(MediaKind::Audio, Direction::SendRecv, None, None, None);
    // Video channels are offered sendrecv like the real client (its join
    // still declares them recvonly in `mediaDescriptions`); that also gives
    // each one an ssrc for the `x-ssrc-range` Teams wants. Their stream is
    // "-", none, as the real client's are (see `sdp::to_teams_offer`). The
    // sections that only receive have no stream of ours at all.
    let video_mids: Vec<Mid> = slots
        .all()
        .map(|slot| match slots.receives_only(slot) {
            true => change.add_media(MediaKind::Video, Direction::RecvOnly, None, None, None),
            false => change.add_media(MediaKind::Video, Direction::SendRecv, Some("-".into()), None, None),
        })
        .collect();
    // The media control plane: a data channel the SFU takes video source
    // requests on (the web client's "main-channel").
    let data_cid = change.add_channel("main-channel".into());
    (mid, video_mids, data_cid)
}

/// Update only negotiated sections. A camera toggle must preserve
/// incoming video even when there is no separate screen channel.
fn video_change<'a>(rtc: &'a mut Rtc, video_mids: &[Mid], slots: VideoSlots, camera: bool, share: bool) -> str0m::change::SdpApi<'a> {
    let camera_mid = video_mids.first().copied().filter(|_| slots.cameras > 0);
    let share_mid = slots.share.and_then(|slot| video_mids.get(slot - 1)).copied();
    // Like the web client, keep the camera negotiated when capture stops.
    let camera_wanted = camera_mid.filter(|_| camera).and_then(|mid| match rtc.media(mid)?.direction() {
        Direction::RecvOnly | Direction::Inactive => Some((mid, Direction::SendRecv)),
        Direction::SendRecv | Direction::SendOnly => None,
    });
    // Stop our own share without disabling a share the peer is sending.
    let share_wanted = share_mid.and_then(|mid| match (share, rtc.media(mid)?.direction()) {
        (true, _) => Some((mid, Direction::SendOnly)),
        (false, Direction::SendOnly) => Some((mid, Direction::Inactive)),
        _ => None,
    });
    let mut change = rtc.sdp_api();
    for (mid, direction) in camera_wanted.into_iter().chain(share_wanted) {
        change.set_direction(mid, direction);
    }
    change
}

impl RustMedia {
    /// Bind a socket, build the `Rtc`, create the SDP offer (with our host
    /// candidate inline), and start the network + audio threads.
    pub fn new(opts: MediaOptions) -> Result<Self> {
        let recorder = opts.recorder.clone();
        let local_ip = local_ip()?;
        let socket = UdpSocket::bind(SocketAddr::new(local_ip, 0)).context("binding media socket")?;
        socket
            .set_read_timeout(Some(Duration::from_millis(20)))
            .context("socket read timeout")?;
        set_receive_buffer(&socket);
        let local_addr = socket.local_addr().context("socket local addr")?;

        let mut rtc = new_rtc(opts.remote_offer.is_none() && opts.slots.for_meeting());
        let cand = Candidate::host(local_addr, "udp").context("host candidate")?;
        rtc.add_local_candidate(cand);
        // Our address as the internet sees it, as a server-reflexive
        // candidate: a call placed to us has the caller reach us, and a
        // private LAN address (all an incoming call had offered, on
        // 2026-09-29 and 09-30) is reachable by nobody. The Teams relay
        // gateway answers a STUN binding (the web client's `MDN_TRAP`
        // relay, udp 3478), a public STUN server failing that.
        let gathering = Instant::now();
        let Gathered { reflexive, relay } = gather(&socket, opts.peer);
        match reflexive {
            Some(mapped) if mapped != local_addr => match Candidate::server_reflexive(mapped, local_addr, "udp") {
                Ok(cand) => {
                    log::info!("ice: host {local_addr}, server-reflexive {mapped}");
                    rtc.add_local_candidate(cand);
                }
                Err(e) => log::warn!("server-reflexive candidate {mapped} not added: {e}"),
            },
            Some(mapped) => log::info!("ice: host {local_addr} is public ({mapped})"),
            None => log::warn!("ice: the host candidate {local_addr} is offered with no server-reflexive one"),
        }
        // A relayed address of our own on the Teams media relay, as the
        // official client offers one: the address that still works when
        // neither side can reach the other's (2026-10-30, a call whose
        // second media session never got past checking).
        let relay = relay.and_then(|relay| match Candidate::relayed(relay.relayed(), local_addr, "udp") {
            Ok(cand) => {
                log::info!("ice: relayed {}", relay.relayed());
                rtc.add_local_candidate(cand);
                Some(relay)
            }
            Err(e) => {
                log::warn!("relayed candidate {} not added: {e}", relay.relayed());
                None
            }
        });
        log::info!("ice: addresses gathered in {:.1}s for {:?}", gathering.elapsed().as_secs_f32(), opts.peer);
        socket.set_read_timeout(Some(Duration::from_millis(20))).context("socket read timeout")?;
        let (mid, video_mids, data_cid, offer_text, pending, slots) = match &opts.remote_offer {
            // Answering: the offer's sections are ours to mirror. Its audio
            // mid carries the call; its video mids are the slots in order;
            // its data channel is the caller's to open, not our control
            // plane (that is the SFU's, and a direct call has none).
            Some(remote) => {
                let sdp = SdpOffer::from_sdp_string(remote).context("the caller's offer")?;
                let answer = rtc.sdp_api().accept_offer(sdp).context("answering the caller's offer")?;
                let (audio, videos) = offered_mids(remote);
                let audio = audio.context("the caller's offer has no audio")?;
                let answer_text = answer.to_sdp_string();
                log::info!("str0m answer: {} bytes, audio mid={audio}, {} video mids", answer_text.len(), videos.len());
                let slots = opts.slots;
                if slots.count() != videos.len() {
                    bail!("the caller's offer has {} video mids but {} video slots", videos.len(), slots.count());
                }
                // The conference server's offer has a data section and opens
                // no channel on it: the control plane's is ours to open, as
                // in a call we join (a person's client opens its own, and a
                // call between two has no control plane). Without it nothing
                // was ever asked of the server in a group call we answered:
                // nobody's camera came (2026-12-09).
                let data_cid = slots
                    .for_meeting()
                    .then(|| rtc.direct_api().create_data_channel(str0m::channel::ChannelConfig { label: "main-channel".into(), ..Default::default() }));
                (audio, videos, data_cid, answer_text, None, slots)
            }
            None => {
                let mut change = rtc.sdp_api();
                let (mid, video_mids, data_cid) = offer_sections(&mut change, opts.slots);
                let (offer, pending) = change.apply().context("no SDP changes to offer")?;
                let offer_text = offer.to_sdp_string();
                log::info!("str0m offer: {} bytes, audio mid={mid}, {} video mids", offer_text.len(), video_mids.len());
                (mid, video_mids, Some(data_cid), offer_text, Some(pending), opts.slots)
            }
        };
        let answered_mids = opts.remote_offer.is_some().then(|| video_mids.iter().map(|mid| mid.to_string()).collect());
        let section_mids = crate::call::sdp::section_mids(opts.remote_offer.as_deref().unwrap_or(&offer_text));
        let offered_ranges = opts.remote_ranges.clone();
        // (An offer of ours goes out numbered by place: `sdp::shape`.)
        let wire_mids = match opts.remote_offer.is_some() || slots.for_meeting() {
            true => section_mids.clone(),
            false => (0..section_mids.len()).map(|i| i.to_string()).collect(),
        };
        let peer = Mutex::new(opts.remote_offer.as_deref().and_then(crate::call::sdp::fingerprint));
        let (mcp_tx, mcp_rx) = tokio::sync::mpsc::unbounded_channel::<McpEvent>();
        let (devices_tx, devices_rx) = mpsc::channel::<(Option<String>, Option<String>)>();

        let (cmd_tx, cmd_rx) = mpsc::channel::<Cmd>();
        let (frame_tx, frame_rx) = mpsc::channel::<Frame>();
        let connected = Arc::new(AtomicBool::new(false));
        let muted = Arc::new(AtomicBool::new(opts.muted));
        let stop = Arc::new(AtomicBool::new(false));
        let speaking = Arc::new(AtomicBool::new(false));
        let level = Arc::new(AtomicU32::new(0));
        let remote_speaking = Arc::new(AtomicBool::new(false));
        let playback: Arc<Mutex<VecDeque<f32>>> = Arc::new(Mutex::new(VecDeque::new()));
        let video: Arc<Mutex<VideoState>> = Arc::new(Mutex::new(VideoState::default()));
        let (video_tx, video_rx) = mpsc::channel::<VideoOut>();
        let camera_stop = Mutex::new(None);
        let camera_gen = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let camera_rtp_ts = Arc::new(AtomicU32::new(rand::random()));
        let background = Arc::new(Mutex::new(Default::default()));
        let camera_caps = Arc::new(Mutex::new(None));
        let screen_stop = Mutex::new(None);
        let screen_gen = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let sharing = Arc::new(AtomicBool::new(false));
        let share_notify = Arc::new(tokio::sync::Notify::new());
        let keyframe_wanted = Arc::new(AtomicBool::new(false));
        let share_keyframe_wanted = Arc::new(AtomicBool::new(false));

        // Network engine thread.
        {
            let connected = connected.clone();
            let stop = stop.clone();
            let playback = playback.clone();
            let remote_speaking = remote_speaking.clone();
            let video = video.clone();
            let keyframe_wanted = keyframe_wanted.clone();
            let share_keyframe_wanted = share_keyframe_wanted.clone();
            let recorder = recorder.clone();
            std::thread::Builder::new()
                .name("teams-media-net".into())
                .spawn(move || {
                    run_real_time("teams-media-net");
                    net_loop(NetLoop {
                        rtc,
                        socket,
                        audio_mid: mid,
                        video_mids,
                        slots,
                        offered_ranges,
                        data_cid,
                        mcp_tx,
                        pending,
                        cmd_rx,
                        frame_rx,
                        video_rx,
                        playback,
                        connected,
                        remote_speaking,
                        video,
                        keyframe_wanted,
                        share_keyframe_wanted,
                        stop,
                        recorder,
                        relay,
                    })
                })
                .context("spawning net thread")?;
        }
        // Audio I/O + encode thread (owns the cpal streams; they aren't Send).
        {
            let shared = AudioShared {
                frame_tx,
                playback: playback.clone(),
                muted: muted.clone(),
                speaking: speaking.clone(),
                render_hot: Arc::new(AtomicU32::new(0)),
                level: level.clone(),
                stop: stop.clone(),
                rtp_ts: Arc::new(AtomicU32::new(rand::random())),
                recorder: recorder.clone(),
            };
            std::thread::Builder::new()
                .name("teams-media-audio".into())
                .spawn(move || {
                    if let Err(e) = audio_loop(opts, shared, devices_rx) {
                        log::warn!("audio loop ended: {e:#}");
                    }
                })
                .context("spawning audio thread")?;
        }

        Ok(Self {
            _in_call: InCall::begin(),
            offer: offer_text,
            slots,
            answered_mids,
            section_mids,
            wire_mids: Mutex::new(wire_mids),
            recorder,
            cmd_tx,
            peer,
            connected,
            muted,
            stop,
            speaking,
            level,
            remote_speaking,
            video,
            video_tx,
            camera_stop,
            camera_gen,
            camera_rtp_ts,
            background,
            camera_caps,
            screen_stop,
            screen_gen,
            sharing,
            share_notify,
            keyframe_wanted,
            share_keyframe_wanted,
            mcp_rx: Mutex::new(Some(mcp_rx)),
            mcp_packetizer: Mutex::new(Default::default()),
            devices_tx,
        })
    }

    /// The video sections as negotiated.
    pub fn slots(&self) -> VideoSlots {
        self.slots
    }

    /// The mid `slot`'s section goes by on the wire: the offerer's, where
    /// this session answered an offer (the conference server's ring names
    /// its sections 2, 5 to 13 and 3), else our own offer's.
    pub fn wire_mid(&self, slot: usize) -> String {
        match &self.answered_mids {
            Some(mids) => mids.get(slot.wrapping_sub(1)).cloned().unwrap_or_else(|| slot.to_string()),
            None => self.slots.mid(slot).to_string(),
        }
    }

    /// [`Self::wire_mid`] of every slot, the first slot's first.
    pub fn wire_mids(&self) -> Vec<String> {
        self.slots.all().map(|slot| self.wire_mid(slot)).collect()
    }

    /// Make the encoder for `slot` ([`CAMERA_SLOT`] or the share slot) emit a
    /// keyframe next. The SFU asks for one out of band (`controlVideoStreaming`
    /// "start") when it begins routing a source; for the share that's the only
    /// request it makes, and without a fresh IDR nothing is forwarded.
    pub fn request_keyframe(&self, slot: usize) {
        if self.slots.share == Some(slot) {
            self.share_keyframe_wanted.store(true, Ordering::Relaxed);
        } else {
            self.keyframe_wanted.store(true, Ordering::Relaxed);
        }
    }

    /// Switch the mic and/or speaker mid-call (`None` = system default).
    pub fn set_devices(&self, mic_device: Option<String>, speaker_device: Option<String>) {
        let _ = self.devices_tx.send((mic_device, speaker_device));
    }

    /// Receiver for media-control-plane events; `None` after the first call.
    pub fn mcp_events(&self) -> Option<tokio::sync::mpsc::UnboundedReceiver<McpEvent>> {
        self.mcp_rx.lock().ok()?.take()
    }

    /// Send messages to the SFU on the media control plane (queued until the
    /// channel is open).
    pub fn send_mcp(&self, msgs: &[serde_json::Value]) {
        let Ok(mut p) = self.mcp_packetizer.lock() else { return };
        log::info!("mcp -> {}", serde_json::Value::Array(msgs.to_vec()));
        let _ = self.cmd_tx.send(Cmd::Mcp(p.frame_mcp(msgs)));
    }

    /// Start (or stop) sharing the screen on the share slot. Starting opens
    /// the desktop portal's source picker; `is_sharing()` stays false until
    /// the user actually confirms a source so opening or cancelling the picker
    /// does not interrupt another presenter's screen share.
    pub fn set_screen_share(&self, on: bool) -> Result<()> {
        if let Some(prev) = self.screen_stop.lock().ok().and_then(|mut g| g.take()) {
            prev.store(true, Ordering::Relaxed);
        }
        let generation = self.screen_gen.fetch_add(1, Ordering::AcqRel) + 1;
        if !on {
            if self.sharing.swap(false, Ordering::AcqRel) {
                self.share_notify.notify_one();
            }
            if let Ok(mut v) = self.video.lock() {
                v.remove(LOCAL_SHARE);
            }
            return Ok(());
        }
        let slot = self.slots.share.context("the caller offered no screen channel")?;
        if self.sharing.swap(false, Ordering::AcqRel) {
            self.share_notify.notify_one();
        }
        let stop = Arc::new(AtomicBool::new(false));
        if let Ok(mut g) = self.screen_stop.lock() {
            *g = Some(stop.clone());
        }
        let sharing = self.sharing.clone();
        let screen_gen = self.screen_gen.clone();
        let share_notify = self.share_notify.clone();
        let video_tx = self.video_tx.clone();
        let video = self.video.clone();
        let video_end = self.video.clone();
        let keyframe_wanted = self.share_keyframe_wanted.clone();
        let recorder = self.recorder.clone();
        let (frame_tx, frame_rx) = mpsc::sync_channel::<crate::call::screen::ScreenFrame>(2);
        {
            let stop = stop.clone();
            let _ = std::thread::Builder::new()
                .name("teams-screen-encode".into())
                .spawn(move || {
                    if let Err(e) = screen_encode_loop(frame_rx, slot, video_tx, video, keyframe_wanted, stop, recorder) {
                        log::warn!("screen encode loop ended: {e:#}");
                    }
                });
        }
        let on_ready = {
            let sharing = sharing.clone();
            let screen_gen = screen_gen.clone();
            let share_notify = share_notify.clone();
            let stop = stop.clone();
            move || {
                if !stop.load(Ordering::Relaxed) && screen_gen.load(Ordering::Acquire) == generation {
                    sharing.store(true, Ordering::Release);
                    share_notify.notify_one();
                }
            }
        };
        // TEAMS_DEBUG_SHARE=test: a synthetic "screen" instead of the portal
        // (headless check of the share send/receive path).
        let synthetic = std::env::var("TEAMS_DEBUG_SHARE").as_deref() == Ok("test");
        let _ = std::thread::Builder::new()
            .name("teams-screen-capture".into())
            .spawn(move || {
                let r = if synthetic {
                    on_ready();
                    synthetic_screen(frame_tx, &stop)
                } else {
                    crate::call::screen::run_capture(frame_tx, stop.clone(), on_ready)
                };
                if let Err(e) = r {
                    log::warn!("screen share ended: {e:#}");
                }
                stop.store(true, Ordering::Relaxed);
                if screen_gen.load(Ordering::Acquire) == generation {
                    if sharing.swap(false, Ordering::AcqRel) {
                        share_notify.notify_one();
                    }
                    if let Ok(mut v) = video_end.lock() {
                        v.remove(LOCAL_SHARE);
                    }
                }
            });
        Ok(())
    }

    /// Wakes when screen-share readiness or shutdown changes `is_sharing()`.
    pub fn share_notify(&self) -> Arc<tokio::sync::Notify> {
        self.share_notify.clone()
    }

    /// Whether a screen share is currently running.
    pub fn is_sharing(&self) -> bool {
        self.sharing.load(Ordering::Relaxed)
    }

    /// Shared video frames (remote slots + local preview).
    pub fn video_state(&self) -> Arc<Mutex<VideoState>> {
        self.video.clone()
    }

    /// What the SFU wants of the camera's encoding; the capture follows it
    /// from its next frame.
    pub fn set_camera_caps(&self, caps: VideoCaps) {
        if let Ok(mut c) = self.camera_caps.lock() {
            *c = Some(caps);
        }
    }

    /// Change the camera's background effect while it runs.
    pub fn set_background(&self, background: crate::call::background::Background) {
        if let Ok(mut b) = self.background.lock() {
            *b = background;
        }
    }

    /// Start (or stop) sending the camera on [`CAMERA_SLOT`], its frames
    /// under `background`.
    pub fn set_camera(&self, on: bool, source: CameraSource, background: crate::call::background::Background) {
        self.set_background(background);
        let Ok(mut slot) = self.camera_stop.lock() else { return };
        // Stop the running capture and wait for it to let the device go (it
        // may be inside a blocking frame read, a frame's worth at most; the
        // generation bump keeps its late frames off the preview).
        let my_gen = self.camera_gen.fetch_add(1, Ordering::Relaxed) + 1;
        if let Some((old, thread)) = slot.take() {
            old.store(true, Ordering::Relaxed);
            let _ = thread.join();
        }
        if !on || self.slots.cameras == 0 {
            if let Ok(mut v) = self.video.lock() {
                v.remove(LOCAL_PREVIEW);
            }
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        let shared = CameraShared {
            background: self.background.clone(),
            caps: self.camera_caps.clone(),
            video_tx: self.video_tx.clone(),
            video: self.video.clone(),
            keyframe_wanted: self.keyframe_wanted.clone(),
            rtp_ts: self.camera_rtp_ts.clone(),
        };
        let gen = self.camera_gen.clone();
        let stop2 = stop.clone();
        let thread = std::thread::Builder::new()
            .name("teams-camera".into())
            .spawn(move || {
                if let Err(e) = camera_loop(source, shared, stop2, gen, my_gen) {
                    log::warn!("camera loop ended: {e:#}");
                }
            });
        if let Ok(thread) = thread {
            *slot = Some((stop, thread));
        }
    }

    /// Tell the camera to stop, without waiting for it to (a stalled one
    /// may not for long): nothing more of it is sent or shown, and the
    /// session's end waits for the device.
    pub fn let_camera_go(&self) {
        self.camera_gen.fetch_add(1, Ordering::Relaxed);
        if let Some((stop, _)) = self.camera_stop.lock().ok().as_deref().and_then(|slot| slot.as_ref()) {
            stop.store(true, Ordering::Relaxed);
        }
        if let Ok(mut v) = self.video.lock() {
            v.remove(LOCAL_PREVIEW);
        }
    }

    /// Shared "remote audio arriving" flag (for a UI handle).
    pub fn remote_speaking_flag(&self) -> Arc<AtomicBool> {
        self.remote_speaking.clone()
    }

    /// Shared "screen share running" flag (cleared when capture ends, e.g.
    /// the portal dialog was cancelled).
    pub fn sharing_flag(&self) -> Arc<AtomicBool> {
        self.sharing.clone()
    }

    /// Shared speaking flag (for a UI handle that outlives borrows).
    pub fn speaking_flag(&self) -> Arc<AtomicBool> {
        self.speaking.clone()
    }

    /// Shared level word (`f32` bits; see [`Self::mic_level`]).
    pub fn level_word(&self) -> Arc<AtomicU32> {
        self.level.clone()
    }

    /// Whether RNNoise's VAD currently hears us speaking (and we're unmuted).
    pub fn is_speaking(&self) -> bool {
        self.speaking.load(Ordering::Relaxed)
    }

    /// Mic input level, 0.0 (silence) .. 1.0 (full scale), smoothed per 10 ms.
    pub fn mic_level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }

    /// The raw WebRTC offer (feed through `sdp::to_teams_offer`), or, for a
    /// session answering an offer, our answer (through `sdp::to_teams_answer`).
    pub fn create_offer(&self) -> Result<String> {
        Ok(self.offer.clone())
    }

    /// Whether the wire names a section otherwise than the engine does.
    fn renamed(&self) -> bool {
        self.wire_mids.lock().is_ok_and(|wire| *wire != self.section_mids)
    }

    /// The peer's description (standard SDP) as the engine is to read it:
    /// its sections under the engine's names for them, by place (what it
    /// calls them is kept for [`Self::on_the_wire`]), and, where the names
    /// differ, without the extension by which a packet names its section.
    /// A meeting's is left as it is: its server is offered our names.
    fn for_engine(&self, standard: &str) -> String {
        use crate::call::sdp;
        if self.slots.for_meeting() {
            return standard.to_string();
        }
        if let Ok(mut wire) = self.wire_mids.lock() {
            for (place, named) in sdp::section_mids(standard).into_iter().enumerate().filter(|(_, named)| !named.is_empty()) {
                if let Some(known) = wire.get_mut(place) {
                    *known = named;
                }
            }
        }
        let read = sdp::with_section_mids(standard, &self.section_mids);
        if self.renamed() { sdp::without_mid_extension(&read) } else { read }
    }

    /// A description of ours (the engine's, standard or in the dialect)
    /// with its sections named as the wire names them.
    pub fn on_the_wire(&self, ours: &str) -> String {
        match (self.slots.for_meeting(), self.wire_mids.lock()) {
            (false, Ok(wire)) => crate::call::sdp::with_section_mids(ours, &wire),
            _ => ours.to_string(),
        }
    }

    /// Apply the peer's answer to an offer of ours made mid-call
    /// ([`Self::offer_video`]): standard SDP, read as its offers are.
    pub fn set_peer_answer(&self, standard: &str, ranges: Vec<(u32, u32)>) -> Result<()> {
        let (answer, _) = crate::call::sdp::revive_rejected(&self.for_engine(standard), &self.section_mids);
        self.cmd_tx.send(Cmd::Answer { sdp: answer, ranges }).map_err(|_| anyhow::anyhow!("media engine is gone"))
    }

    /// Apply the (templated) answer. In a call between two people, a video
    /// section the other client rejected stays the engine's as an inactive
    /// one (the web client rejects our share's until one is offered), and
    /// where the wire's names are not the engine's the engine is shown no
    /// way to name a packet's section.
    pub fn set_answer(&self, answer_sdp: &str, ranges: Vec<(u32, u32)>) -> Result<()> {
        let kept;
        let answer_sdp = match self.slots.for_meeting() {
            true => answer_sdp,
            false => {
                let (revived, _) = crate::call::sdp::revive_rejected(answer_sdp, &self.section_mids);
                kept = if self.renamed() { crate::call::sdp::without_mid_extension(&revived) } else { revived };
                kept.as_str()
            }
        };
        if let Ok(mut peer) = self.peer.lock() {
            *peer = crate::call::sdp::fingerprint(answer_sdp);
        }
        self.cmd_tx
            .send(Cmd::Answer { sdp: answer_sdp.to_string(), ranges })
            .map_err(|_| anyhow::anyhow!("media engine is gone"))
    }

    /// Whether an offer comes from the peer this session talks to (the
    /// same DTLS certificate), so the session can answer it in place.
    pub fn is_peer_of(&self, offer: &str) -> bool {
        let theirs = crate::call::sdp::fingerprint(offer);
        theirs.is_some() && self.peer.lock().is_ok_and(|p| *p == theirs)
    }

    /// Answer the peer's new offer (standard SDP) on the running session:
    /// what changed is taken up (a section added, the codecs narrowed, an
    /// ICE restart) and the DTLS association carries on.
    ///
    /// A section the offer rejects is kept by the engine as an inactive
    /// one (`sdp::revive_rejected`); the answer and those sections' places
    /// are returned, for the answer on the wire to reject them
    /// (`sdp::reject_sections`).
    pub async fn answer_in_place(&self, offer: String, ranges: Vec<(u32, u32)>) -> Result<(String, Vec<usize>)> {
        let (offer, rejected) = crate::call::sdp::revive_rejected(&self.for_engine(&offer), &self.section_mids);
        let (tx, rx) = tokio::sync::oneshot::channel();
        self.cmd_tx.send(Cmd::Offer { sdp: offer, ranges, reply: tx }).map_err(|_| anyhow::anyhow!("media engine is gone"))?;
        let answer = rx.await.context("the media engine stopped before answering")??;
        Ok((answer, rejected))
    }

    /// An offer of our own (standard SDP) on the running session: the
    /// share's section sending or not as `share` says, and with `camera`
    /// the camera's sending if it was not. `None` where the sections are
    /// already so. The peer's answer goes to [`Self::set_answer`].
    ///
    /// For a call between two people, where each side adds video by an
    /// offer (a group's or a meeting's server is told by
    /// `updateMediaDescriptions`, its sections being there from the join).
    ///
    /// The web client rejects its share's section in every offer it makes
    /// while it shares nothing, and one that shares uses the section anew
    /// under a mid not used before (its one to one call of 2026-12-09: 5,
    /// where the section had been 2). Ours goes back under the mid it
    /// had, which the web client takes: the engine names the section by
    /// that mid in every packet, and under another on the wire nothing of
    /// the share was taken in (tried that day).
    pub async fn offer_video(&self, camera: bool, share: bool) -> Result<Option<String>> {
        let (reply, made) = tokio::sync::oneshot::channel();
        self.cmd_tx.send(Cmd::Reoffer { camera, share, reply }).map_err(|_| anyhow::anyhow!("media engine is gone"))?;
        made.await.context("the media engine stopped before offering")
    }

    pub fn is_connected(&self) -> bool {
        self.connected.load(Ordering::Relaxed)
    }

    /// What the encode threads read before each packet, shared: to mute
    /// without waiting for whoever owns the call.
    pub fn muted_flag(&self) -> Arc<AtomicBool> {
        self.muted.clone()
    }
}

impl Drop for RustMedia {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(stop) = self.screen_stop.lock().ok().and_then(|mut g| g.take()) {
            stop.store(true, Ordering::Relaxed);
        }
        let _ = self.cmd_tx.send(Cmd::Stop);
        // The camera goes with the session, and is let go before a
        // session taking this one's place opens it (else: busy).
        if let Some((stop, thread)) = self.camera_stop.lock().ok().and_then(|mut s| s.take()) {
            stop.store(true, Ordering::Relaxed);
            let _ = thread.join();
        }
    }
}

/// The addresses a media session asks for its own: the relay's gateways,
/// and the STUN servers (two of the gateways, which answer a binding,
/// and a public server). The names are looked up now, for at most
/// `LOOKUP_WAIT`; one that gives nothing in that time has the addresses
/// its last lookup gave (see `lookup`).
pub fn gathering_servers() -> (Vec<SocketAddr>, Vec<SocketAddr>) {
    const PUBLIC_STUN: &str = "stun.l.google.com:19302";
    const LOOKUP_WAIT: Duration = Duration::from_millis(600);
    let [gateways, public] = crate::call::lookup::addrs([crate::call::turn::GATEWAY, PUBLIC_STUN], LOOKUP_WAIT);
    let stun_servers = gateways.iter().take(2).chain(public.first()).copied().collect();
    (gateways, stun_servers)
}

/// Our socket's address as a STUN server sees it (RFC 5389 binding).
/// Every server is asked at once and asked again as RFC 5389's
/// retransmissions are (one datagram, sent once and waited for half a
/// second, was all a call's public address hung on); the first answer is
/// taken, and none within a second and a half is none.
pub fn stun_reflexive(socket: &UdpSocket, servers: &[SocketAddr]) -> Option<SocketAddr> {
    if servers.is_empty() {
        return None;
    }
    let mut tx = [0u8; 12];
    tx.copy_from_slice(&uuid::Uuid::new_v4().as_bytes()[..12]);
    let mut req = Vec::with_capacity(20);
    req.extend_from_slice(&[0x00, 0x01, 0x00, 0x00, 0x21, 0x12, 0xA4, 0x42]);
    req.extend_from_slice(&tx);
    let _ = socket.set_read_timeout(Some(Duration::from_millis(50)));
    let started = Instant::now();
    let mut asks = [0u64, 150, 400, 900].into_iter().peekable();
    let mut buf = [0u8; 256];
    while started.elapsed() < Duration::from_millis(1500) {
        if asks.next_if(|at| started.elapsed() >= Duration::from_millis(*at)).is_some() {
            for server in servers {
                let _ = socket.send_to(&req, server);
            }
        }
        let Ok((n, from)) = socket.recv_from(&mut buf) else { continue };
        if !servers.contains(&from) || n < 20 || buf[0] != 0x01 || buf[1] != 0x01 || buf[8..20] != tx {
            continue;
        }
        if let Some(mapped) = stun_mapped_address(&buf[20..n], &tx) {
            return Some(mapped);
        }
    }
    None
}

/// The XOR-MAPPED-ADDRESS (else MAPPED-ADDRESS) of a binding response's
/// attributes, IPv4.
fn stun_mapped_address(mut attrs: &[u8], tx: &[u8; 12]) -> Option<SocketAddr> {
    let mut plain = None;
    while attrs.len() >= 4 {
        let kind = u16::from_be_bytes([attrs[0], attrs[1]]);
        let len = u16::from_be_bytes([attrs[2], attrs[3]]) as usize;
        let value = attrs.get(4..4 + len)?;
        if (kind == 0x0020 || kind == 0x0001) && value.len() >= 8 && value[1] == 0x01 {
            let mut port = u16::from_be_bytes([value[2], value[3]]);
            let mut ip = [value[4], value[5], value[6], value[7]];
            if kind == 0x0020 {
                port ^= 0x2112;
                for (b, m) in ip.iter_mut().zip([0x21, 0x12, 0xA4, 0x42]) {
                    *b ^= m;
                }
                return Some(SocketAddr::from((ip, port)));
            }
            let _ = tx;
            plain = Some(SocketAddr::from((ip, port)));
        }
        attrs = attrs.get(4 + (len + 3) / 4 * 4..).unwrap_or_default();
    }
    plain
}

/// The IP a default-route socket would source from (our host candidate).
fn local_ip() -> Result<IpAddr> {
    let probe = UdpSocket::bind("0.0.0.0:0").context("probe socket")?;
    probe
        .connect("52.115.0.1:3478")
        .context("probe connect (no default route?)")?;
    Ok(probe.local_addr().context("probe local addr")?.ip())
}

/// Whether the media socket goes on after a receive ended this way: its
/// timeout, a signal, or (Windows) an earlier datagram that found nobody at
/// one of the other side's addresses, which connectivity checks expect.
fn passing(error: std::io::ErrorKind) -> bool {
    use std::io::ErrorKind::{ConnectionReset, Interrupted, TimedOut, WouldBlock};
    matches!(error, WouldBlock | TimedOut | Interrupted | ConnectionReset)
}

/// Everything the network thread owns.
struct NetLoop {
    rtc: Rtc,
    socket: UdpSocket,
    audio_mid: Mid,
    video_mids: Vec<Mid>,
    slots: VideoSlots,
    /// Each section's ssrc range as the offer we answered gave it.
    offered_ranges: Vec<(u32, u32)>,
    /// Our media control plane channel; none when answering an offer.
    data_cid: Option<ChannelId>,
    mcp_tx: tokio::sync::mpsc::UnboundedSender<McpEvent>,
    pending: Option<str0m::change::SdpPendingOffer>,
    cmd_rx: mpsc::Receiver<Cmd>,
    frame_rx: mpsc::Receiver<Frame>,
    video_rx: mpsc::Receiver<VideoOut>,
    playback: Arc<Mutex<VecDeque<f32>>>,
    connected: Arc<AtomicBool>,
    remote_speaking: Arc<AtomicBool>,
    video: Arc<Mutex<VideoState>>,
    keyframe_wanted: Arc<AtomicBool>,
    share_keyframe_wanted: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    recorder: Option<crate::call::record::Recorder>,
    /// Our allocation on the media relay, when there is one: what str0m
    /// sends from the relayed address goes through it, and what it
    /// forwards comes in through it.
    relay: Option<crate::call::turn::Relay>,
}

/// Put the calling thread at real-time priority, as Firefox puts its audio
/// threads (Mozilla's audio_thread_priority: rtkit on Linux, a time
/// constraint policy on macOS), so whatever else keeps the processors busy
/// (a build, a game server) can't keep a call's audio and packets waiting:
/// on 2026-11-09 a call went choppy under such load, its socket
/// overflowing. For the network thread, which must never be busy long
/// (received video is decoded elsewhere), and the mic's encode thread.
///
/// The budget asked for is rtkit's whole allowance (200 ms of CPU without
/// blocking): the crate sets the process's soft RLIMIT_RTTIME to it, and
/// past a soft limit below the hard one the kernel sends SIGXCPU, which
/// ends the process. A thread over the hard limit is killed either way,
/// rtkit's condition for granting the priority. The thread keeps it until
/// it ends; without rtkit (or its permission) it runs at normal priority.
fn run_real_time(thread: &str) {
    match audio_thread_priority::promote_current_thread_to_real_time(SAMPLE_RATE / 5, SAMPLE_RATE) {
        Ok(_) => log::info!("{thread}: real-time priority"),
        Err(e) => log::warn!("{thread}: real-time priority refused ({e}); it runs at normal priority, so other load can delay it"),
    }
}

/// The receive buffer asked for on the media socket.
const MEDIA_RECEIVE_BUFFER: usize = 4 * 1024 * 1024;

/// Give the media socket room for a burst: the kernel's default (208 KB
/// on Linux) holds well under a second of a call with video, and when the
/// network thread falls behind for longer, what arrives meanwhile is
/// dropped (on 2026-11-09, thousands of datagrams through a call that went
/// choppy). The kernel caps the size at `net.core.rmem_max`; what it gave
/// is logged.
fn set_receive_buffer(socket: &UdpSocket) {
    let sock = socket2::SockRef::from(socket);
    if let Err(e) = sock.set_recv_buffer_size(MEDIA_RECEIVE_BUFFER) {
        log::warn!("media socket receive buffer of {} KB refused: {e}; keeping the system's default", MEDIA_RECEIVE_BUFFER / 1024);
    }
    match sock.recv_buffer_size() {
        Ok(size) => log::info!("media socket receive buffer: {} KB (asked {} KB)", size / 1024, MEDIA_RECEIVE_BUFFER / 1024),
        Err(e) => log::warn!("media socket receive buffer unknown: {e}"),
    }
}

/// Access units the decode thread may have waiting: two seconds of a
/// 30 fps stream.
const DECODE_QUEUE: usize = 60;

/// A received picture as it was sent (an H264 access unit, or an AV1
/// temporal unit), for the decode thread.
struct AccessUnit {
    mid: Mid,
    codec: Codec,
    /// The Teams slot it came on.
    slot: usize,
    data: Arc<[u8]>,
    /// Reset the stream's decoder before decoding (active SSRC switched).
    reset_decoder: bool,
}

/// Consecutive `Ok(None)` decode returns before asking the sender for a fresh
/// IDR keyframe (OpenH264 returns `Ok(None)` when P-frames arrive before an
/// IDR or after reference-frame loss).
const DECODE_NONE_KEYFRAME_STREAK: u32 = 3;
/// Minimum interval between PLI keyframe requests on the same video mid.
const KEYFRAME_PLI_COOLDOWN: Duration = Duration::from_secs(1);

/// Decode received video on a thread of its own, so the network thread
/// does nothing slower than a packet's work between reads: a screen
/// share's keyframe takes tens of milliseconds to decode, and the socket's
/// buffer holds about that much of a call. Pictures go into `video` (and
/// the share's access units to the recording); a stream that fails to
/// decode comes back on the returned receiver, for the network thread to
/// ask a keyframe of. The thread ends with the sender.
fn spawn_video_decoder(
    video: Arc<Mutex<VideoState>>,
    recorder: Option<crate::call::record::Recorder>,
    slots: VideoSlots,
) -> std::io::Result<(mpsc::SyncSender<AccessUnit>, mpsc::Receiver<Mid>)> {
    let (tx, rx) = mpsc::sync_channel::<AccessUnit>(DECODE_QUEUE);
    let (keyframe_tx, keyframe_rx) = mpsc::channel();
    std::thread::Builder::new().name("teams-video-decode".into()).spawn(move || {
        let mut decoders: std::collections::HashMap<Mid, StreamDecoder> = Default::default();
        let mut none_streak: std::collections::HashMap<Mid, (u32, Option<Instant>)> = Default::default();
        let mut video_seq: u64 = 0;
        // A share that comes as AV1 is recorded as H264 (the recording's
        // file and player are H264's).
        let mut for_recording: Option<crate::call::av1::ForRecording> = None;
        for AccessUnit { mid, codec, slot, data, reset_decoder } in rx {
            let key = slots.frame_key(slot);
            // A section's stream may change codec or SSRC: a new decoder then.
            if reset_decoder || decoders.get(&mid).is_some_and(|d| d.codec() != codec) {
                decoders.remove(&mid);
                none_streak.remove(&mid);
            }
            let dec = match decoders.entry(mid) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(v) => match StreamDecoder::new(codec) {
                    Ok(dec) => {
                        log::info!("video decode: slot {slot} is {codec:?}");
                        v.insert(dec)
                    }
                    Err(e) => {
                        log::warn!("no decoder for {codec:?} on slot {slot}: {e:#}");
                        continue;
                    }
                },
            };
            match dec.decode(&data, video_seq + 1) {
                Ok(Some(frame)) => {
                    none_streak.remove(&mid);
                    video_seq += 1;
                    if let Some(r) = recorder.as_ref().filter(|r| key == REMOTE_SHARE && r.writing()) {
                        let (w, h) = (frame.width, frame.height);
                        match (codec, &frame.pixels) {
                            (Codec::Av1, VideoPixels::Bgra(bgra)) => {
                                let again = match &mut for_recording {
                                    Some(again) => Ok(again),
                                    none => crate::call::av1::ForRecording::new().map(|again| none.insert(again)),
                                };
                                match again.and_then(|again| again.encode(bgra, w as usize, h as usize)) {
                                    Ok((w, h, unit)) => r.share(w as u32, h as u32, &unit),
                                    Err(e) => log::debug!("the share is not recorded: {e:#}"),
                                }
                            }
                            (Codec::H264, _) => r.share(w, h, &data),
                            _ => log::warn!("the share is not recorded: unexpected format for {codec:?}"),
                        }
                    }
                    if let Ok(mut v) = video.lock() {
                        v.publish(key, frame);
                    }
                }
                Ok(None) => {
                    let (count, last_req) = none_streak.entry(mid).or_insert((0, None));
                    *count += 1;
                    if *count >= DECODE_NONE_KEYFRAME_STREAK
                        && last_req.is_none_or(|t| t.elapsed() >= KEYFRAME_PLI_COOLDOWN)
                    {
                        log::debug!("{codec:?} decode (slot {slot}): {count} units without a picture; requesting keyframe");
                        *last_req = Some(Instant::now());
                        let _ = keyframe_tx.send(mid);
                    }
                }
                Err(e) => {
                    log::debug!("{codec:?} decode (slot {slot}): {e:#}; requesting keyframe");
                    let _ = keyframe_tx.send(mid);
                }
            }
        }
    })?;
    Ok((tx, keyframe_rx))
}

/// One received stream's decoder: H264 by OpenH264, AV1 by dav1d.
enum StreamDecoder {
    H264(openh264::decoder::Decoder),
    Av1(crate::call::av1::Decoder),
}

impl StreamDecoder {
    fn new(codec: Codec) -> Result<Self> {
        match codec {
            Codec::H264 => Ok(Self::H264(openh264::decoder::Decoder::new().context("h264 decoder")?)),
            Codec::Av1 => Ok(Self::Av1(crate::call::av1::Decoder::new()?)),
            other => anyhow::bail!("{other:?} is not a codec a call's video comes in"),
        }
    }

    fn codec(&self) -> Codec {
        match self {
            Self::H264(_) => Codec::H264,
            Self::Av1(_) => Codec::Av1,
        }
    }

    /// OpenH264 lends its planes until the next decode. Copy just their
    /// visible rows, keeping I420 through to the window's NV12 upload.
    fn decode(&mut self, data: &[u8], seq: u64) -> Result<Option<SlotFrame>> {
        match self {
            Self::H264(dec) => {
                use openh264::formats::YUVSource as _;
                let Some(yuv) = dec.decode(data).map_err(|e| anyhow::anyhow!("{e}"))? else { return Ok(None) };
                let (w, h) = yuv.dimensions();
                let (ys, us, vs) = yuv.strides();
                let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
                let pixels = VideoPixels::I420 {
                    y: packed_plane(yuv.y(), ys, w, h)?,
                    u: packed_plane(yuv.u(), us, cw, ch)?,
                    v: packed_plane(yuv.v(), vs, cw, ch)?,
                };
                Ok(Some(SlotFrame { width: w as u32, height: h as u32, seq, pixels }))
            }
            Self::Av1(dec) => {
                let mut bgra = Vec::new();
                let Some((w, h)) = dec.decode(data, &mut bgra)? else { return Ok(None) };
                Ok(Some(SlotFrame { width: w as u32, height: h as u32, seq, pixels: VideoPixels::Bgra(Arc::new(bgra)) }))
            }
        }
    }
}

fn packed_plane(bytes: &[u8], stride: usize, width: usize, height: usize) -> Result<Arc<Vec<u8>>> {
    if width == 0 || height == 0 || stride < width || bytes.len() / stride < height {
        bail!("invalid H264 plane: {width}x{height}, stride {stride}, {} bytes", bytes.len());
    }
    let mut packed = Vec::with_capacity(width * height);
    for row in bytes.chunks_exact(stride).take(height) {
        packed.extend_from_slice(&row[..width]);
    }
    Ok(Arc::new(packed))
}

fn net_loop(n: NetLoop) {
    let NetLoop {
        mut rtc,
        socket,
        audio_mid: mid,
        video_mids,
        slots,
        offered_ranges,
        data_cid,
        mcp_tx,
        mut pending,
        cmd_rx,
        frame_rx,
        video_rx,
        playback,
        connected,
        remote_speaking,
        video,
        keyframe_wanted,
        share_keyframe_wanted,
        stop,
        recorder,
        relay,
    } = n;
    let relay = std::cell::RefCell::new(relay);
    let relayed_addr = relay.borrow().as_ref().map(|r| r.relayed());
    // Teams slot (1-based) for a video mid, in offer order.
    let slot_of = |m: Mid| video_mids.iter().position(|x| *x == m).map(|i| i + 1);
    let (decode_tx, keyframe_rx) = match spawn_video_decoder(video.clone(), recorder.clone(), slots) {
        Ok((tx, rx)) => (Some(tx), Some(rx)),
        Err(e) => {
            log::warn!("spawning the video decode thread: {e}; received video is not shown");
            (None, None)
        }
    };
    // Mids whose access units the decode thread had no room for: a keyframe
    // is asked for once, when it falls behind.
    let mut decode_behind: std::collections::HashSet<Mid> = Default::default();
    let mut video_writes: u64 = 0;
    let mut video_rx_units: u64 = 0;
    let mut known_ssrcs: std::collections::HashSet<u32> = Default::default();
    let mut next_video_slot: usize = 0;
    // Each answered section's `x-ssrc-range` (audio first, then the video
    // slots): the SFU's actual ssrcs fall inside their section's range (1002
    // in 1001..1100), which tells a camera slot's packets from another's.
    // A call we answered has them from its offer: without, a screen shared
    // in a group call we answered was taken for the first camera's
    // (2026-12-09).
    let mut rx_ranges: Vec<(u32, u32)> = offered_ranges;
    let mut last_talkers: Option<Vec<u32>> = None;
    let talkers_to = recorder.clone();
    // Video SSRCs the SFU is currently sending on. Teams' SFU forwards video
    // at whatever downlink rate the receiver advertises via REMB (its packets
    // carry no transport-cc extension, so str0m can't feed back that way);
    // without REMB it stays at a few hundred kbps and drops frames. Tell it
    // once a second what we can take.
    let mut video_rx_ssrcs: std::collections::HashSet<u32> = Default::default();
    // Most recently observed RTP SSRC per video mid, so PLI targets the live
    // sender rather than an idle/stale SSRC on the same mid.
    let active_video_ssrc: std::cell::RefCell<std::collections::HashMap<Mid, u32>> = Default::default();
    let reset_decoder_mids: std::cell::RefCell<std::collections::HashSet<Mid>> = Default::default();
    let last_pli: std::cell::RefCell<std::collections::HashMap<Mid, Instant>> = Default::default();
    // Per-mid packet vs depacketized-unit counts over a short 2s window for
    // rapid stall detection and PLI recovery.
    let mut recent_video_pkts: std::collections::HashMap<Mid, u32> = Default::default();
    let recent_video_units: std::cell::RefCell<std::collections::HashMap<Mid, u32>> = Default::default();
    let mut stall_checked = Instant::now();
    let mut last_remb = Instant::now();
    // What a frozen picture was (2026-12-02: a camera gave no pictures for
    // three minutes and the log could not say whether its packets had
    // stopped coming or had come and been dropped here). Per slot, the
    // pictures handed over since the last look; per incoming video ssrc,
    // its packets since then with the first and last sequence numbers.
    let video_units: std::cell::RefCell<std::collections::HashMap<usize, u32>> = Default::default();
    let mut video_packets: std::collections::HashMap<u32, (u32, u16, u16)> = Default::default();
    let mut video_looked = Instant::now();
    let local_addr = match socket.local_addr() {
        Ok(a) => a,
        Err(e) => {
            log::warn!("media socket has no local addr: {e}");
            return;
        }
    };
    let mut decoder = match audiopus::coder::Decoder::new(
        audiopus::SampleRate::Hz48000,
        audiopus::Channels::Mono,
    ) {
        Ok(d) => d,
        Err(e) => {
            log::warn!("opus decoder: {e}");
            return;
        }
    };
    let mut pcm = vec![0i16; OPUS_FRAME * 6];
    let mut buf = vec![0u8; 2000];
    let mut pt: Option<Pt> = None;
    // Receive diagnostics: (last log, media packets, decoded samples).
    let rx_stats = std::cell::Cell::new((Instant::now(), 0u32, 0usize));
    // Media control plane channel: messages queue until it opens.
    let mcp_open = std::cell::Cell::new(false);
    let mcp_queue: std::cell::RefCell<Vec<Vec<u8>>> = Default::default();
    let mut mcp_depack = crate::call::mcp::Depacketizer::default();
    let mut remote_hang: u8 = 0;
    // Connectivity diagnostics until the session connects: the datagrams
    // sent to each address (ICE checks, mostly) and heard from each, logged
    // every two seconds, so a session stuck checking says whether the far
    // side's checks reach us at all.
    let checks_out: std::cell::RefCell<std::collections::BTreeMap<std::net::SocketAddr, u32>> = Default::default();
    let mut checks_in: std::collections::BTreeMap<std::net::SocketAddr, u32> = Default::default();
    let checks_since = Instant::now();
    let mut checks_logged = Instant::now();
    let mut checks_done = false;

    // Drain helper: run poll_output until Timeout, honouring the single-mutation
    // invariant. Returns the next deadline.
    let mut drain = |rtc: &mut Rtc,
                     decoder: &mut audiopus::coder::Decoder,
                     pcm: &mut Vec<i16>|
     -> Instant {
        loop {
            match rtc.poll_output() {
                Ok(Output::Timeout(t)) => return t,
                Ok(Output::Transmit(t)) => {
                    match relay.borrow_mut().as_mut().filter(|_| Some(t.source) == relayed_addr) {
                        Some(relay) => relay.send(&socket, t.destination, &t.contents),
                        None => {
                            if let Err(e) = socket.send_to(&t.contents, t.destination) {
                                log::debug!("send_to {}: {e}", t.destination);
                            }
                        }
                    }
                    if !rtc.is_connected() {
                        *checks_out.borrow_mut().entry(t.destination).or_default() += 1;
                    }
                }
                Ok(Output::Event(ev)) => match ev {
                    Event::IceConnectionStateChange(s) => {
                        log::info!("ice: {s:?}");
                        if matches!(s, IceConnectionState::Disconnected) {
                            connected.store(false, Ordering::Relaxed);
                        }
                    }
                    Event::Connected => {
                        log::info!("dtls-srtp connected");
                        connected.store(true, Ordering::Relaxed);
                        // A camera or screen share started before DTLS finished
                        // had its initial IDR dropped; emit a fresh one now.
                        keyframe_wanted.store(true, Ordering::Relaxed);
                        share_keyframe_wanted.store(true, Ordering::Relaxed);
                    }
                    Event::StreamPaused(p) => {
                        if let Some(slot) = slot_of(p.mid) {
                            let active = active_video_ssrc.borrow().get(&p.mid).copied();
                            if p.paused {
                                // An older SSRC went quiet after another SSRC
                                // took over this mid: str0m just reset the
                                // depayloader, so drop the stale stream, reset
                                // our H264 decoder, and request a fresh IDR.
                                if active.is_some_and(|cur| cur != *p.ssrc) {
                                    rtc.direct_api().remove_stream_rx(p.ssrc);
                                    reset_decoder_mids.borrow_mut().insert(p.mid);
                                    log::info!("video slot {slot}: stale ssrc {:?} paused after switch to {:?}; requesting keyframe", p.ssrc, active);
                                    request_video_keyframe(rtc, &active_video_ssrc.borrow(), &mut last_pli.borrow_mut(), p.mid);
                                }
                            } else {
                                log::debug!("video slot {slot}: stream {:?} resumed; requesting keyframe", p.ssrc);
                                request_video_keyframe(rtc, &active_video_ssrc.borrow(), &mut last_pli.borrow_mut(), p.mid);
                            }
                        }
                    }
                    Event::KeyframeRequest(k) => {
                        log::info!("keyframe requested by the SFU: {k:?}");
                        if slots.share.is_some_and(|slot| slot_of(k.mid) == Some(slot)) {
                            share_keyframe_wanted.store(true, Ordering::Relaxed);
                        } else {
                            keyframe_wanted.store(true, Ordering::Relaxed);
                        }
                    }
                    Event::AppSpecificFeedback(fb) => {
                        // Teams' NGC signals video control in-band ("x-message app":
                        // src/csrc/vc). Log what arrives so we can learn the dialect.
                        let text = String::from_utf8_lossy(&fb.payload);
                        log::info!(
                            "x-message from ssrc {:?} media {:?} ({} B): {}",
                            fb.sender_ssrc,
                            fb.media_ssrc,
                            fb.payload.len(),
                            text.chars().take(300).collect::<String>()
                        );
                    }
                    Event::MediaData(d) if matches!(d.params.spec().codec, Codec::H264 | Codec::Av1) => {
                        let Some(slot) = slot_of(d.mid) else { continue };
                        video_rx_units += 1;
                        *video_units.borrow_mut().entry(slot).or_default() += 1;
                        *recent_video_units.borrow_mut().entry(d.mid).or_default() += 1;
                        if video_rx_units % 60 == 1 {
                            log::info!("video rx: {video_rx_units} access units on slot {slot} ({} B)", d.data.len());
                        }
                        let Some(tx) = &decode_tx else { continue };
                        let reset_decoder = reset_decoder_mids.borrow_mut().remove(&d.mid);
                        match tx.try_send(AccessUnit { mid: d.mid, codec: d.params.spec().codec, slot, data: d.data, reset_decoder }) {
                            Ok(()) => {
                                decode_behind.remove(&d.mid);
                            }
                            // Dropped: the pictures after it don't decode
                            // cleanly until the next keyframe.
                            Err(mpsc::TrySendError::Full(_)) => {
                                if decode_behind.insert(d.mid) {
                                    log::info!("video decode behind on slot {slot}: dropping access units, keyframe requested");
                                    request_video_keyframe(rtc, &active_video_ssrc.borrow(), &mut last_pli.borrow_mut(), d.mid);
                                }
                            }
                            Err(mpsc::TrySendError::Disconnected(_)) => {}
                        }
                    }
                    Event::MediaData(d) => {
                        if d.params.spec().codec != Codec::Opus {
                            continue;
                        }
                        let packet = match audiopus::packet::Packet::try_from(&d.data[..]) {
                            Ok(p) => p,
                            Err(_) => continue,
                        };
                        let out = match audiopus::MutSignals::try_from(&mut pcm[..]) {
                            Ok(o) => o,
                            Err(_) => continue,
                        };
                        match decoder.decode(Some(packet), out, false) {
                            Ok(n) => {
                                // Remote activity: energy of what we just decoded,
                                // with a hangover so the indicator doesn't flicker.
                                let sumsq: f32 = pcm[..n].iter().map(|s| { let x = *s as f32 / 32768.0; x * x }).sum();
                                let rms_db = 10.0 * (sumsq / n.max(1) as f32).max(1e-12).log10();
                                if rms_db > SPEECH_DB {
                                    remote_hang = SPEECH_HOLD_FRAMES;
                                } else {
                                    remote_hang = remote_hang.saturating_sub(1);
                                }
                                remote_speaking.store(remote_hang > 0, Ordering::Relaxed);
                                AUDIO_RECEIVED.fetch_add(1, Ordering::Relaxed);
                                let (t, pk, sm) = rx_stats.get();
                                rx_stats.set((t, pk + 1, sm + n));
                                if t.elapsed() >= Duration::from_secs(2) {
                                    log::info!("rx: {} audio pkts, {} samples decoded", pk + 1, sm + n);
                                    rx_stats.set((Instant::now(), 0, 0));
                                }
                                if let Some(r) = &recorder {
                                    r.audio(crate::call::record::Side::Others, &pcm[..n]);
                                }
                                let mut ring = playback.lock().unwrap();
                                for s in &pcm[..n] {
                                    ring.push_back(*s as f32 / 32768.0);
                                }
                                // Cap latency at ~1s of audio.
                                let cap = SAMPLE_RATE as usize;
                                while ring.len() > cap {
                                    ring.pop_front();
                                }
                            }
                            Err(e) => log::debug!("opus decode: {e}"),
                        }
                    }
                    Event::MediaAdded(m) => log::info!("media added: {m:?}"),
                    Event::ChannelOpen(id, label) => {
                        log::info!("data channel open: {label} ({id:?})");
                        if Some(id) == data_cid {
                            mcp_open.set(true);
                            if let Some(mut ch) = rtc.channel(id) {
                                for bytes in mcp_queue.borrow_mut().drain(..) {
                                    if let Err(e) = ch.write(true, &bytes) {
                                        log::warn!("mcp write: {e}");
                                    }
                                }
                            }
                            let _ = mcp_tx.send(McpEvent::Open);
                        }
                    }
                    Event::ChannelClose(id) => {
                        log::info!("data channel closed ({id:?})");
                        if Some(id) == data_cid {
                            mcp_open.set(false);
                            let _ = mcp_tx.send(McpEvent::Closed);
                        }
                    }
                    Event::ChannelData(d) if Some(d.id) == data_cid => {
                        if let Some((data_id, payload)) = mcp_depack.push(&d.data) {
                            if data_id == crate::call::mcp::MCP_DATA_ID {
                                match crate::call::mcp::parse_mcp(&payload) {
                                    Some(msgs) => {
                                        log::info!("mcp <- {}", serde_json::Value::Array(msgs.clone()));
                                        let _ = mcp_tx.send(McpEvent::Messages(msgs));
                                    }
                                    None => log::warn!("mcp: undecodable payload ({} B)", payload.len()),
                                }
                            } else {
                                log::debug!("data channel: data id {data_id}, {} B", payload.len());
                            }
                        }
                    }
                    _ => {}
                },
                Err(e) => {
                    log::warn!("rtc poll_output: {e}");
                    return Instant::now() + Duration::from_millis(100);
                }
            }
        }
    };

    let mut deadline = drain(&mut rtc, &mut decoder, &mut pcm);
    while !stop.load(Ordering::Relaxed) && rtc.is_alive() {
        if last_remb.elapsed() >= Duration::from_secs(1) && !video_rx_ssrcs.is_empty() {
            last_remb = Instant::now();
            for ssrc in &video_rx_ssrcs {
                if let Some(rx) = rtc.direct_api().stream_rx(&(*ssrc).into()) {
                    rx.request_remb(REMB_BITRATE);
                }
            }
        }
        if stall_checked.elapsed() >= Duration::from_secs(2) {
            stall_checked = Instant::now();
            let units_now = recent_video_units.borrow();
            let mut stalled_mids = Vec::new();
            for (&m, &pkts) in &recent_video_pkts {
                if pkts > 0 && units_now.get(&m).copied().unwrap_or(0) == 0 {
                    stalled_mids.push(m);
                }
            }
            drop(units_now);
            for m in stalled_mids {
                if request_video_keyframe(&mut rtc, &active_video_ssrc.borrow(), &mut last_pli.borrow_mut(), m) {
                    log::debug!("video packets arrived on {m:?} without a decoded picture in 2s; keyframe requested");
                }
            }
            recent_video_pkts.clear();
            recent_video_units.borrow_mut().clear();
            deadline = drain(&mut rtc, &mut decoder, &mut pcm);
        }
        if video_looked.elapsed() >= Duration::from_secs(10) {
            video_looked = Instant::now();
            let mut stalled_slots = Vec::new();
            video_units.borrow_mut().retain(|slot, units| {
                let had = std::mem::take(units);
                if had > 0 {
                    return true;
                }
                let active_ssrc = video_mids.get(slot.saturating_sub(1)).and_then(|m| active_video_ssrc.borrow().get(m).copied());
                // The slot's packets: its ssrcs are in its answered range or its active SSRC.
                let came: Vec<String> = video_packets
                    .iter()
                    .filter(|(ssrc, _)| {
                        rx_ranges.get(*slot).is_some_and(|(lo, hi)| (*lo..=*hi).contains(*ssrc))
                            || active_ssrc == Some(**ssrc)
                    })
                    .map(|(ssrc, (packets, first, last))| format!("{packets} on ssrc {ssrc} (seq {first} to {last})"))
                    .collect();
                if came.is_empty() {
                    // Nothing was sent: said once, until pictures come again.
                    log::info!("video stalled on slot {slot}: no pictures in 10s and no packets came for it");
                    false
                } else {
                    log::warn!("video stalled on slot {slot}: no pictures in 10s though packets came: {}; requesting keyframe", came.join(", "));
                    stalled_slots.push(*slot);
                    true
                }
            });
            for slot in stalled_slots {
                if let Some(&m) = video_mids.get(slot.saturating_sub(1)) {
                    request_video_keyframe(&mut rtc, &active_video_ssrc.borrow(), &mut last_pli.borrow_mut(), m);
                }
            }
            video_packets.clear();
        }
        // Commands (answer / stop).
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                Cmd::Stop => return,
                Cmd::Mcp(bytes) => {
                    if mcp_open.get() {
                        match data_cid.and_then(|cid| rtc.channel(cid)) {
                            Some(mut ch) => {
                                if let Err(e) = ch.write(true, &bytes) {
                                    log::warn!("mcp write: {e}");
                                }
                            }
                            None => log::warn!("mcp: channel unavailable"),
                        }
                    } else {
                        mcp_queue.borrow_mut().push(bytes);
                    }
                }
                Cmd::Offer { sdp: text, ranges, reply } => {
                    let was_receiving: Vec<bool> = video_mids.iter().map(|&m| rtc.media(m).is_some_and(|media| media.direction().is_receiving())).collect();
                    let answered = SdpOffer::from_sdp_string(&text)
                        .context("the peer's new offer")
                        .and_then(|offer| rtc.sdp_api().accept_offer(offer).context("answering the peer's new offer"))
                        .map(|answer| answer.to_sdp_string());
                    if answered.is_ok() {
                        let declared = expect_peer_streams(&mut rtc, &text, mid, &video_mids);
                        if declared > 0 {
                            log::info!("rx streams: {declared} of the peer's new offer declared");
                        }
                        merge_rx_ranges(&mut rx_ranges, &ranges, &text);
                        clear_non_receiving_video(&rtc, &video_mids, slots, &video);
                        keyframe_wanted.store(true, Ordering::Relaxed);
                        share_keyframe_wanted.store(true, Ordering::Relaxed);
                        for (i, &m) in video_mids.iter().enumerate() {
                            let now_receiving = rtc.media(m).is_some_and(|media| media.direction().is_receiving());
                            if now_receiving && !was_receiving[i] {
                                reset_decoder_mids.borrow_mut().insert(m);
                                request_video_keyframe(&mut rtc, &active_video_ssrc.borrow(), &mut last_pli.borrow_mut(), m);
                            }
                        }
                    }
                    // An offer of ours still out is void now.
                    pending = None;
                    let _ = reply.send(answered);
                    deadline = drain(&mut rtc, &mut decoder, &mut pcm);
                }
                Cmd::Reoffer { camera, share, reply } => {
                    let change = video_change(&mut rtc, &video_mids, slots, camera, share);
                    let made = change.apply().map(|(offer, awaited)| {
                        pending = Some(awaited);
                        offer.to_sdp_string()
                    });
                    let _ = reply.send(made);
                }
                Cmd::Answer { sdp: text, ranges } => {
                    let answer = match SdpAnswer::from_sdp_string(&text) {
                        Ok(a) => a,
                        Err(e) => {
                            log::warn!("answer SDP rejected by str0m: {e}");
                            continue;
                        }
                    };
                    let Some(p) = pending.take() else {
                        log::warn!("answer arrived with no pending offer");
                        continue;
                    };
                    let was_receiving: Vec<bool> = video_mids.iter().map(|&m| rtc.media(m).is_some_and(|media| media.direction().is_receiving())).collect();
                    match rtc.sdp_api().accept_answer(p, answer) {
                        Ok(()) => log::info!("answer accepted"),
                        Err(e) => log::warn!("accept_answer: {e}"),
                    }
                    // Declare primary + RTX pairs so NACK/RTX stay enabled on
                    // video streams instead of registering RTX SSRCs as primary.
                    let declared = expect_peer_streams(&mut rtc, &text, mid, &video_mids);
                    let known = text.lines().filter(|l| l.starts_with("a=ssrc:") || l.starts_with("a=ssrc-group:FID ")).count();
                    let sections = text.lines().filter(|l| l.starts_with("m=")).count();
                    log::info!("rx streams: {known} ssrc/fid lines across {sections} sections, {declared} newly declared");
                    merge_rx_ranges(&mut rx_ranges, &ranges, &text);
                    log::info!("rx ssrc ranges by section: {rx_ranges:?}");
                    clear_non_receiving_video(&rtc, &video_mids, slots, &video);
                    keyframe_wanted.store(true, Ordering::Relaxed);
                    share_keyframe_wanted.store(true, Ordering::Relaxed);
                    for (i, &m) in video_mids.iter().enumerate() {
                        let now_receiving = rtc.media(m).is_some_and(|media| media.direction().is_receiving());
                        if now_receiving && !was_receiving[i] {
                            reset_decoder_mids.borrow_mut().insert(m);
                            request_video_keyframe(&mut rtc, &active_video_ssrc.borrow(), &mut last_pli.borrow_mut(), m);
                        }
                    }
                    // Belt and braces: also feed the relay candidates explicitly.
                    for line in text.lines().filter_map(|l| l.strip_prefix("a=")) {
                        if line.starts_with("candidate:") {
                            match Candidate::from_sdp_string(line) {
                                Ok(c) => rtc.add_remote_candidate(c),
                                Err(e) => log::debug!("remote candidate skipped: {e}"),
                            }
                        }
                    }
                    deadline = drain(&mut rtc, &mut decoder, &mut pcm);
                }
            }
        }
        // Outgoing mic frames.
        while let Ok(f) = frame_rx.try_recv() {
            if !rtc.is_connected() {
                continue;
            }
            let Some(writer) = rtc.writer(mid) else { continue };
            if pt.is_none() {
                pt = writer
                    .payload_params()
                    .find(|p| p.spec().codec == Codec::Opus)
                    .map(|p| p.pt())
                    .or_else(|| Some(Pt::from(OPUS_PT)));
            }
            let Some(p) = pt else { continue };
            let rtp_time = MediaTime::new(u64::from(f.rtp_ts), Frequency::FORTY_EIGHT_KHZ);
            match writer.write(p, Instant::now(), rtp_time, f.data) {
                Ok(()) => {
                    AUDIO_SENT.fetch_add(1, Ordering::Relaxed);
                }
                Err(e) => log::debug!("writer.write: {e}"),
            }
            deadline = drain(&mut rtc, &mut decoder, &mut pcm);
        }
        // Outgoing video (camera / screen) frames.
        while let Ok(f) = video_rx.try_recv() {
            if !rtc.is_connected() {
                continue;
            }
            let Some(m) = video_mids.get(f.slot.saturating_sub(1)).copied() else { continue };
            let Some(writer) = rtc.writer(m) else { continue };
            // The payload type Teams answers with and wants ours on (its
            // answer asks for constrained baseline there, packetization-mode
            // 1: what the encoders produce). A caller's offer may number it
            // otherwise: then the kind that matches, else any H264.
            let Some(pt) = writer
                .payload_params()
                .filter(|p| p.spec().codec == Codec::H264)
                .find(|p| p.pt() == Pt::from(H264_PT))
                .or_else(|| {
                    writer.payload_params().filter(|p| p.spec().codec == Codec::H264).find(|p| {
                        p.spec().format.packetization_mode == Some(1) && p.spec().format.profile_level_id == Some(0x42e01f)
                    })
                })
                .or_else(|| writer.payload_params().find(|p| p.spec().codec == Codec::H264))
                .map(|p| p.pt())
            else {
                continue;
            };
            let rtp_time = MediaTime::new(u64::from(f.rtp_ts), Frequency::NINETY_KHZ);
            match writer.write(pt, Instant::now(), rtp_time, f.data) {
                Ok(()) => video_writes += 1,
                Err(e) => log::debug!("video write: {e}"),
            }
            if video_writes % 60 == 1 {
                log::info!("video: {video_writes} access units written (pt {pt:?})");
            }
            deadline = drain(&mut rtc, &mut decoder, &mut pcm);
        }
        // Streams the decode thread couldn't decode: a keyframe for each.
        while let Some(m) = keyframe_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            request_video_keyframe(&mut rtc, &active_video_ssrc.borrow(), &mut last_pli.borrow_mut(), m);
            deadline = drain(&mut rtc, &mut decoder, &mut pcm);
        }
        // Network input or timeout.
        let now = Instant::now();
        let wait = deadline.saturating_duration_since(now).min(Duration::from_millis(20));
        let _ = socket.set_read_timeout(Some(wait.max(Duration::from_millis(1))));
        if !checks_done {
            let connected_now = rtc.is_connected();
            if connected_now || checks_logged.elapsed() >= Duration::from_secs(2) {
                let out = checks_out.borrow();
                log::info!(
                    "ice {} {:.1}s: sent {:?}, heard from {:?}",
                    if connected_now { "connected after" } else { "still checking at" },
                    checks_since.elapsed().as_secs_f32(),
                    *out,
                    checks_in
                );
                checks_logged = Instant::now();
                checks_done = connected_now;
            }
        }
        if let Some(relay) = relay.borrow_mut().as_mut() {
            relay.tick(&socket);
        }
        match socket.recv_from(&mut buf) {
            Ok((n, source)) => {
                if !checks_done {
                    *checks_in.entry(source).or_default() += 1;
                }
                // What the relay forwards is a peer's, arriving at our
                // relayed address; the relay's own answers are its own.
                let (n, source, destination) = match relay.borrow_mut().as_mut().map(|r| r.recv(&socket, source, &buf[..n])) {
                    Some(crate::call::turn::Received::Peer { from, data }) if data.len() <= buf.len() => {
                        buf[..data.len()].copy_from_slice(&data);
                        (data.len(), from, relayed_addr.unwrap_or(local_addr))
                    }
                    Some(crate::call::turn::Received::Peer { .. }) | Some(crate::call::turn::Received::Handled) => continue,
                    Some(crate::call::turn::Received::NotOurs) | None => (n, source, local_addr),
                };
                // Teams' SFU sends media on SSRCs it never declared (the answer's
                // x-ssrc-range is not what it uses, e.g. 1002 for video) and
                // without the `mid` header extension, so str0m would drop the
                // packets on the floor. Peek the cleartext RTP header and declare
                // unknown SSRCs on the mid their payload type implies: Opus →
                // audio; H264 → the video slot whose answered ssrc range holds
                // it, else the next free one. RTX for a Teams stream is that
                // SSRC + 50.
                if n >= 12 && buf[0] >> 6 == 2 {
                    let pt = buf[1] & 0x7f;
                    let is_rtcp = (200..=207).contains(&buf[1]);
                    // The payload type's codec as negotiated: the SFU
                    // answers our numbers, a caller's or the mixer's offer
                    // brings its own (Opus at 102 after an escalation).
                    let codec = (!is_rtcp)
                        .then(|| rtc.codec_config().params().iter().find(|p| p.pt() == Pt::from(pt)).map(|p| p.spec().codec))
                        .flatten();
                    // Only Opus names talkers. Interleaved video packets
                    // carry different sources and used to log a change
                    // twice per picture. The RTP count is four bits.
                    let cc = usize::from(buf[0] & 0x0f);
                    if codec == Some(Codec::Opus) && n >= 12 + 4 * cc {
                        let mut sources = [0; 15];
                        let talkers = &mut sources[..cc];
                        for (dst, bytes) in talkers.iter_mut().zip(buf[12..n].as_chunks::<4>().0) {
                            *dst = u32::from_be_bytes(*bytes);
                        }
                        if last_talkers.as_deref() != Some(talkers) {
                            log::info!("rtp csrc (pt {pt}): {talkers:?}");
                            if let Some(recorder) = &talkers_to {
                                recorder.talkers(talkers);
                            }
                            last_talkers = Some(talkers.to_vec());
                        }
                    }
                    if matches!(codec, Some(Codec::Opus) | Some(Codec::H264) | Some(Codec::Av1)) {
                        let is_video = codec != Some(Codec::Opus);
                        let ssrc = u32::from_be_bytes([buf[8], buf[9], buf[10], buf[11]]);
                        let mut video_mid = is_video
                            .then(|| rtc.direct_api().stream_rx(&ssrc.into()).map(|rx| rx.mid()))
                            .flatten();
                        if !known_ssrcs.contains(&ssrc) && rtc.direct_api().stream_rx(&ssrc.into()).is_none() {
                            let target = if !is_video {
                                Some(mid)
                            } else {
                                let in_range = rx_ranges.iter().enumerate().skip(1).find(|(_, (lo, hi))| (*lo..=*hi).contains(&ssrc)).map(|(i, _)| i - 1);
                                let slot = in_range.unwrap_or_else(|| {
                                    if !slots.for_meeting() {
                                        // On a 1:1 call, a peer camera SSRC rotation must stay on the
                                        // receiving camera mid rather than spilling into REMOTE_SHARE
                                        // or getting permanently blackholed past video_mids.len().
                                        let receiving = video_mids
                                            .iter()
                                            .position(|&m| rtc.media(m).is_some_and(|media| media.direction().is_receiving()));
                                        let chosen = receiving.unwrap_or(0);
                                        log::info!("incoming video ssrc {ssrc} is in no answered range; taking receiving slot {}", chosen + 1);
                                        chosen
                                    } else {
                                        let slot = next_video_slot;
                                        next_video_slot += 1;
                                        log::info!("incoming video ssrc {ssrc} is in no answered range; taking slot {}", slot + 1);
                                        slot
                                    }
                                });
                                video_mids.get(slot).copied()
                            };
                            if let Some(target) = target {
                                let rtx = if is_video { Some((ssrc + 50).into()) } else { None };
                                rtc.direct_api().expect_stream_rx(ssrc.into(), rtx, target, None);
                                log::info!("mapped incoming ssrc {ssrc} (pt {pt}) to mid {target:?}");
                                if is_video {
                                    video_mid = Some(target);
                                }
                            }
                            known_ssrcs.insert(ssrc);
                        }
                        if is_video {
                            video_rx_ssrcs.insert(ssrc);
                            let seq = u16::from_be_bytes([buf[2], buf[3]]);
                            let counted = video_packets.entry(ssrc).or_insert((0, seq, seq));
                            counted.0 += 1;
                            counted.2 = seq;
                            if let Some(target) = video_mid {
                                *recent_video_pkts.entry(target).or_default() += 1;
                                let switched = active_video_ssrc.borrow_mut().insert(target, ssrc) != Some(ssrc);
                                if switched {
                                    reset_decoder_mids.borrow_mut().insert(target);
                                    request_video_keyframe(&mut rtc, &active_video_ssrc.borrow(), &mut last_pli.borrow_mut(), target);
                                }
                            }
                        }
                    }
                }
                let recv = Receive {
                    proto: str0m::net::Protocol::Udp,
                    source,
                    destination,
                    contents: match (&buf[..n]).try_into() {
                        Ok(c) => c,
                        Err(_) => continue,
                    },
                };
                if let Err(e) = rtc.handle_input(Input::Receive(Instant::now(), recv)) {
                    log::debug!("handle_input: {e}");
                }
                deadline = drain(&mut rtc, &mut decoder, &mut pcm);
            }
            Err(e) if passing(e.kind()) => {
                if Instant::now() >= deadline {
                    if let Err(e) = rtc.handle_input(Input::Timeout(Instant::now())) {
                        log::debug!("timeout input: {e}");
                    }
                    deadline = drain(&mut rtc, &mut decoder, &mut pcm);
                }
            }
            Err(e) => {
                log::warn!("media socket recv: {e}");
                break;
            }
        }
    }
    if let Some(relay) = relay.borrow_mut().as_mut() {
        relay.release(&socket);
    }
    log::info!("media net loop ended");
}

/// Pick the device with `id` (from [`list_devices`]) or fall back to the default.
fn find_device(host: &cpal::Host, input: bool, id: Option<&str>) -> Option<cpal::Device> {
    if let Some(id) = id {
        let devs: Vec<cpal::Device> = if input {
            host.input_devices().ok()?.collect()
        } else {
            host.output_devices().ok()?.collect()
        };
        if let Some(d) = devs
            .into_iter()
            .find(|d| d.id().ok().is_some_and(|x| x.id() == id))
        {
            return Some(d);
        }
        log::warn!("audio device {id} not found; using the default");
    }
    if input {
        host.default_input_device()
    } else {
        host.default_output_device()
    }
}

/// Open a capture stream on `dev`; raw interleaved f32 blocks go to `raw_tx`.
/// Returns the stream (keep it alive) plus its sample rate and channel count.
fn open_capture(
    dev: &cpal::Device,
    raw_tx: mpsc::Sender<Vec<f32>>,
) -> Result<(cpal::Stream, u32, usize)> {
    let cfg = pick_config(dev, true)?;
    let channels = cfg.channels() as usize;
    let rate = cfg.sample_rate();
    log::info!(
        "mic: {} ({} ch, {} Hz, {:?})",
        dev,
        channels,
        rate,
        cfg.sample_format()
    );
    let stream = match cfg.sample_format() {
        cpal::SampleFormat::F32 => dev.build_input_stream(
            cfg.config(),
            move |data: &[f32], _| {
                let _ = raw_tx.send(data.to_vec());
            },
            |e| log::warn!("input stream: {e}"),
            None,
        ),
        cpal::SampleFormat::I16 => dev.build_input_stream(
            cfg.config(),
            move |data: &[i16], _| {
                let _ = raw_tx.send(data.iter().map(|s| *s as f32 / 32768.0).collect());
            },
            |e| log::warn!("input stream: {e}"),
            None,
        ),
        other => bail!("unsupported mic sample format {other:?}"),
    }
    .context("building input stream")?;
    stream.play().context("starting input stream")?;
    Ok((stream, rate, channels))
}

/// Open a playback stream on `dev` that drains the 48 kHz mono `ring`.
fn open_playback(dev: &cpal::Device, ring: Arc<Mutex<VecDeque<f32>>>, render_hot: Arc<AtomicU32>, apm: Option<Render>) -> Result<cpal::Stream> {
    let cfg = pick_config(dev, false)?;
    let channels = cfg.channels() as usize;
    let rate = cfg.sample_rate();
    log::info!(
        "speaker: {} ({} ch, {} Hz, {:?})",
        dev,
        channels,
        rate,
        cfg.sample_format()
    );
    let mut resampler = Resampler::new(SAMPLE_RATE, rate)?;
    let mut pending: VecDeque<f32> = VecDeque::new();
    let stream = dev
        .build_output_stream(
            cfg.config(),
            move |out: &mut [f32], _| {
                let frames = out.len() / channels.max(1);
                while pending.len() < frames {
                    let mut chunk: [f32; DENOISE_FRAME] = {
                        let mut r = ring.lock().unwrap();
                        std::array::from_fn(|_| r.pop_front().unwrap_or(0.0))
                    };
                    // What's about to be played is the echo canceller's
                    // reference (48 kHz mono, before device resampling),
                    // given to it here, in playback's own time: a queue the
                    // mic side drained at its pace drifted against what the
                    // speaker was really playing, and the leftovers passed
                    // for speech whenever someone else talked.
                    if let Some(apm) = &apm {
                        Aec::render(apm, &mut chunk);
                    }
                    // Sound going out keeps the speaker "hot" for half a
                    // second: only then can the mic be hearing an echo.
                    let energy: f32 = chunk.iter().map(|x| x * x).sum::<f32>() / DENOISE_FRAME as f32;
                    if energy > RENDER_HOT_ENERGY {
                        render_hot.store(RENDER_HOT_FRAMES, Ordering::Relaxed);
                    } else {
                        let n = render_hot.load(Ordering::Relaxed);
                        render_hot.store(n.saturating_sub(1), Ordering::Relaxed);
                    }
                    for s in resampler.process(&chunk) {
                        pending.push_back(s);
                    }
                }
                for f in 0..frames {
                    let s = pending.pop_front().unwrap_or(0.0);
                    for c in 0..channels {
                        out[f * channels + c] = s;
                    }
                }
            },
            |e| log::warn!("output stream: {e}"),
            None,
        )
        .context("building output stream")?;
    stream.play().context("starting output stream")?;
    Ok(stream)
}

/// Capture + denoise + encode, and playback. Owns the cpal streams.
/// Everything the audio thread needs to (re)open its streams.
struct AudioStreams {
    _out: Option<cpal::Stream>,
    _in: Option<cpal::Stream>,
    _tone: Option<ToneStop>,
}

/// Ends a tone's thread when the streams it belongs to are dropped.
struct ToneStop(Arc<AtomicBool>);

impl Drop for ToneStop {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// What the audio threads share with the session: frames out, sound to
/// play, the mic's state for the UI, and the RTP clock (one across the
/// encode threads, so a device switch doesn't jump the send timeline).
#[derive(Clone)]
struct AudioShared {
    frame_tx: mpsc::Sender<Frame>,
    playback: Arc<Mutex<VecDeque<f32>>>,
    /// Frames (10 ms) of recent speaker sound still counting: while
    /// above zero the speaker is playing something an echo could be of.
    render_hot: Arc<AtomicU32>,
    muted: Arc<AtomicBool>,
    speaking: Arc<AtomicBool>,
    level: Arc<AtomicU32>,
    stop: Arc<AtomicBool>,
    rtp_ts: Arc<AtomicU32>,
    recorder: Option<crate::call::record::Recorder>,
}

/// Capture on `mic_device`, feeding a fresh encode thread.
fn open_microphone(host: &cpal::Host, mic_device: Option<&str>, shared: &AudioShared, apm: Option<Capture>) -> Result<cpal::Stream> {
    let dev = find_device(host, true, mic_device).context("no input device")?;
    let (raw_tx, raw_rx) = mpsc::channel::<Vec<f32>>();
    let (stream, rate, channels) = open_capture(&dev, raw_tx)?;
    let shared = shared.clone();
    std::thread::Builder::new()
        .name("teams-media-encode".into())
        .spawn(move || {
            run_real_time("teams-media-encode");
            if let Err(e) = encode_loop(raw_rx, rate, channels, shared, apm) {
                log::warn!("encode loop ended: {e:#}");
            }
        })
        .context("spawning encode thread")?;
    Ok(stream)
}

/// Open playback on `speaker` and, unless the mic source is silence, capture
/// on `mic` feeding a fresh encode thread. Dropping the result closes the
/// capture stream, which ends that encode thread (its channel disconnects).
fn open_audio_streams(host: &cpal::Host, mic: MicSource, mic_device: Option<&str>, speaker_device: Option<&str>, shared: &AudioShared) -> Result<AudioStreams> {
    // The echo canceller, shared by playback (its render side) and the mic
    // chain (its capture side).
    let (render, capture) = match Aec::processor() {
        Ok((render, capture)) => (Some(render), Some(capture)),
        Err(e) => {
            log::warn!("echo cancellation unavailable: {e}; speaker audio may echo back");
            (None, None)
        }
    };
    let out = match find_device(host, false, speaker_device) {
        // A speaker that will not open leaves the call without sound to
        // hear, not without a microphone too: the whole audio loop ended
        // on it, and nothing was sent (a build server's ALSA names a
        // device it cannot open; first native answer, 2026-12-04).
        Some(dev) => match open_playback(&dev, shared.playback.clone(), shared.render_hot.clone(), render) {
            Ok(stream) => Some(stream),
            Err(e) => {
                log::warn!("the speaker could not be opened ({e:#}); the call goes on with no playback");
                None
            }
        },
        None => {
            log::warn!("no output device; no playback");
            None
        }
    };
    let input = if mic == MicSource::Default {
        // Nor does a microphone that will not open take the sound with it,
        // or the loop that would open the next one picked.
        match open_microphone(host, mic_device, shared, capture.filter(|_| out.is_some())) {
            Ok(stream) => Some(stream),
            Err(e) => {
                log::warn!("the microphone could not be opened ({e:#}); the call goes on without one");
                None
            }
        }
    } else {
        None
    };
    let tone = if mic == MicSource::Tone {
        let over = Arc::new(AtomicBool::new(false));
        let (shared, stop) = (shared.clone(), over.clone());
        std::thread::Builder::new()
            .name("teams-media-tone".into())
            .spawn(move || {
                if let Err(e) = tone_loop(shared, stop) {
                    log::warn!("tone loop ended: {e:#}");
                }
            })
            .context("spawning tone thread")?;
        Some(ToneStop(over))
    } else {
        None
    };
    Ok(AudioStreams { _out: out, _in: input, _tone: tone })
}

/// Request a PLI keyframe for `mid`, targeting its live incoming video SSRC
/// directly (so multi-SSRC sections never send PLI to an idle or stale SSRC),
/// rate-limited per mid. Returns true when a request was queued.
fn request_video_keyframe(
    rtc: &mut Rtc,
    active_video_ssrc: &std::collections::HashMap<Mid, u32>,
    last_pli: &mut std::collections::HashMap<Mid, Instant>,
    mid: Mid,
) -> bool {
    if !rtc.media(mid).is_some_and(|media| media.direction().is_receiving()) {
        return false;
    }
    if last_pli.get(&mid).is_some_and(|t| t.elapsed() < KEYFRAME_PLI_COOLDOWN) {
        return false;
    }
    let queued = if let Some(&ssrc) = active_video_ssrc.get(&mid) {
        if let Some(rx) = rtc.direct_api().stream_rx(&ssrc.into()) {
            rx.request_keyframe(KeyframeRequestKind::Pli);
            true
        } else {
            false
        }
    } else {
        false
    };
    let queued = queued || rtc.writer(mid).is_some_and(|mut w| w.request_keyframe(None, KeyframeRequestKind::Pli).is_ok());
    if queued {
        last_pli.insert(mid, Instant::now());
    }
    queued
}

/// Drop cached remote frames for any video section whose negotiated direction
/// stopped receiving (for example when a 1:1 peer turns their camera off via
/// renegotiation), so the UI switches back to their avatar instead of showing
/// a frozen last frame.
fn clear_non_receiving_video(rtc: &Rtc, video_mids: &[Mid], slots: VideoSlots, video: &Arc<Mutex<VideoState>>) {
    let mut gone = Vec::new();
    for (i, &m) in video_mids.iter().enumerate() {
        if rtc.media(m).is_some_and(|media| !media.direction().is_receiving()) {
            gone.push(slots.frame_key(i + 1));
        }
    }
    if !gone.is_empty() {
        if let Ok(mut v) = video.lock() {
            for key in gone {
                v.remove(key);
            }
        }
    }
}

/// Merge newly negotiated per-section SSRC ranges (from `a=x-ssrc-range`,
/// `a=ssrc:`, and `a=ssrc-group:FID`) into `current` without wiping valid
/// ranges when a peer answer omits SSRC lines.
fn merge_rx_ranges(current: &mut Vec<(u32, u32)>, incoming: &[(u32, u32)], description: &str) {
    let mut from_desc: Vec<(u32, u32)> = Vec::new();
    for line in description.lines() {
        if line.starts_with("m=") {
            from_desc.push((u32::MAX, 0));
            continue;
        }
        let Some(range) = from_desc.last_mut() else { continue };
        if let Some(pair) = line.strip_prefix("a=ssrc-group:FID ") {
            for ssrc in pair.split_whitespace().filter_map(|n| n.parse::<u32>().ok()) {
                range.0 = range.0.min(ssrc);
                range.1 = range.1.max(ssrc);
            }
        } else if let Some(ssrc) = line.strip_prefix("a=ssrc:").and_then(|l| l.split_whitespace().next()?.parse::<u32>().ok()) {
            range.0 = range.0.min(ssrc);
            range.1 = range.1.max(ssrc);
        }
    }
    let sections = current.len().max(incoming.len()).max(from_desc.len());
    if current.len() < sections {
        current.resize(sections, (u32::MAX, 0));
    }
    for (i, slot) in current.iter_mut().enumerate().take(sections) {
        let mut merged = (u32::MAX, 0u32);
        for candidate in [incoming.get(i).copied(), from_desc.get(i).copied()].into_iter().flatten() {
            if candidate.0 <= candidate.1 {
                merged.0 = merged.0.min(candidate.0);
                merged.1 = merged.1.max(candidate.1);
            }
        }
        if merged.0 <= merged.1 {
            *slot = merged;
        }
    }
}

/// Tell the engine which section each stream the peer's description names
/// belongs to (`a=ssrc:` lines and `a=ssrc-group:FID` pairs), by the section's
/// place: the audio's first, then the video sections in order. The engine
/// places a packet by its ssrc where it knows it, else by the section the
/// packet names; a peer's packets name the wire's sections, which in a call
/// we placed are not the engine's. Returns how many streams were new or
/// upgraded with an RTX pairing.
fn expect_peer_streams(rtc: &mut Rtc, description: &str, audio: Mid, videos: &[Mid]) -> usize {
    type SectionStreams = (Vec<u32>, Vec<(u32, u32)>);
    let mut sections: Vec<SectionStreams> = Vec::new();
    for line in description.lines() {
        if line.starts_with("m=") {
            sections.push((Vec::new(), Vec::new()));
            continue;
        }
        let Some((ssrcs, pairs)) = sections.last_mut() else { continue };
        if let Some(pair) = line.strip_prefix("a=ssrc-group:FID ") {
            let named: Vec<u32> = pair.split_whitespace().filter_map(|n| n.parse().ok()).collect();
            if let [main, resend] = named[..] {
                pairs.push((main, resend));
                if !ssrcs.contains(&main) {
                    ssrcs.push(main);
                }
            }
        } else if let Some(ssrc) = line.strip_prefix("a=ssrc:").and_then(|l| l.split_whitespace().next()?.parse::<u32>().ok()) {
            if !ssrcs.contains(&ssrc) {
                ssrcs.push(ssrc);
            }
        }
    }
    let mut declared = 0;
    for (place, (ssrcs, pairs)) in sections.iter().enumerate() {
        let Some(mid) = (if place == 0 { Some(audio) } else { videos.get(place - 1).copied() }) else { continue };
        for ssrc in ssrcs.iter().filter(|ssrc| !pairs.iter().any(|(_, resend)| resend == *ssrc)) {
            let resend = pairs.iter().find(|(main, _)| main == ssrc).map(|(_, resend)| (*resend).into());
            let needs_rtx_upgrade = resend.is_some()
                && rtc.direct_api().stream_rx(&(*ssrc).into()).is_some_and(|rx| rx.rtx().is_none());
            if needs_rtx_upgrade {
                rtc.direct_api().remove_stream_rx((*ssrc).into());
            }
            if rtc.direct_api().stream_rx(&(*ssrc).into()).is_none() {
                rtc.direct_api().expect_stream_rx((*ssrc).into(), resend, mid, None);
                declared += 1;
            }
        }
    }
    declared
}

/// The tone's next 20 ms, going on from `phase`.
fn tone_frame(phase: &mut f32) -> Vec<i16> {
    let step = std::f32::consts::TAU * 440.0 / SAMPLE_RATE as f32;
    (0..OPUS_FRAME)
        .map(|_| {
            *phase = (*phase + step) % std::f32::consts::TAU;
            (phase.sin() * 0.25 * 32767.0) as i16
        })
        .collect()
}

/// [`MicSource::Tone`]: a 440 Hz tone at a quarter of full scale, a 20 ms
/// frame every 20 ms by the clock, encoded with no silence suppression.
fn tone_loop(shared: AudioShared, over: Arc<AtomicBool>) -> Result<()> {
    let AudioShared { frame_tx, muted, stop, rtp_ts: rtp_ts_shared, .. } = shared;
    let mut encoder = audiopus::coder::Encoder::new(audiopus::SampleRate::Hz48000, audiopus::Channels::Mono, audiopus::Application::Voip).context("opus encoder")?;
    encoder.set_bitrate(audiopus::Bitrate::BitsPerSecond(32_000)).context("opus bitrate")?;
    let (started, mut sent, mut phase) = (Instant::now(), 0u32, 0f32);
    let mut opus_out = vec![0u8; 1500];
    while !stop.load(Ordering::Relaxed) && !over.load(Ordering::Relaxed) {
        let due = started + Duration::from_millis(20) * sent;
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        sent += 1;
        let frame = tone_frame(&mut phase);
        let ts = rtp_ts_shared.fetch_add(OPUS_FRAME as u32, Ordering::Relaxed);
        if muted.load(Ordering::Relaxed) {
            continue;
        }
        let n = encoder.encode(&frame, &mut opus_out).context("opus encode")?;
        if frame_tx.send(Frame { rtp_ts: ts, data: opus_out[..n].to_vec() }).is_err() {
            break;
        }
    }
    Ok(())
}

fn audio_loop(opts: MediaOptions, shared: AudioShared, devices_rx: mpsc::Receiver<(Option<String>, Option<String>)>) -> Result<()> {
    let host = cpal::default_host();
    let mut streams = open_audio_streams(&host, opts.mic, opts.mic_device.as_deref(), opts.speaker_device.as_deref(), &shared)?;

    // RustMedia owns the only sender. Dropping it wakes this thread even
    // when there are no device changes for the entire call.
    while let Ok((mic_device, speaker_device)) = devices_rx.recv() {
        if shared.stop.load(Ordering::Relaxed) {
            break;
        }
        // Close first: the same device can't be opened twice, and the
        // old encode thread must be gone before the new one starts.
        drop(streams);
        streams = AudioStreams { _out: None, _in: None, _tone: None };
        match open_audio_streams(&host, opts.mic, mic_device.as_deref(), speaker_device.as_deref(), &shared) {
            Ok(s) => {
                log::info!("audio devices switched: mic={mic_device:?} speaker={speaker_device:?}");
                streams = s;
            }
            Err(e) => log::warn!("switching audio devices failed ({e:#}); audio is off until the next switch"),
        }
    }
    drop(streams);
    Ok(())
}

enum Denoiser {
    Muted,
    Warmup,
    Running(Box<nnnoiseless::DenoiseState<'static>>),
}

/// Front half of the send path: raw device samples → 48 kHz mono → RNNoise →
/// VAD gate. Also publishes the mic level and speaking state for the UI.
struct MicAnalyzer {
    resampler: Resampler,
    channels: usize,
    denoise: Denoiser,
    hangover: u32,
    mono48: VecDeque<f32>,
    din: [f32; DENOISE_FRAME],
    dout: [f32; DENOISE_FRAME],
    speaking: Arc<AtomicBool>,
    level: Arc<AtomicU32>,
    /// Echo canceller (in a call, when there's playback to cancel).
    aec: Option<Aec>,
    near: [f32; DENOISE_FRAME],
    /// Voiced frames lately, towards the gate's onset: up by one for a
    /// voiced frame, down by one for an unvoiced, so a frame that dips
    /// under the threshold mid-word does not start the count over.
    onset: u32,
    render_hot: Arc<AtomicU32>,
    report: MicReport,
}

/// What the gate did over the last report period, for the log: a mic
/// that went quiet mid-call shows here as voiced frames the gate kept
/// shut, and why (echo veto, or voice under the threshold).
#[derive(Default)]
struct MicReport {
    since: Option<Instant>,
    frames: u32,
    voiced: u32,
    echo_vetoed: u32,
    open: u32,
    meter_sum: f32,
    meter_max: f32,
    vad_sum: f32,
}

impl MicReport {
    fn note(&mut self, meter: f32, vad: f32, voiced_by_vad: bool, echo_vetoed: bool, open: bool) {
        self.frames += 1;
        self.voiced += u32::from(voiced_by_vad);
        self.echo_vetoed += u32::from(echo_vetoed);
        self.open += u32::from(open);
        self.meter_sum += meter;
        self.meter_max = self.meter_max.max(meter);
        self.vad_sum += vad;
    }

    /// Log the period's figures once it is up, and start the next.
    fn flush(&mut self, muted: bool, speaker_hot: bool) {
        let since = *self.since.get_or_insert_with(Instant::now);
        if since.elapsed() < MIC_REPORT_EVERY || self.frames == 0 {
            return;
        }
        let pct = |n: u32| n * 100 / self.frames;
        let n = self.frames as f32;
        log::info!(
            "mic: level avg {:.2} max {:.2}, vad avg {:.2}, voiced {}%, echo-vetoed {}%, gate open {}%{}{}",
            self.meter_sum / n,
            self.meter_max,
            self.vad_sum / n,
            pct(self.voiced),
            pct(self.echo_vetoed),
            pct(self.open),
            if muted { ", muted" } else { "" },
            if speaker_hot { ", speaker playing" } else { "" },
        );
        *self = Self { since: Some(Instant::now()), ..Self::default() };
    }
}

#[cfg(windows)]
#[path = "aec_windows.rs"]
mod aec_windows;
#[cfg(windows)]
use aec_windows::{Aec, Capture, Render};
#[cfg(not(windows))]
type Render = Arc<webrtc_audio_processing::Processor>;
#[cfg(not(windows))]
type Capture = Render;

/// WebRTC AEC3 over 10 ms 48 kHz mono frames: playback feeds the render
/// stream as it plays, the mic frame comes back with the echo removed.
#[cfg(not(windows))]
struct Aec {
    proc: Capture,
}

#[cfg(not(windows))]
impl Aec {
    fn processor() -> Result<(Render, Capture)> {
        use webrtc_audio_processing::config::{Config, EchoCanceller};
        use webrtc_audio_processing::Processor;
        let proc = Processor::new(SAMPLE_RATE).map_err(|e| anyhow::anyhow!("{e:?}"))?;
        if proc.num_samples_per_frame() != DENOISE_FRAME {
            bail!("unexpected AEC frame size {}", proc.num_samples_per_frame());
        }
        proc.set_config(Config {
            echo_canceller: Some(EchoCanceller::Full { stream_delay_ms: None }),
            ..Default::default()
        });
        log::info!("echo cancellation on (WebRTC AEC3)");
        let proc = Arc::new(proc);
        Ok((proc.clone(), proc))
    }

    fn render(proc: &Render, chunk: &mut [f32; DENOISE_FRAME]) {
        if let Err(e) = proc.process_render_frame([&mut chunk[..]]) {
            log::debug!("aec render: {e:?}");
        }
    }

    fn new(proc: Capture) -> Result<Self> {
        Ok(Self { proc })
    }

    /// Cancel the speaker echo from one mic frame (in place).
    fn process(&mut self, near: &mut [f32; DENOISE_FRAME]) {
        if let Err(e) = self.proc.process_capture_frame([&mut near[..]]) {
            log::debug!("aec capture: {e:?}");
        }
    }

    /// How likely the canceller finds echo left in what it just returned.
    fn residual_echo_likelihood(&self) -> Option<f64> {
        self.proc.get_stats().residual_echo_likelihood
    }
}

impl MicAnalyzer {
    fn new(rate: u32, channels: usize, speaking: Arc<AtomicBool>, level: Arc<AtomicU32>, render_hot: Arc<AtomicU32>) -> Result<Self> {
        Ok(Self {
            resampler: Resampler::new(rate, SAMPLE_RATE)?,
            channels: channels.max(1),
            denoise: Denoiser::Warmup,
            hangover: 0,
            mono48: VecDeque::new(),
            din: [0.0; DENOISE_FRAME],
            dout: [0.0; DENOISE_FRAME],
            speaking,
            level,
            aec: None,
            near: [0.0; DENOISE_FRAME],
            onset: 0,
            render_hot,
            report: MicReport::default(),
        })
    }

    fn mute(&mut self, out: &mut [f32]) {
        self.denoise = Denoiser::Muted;
        self.onset = 0;
        self.hangover = 0;
        self.speaking.store(false, Ordering::Relaxed);
        // A half-assembled Opus packet must not survive a mute.
        out.fill(0.0);
    }

    /// Feed raw interleaved samples; appends clean 48 kHz mono (gated to exact
    /// zeros when not speaking) to `out`.
    fn push(&mut self, raw: &[f32], out: &mut Vec<f32>, muted: bool) {
        if muted && !matches!(self.denoise, Denoiser::Muted) {
            self.mute(out);
        } else if !muted && matches!(self.denoise, Denoiser::Muted) {
            // Keep partial input frames for the meter until unmute.
            // Only silence may cross that boundary into the encoder.
            self.mono48.make_contiguous().fill(0.0);
            self.resampler.last = 0.0;
            self.denoise = Denoiser::Warmup;
        }
        let mono: Vec<f32> = raw
            .chunks(self.channels)
            .map(|fr| fr.iter().sum::<f32>() / fr.len() as f32)
            .collect();
        self.mono48.extend(self.resampler.process(&mono));
        while self.mono48.len() >= DENOISE_FRAME {
            for s in self.near.iter_mut() {
                *s = self.mono48.pop_front().unwrap_or(0.0);
            }
            // Echo first, then noise: RNNoise's VAD shouldn't see our own speaker.
            if let Some(aec) = &mut self.aec {
                aec.process(&mut self.near);
            }
            let mut sumsq = 0.0f32;
            for (s, x) in self.din.iter_mut().zip(self.near.iter()) {
                sumsq += x * x;
                *s = x * 32767.0;
            }
            // Level as a 0..1 meter over a 60 dB range.
            let rms = (sumsq / DENOISE_FRAME as f32).sqrt().max(1e-6);
            let meter = ((20.0 * rms.log10() + 60.0) / 60.0).clamp(0.0, 1.0);
            self.level.store(meter.to_bits(), Ordering::Relaxed);

            // Keep the meter, echo canceller and recording clock running
            // while muted. No need to run voice detection on those frames.
            let vad = match &mut self.denoise {
                Denoiser::Muted => {
                    self.report.note(meter, 0.0, false, false, false);
                    out.extend(std::iter::repeat_n(0.0, DENOISE_FRAME));
                    continue;
                }
                Denoiser::Warmup => {
                    // RNNoise's first output after a restart is unusable.
                    let mut state = nnnoiseless::DenoiseState::new();
                    state.process_frame(&mut self.dout, &self.din);
                    self.denoise = Denoiser::Running(state);
                    out.extend(std::iter::repeat_n(0.0, DENOISE_FRAME));
                    continue;
                }
                Denoiser::Running(state) => state.process_frame(&mut self.dout, &self.din),
            };
            // Gate on RNNoise's ML voice probability with a short hangover so
            // word endings aren't clipped. Denoised silence still carries a
            // little residual that keeps Opus DTX from engaging, so non-speech
            // frames become exact zeros: that's what makes us go quiet on the
            // wire like the real client. A voiced frame the canceller marks
            // as likely echo does not count, and the gate opens on a few
            // voiced frames in a row rather than one.
            let speaker_hot = self.render_hot.load(Ordering::Relaxed) > 0;
            let voiced_by_vad = vad > VAD_THRESHOLD;
            let echo = speaker_hot && self.aec.as_ref().and_then(Aec::residual_echo_likelihood).is_some_and(|l| l > RESIDUAL_ECHO_LIKELY);
            let voiced = voiced_by_vad && !echo;
            (self.onset, self.hangover) = gate_step(self.onset, self.hangover, voiced);
            let talking = self.hangover > 0;
            self.speaking.store(talking, Ordering::Relaxed);
            self.report.note(meter, vad, voiced_by_vad, voiced_by_vad && echo, talking);
            if talking {
                out.extend(self.dout.iter().map(|s| (s / 32767.0).clamp(-1.0, 1.0)));
            } else {
                out.extend(std::iter::repeat_n(0.0f32, DENOISE_FRAME));
            }
        }
    }
}

/// One 10 ms frame through the gate: the onset count and the hangover
/// after it. The gate opens on `VAD_ONSET_FRAMES` voiced frames, a dip
/// in between costing one rather than starting the count over, and
/// stays open `VAD_HANGOVER_FRAMES` past the last voiced frame.
fn gate_step(onset: u32, hangover: u32, voiced: bool) -> (u32, u32) {
    let onset = if voiced { (onset + 1).min(VAD_ONSET_FRAMES) } else { onset.saturating_sub(1) };
    let hangover = if voiced && (hangover > 0 || onset >= VAD_ONSET_FRAMES) {
        VAD_HANGOVER_FRAMES
    } else {
        hangover.saturating_sub(1)
    };
    (onset, hangover)
}

#[cfg(test)]
mod gate_tests {
    use super::*;

    fn run(frames: &[bool]) -> Vec<bool> {
        let (mut onset, mut hangover) = (0, 0);
        frames
            .iter()
            .map(|&v| {
                (onset, hangover) = gate_step(onset, hangover, v);
                hangover > 0
            })
            .collect()
    }

    #[test]
    fn mute_keeps_time_and_meter_without_carrying_voice_across_unmute() {
        let speaking = Arc::new(AtomicBool::new(true));
        let level = Arc::new(AtomicU32::new(0));
        let mut mic = MicAnalyzer::new(SAMPLE_RATE, 1, speaking.clone(), level.clone(), Arc::default()).unwrap();
        let mut out = Vec::new();
        mic.push(&[0.1; DENOISE_FRAME], &mut out, false);
        assert!(matches!(mic.denoise, Denoiser::Running(_)));
        mic.hangover = 10;
        out.fill(0.3);
        mic.push(&[0.4; DENOISE_FRAME - 1], &mut out, true);
        mic.push(&[0.4; 11], &mut out, true);
        assert!(matches!(mic.denoise, Denoiser::Muted));
        assert_eq!(out, vec![0.0; OPUS_FRAME]);
        assert!(f32::from_bits(level.load(Ordering::Relaxed)) > 0.8);
        assert!(!speaking.load(Ordering::Relaxed));
        assert_eq!(mic.hangover, 0);
        out.clear();
        mic.push(&[0.0; DENOISE_FRAME - 10], &mut out, false);
        assert!(matches!(mic.denoise, Denoiser::Running(_)));
        assert_eq!(mic.din, [0.0; DENOISE_FRAME]);
        assert_eq!(out, vec![0.0; DENOISE_FRAME]);
    }

    #[test]
    fn the_gate_opens_on_three_voiced_frames_and_not_on_one() {
        assert_eq!(run(&[true, false, false, false, false]), [false; 5]);
        assert_eq!(run(&[true, true, true]), [false, false, true]);
    }

    #[test]
    fn a_dip_under_the_threshold_mid_word_does_not_start_the_count_over() {
        // Voiced, voiced, a dip, voiced, voiced: the dip costs one frame,
        // so the gate opens on the fifth rather than needing three more.
        assert_eq!(run(&[true, true, false, true, true]), [false, false, false, false, true]);
        // Three dips in a row do drain it.
        assert_eq!(run(&[true, true, false, false, false, true, true]), [false; 7]);
    }

    #[test]
    fn the_gate_stays_open_through_the_hangover_then_shuts() {
        let mut frames = vec![true, true, true];
        frames.extend(std::iter::repeat_n(false, VAD_HANGOVER_FRAMES as usize + 1));
        let open = run(&frames);
        assert!(open[2..2 + VAD_HANGOVER_FRAMES as usize].iter().all(|&o| o));
        assert!(!open[frames.len() - 1]);
    }
}

/// Raw device samples → analyzer → Opus → frames to `net`.
fn encode_loop(raw_rx: mpsc::Receiver<Vec<f32>>, rate: u32, channels: usize, shared: AudioShared, apm: Option<Capture>) -> Result<()> {
    let AudioShared { frame_tx, muted, speaking, level, stop, rtp_ts: rtp_ts_shared, playback: _, render_hot, recorder } = shared;
    let mut analyzer = MicAnalyzer::new(rate, channels, speaking, level, render_hot)?;
    analyzer.aec = apm.and_then(|capture| match Aec::new(capture) {
        Ok(aec) => Some(aec),
        Err(e) => {
            log::warn!("echo cancellation unavailable: {e}; speaker audio may echo back");
            None
        }
    });
    let mut encoder = audiopus::coder::Encoder::new(
        audiopus::SampleRate::Hz48000,
        audiopus::Channels::Mono,
        audiopus::Application::Voip,
    )
    .context("opus encoder")?;
    encoder
        .set_bitrate(audiopus::Bitrate::BitsPerSecond(32_000))
        .context("opus bitrate")?;
    encoder.set_vbr(true).context("opus vbr")?;
    encoder.set_inband_fec(true).context("opus fec")?;
    encoder.set_dtx(true).context("opus dtx")?;
    encoder
        .set_bandwidth(audiopus::Bandwidth::Wideband)
        .context("opus bandwidth")?;

    let mut clean: Vec<f32> = Vec::new();
    let mut rtp_ts: u32 = rtp_ts_shared.load(Ordering::Relaxed);
    let mut opus_out = vec![0u8; 1500];

    while !stop.load(Ordering::Relaxed) {
        let raw = match raw_rx.recv_timeout(Duration::from_millis(100)) {
            Ok(r) => r,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        let was_muted = muted.load(Ordering::Relaxed);
        analyzer.push(&raw, &mut clean, was_muted);
        let is_muted = was_muted || muted.load(Ordering::Relaxed);
        if is_muted && !was_muted {
            analyzer.mute(&mut clean);
        }
        let speaker_hot = analyzer.render_hot.load(Ordering::Relaxed) > 0;
        analyzer.report.flush(is_muted, speaker_hot);

        // Encode in 20 ms frames.
        while clean.len() >= OPUS_FRAME {
            let frame: Vec<i16> = clean
                .drain(..OPUS_FRAME)
                .map(|s| (s * 32767.0) as i16)
                .collect();
            let ts = rtp_ts;
            rtp_ts = rtp_ts.wrapping_add(OPUS_FRAME as u32);
            rtp_ts_shared.store(rtp_ts, Ordering::Relaxed);
            if let Some(r) = &recorder {
                // What the others hear of us: silence while muted.
                let silence = [0i16; OPUS_FRAME];
                r.audio(crate::call::record::Side::Me, if is_muted { &silence } else { &frame });
            }
            if is_muted {
                continue; // muted: send nothing at all (like Electron)
            }
            let n = encoder.encode(&frame, &mut opus_out).context("opus encode")?;
            // DTX frames are 1–2 bytes: don't transmit them.
            if n <= 2 {
                continue;
            }
            if frame_tx
                .send(Frame { rtp_ts: ts, data: opus_out[..n].to_vec() })
                .is_err()
            {
                break;
            }
        }
    }
    Ok(())
}

/// Where camera frames come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CameraSource {
    /// A V4L2 camera by index (see [`list_cameras`]).
    Device(u32),
    /// A synthetic moving pattern (exercises encode/send without hardware).
    TestPattern,
    /// A picture on disk (PNG or JPEG) as every frame, at 1280x720: a
    /// scene for the background's work to be tried on without a camera.
    Picture(std::path::PathBuf),
}

/// A camera as presented in the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CameraDevice {
    pub index: u32,
    pub name: String,
}

/// Enumerate cameras (V4L2).
pub fn list_cameras() -> Vec<CameraDevice> {
    let mut cams: Vec<CameraDevice> = nokhwa::query(nokhwa::utils::ApiBackend::Auto)
        .map(|cams| {
            cams.into_iter()
                .filter_map(|c| match c.index() {
                    nokhwa::utils::CameraIndex::Index(i) => Some(CameraDevice { index: *i, name: c.human_name() }),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    // A UVC camera shows up as two V4L2 nodes (capture + metadata) with the
    // same name; the lower index is the capture node.
    cams.sort_by_key(|c| c.index);
    let mut seen = std::collections::HashSet::new();
    cams.retain(|c| seen.insert(c.name.clone()));
    cams
}

/// Capture the camera, encode H.264 (baseline, packetization-mode 1), send on
/// [`CAMERA_SLOT`], and publish a local preview.
/// A frame producer for the camera loop: RGB8 frames at some size/fps.
enum FrameSource {
    Camera(nokhwa::Camera),
    Pattern { w: usize, h: usize, n: u64, buf: Vec<u8> },
    Still { w: usize, h: usize, rgb: Vec<u8> },
}

impl FrameSource {
    fn open(source: CameraSource, cancelled: impl Fn() -> bool) -> Result<Option<(Self, u32)>> {
        use nokhwa::pixel_format::RgbFormat;
        use nokhwa::utils::{CameraFormat, CameraIndex, FrameFormat, RequestedFormat, RequestedFormatType, Resolution};
        if cancelled() {
            return Ok(None);
        }
        match source {
            CameraSource::TestPattern => Ok(Some((Self::Pattern { w: 640, h: 360, n: 0, buf: vec![0; 640 * 360 * 3] }, 15))),
            CameraSource::Picture(path) => {
                let picture = image::open(&path).with_context(|| format!("reading {} as the camera's picture", path.display()))?;
                let rgb = picture.resize_exact(1280, 720, image::imageops::FilterType::CatmullRom).to_rgb8().into_raw();
                Ok(Some((Self::Still { w: 1280, h: 720, rgb }, 15)))
            }
            CameraSource::Device(device) => {
                #[cfg(target_os = "macos")]
                {
                    if super::camera_permission::request(&cancelled)? == super::camera_permission::Permission::Cancelled {
                        return Ok(None);
                    }
                }
                // Prefer 720p MJPEG @30 (what webcams do best); fall back to the
                // device's own default format.
                let wanted = CameraFormat::new(Resolution::new(1280, 720), FrameFormat::MJPEG, 30);
                let mut cam = match nokhwa::Camera::new(
                    CameraIndex::Index(device),
                    RequestedFormat::new::<RgbFormat>(RequestedFormatType::Closest(wanted)),
                ) {
                    Ok(c) => c,
                    Err(e) => {
                        log::info!("camera {device}: preferred format unavailable ({e}); using device default");
                        nokhwa::Camera::new(
                            CameraIndex::Index(device),
                            RequestedFormat::new::<RgbFormat>(RequestedFormatType::AbsoluteHighestResolution),
                        )
                        .context("opening camera")?
                    }
                };
                cam.open_stream().context("starting camera stream")?;
                let fmt = cam.camera_format();
                log::info!("camera: {} {}x{} @{} {:?}", cam.info().human_name(), fmt.width(), fmt.height(), fmt.frame_rate(), fmt.format());
                let fps = fmt.frame_rate().max(1);
                Ok(Some((Self::Camera(cam), fps)))
            }
        }
    }

    /// Next RGB8 frame as (width, height, pixels). Blocks at the source rate.
    fn next(&mut self) -> Result<(usize, usize, Vec<u8>)> {
        match self {
            Self::Camera(cam) => {
                let frame = cam.frame().context("camera frame")?;
                let img = frame.decode_image::<nokhwa::pixel_format::RgbFormat>().context("camera decode")?;
                let (w, h) = (img.width() as usize, img.height() as usize);
                let mut rgb = img.into_raw();
                // AVFoundation's buffer can run past the picture (the
                // FaceTime HD camera's 720p YUYV carries a spare row), and
                // nokhwa decodes all of it.
                if rgb.len() < w * h * 3 {
                    anyhow::bail!("camera frame: {} bytes for {w}x{h} RGB", rgb.len());
                }
                rgb.truncate(w * h * 3);
                Ok((w, h, rgb))
            }
            Self::Pattern { w, h, n, buf } => {
                std::thread::sleep(Duration::from_millis(66));
                *n += 1;
                let (w, h) = (*w, *h);
                for y in 0..h {
                    for x in 0..w {
                        let i = (y * w + x) * 3;
                        let t = *n as usize;
                        buf[i] = ((x + t * 4) % 256) as u8;
                        buf[i + 1] = ((y + t * 2) % 256) as u8;
                        buf[i + 2] = (((x / 40 + y / 40 + t / 8) % 2) * 200) as u8;
                    }
                }
                Ok((w, h, buf.clone()))
            }
            Self::Still { w, h, rgb } => {
                std::thread::sleep(Duration::from_millis(66));
                Ok((*w, *h, rgb.clone()))
            }
        }
    }

    fn stop(self) {
        if let Self::Camera(mut cam) = self {
            let _ = cam.stop_stream();
        }
    }
}

/// RGB8 → BGRA8 (opaque) into `out`.
fn rgb_to_bgra(rgb: &[u8], w: usize, h: usize, out: &mut Vec<u8>) {
    out.resize(w * h * 4, 255);
    for (i, px) in rgb.as_chunks::<3>().0.iter().take(w * h).enumerate() {
        out[i * 4] = px[2];
        out[i * 4 + 1] = px[1];
        out[i * 4 + 2] = px[0];
    }
}

/// Live frames from a camera outside a call (the pre-join preview).
pub struct CameraPreview {
    stop: Arc<AtomicBool>,
    frame: Arc<Mutex<Option<VideoFrame>>>,
    background: Arc<Mutex<crate::call::background::Background>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl CameraPreview {
    /// Open `source` and keep publishing its latest frame, under
    /// `background`, until dropped.
    pub fn start(source: CameraSource, background: crate::call::background::Background) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let frame: Arc<Mutex<Option<VideoFrame>>> = Default::default();
        let background = Arc::new(Mutex::new(background));
        let (stop2, frame2, background2) = (stop.clone(), frame.clone(), background.clone());
        let thread = std::thread::Builder::new()
            .name("teams-camera-preview".into())
            .spawn(move || {
                let mut src = match FrameSource::open(source, || stop2.load(Ordering::Relaxed)) {
                    Ok(Some((s, _fps))) => s,
                    Ok(None) => return,
                    Err(e) => {
                        log::warn!("camera preview: {e:#}");
                        return;
                    }
                };
                let mut effect = crate::call::background::BackgroundEffect::new(background2.lock().map(|b| b.clone()).unwrap_or_default());
                let mut bgra = Vec::new();
                let mut seq = 0u64;
                while !stop2.load(Ordering::Relaxed) {
                    match src.next() {
                        Ok((w, h, mut rgb)) => {
                            effect.follow(&background2);
                            effect.apply(&mut rgb, w, h);
                            rgb_to_bgra(&rgb, w, h, &mut bgra);
                            seq += 1;
                            if let Ok(mut f) = frame2.lock() {
                                *f = Some(VideoFrame { width: w as u32, height: h as u32, bgra: Arc::new(bgra.clone()), seq });
                            }
                        }
                        Err(e) => {
                            log::debug!("camera preview: {e}");
                            std::thread::sleep(Duration::from_millis(20));
                        }
                    }
                }
                src.stop();
            })
            .ok();
        Self { stop, frame, background, thread }
    }

    /// Change the background effect without reopening the camera.
    pub fn set_background(&self, background: crate::call::background::Background) {
        if let Ok(mut b) = self.background.lock() {
            *b = background;
        }
    }

    /// The latest frame, if the camera has produced one.
    pub fn frame(&self) -> Option<VideoFrame> {
        self.frame.lock().ok().and_then(|f| f.clone())
    }
}

impl Drop for CameraPreview {
    /// Stops and waits for the capture thread, so the device is free again
    /// (the call opens the same camera right after).
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// The session's side of the camera: what the UI and the SFU ask of it,
/// and where its frames go.
struct CameraShared {
    background: Arc<Mutex<crate::call::background::Background>>,
    caps: Arc<Mutex<Option<VideoCaps>>>,
    video_tx: mpsc::Sender<VideoOut>,
    video: Arc<Mutex<VideoState>>,
    keyframe_wanted: Arc<AtomicBool>,
    rtp_ts: Arc<AtomicU32>,
}

/// Capture `source` until `stop`, or until the camera's generation moves
/// past `my_gen` (a newer capture has taken over).
fn camera_loop(source: CameraSource, shared: CameraShared, stop: Arc<AtomicBool>, gen: Arc<std::sync::atomic::AtomicU64>, my_gen: u64) -> Result<()> {
    let CameraShared { background, caps, video_tx, video, keyframe_wanted, rtp_ts: rtp_ts_shared } = shared;
    let current = || gen.load(Ordering::Relaxed) == my_gen;
    use openh264::encoder::{BitRate, Encoder, EncoderConfig, FrameRate, Profile, RateControlMode, UsageType};
    use openh264::formats::{RgbSliceU8, YUVBuffer};

    let Some((mut src, fps)) = FrameSource::open(source, || stop.load(Ordering::Relaxed) || !current())? else {
        return Ok(());
    };
    let mut effect = crate::call::background::BackgroundEffect::new(background.lock().map(|b| b.clone()).unwrap_or_default());

    let make_encoder = |kbps: u32, fps: f32| -> Result<Encoder> {
        let cfg = EncoderConfig::new()
            .usage_type(UsageType::CameraVideoRealTime)
            .rate_control_mode(RateControlMode::Bitrate)
            .bitrate(BitRate::from_bps(kbps * 1000))
            .max_frame_rate(FrameRate::from_hz(fps))
            .profile(Profile::Baseline);
        Encoder::with_api_config(openh264::OpenH264API::from_source(), cfg).context("h264 encoder")
    };
    let mut enc = make_encoder(2_500, fps as f32)?;
    // The size, rate and bitrate the SFU last asked for; none until it has
    // (it forwards nothing it hasn't asked for).
    let mut applied: Option<VideoCaps> = None;
    let mut target: Option<(usize, usize, u32)> = None;
    let mut scaled: Vec<u8> = Vec::new();
    let mut last_sent_at: Option<Instant> = None;

    // RTP time follows the wall clock at capture, continuing monotonically from
    // the previous camera run so off/on toggles never jump the send timeline.
    let ts_base: u32 = rtp_ts_shared.load(Ordering::Relaxed).wrapping_add(3_000);
    let started = Instant::now();
    let mut seq: u64 = 0;
    let mut bgra: Vec<u8> = Vec::new();
    let (mut sent_frames, mut sent_bytes, mut stats_at) = (0u32, 0usize, Instant::now());
    let mut dump = std::env::var_os("TEAMS_DEBUG_H264_DUMP").and_then(|p| std::fs::File::create(p).ok());
    while !stop.load(Ordering::Relaxed) && current() {
        let (w, h, mut rgb_owned) = match src.next() {
            Ok(f) => f,
            Err(e) => {
                log::debug!("camera: {e}");
                std::thread::sleep(Duration::from_millis(20));
                continue;
            }
        };
        if stop.load(Ordering::Relaxed) || !current() {
            break; // a frame that arrived after we were told to stop
        }
        // The background effect, before the preview and the encoder alike.
        effect.follow(&background);
        effect.apply(&mut rgb_owned, w, h);
        let rgb: &[u8] = &rgb_owned;

        // Local preview (BGRA).
        rgb_to_bgra(rgb, w, h, &mut bgra);
        seq += 1;
        if let Ok(mut v) = video.lock() {
            v.publish(LOCAL_PREVIEW, VideoFrame { width: w as u32, height: h as u32, bgra: Arc::new(bgra.clone()), seq }.into());
        }

        // What the SFU wants: the size and rate its viewers can take. A
        // change remakes the encoder (a keyframe comes with it).
        let wanted = caps.lock().ok().and_then(|c| *c);
        if wanted != applied {
            applied = wanted;
            target = wanted.map(|c| c.target(w, h));
            if let (Some(c), Some((tw, th, kbps))) = (wanted, target) {
                log::info!("camera: the SFU asks for at most {} macroblocks, {:.0} fps, {} kbit/s: encoding {tw}x{th} at {kbps} kbit/s", c.max_fs, c.fps(), c.max_br_kbps);
                match make_encoder(kbps, c.fps().min(fps as f32)) {
                    Ok(e) => enc = e,
                    // The camera goes on with the encoder it has rather than dropping out of the call.
                    Err(e) => log::warn!("camera: a new encoder for {tw}x{th} couldn't be made ({e:#}); keeping the old one"),
                }
            }
        }
        if let Some(c) = wanted {
            // The rate the viewers asked for: frames beyond it are skipped.
            let interval = Duration::from_secs_f32(1. / c.fps());
            if last_sent_at.is_some_and(|t| t.elapsed() + Duration::from_millis(3) < interval) {
                continue;
            }
        }
        last_sent_at = Some(Instant::now());
        let (rgb, w, h) = match target {
            Some((tw, th, _)) if (tw, th) != (w, h) => {
                teams_matting::frame::resize(rgb, w, h, tw, th, &mut scaled);
                (scaled.as_slice(), tw, th)
            }
            _ => (rgb, w, h),
        };

        // Encode + send.
        if keyframe_wanted.swap(false, Ordering::Relaxed) {
            enc.force_intra_frame();
        }
        let yuv = YUVBuffer::from_rgb8_source(RgbSliceU8::new(rgb, (w, h)));
        let ts = ts_base.wrapping_add((started.elapsed().as_secs_f64() * 90_000.0) as u32);
        rtp_ts_shared.store(ts, Ordering::Relaxed);
        match enc.encode(&yuv) {
            Ok(bs) => {
                let data = bs.to_vec();
                sent_frames += 1;
                sent_bytes += data.len();
                // TEAMS_DEBUG_H264_DUMP=<file>: the stream as sent, Annex B, for ffprobe.
                if let Some(f) = dump.as_mut() {
                    use std::io::Write as _;
                    let _ = f.write_all(&data);
                }
                if !data.is_empty() && video_tx.send(VideoOut { slot: CAMERA_SLOT, rtp_ts: ts, data }).is_err() {
                    break;
                }
            }
            Err(e) => log::debug!("h264 encode: {e}"),
        }
        if stats_at.elapsed() >= Duration::from_secs(2) {
            log::info!("camera: {sent_frames} frames / {sent_bytes} B encoded in 2s ({w}x{h})");
            sent_frames = 0;
            sent_bytes = 0;
            stats_at = Instant::now();
        }
    }
    src.stop();
    // The preview must not outlive the camera; but if a newer capture has
    // already taken over, the preview is its to keep.
    if current() {
        if let Ok(mut v) = video.lock() {
            v.remove(LOCAL_PREVIEW);
        }
    }
    log::info!("camera stopped");
    Ok(())
}

/// Encode captured screen frames (screen-content tuned H.264) and send them
/// on the share slot.
/// A moving synthetic "screen" (1280x720, 15 fps): text-like bands on a
/// light background, so it's distinguishable from the camera pattern.
fn synthetic_screen(frames: mpsc::SyncSender<crate::call::screen::ScreenFrame>, stop: &AtomicBool) -> Result<()> {
    let (w, h) = (1280usize, 720usize);
    let mut n: u64 = 0;
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(66));
        n += 1;
        let mut rgb = vec![240u8; w * h * 3];
        for y in 0..h {
            let band = (y / 24 + (n / 15) as usize) % 3;
            for x in 0..w {
                let i = (y * w + x) * 3;
                let on = band == 0 && !(x / 12 + y / 24 + n as usize / 4).is_multiple_of(3) && x > 40 && x < w - 40;
                if on {
                    rgb[i] = 30;
                    rgb[i + 1] = 30;
                    rgb[i + 2] = 60;
                } else if y < 40 {
                    rgb[i] = 91;
                    rgb[i + 1] = 95;
                    rgb[i + 2] = 199;
                }
            }
        }
        if frames.try_send(crate::call::screen::ScreenFrame { width: w, height: h, rgb }).is_err() {
            // Encoder busy; drop the frame.
        }
    }
    Ok(())
}

fn screen_encode_loop(
    frames: mpsc::Receiver<crate::call::screen::ScreenFrame>,
    slot: usize,
    video_tx: mpsc::Sender<VideoOut>,
    video: Arc<Mutex<VideoState>>,
    keyframe_wanted: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    recorder: Option<crate::call::record::Recorder>,
) -> Result<()> {
    use openh264::encoder::{BitRate, Encoder, EncoderConfig, FrameRate, Profile, RateControlMode, UsageType};
    use openh264::formats::{RgbSliceU8, YUVBuffer};
    let fps = 15u32;
    let cfg = EncoderConfig::new()
        .usage_type(UsageType::ScreenContentRealTime)
        .rate_control_mode(RateControlMode::Bitrate)
        .bitrate(BitRate::from_bps(2_500_000))
        .max_frame_rate(FrameRate::from_hz(fps as f32))
        .profile(Profile::Baseline);
    let mut enc = Encoder::with_api_config(openh264::OpenH264API::from_source(), cfg).context("h264 encoder")?;
    let ts_base: u32 = rand::random();
    let started = Instant::now();
    let mut last_dims = (0usize, 0usize);
    let mut n: u64 = 0;
    let mut bgra: Vec<u8> = Vec::new();
    // A capture gives a frame only when the screen changes, and whoever
    // starts watching a still one needs a keyframe all the same.
    let mut last = None;
    while !stop.load(Ordering::Relaxed) {
        let f = match frames.recv_timeout(Duration::from_millis(200)) {
            Ok(f) => f,
            Err(mpsc::RecvTimeoutError::Timeout) if keyframe_wanted.load(Ordering::Relaxed) => match last.take() {
                Some(f) => f,
                None => continue,
            },
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        // H.264 wants even dimensions; crop a pixel if needed.
        let (w, h) = (f.width & !1, f.height & !1);
        if w == 0 || h == 0 {
            continue;
        }
        let rgb: std::borrow::Cow<[u8]> = if (w, h) == (f.width, f.height) {
            std::borrow::Cow::Borrowed(&f.rgb)
        } else {
            let mut v = Vec::with_capacity(w * h * 3);
            for y in 0..h {
                v.extend_from_slice(&f.rgb[y * f.width * 3..y * f.width * 3 + w * 3]);
            }
            std::borrow::Cow::Owned(v)
        };
        if (w, h) != last_dims {
            log::info!("screen share encoding at {w}x{h}");
            last_dims = (w, h);
            enc.force_intra_frame();
        }
        if keyframe_wanted.swap(false, Ordering::Relaxed) {
            enc.force_intra_frame();
        }
        // What we're sending, for our own stage.
        rgb_to_bgra(&rgb, w, h, &mut bgra);
        n += 1;
        if let Ok(mut v) = video.lock() {
            v.publish(LOCAL_SHARE, VideoFrame { width: w as u32, height: h as u32, bgra: Arc::new(bgra.clone()), seq: n }.into());
        }
        let yuv = YUVBuffer::from_rgb8_source(RgbSliceU8::new(&rgb, (w, h)));
        let ts = ts_base.wrapping_add((started.elapsed().as_secs_f64() * 90_000.0) as u32);
        match enc.encode(&yuv) {
            Ok(bs) => {
                let data = bs.to_vec();
                if n % 30 == 1 {
                    log::info!("screen share: frame {n}, {} B", data.len());
                }
                if let (Some(r), false) = (&recorder, data.is_empty()) {
                    r.share(w as u32, h as u32, &data);
                }
                if !data.is_empty() && video_tx.send(VideoOut { slot, rtp_ts: ts, data }).is_err() {
                    break;
                }
            }
            Err(e) => log::debug!("screen h264 encode: {e}"),
        }
        last = Some(f);
    }
    if let Ok(mut v) = video.lock() {
        v.remove(LOCAL_SHARE);
    }
    Ok(())
}

/// Live mic monitoring for a pre-join screen: level meter + speaking flag,
/// with the same denoise/VAD as the call so what you see is what will be sent.
/// Drop to stop.
pub struct MicPreview {
    stop: Arc<AtomicBool>,
    speaking: Arc<AtomicBool>,
    level: Arc<AtomicU32>,
}

impl MicPreview {
    pub fn start(mic_device: Option<String>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let speaking = Arc::new(AtomicBool::new(false));
        let level = Arc::new(AtomicU32::new(0));
        let (stop2, speaking2, level2) = (stop.clone(), speaking.clone(), level.clone());
        let _ = std::thread::Builder::new()
            .name("teams-mic-preview".into())
            .spawn(move || {
                let host = cpal::default_host();
                let Some(dev) = find_device(&host, true, mic_device.as_deref()) else {
                    log::warn!("mic preview: no input device");
                    return;
                };
                let (raw_tx, raw_rx) = mpsc::channel::<Vec<f32>>();
                let (_stream, rate, channels) = match open_capture(&dev, raw_tx) {
                    Ok(x) => x,
                    Err(e) => {
                        log::warn!("mic preview: {e:#}");
                        return;
                    }
                };
                let Ok(mut analyzer) = MicAnalyzer::new(rate, channels, speaking2, level2, Arc::new(AtomicU32::new(0))) else {
                    return;
                };
                let mut sink = Vec::new();
                while !stop2.load(Ordering::Relaxed) {
                    match raw_rx.recv_timeout(Duration::from_millis(100)) {
                        Ok(raw) => {
                            analyzer.push(&raw, &mut sink, false);
                            sink.clear();
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
            });
        Self { stop, speaking, level }
    }

    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }

    pub fn is_speaking(&self) -> bool {
        self.speaking.load(Ordering::Relaxed)
    }
}

impl Drop for MicPreview {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// How long a microphone test listens.
pub const MIC_TEST: Duration = Duration::from_secs(5);

/// Where a [`MicTest`] stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum MicTestPhase {
    /// Listening to the microphone.
    Recording = 0,
    /// Playing what was heard on the speaker.
    Playing,
    /// Played to the end, or stopped.
    Done,
    /// Nothing passed the voice gate: there is nothing to play.
    Silent,
    /// A device could not be opened (the log says which and why).
    Failed,
}

/// A test of the microphone and the speaker with no call: what the
/// microphone hears for [`MIC_TEST`], through the call's own noise removal
/// and voice gate (so it is what a call would send), then played back on
/// the speaker. Drop to stop.
pub struct MicTest {
    stop: Arc<AtomicBool>,
    phase: Arc<AtomicU8>,
    speaking: Arc<AtomicBool>,
    level: Arc<AtomicU32>,
    progress: Arc<AtomicU32>,
}

impl MicTest {
    pub fn start(mic_device: Option<String>, speaker_device: Option<String>) -> Self {
        let test = Self { stop: Arc::default(), phase: Arc::default(), speaking: Arc::default(), level: Arc::default(), progress: Arc::default() };
        let (stop, phase, speaking, level, progress) = (test.stop.clone(), test.phase.clone(), test.speaking.clone(), test.level.clone(), test.progress.clone());
        let phase2 = phase.clone();
        let spawned = std::thread::Builder::new().name("teams-mic-test".into()).spawn(move || {
            let ended = mic_test(mic_device.as_deref(), speaker_device.as_deref(), &stop, &phase, &speaking, &level, &progress).unwrap_or_else(|e| {
                log::warn!("mic test: {e:#}");
                MicTestPhase::Failed
            });
            speaking.store(false, Ordering::Relaxed);
            level.store(0f32.to_bits(), Ordering::Relaxed);
            phase.store(ended as u8, Ordering::Relaxed);
        });
        if let Err(e) = spawned {
            log::warn!("mic test: its thread did not start: {e}");
            phase2.store(MicTestPhase::Failed as u8, Ordering::Relaxed);
        }
        test
    }

    pub fn phase(&self) -> MicTestPhase {
        match self.phase.load(Ordering::Relaxed) {
            0 => MicTestPhase::Recording,
            1 => MicTestPhase::Playing,
            2 => MicTestPhase::Done,
            3 => MicTestPhase::Silent,
            _ => MicTestPhase::Failed,
        }
    }

    /// The level of what is being heard, or played: a 0..1 meter.
    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }

    /// Whether the voice gate is open on what is being heard.
    pub fn is_speaking(&self) -> bool {
        self.speaking.load(Ordering::Relaxed)
    }

    /// How far through the listening, or the playing: 0..1.
    pub fn progress(&self) -> f32 {
        f32::from_bits(self.progress.load(Ordering::Relaxed))
    }
}

impl Drop for MicTest {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// A block of samples as a 0..1 meter over a 60 dB range.
fn meter_of(samples: &[f32]) -> f32 {
    let rms = (samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32).sqrt().max(1e-6);
    ((20.0 * rms.log10() + 60.0) / 60.0).clamp(0.0, 1.0)
}

/// The test's thread: listen, then play. How it ended.
fn mic_test(mic: Option<&str>, speaker: Option<&str>, stop: &AtomicBool, phase: &AtomicU8, speaking: &Arc<AtomicBool>, level: &Arc<AtomicU32>, progress: &AtomicU32) -> Result<MicTestPhase> {
    let host = cpal::default_host();
    let heard = {
        let dev = find_device(&host, true, mic).context("no microphone to listen to")?;
        let (raw_tx, raw_rx) = mpsc::channel::<Vec<f32>>();
        let (_stream, rate, channels) = open_capture(&dev, raw_tx).context("opening the microphone")?;
        let mut analyzer = MicAnalyzer::new(rate, channels, speaking.clone(), level.clone(), Arc::new(AtomicU32::new(0)))?;
        let mut heard = Vec::new();
        let began = Instant::now();
        while began.elapsed() < MIC_TEST {
            if stop.load(Ordering::Relaxed) {
                return Ok(MicTestPhase::Done);
            }
            progress.store((began.elapsed().as_secs_f32() / MIC_TEST.as_secs_f32()).min(1.).to_bits(), Ordering::Relaxed);
            match raw_rx.recv_timeout(Duration::from_millis(50)) {
                Ok(raw) => analyzer.push(&raw, &mut heard, false),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => bail!("the microphone's stream ended"),
            }
        }
        heard
    };
    speaking.store(false, Ordering::Relaxed);
    if heard.iter().all(|s| *s == 0.) {
        log::info!("mic test: nothing passed the voice gate in {} s", MIC_TEST.as_secs());
        return Ok(MicTestPhase::Silent);
    }
    phase.store(MicTestPhase::Playing as u8, Ordering::Relaxed);
    progress.store(0f32.to_bits(), Ordering::Relaxed);
    let dev = find_device(&host, false, speaker).context("no speaker to play on")?;
    let ring = Arc::new(Mutex::new(VecDeque::from(heard.clone())));
    let _stream = open_playback(&dev, ring.clone(), Arc::new(AtomicU32::new(0)), None).context("opening the speaker")?;
    loop {
        if stop.load(Ordering::Relaxed) {
            return Ok(MicTestPhase::Done);
        }
        let left = ring.lock().map(|ring| ring.len()).unwrap_or(0);
        if left == 0 {
            break;
        }
        let at = heard.len() - left.min(heard.len());
        progress.store((at as f32 / heard.len() as f32).to_bits(), Ordering::Relaxed);
        level.store(meter_of(&heard[at..(at + DENOISE_FRAME).min(heard.len())]).to_bits(), Ordering::Relaxed);
        std::thread::sleep(Duration::from_millis(30));
    }
    // What the device still holds plays out.
    std::thread::sleep(Duration::from_millis(300));
    Ok(MicTestPhase::Done)
}

/// Mono resampler between arbitrary rates (identity when equal). Linear
/// interpolation: plenty for voice, and we ask the device for 48 kHz first so
/// this is normally a no-op.
struct Resampler {
    ratio: f64, // input samples per output sample
    pos: f64,
    last: f32,
    identity: bool,
}

impl Resampler {
    fn new(from: u32, to: u32) -> Result<Self> {
        if from == 0 || to == 0 {
            bail!("invalid sample rate {from} -> {to}");
        }
        Ok(Self {
            ratio: from as f64 / to as f64,
            pos: 0.0,
            last: 0.0,
            identity: from == to,
        })
    }

    /// Feed samples; returns the resampled output.
    fn process(&mut self, input: &[f32]) -> Vec<f32> {
        if self.identity {
            return input.to_vec();
        }
        // Virtual input timeline: index -1 is `last` (carry from previous call).
        let mut out = Vec::with_capacity((input.len() as f64 / self.ratio) as usize + 2);
        let n = input.len();
        let sample = |i: isize| -> f32 {
            if i < 0 {
                self.last
            } else {
                input[(i as usize).min(n - 1)]
            }
        };
        while self.pos < n as f64 {
            let i = self.pos.floor();
            let frac = (self.pos - i) as f32;
            let a = sample(i as isize - 1);
            let b = sample(i as isize);
            out.push(a + (b - a) * frac);
            self.pos += self.ratio;
        }
        self.pos -= n as f64;
        if n > 0 {
            self.last = input[n - 1];
        }
        out
    }
}

/// Prefer a 48 kHz f32/i16 config (so no resampling is needed); fall back to
/// the device default.
fn pick_config(dev: &cpal::Device, input: bool) -> Result<cpal::SupportedStreamConfig> {
    let ranges: Vec<cpal::SupportedStreamConfigRange> = if input {
        dev.supported_input_configs().map(|it| it.collect()).unwrap_or_default()
    } else {
        dev.supported_output_configs().map(|it| it.collect()).unwrap_or_default()
    };
    let want = |f: cpal::SampleFormat| matches!(f, cpal::SampleFormat::F32 | cpal::SampleFormat::I16);
    let pick = ranges
        .iter()
        .filter(|r| want(r.sample_format()))
        .filter(|r| r.min_sample_rate() <= SAMPLE_RATE && SAMPLE_RATE <= r.max_sample_rate())
        .min_by_key(|r| (r.sample_format() != cpal::SampleFormat::F32, r.channels()))
        .map(|r| (*r).with_sample_rate(SAMPLE_RATE));
    match pick {
        Some(c) => Ok(c),
        None => if input {
            dev.default_input_config().context("input config")
        } else {
            dev.default_output_config().context("output config")
        },
    }
}

#[cfg(test)]
mod mic_test_tests {
    use super::*;

    #[test]
    fn the_meter_runs_from_silence_to_full_scale_over_sixty_decibels() {
        assert_eq!(meter_of(&[0.; 480]), 0.);
        assert_eq!(meter_of(&[]), 0.);
        assert_eq!(meter_of(&[1.; 480]), 1.);
        // A tenth of full scale is 20 dB down: two thirds of the way up.
        assert!((meter_of(&[0.1; 480]) - 2. / 3.).abs() < 1e-3);
    }
}

#[cfg(test)]
mod receive_tests {
    use super::*;

    /// Needs rtkit on the system bus, which a build container lacks: run on
    /// the desktop with `--ignored`.
    #[test]
    #[ignore]
    #[cfg(target_os = "linux")]
    fn a_media_thread_is_granted_real_time_priority() {
        let policy = std::thread::spawn(|| {
            run_real_time("test");
            // /proc's stat: the policy is the 41st field, counted past the
            // parenthesised name.
            let stat = std::fs::read_to_string("/proc/thread-self/stat").expect("stat");
            stat.rsplit_once(')').and_then(|(_, rest)| rest.split_whitespace().nth(38).map(str::to_string))
        })
        .join()
        .expect("thread");
        // SCHED_FIFO or SCHED_RR.
        assert!(matches!(policy.as_deref(), Some("1") | Some("2")), "policy {policy:?}");
    }

    #[test]
    fn the_media_socket_gets_a_larger_receive_buffer_than_the_default() {
        let socket = UdpSocket::bind("127.0.0.1:0").expect("bound");
        let default = socket2::SockRef::from(&socket).recv_buffer_size().expect("default size");
        set_receive_buffer(&socket);
        let size = socket2::SockRef::from(&socket).recv_buffer_size().expect("size");
        assert!(size > default, "{size} B, the default {default} B");
    }

    /// One 64×48 grey picture, encoded as the camera encodes.
    pub(super) fn keyframe(grey: u8) -> Arc<[u8]> {
        use openh264::encoder::{Encoder, EncoderConfig, Profile, UsageType};
        use openh264::formats::{RgbSliceU8, YUVBuffer};
        let cfg = EncoderConfig::new().usage_type(UsageType::CameraVideoRealTime).profile(Profile::Baseline);
        let mut enc = Encoder::with_api_config(openh264::OpenH264API::from_source(), cfg).expect("h264 encoder");
        let rgb = vec![grey; 64 * 48 * 3];
        let yuv = YUVBuffer::from_rgb8_source(RgbSliceU8::new(&rgb, (64, 48)));
        enc.encode(&yuv).expect("encoded").to_vec().into()
    }

    /// One 320×240 picture as another client's encoder might send it:
    /// x264 at `profile`, no reordering. None where ffmpeg is not there
    /// to make it (the build image has it).
    fn picture_at(profile: &str) -> Option<Arc<[u8]>> {
        let made = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", "testsrc=size=320x240:rate=30", "-frames:v", "1"])
            .args(["-c:v", "libx264", "-profile:v", profile, "-bf", "0", "-tune", "zerolatency", "-pix_fmt", "yuv420p"])
            .args(["-f", "h264", "-"])
            .output()
            .ok()?;
        (made.status.success() && !made.stdout.is_empty()).then(|| made.stdout.into())
    }

    /// The profile a stream says it is, from its sequence parameter set.
    fn profile_of(stream: &[u8]) -> Option<u8> {
        let at = stream.windows(4).position(|w| w[..3] == [0, 0, 1] && w[3] & 0x1f == 7)?;
        stream.get(at + 4).copied()
    }

    /// A meeting's sections say they take baseline, main and high H264
    /// (`MEETING_H264`): a picture at each is decoded.
    #[test]
    fn a_picture_at_each_profile_a_meeting_offers_is_decoded() {
        let video: Arc<Mutex<VideoState>> = Default::default();
        let (tx, keyframes) = spawn_video_decoder(video.clone(), None, VideoSlots::MEETING).expect("decode thread");
        let mut seen = 0;
        for (slot, (profile, idc)) in [("baseline", 66u8), ("main", 77), ("high", 100)].into_iter().enumerate() {
            let Some(picture) = picture_at(profile) else {
                eprintln!("no ffmpeg with x264 here; {profile} not tried");
                continue;
            };
            assert_eq!(profile_of(&picture), Some(idc), "{profile}");
            let slot = slot + 1;
            tx.send(AccessUnit { mid: Mid::from(slot.to_string().as_str()), codec: Codec::H264, slot, data: picture, reset_decoder: false }).expect("queued");
            seen += 1;
        }
        drop(tx);
        // The thread ends having decoded each: none asked for a keyframe.
        assert!(keyframes.recv_timeout(Duration::from_secs(10)).is_err(), "a picture was not decoded");
        let frames = video.lock().map(|v| v.frames.len()).unwrap_or(0);
        assert_eq!(frames, seen);
        if let Some(f) = video.lock().ok().and_then(|v| v.frames.get(&1).map(|f| (f.width, f.height))) {
            assert_eq!(f, (320, 240));
        }
    }

    #[test]
    fn camera_planes_are_tightly_packed_without_stride_padding() {
        let plane = packed_plane(&[1, 2, 99, 3, 4, 99], 3, 2, 2).expect("two padded rows");
        assert_eq!(plane.as_slice(), [1, 2, 3, 4]);
        assert!(packed_plane(&[1, 2], 2, 2, 2).is_err());
        assert!(packed_plane(&[1, 2], 0, 2, 1).is_err());
    }

    #[test]
    fn a_received_picture_is_decoded_off_the_network_thread_and_a_broken_one_asks_a_keyframe() {
        let video: Arc<Mutex<VideoState>> = Default::default();
        let (tx, keyframes) = spawn_video_decoder(video.clone(), None, VideoSlots::MEETING).expect("decode thread");
        let camera = Mid::from("1");
        tx.send(AccessUnit { mid: camera, codec: Codec::H264, slot: 1, data: keyframe(128), reset_decoder: false }).expect("queued");
        let broken = Mid::from("2");
        tx.send(AccessUnit { mid: broken, codec: Codec::H264, slot: 2, data: vec![0, 0, 0, 1, 0x65, 0xff, 0xff, 0xff].into(), reset_decoder: false }).expect("queued");
        assert_eq!(keyframes.recv_timeout(Duration::from_secs(5)).ok(), Some(broken));
        let frame = video.lock().expect("video").frames[&1].clone();
        assert_eq!((frame.width, frame.height, frame.seq), (64, 48, 1));
        let VideoPixels::I420 { y, u, v } = frame.pixels else { panic!("H264 should stay planar") };
        assert_eq!((y.len(), u.len(), v.len()), (64 * 48, 32 * 24, 32 * 24));
        assert!(u.iter().chain(v.iter()).all(|c| c.abs_diff(128) <= 2));
        // The thread ends with its sender, and with it the requests.
        drop(tx);
        assert!(keyframes.recv_timeout(Duration::from_secs(5)).is_err());
    }
}

#[cfg(test)]
mod renegotiation_tests {
    use super::*;

    const FIXTURES: [&str; 5] = [
        include_str!("../../../../tests/fixtures/renegotiation/caller-offer.sdp"),
        include_str!("../../../../tests/fixtures/renegotiation/reoffer-data.sdp"),
        include_str!("../../../../tests/fixtures/renegotiation/reoffer-selected.sdp"),
        include_str!("../../../../tests/fixtures/renegotiation/reoffer-ice-restart.sdp"),
        include_str!("../../../../tests/fixtures/renegotiation/reoffer-ice-restart-selected.sdp"),
    ];

    fn ufrag(sdp: &str) -> Option<&str> {
        sdp.lines().find_map(|l| l.strip_prefix("a=ice-ufrag:"))
    }

    #[test]
    fn only_a_screen_section_goes_to_the_share_and_its_recording() {
        let camera = "v=0\r\nm=video 9 RTP/SAVP 107\r\na=mid:1\r\na=label:main-video\r\n";
        let screen = "m=video 9 RTP/SAVP 107\r\na=mid:2\r\na=label:applicationsharing-video\r\n";
        let slots = VideoSlots::from_offer(&format!("{camera}{screen}"));
        assert_eq!(slots, VideoSlots::DIRECT);
        assert_eq!(slots.frame_key(1), CAMERA_SLOT);
        assert_eq!(slots.frame_key(2), REMOTE_SHARE);
        let only_screen = VideoSlots::from_offer(&format!("v=0\r\n{screen}"));
        assert_eq!(only_screen.cameras, 0);
        assert_eq!(only_screen.frame_key(1), REMOTE_SHARE);
        let rejected = format!("{camera}m=video 0 RTP/SAVP 34\r\na=label:applicationsharing-video\r\n");
        assert_eq!(VideoSlots::from_offer(&rejected), VideoSlots::of_sections(1));
    }

    #[test]
    fn turning_on_the_camera_keeps_a_remote_share_receiving() {
        let (mut caller, mut receiver) = (new_rtc(false), new_rtc(false));
        let mut change = caller.sdp_api();
        let camera = change.add_media(MediaKind::Video, Direction::SendOnly, None, None, None);
        let screen = change.add_media(MediaKind::Video, Direction::SendOnly, None, None, None);
        let (offer, _) = change.apply().expect("offer");
        receiver.sdp_api().accept_offer(offer).expect("answer");
        let (offer, _) = video_change(&mut receiver, &[camera, screen], VideoSlots::DIRECT, true, false).apply().expect("enable camera");
        let sdp = offer.to_sdp_string();
        let mut sections = sdp.split("\nm=video ").skip(1);
        assert!(sections.next().expect("camera").lines().any(|l| l == "a=sendrecv"));
        assert!(sections.next().expect("screen").lines().any(|l| l == "a=recvonly"));
    }

    #[test]
    fn a_single_video_section_keeps_receiving_the_callers_camera() {
        let (_, videos) = offered_mids(FIXTURES[0]);
        let slots = VideoSlots::from_offer(FIXTURES[0]);
        assert_eq!(slots.count(), 1);
        assert_eq!(slots.cameras().collect::<Vec<_>>(), [CAMERA_SLOT]);
        assert_eq!(slots.frame_key(CAMERA_SLOT), CAMERA_SLOT);
        assert_eq!(slots.share, None);

        let mut rtc = new_rtc(false);
        for offer in &FIXTURES[..3] {
            rtc.sdp_api().accept_offer(SdpOffer::from_sdp_string(offer).expect("offer")).expect("answer");
        }
        let camera = videos[0];
        assert_eq!(rtc.media(camera).expect("camera").direction(), Direction::SendRecv);
        for on in [true, false, true] {
            assert!(video_change(&mut rtc, &videos, slots, on, false).apply().is_none());
            assert_eq!(rtc.media(camera).expect("camera").direction(), Direction::SendRecv);
        }
    }

    /// The offers a caller's client sent in the first 20 s of an incoming
    /// call (2026-10-29, as `sdp::from_teams_offer` converts them, addresses
    /// replaced): its data channel added, the selected pair named, ICE
    /// restarted and named again. Each is from the same peer and answered by
    /// the one engine, which keeps its key throughout and its ICE
    /// credentials until the caller restarts ICE.
    #[test]
    fn a_callers_reoffers_are_answered_by_the_running_engine() {
        let [first, reoffers @ ..] = FIXTURES;
        let mut rtc = new_rtc(false);
        let host = Candidate::host("192.168.1.2:40000".parse().expect("address"), "udp").expect("candidate");
        rtc.add_local_candidate(host);
        let answer = |rtc: &mut Rtc, offer: &str| {
            let offer = SdpOffer::from_sdp_string(offer).expect("offer parses");
            rtc.sdp_api().accept_offer(offer).expect("offer answered").to_sdp_string()
        };
        let a0 = answer(&mut rtc, first);
        let key = crate::call::sdp::fingerprint(&a0);
        assert!(key.is_some());
        let mut answers = Vec::new();
        for offer in reoffers {
            assert_eq!(crate::call::sdp::fingerprint(offer), crate::call::sdp::fingerprint(first), "the same peer");
            let a = answer(&mut rtc, offer);
            assert_eq!(crate::call::sdp::fingerprint(&a), key, "our key stays");
            answers.push(a);
        }
        assert!(answers[0].contains("m=application"), "the data channel is answered");
        assert_eq!(ufrag(&answers[0]), ufrag(&a0));
        assert_eq!(ufrag(&answers[1]), ufrag(&a0));
        assert_ne!(ufrag(&answers[2]), ufrag(&a0), "the caller restarted ICE");
        assert_eq!(ufrag(&answers[3]), ufrag(&answers[2]));
    }
}

#[cfg(test)]
mod meeting_offer_tests {
    use super::*;
    use crate::call::sdp;

    /// The meeting server's answer to `teams_offer`, as it answers the web
    /// client's (2026-11-30): every section taken, its own payload types
    /// whatever was offered (107 and 99), a range of a hundred ssrcs and a
    /// stream id for each, the receive-only sections answered `sendonly`,
    /// and the one that stands for more streams with their ssrcs instead
    /// of a range.
    fn server_answer(teams_offer: &str) -> String {
        let mut out = vec!["v=0", "o=- 348530 0 IN IP4 127.0.0.1", "s=session", "c=IN IP4 52.113.27.14", "b=CT:10000000", "t=0 0"]
            .into_iter()
            .map(String::from)
            .collect::<Vec<_>>();
        let group = teams_offer.lines().find(|l| l.starts_with("a=group:BUNDLE")).expect("a bundle");
        out.push(group.to_string());
        let transport = ["a=rtcp:3480", "a=setup:passive", "a=ice-ufrag:fx00", "a=ice-pwd:fixtureIcePassword000003", "a=rtcp-mux"];
        let fingerprint = "a=fingerprint:sha-256 AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:AA:03";
        let mut ssrc = 111_306u32;
        for (i, section) in teams_offer.split("\r\nm=").skip(1).enumerate() {
            let kind = section.split_whitespace().next().expect("a kind");
            let line = |prefix: &str| section.lines().find_map(|l| l.strip_prefix(prefix)).map(str::to_string);
            let mid = line("a=mid:").expect("a mid");
            let label = line("a=label:").expect("a label");
            let multi = section.contains("a=x-multi-stream:");
            out.push(match kind {
                "audio" => "m=audio 3480 RTP/SAVP 111 13 101 0 8".to_string(),
                "video" => "m=video 3480 RTP/SAVP 107 99".to_string(),
                _ => "m=x-data 3480 RTP/SAVP 127 126".to_string(),
            });
            out.push("c=IN IP4 52.113.27.14".to_string());
            if multi {
                out.push(format!("a=x-multi-stream:8 {ssrc} 100 50"));
            }
            out.push(format!("a=x-source-streamid:{}", 1470 + i));
            out.extend(transport.iter().map(|l| l.to_string()));
            out.push(format!("a=label:{label}"));
            out.push(format!("a=mid:{mid}"));
            if section.lines().any(|l| l == "a=recvonly") {
                out.push("a=sendonly".to_string());
            }
            match kind {
                "audio" => out.push("a=rtpmap:111 OPUS/48000/2".to_string()),
                "video" => out.extend(
                    [
                        "a=rtpmap:107 H264/90000",
                        "a=fmtp:107 profile-level-id=42C01E;packetization-mode=1;max-mbps=108000;max-fs=3600;max-br=2000;max-fps=3000",
                        "a=rtpmap:99 rtx/90000",
                        "a=fmtp:99 apt=107;rtx-time=3000",
                    ]
                    .map(String::from),
                ),
                _ => out.push("a=rtpmap:127 x-data/90000".to_string()),
            }
            out.push(fingerprint.to_string());
            let width = if kind == "audio" { 1 } else { 100 };
            if !multi {
                out.push(format!("a=x-ssrc-range:{ssrc}-{}", ssrc + width - 1));
            }
            ssrc += if multi { 800 } else { width };
        }
        out.push(String::new());
        out.join("\r\n")
    }

    /// A meeting's offer has the web client's sections and kinds of H264,
    /// and the server's answer to them (every section taken, on its own
    /// payload types) is one the engine accepts: each camera slot named,
    /// and what we send goes on the payload type the answer asks for.
    #[test]
    fn a_meetings_offer_is_the_web_clients_and_its_answer_is_taken() {
        let slots = VideoSlots::MEETING;
        let mut rtc = new_rtc(true);
        let host = Candidate::host("192.168.1.2:40000".parse().expect("address"), "udp").expect("candidate");
        rtc.add_local_candidate(host);
        let mut change = rtc.sdp_api();
        let (_, video_mids, _) = offer_sections(&mut change, slots);
        let (offer, pending) = change.apply().expect("an offer");
        let raw = offer.to_sdp_string();
        let teams = sdp::to_meeting_offer(&raw);

        // The web client's sections: the audio, eleven of video, the data;
        // their mids in order to the ninth camera, then 17, 18 and 19.
        assert!(teams.contains("a=group:BUNDLE 0 1 2 3 4 5 6 7 8 9 17 18 19\r\n"));
        let sections: Vec<&str> = teams.split("\r\nm=").skip(1).collect();
        assert_eq!(sections.len(), 13);
        assert!(sections[0].starts_with("audio 40000 RTP/SAVP 111 9 0 8 13 110 126\r\n"));
        let video: Vec<&str> = sections.iter().copied().filter(|s| s.starts_with("video ")).collect();
        assert_eq!(video.len(), slots.count());
        // How each line of a section begins, in order: the web client's
        // (its join of 2026-11-30), line for line.
        let begins = |section: &str| -> Vec<String> {
            section.lines().map(|l| l.split([':', ' ']).next().unwrap_or("").to_string()).collect()
        };
        let run = |name: &str, n: usize| vec![name.to_string(); n];
        let web_clients = |receives_only: bool, stands_for_more: bool| -> Vec<String> {
            let codecs = if receives_only { 20 } else { 14 };
            [
                vec!["video".into(), "c=IN".into()],
                run("a=x-multi-stream", usize::from(stands_for_more)),
                vec!["a=x-signaling-fb".into()],
                run("a=x-ssrc-range", usize::from(!stands_for_more)),
                run("a=rtpmap", codecs),
                run("a=fmtp", codecs),
                vec!["a=rtcp".into()],
                run("a=rtcp-fb", 5),
                run("a=extmap", 12),
                vec!["a=setup".into(), "a=mid".into()],
                run("a=msid", usize::from(!receives_only)),
                vec![if receives_only { "a=recvonly" } else { "a=sendrecv" }.to_string()],
                vec!["a=ice-ufrag".into(), "a=ice-pwd".into(), "a=fingerprint".into(), "a=ice-options".into()],
                run("a=ssrc", if receives_only { 1 } else { 4 }),
                run("a=ssrc-group", usize::from(!receives_only)),
                vec!["a=rtcp-mux".into(), "a=rtcp-rsize".into(), "a=label".into()],
            ]
            .concat()
        };
        for (i, section) in video.iter().enumerate() {
            let slot = i + 1;
            let receives_only = slots.receives_only(slot);
            assert_eq!(begins(section), web_clients(receives_only, slot == 10), "slot {slot}");
            assert!(section.contains(&format!("a=mid:{}\r\n", slots.mid(slot))), "slot {slot}");
            let payloads = match receives_only {
                true => "107 102 104 114 116 39 41 43 45 47 99 103 105 115 117 40 42 44 46 48",
                false => "107 102 104 114 116 39 45 99 103 105 115 117 40 46",
            };
            assert!(section.starts_with(&format!("video 40000 RTP/SAVP {payloads}\r\n")), "slot {slot}");
            let max_fps = if slots.share == Some(slot) { 1500 } else { 3000 };
            assert!(section.contains(&format!(
                "a=fmtp:107 level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=64001f;max-fs=8160;max-mbps=244800;max-fps={max_fps}\r\na=fmtp:99 apt=107\r\n"
            )));
            assert!(section.contains("a=fmtp:39 level-asymmetry-allowed=1;packetization-mode=0;profile-level-id=4d001f\r\na=fmtp:40 apt=39\r\n"));
            assert!(section.contains("a=fmtp:45 level-idx=5;profile=0;tier=0\r\na=fmtp:46 apt=45\r\n"));
            assert!(section.contains("a=extmap:9 http://www.webrtc.org/experiments/rtp-hdrext/video-layers-allocation00-non-advertised\r\n"));
            let label = if slots.share == Some(slot) { "applicationsharing-video" } else { "main-video" };
            assert!(section.ends_with(&format!("a=label:{label}")), "slot {slot}");
        }
        // Cameras 7 to 9 receive only, each with the range 1 to 1; the
        // tenth section stands for eight more streams and has no range.
        for slot in 7..=9 {
            assert!(video[slot - 1].contains("a=x-ssrc-range:1-1\r\n") && video[slot - 1].contains("a=ssrc:1 cname:"), "slot {slot}");
        }
        assert!(video[9].contains("a=x-multi-stream:8 1 1 1\r\n"));
        // The join names the sections that send, by their mids.
        assert_eq!(slots.described().map(|slot| slots.mid(slot)).collect::<Vec<_>>(), vec![1, 2, 3, 4, 5, 6, 18]);

        let answer = server_answer(&teams);
        for slot in slots.all() {
            assert!(sdp::source_stream_id(&answer, &slots.mid(slot).to_string()).is_some(), "slot {slot} has a stream id");
        }
        let templated = sdp::from_teams_answer(&raw, &answer);
        let parsed = SdpAnswer::from_sdp_string(&templated).expect("the answer parses");
        rtc.sdp_api().accept_answer(pending, parsed).expect("the answer is accepted");
        for (i, mid) in video_mids.iter().enumerate() {
            let slot = i + 1;
            let media = rtc.media(*mid).expect("the section is kept");
            let want = if slots.receives_only(slot) { Direction::RecvOnly } else { Direction::SendRecv };
            assert_eq!(media.direction(), want, "slot {slot}");
            // The server's ssrcs for the section are declared on it.
            if slot != 10 {
                assert!(templated.contains(&format!("a=ssrc:{} cname:teams-sfu", 111_307 + 100 * if slot < 10 { slot as u32 - 1 } else { 17 })), "slot {slot}");
            }
        }
        // Ours goes out on 107, a kind of H264, and any offered kind is
        // taken coming in.
        let writer = rtc.writer(video_mids[0]).expect("a writer for the camera");
        let h264: Vec<u8> = writer.payload_params().filter(|p| p.spec().codec == Codec::H264).map(|p| *p.pt()).collect();
        assert_eq!(h264, vec![107, 102, 104, 114, 116, 39]);
        assert!(writer.payload_params().any(|p| p.spec().codec == Codec::Av1 && *p.pt() == 45), "AV1 is taken too");
    }
}

#[cfg(test)]
mod video_rtp_tests {
    use super::*;

    /// A few 320×240 pictures as AV1 (SVT-AV1 through ffmpeg), one temporal
    /// unit each, without their delimiters: what an encoder hands the RTP
    /// stack. None where ffmpeg is not there to make them (the build image
    /// has it).
    fn pictures() -> Option<Vec<Vec<u8>>> {
        let made = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", "testsrc=size=320x240:rate=30", "-frames:v", "4"])
            .args(["-c:v", "libsvtav1", "-preset", "12", "-pix_fmt", "yuv420p", "-f", "obu", "-"])
            .output()
            .ok()?;
        if !made.status.success() || made.stdout.is_empty() {
            return None;
        }
        // The stream is OBUs, each a header byte (its type in bits 3 to
        // 6, an extension byte when bit 2 is set), a LEB128 size and that
        // many bytes; a temporal delimiter (type 2) begins each picture.
        let stream = made.stdout;
        let mut units: Vec<Vec<u8>> = Vec::new();
        let mut at = 0;
        while at < stream.len() {
            let header = stream[at];
            let mut size_at = at + 1 + usize::from(header & 0b100 != 0);
            let (mut size, mut shift) = (0usize, 0);
            loop {
                let byte = *stream.get(size_at)?;
                size |= usize::from(byte & 0x7f) << shift;
                shift += 7;
                size_at += 1;
                if byte & 0x80 == 0 {
                    break;
                }
            }
            let end = size_at + size;
            match (header >> 3) & 0xf {
                2 => units.push(Vec::new()),
                _ => units.last_mut()?.extend_from_slice(stream.get(at..end)?),
            }
            at = end;
        }
        units.retain(|u| !u.is_empty());
        (!units.is_empty()).then_some(units)
    }

    /// Pass packets directly between two engines without using the network.
    fn over_rtp(codec: Codec, pt: u8, units: Vec<Vec<u8>>, mut before_picture: impl FnMut(&mut Rtc, Mid, usize)) -> Vec<Arc<[u8]>> {
        let (addr_a, addr_b): (SocketAddr, SocketAddr) = ("192.168.1.2:40000".parse().expect("address"), "192.168.1.3:40000".parse().expect("address"));
        let (mut a, mut b) = (new_rtc(codec == Codec::Av1), new_rtc(codec == Codec::Av1));
        a.add_local_candidate(Candidate::host(addr_a, "udp").expect("candidate"));
        b.add_local_candidate(Candidate::host(addr_b, "udp").expect("candidate"));
        let mut change = a.sdp_api();
        let mid = change.add_media(MediaKind::Video, Direction::SendRecv, None, None, None);
        let (offer, pending) = change.apply().expect("an offer");
        let answer = b.sdp_api().accept_offer(offer).expect("an answer");
        a.sdp_api().accept_answer(pending, answer).expect("the answer taken");

        let mut now = Instant::now();
        let mut received: Vec<Arc<[u8]>> = Vec::new();
        let count = units.len();
        let mut to_send = units.into_iter().enumerate().peekable();
        for _ in 0..4000 {
            for sender_is_a in [true, false] {
                let (from, to, source, destination) = if sender_is_a { (&mut a, &mut b, addr_a, addr_b) } else { (&mut b, &mut a, addr_b, addr_a) };
                loop {
                    match from.poll_output().expect("output") {
                        Output::Timeout(_) => break,
                        Output::Transmit(t) => {
                            let Ok(contents) = (&*t.contents).try_into() else { continue };
                            let receive = Receive { proto: str0m::net::Protocol::Udp, source, destination, contents };
                            to.handle_input(Input::Receive(now, receive)).expect("input");
                        }
                        Output::Event(Event::MediaData(d)) if !sender_is_a => {
                            assert_eq!(d.params.spec().codec, codec);
                            received.push(d.data);
                        }
                        Output::Event(_) => {}
                    }
                }
            }
            if a.is_connected() && b.is_connected() {
                // Each next picture is sent only after the previous one arrived.
                if to_send.peek().is_some_and(|(i, _)| *i == received.len()) {
                    let (i, unit) = to_send.next().expect("next picture");
                    before_picture(&mut b, mid, i);
                    let writer = a.writer(mid).expect("video writer");
                    let time = MediaTime::new(3000 * i as u64, Frequency::NINETY_KHZ);
                    writer.write(Pt::from(pt), now, time, unit).expect("written");
                }
            }
            if received.len() == count {
                break;
            }
            now += Duration::from_millis(5);
            a.handle_input(Input::Timeout(now)).expect("time");
            b.handle_input(Input::Timeout(now)).expect("time");
        }
        assert_eq!(received.len(), count, "every picture came through");
        received
    }

    #[test]
    fn the_callers_camera_keeps_moving_as_we_turn_ours_on_and_off() {
        let slots = VideoSlots::of_sections(1);
        let units = [32, 96, 160, 224].map(|grey| receive_tests::keyframe(grey).to_vec());
        let received = over_rtp(Codec::H264, H264_PT, units.into(), |receiver, mid, i| {
            if i > 0 {
                let change = video_change(receiver, &[mid], slots, i != 2, false);
                assert!(change.apply().is_none(), "camera toggle changed the negotiated stream");
            }
        });

        let video: Arc<Mutex<VideoState>> = Default::default();
        let (tx, keyframes) = spawn_video_decoder(video.clone(), None, slots).expect("decode thread");
        for data in received {
            tx.send(AccessUnit { mid: Mid::from("1"), codec: Codec::H264, slot: CAMERA_SLOT, data, reset_decoder: false }).expect("queued");
        }
        drop(tx);
        assert_eq!(keyframes.recv_timeout(Duration::from_secs(5)), Err(mpsc::RecvTimeoutError::Disconnected));
        let video = video.lock().expect("video");
        assert!(!video.frames.contains_key(&REMOTE_SHARE));
        let frame = &video.frames[&CAMERA_SLOT];
        assert_eq!(frame.seq, 4);
        let VideoPixels::I420 { y, .. } = &frame.pixels else { panic!("H264 should stay planar") };
        assert!(y[0] > 190, "the final, lightest picture should be visible");
    }

    #[test]
    fn fid_only_offer_declares_primary_and_rtx_and_preserves_rx_ranges() {
        let (addr_a, addr_b): (SocketAddr, SocketAddr) = ("192.168.1.9:40000".parse().expect("a"), "192.168.1.10:40000".parse().expect("b"));
        let (mut rtc, mut peer) = (new_rtc(false), new_rtc(false));
        rtc.add_local_candidate(Candidate::host(addr_a, "udp").expect("a"));
        peer.add_local_candidate(Candidate::host(addr_b, "udp").expect("b"));
        let mut change = rtc.sdp_api();
        let audio = change.add_media(MediaKind::Audio, Direction::SendRecv, None, None, None);
        let video = change.add_media(MediaKind::Video, Direction::SendRecv, None, None, None);
        let (offer, pending) = change.apply().expect("offer");
        let answer = peer.sdp_api().accept_offer(offer).expect("answer");
        rtc.sdp_api().accept_answer(pending, answer).expect("accept");

        // Teams desktop sends FID without a=ssrc: lines.
        let desc = "v=0\r\nm=audio 3480 UDP/TLS/RTP/SAVPF 102\r\na=ssrc:62780 cname:peer\r\n\
            m=video 3480 UDP/TLS/RTP/SAVPF 107 99\r\na=ssrc-group:FID 62781 62831\r\n";
        assert_eq!(expect_peer_streams(&mut rtc, desc, audio, &[video]), 2);
        assert_eq!(rtc.direct_api().stream_rx(&62781u32.into()).and_then(|rx| rx.rtx()), Some(62831u32.into()), "RTX must be paired so NACK stays enabled");
        assert!(rtc.direct_api().stream_rx(&62831u32.into()).is_none(), "RTX SSRC must not be registered as primary");

        // Upgrading a stream that previously had rtx=None attaches its RTX SSRC.
        rtc.direct_api().expect_stream_rx(70001u32.into(), None, video, None);
        let upgrade = "v=0\r\nm=audio 3480 UDP/TLS/RTP/SAVPF 102\r\nm=video 3480 UDP/TLS/RTP/SAVPF 107 99\r\na=ssrc-group:FID 70001 70051\r\n";
        assert_eq!(expect_peer_streams(&mut rtc, upgrade, audio, &[video]), 1);
        assert_eq!(rtc.direct_api().stream_rx(&70001u32.into()).and_then(|s| s.rtx()), Some(70051u32.into()));

        // An answer omitting SSRC lines must never wipe existing ranges.
        let mut ranges = vec![(62780, 62780), (62781, 62880)];
        merge_rx_ranges(&mut ranges, &[(u32::MAX, 0), (u32::MAX, 0)], "v=0\r\nm=audio 9 UDP/TLS/RTP/SAVPF 102\r\nm=video 9 UDP/TLS/RTP/SAVPF 107\r\n");
        assert_eq!(ranges, vec![(62780, 62780), (62781, 62880)]);
    }

    #[test]
    fn non_receiving_video_clears_stale_frame_and_ok_none_streak_requests_keyframe() {
        let slots = VideoSlots::DIRECT;
        let video: Arc<Mutex<VideoState>> = Default::default();
        let (tx, keyframes) = spawn_video_decoder(video.clone(), None, slots).expect("decode thread");
        let mid = Mid::from("1");

        // Feed a real keyframe first, then bare SPS NALs that make OpenH264 return Ok(None) without error.
        let idr = receive_tests::keyframe(128);
        tx.send(AccessUnit { mid, codec: Codec::H264, slot: CAMERA_SLOT, data: idr.clone(), reset_decoder: false }).expect("idr");
        // SPS-only Annex B unit (NAL type 7) decodes to Ok(None) in OpenH264.
        let sps_only: Arc<[u8]> = Arc::from([0, 0, 0, 1, 0x67, 0x42, 0xe0, 0x1f, 0xda, 0x05, 0x82, 0x51]);
        for _ in 0..DECODE_NONE_KEYFRAME_STREAK {
            tx.send(AccessUnit { mid, codec: Codec::H264, slot: CAMERA_SLOT, data: sps_only.clone(), reset_decoder: false }).expect("sps");
        }
        assert_eq!(keyframes.recv_timeout(Duration::from_secs(5)), Ok(mid), "Ok(None) streak must request a keyframe");

        // Verify reset_decoder clears decoder state and accepts a fresh IDR.
        tx.send(AccessUnit { mid, codec: Codec::H264, slot: CAMERA_SLOT, data: idr, reset_decoder: true }).expect("idr after reset");
        drop(tx);
        while keyframes.recv_timeout(Duration::from_secs(2)).is_ok() {}
        assert_eq!(video.lock().expect("video").frames[&CAMERA_SLOT].seq, 2);

        // When a 1:1 peer stops sending video (remote recvonly -> local SendOnly), clear the stale frame.
        let (addr_a, addr_b): (SocketAddr, SocketAddr) = ("192.168.1.2:40010".parse().expect("a"), "192.168.1.3:40010".parse().expect("b"));
        let (mut a, mut b) = (new_rtc(false), new_rtc(false));
        a.add_local_candidate(Candidate::host(addr_a, "udp").expect("a"));
        b.add_local_candidate(Candidate::host(addr_b, "udp").expect("b"));
        let mut ch = a.sdp_api();
        let vmid = ch.add_media(MediaKind::Video, Direction::SendRecv, None, None, None);
        let (offer, pending) = ch.apply().expect("offer");
        let answer = b.sdp_api().accept_offer(offer).expect("answer");
        a.sdp_api().accept_answer(pending, answer).expect("accept");
        clear_non_receiving_video(&a, &[vmid], slots, &video);
        assert!(video.lock().expect("video").frames.contains_key(&CAMERA_SLOT), "receiving stream keeps its frame");

        let mut ch_b = b.sdp_api();
        ch_b.set_direction(vmid, Direction::RecvOnly);
        let (reoffer, pending_b) = ch_b.apply().expect("reoffer");
        let reanswer = a.sdp_api().accept_offer(reoffer).expect("reanswer");
        b.sdp_api().accept_answer(pending_b, reanswer).expect("accept");
        clear_non_receiving_video(&a, &[vmid], slots, &video);
        assert!(!video.lock().expect("video").frames.contains_key(&CAMERA_SLOT), "stopped remote camera must clear its frozen frame");
    }

    #[test]
    fn keyframe_request_targets_active_ssrc_and_rate_limits() {
        let (addr_a, addr_b): (SocketAddr, SocketAddr) = ("192.168.1.2:40020".parse().expect("a"), "192.168.1.3:40020".parse().expect("b"));
        let (mut a, mut b) = (new_rtc(false), new_rtc(false));
        a.add_local_candidate(Candidate::host(addr_a, "udp").expect("a"));
        b.add_local_candidate(Candidate::host(addr_b, "udp").expect("b"));
        let mut ch = a.sdp_api();
        let vmid = ch.add_media(MediaKind::Video, Direction::SendRecv, None, None, None);
        let (offer, pending) = ch.apply().expect("offer");
        let answer = b.sdp_api().accept_offer(offer).expect("answer");
        a.sdp_api().accept_answer(pending, answer).expect("accept");

        a.direct_api().expect_stream_rx(1001u32.into(), Some(1051u32.into()), vmid, None);
        a.direct_api().expect_stream_rx(1002u32.into(), Some(1052u32.into()), vmid, None);
        let active = std::collections::HashMap::from([(vmid, 1002u32)]);
        let mut last_pli = std::collections::HashMap::new();
        assert!(request_video_keyframe(&mut a, &active, &mut last_pli, vmid));
        assert!(!request_video_keyframe(&mut a, &active, &mut last_pli, vmid), "second PLI within cooldown should be rate-limited");
    }

    /// AV1 pictures sent by one engine and received by another, over the
    /// RTP stack's own packets, come out as dav1d decodes: the path a
    /// share that comes as AV1 takes. And a decoded one goes into a
    /// recording as H264.
    #[test]
    fn av1_sent_over_rtp_is_decoded_and_recorded_as_h264() {
        let Some(units) = pictures() else {
            eprintln!("no ffmpeg with SVT-AV1 here; AV1 not tried");
            return;
        };
        let received = over_rtp(Codec::Av1, AV1_PT.0, units, |_, _, _| {});
        assert_eq!(received.len(), 4);
        let mut decoder = StreamDecoder::new(Codec::Av1).expect("an AV1 decoder");
        let mut again = crate::call::av1::ForRecording::new().expect("an encoder");
        let mut h264 = openh264::decoder::Decoder::new().expect("an H264 decoder");
        let mut shown = 0;
        for unit in &received {
            let Some(frame) = decoder.decode(unit, shown + 1).expect("decoded") else { continue };
            let (w, h) = (frame.width as usize, frame.height as usize);
            let VideoPixels::Bgra(bgra) = frame.pixels else { panic!("the AV1 recorder takes BGRA") };
            assert_eq!((w, h, bgra.len()), (320, 240, 320 * 240 * 4));
            // The test card is not one flat colour.
            assert!(bgra.chunks_exact(4).any(|px| px[..3] != bgra[..3]));
            shown += 1;
            let (rw, rh, recorded) = again.encode(&bgra, w, h).expect("encoded for the recording");
            assert_eq!((rw, rh), (320, 240));
            use openh264::formats::YUVSource as _;
            let picture = h264.decode(&recorded).expect("the recording's picture decodes").expect("a picture");
            assert_eq!(picture.dimensions(), (320, 240));
        }
        assert_eq!(shown, 4, "every picture was shown");
    }
}

#[cfg(test)]
mod tone_tests {
    use super::*;

    /// What the tone's thread sends is heard as a tone at the other end:
    /// its frames, through Opus and back, are about as loud as they went
    /// in, with no step where one frame ends and the next begins.
    #[test]
    fn the_tone_comes_out_of_opus_as_loud_as_it_went_in() {
        let mut encoder = audiopus::coder::Encoder::new(audiopus::SampleRate::Hz48000, audiopus::Channels::Mono, audiopus::Application::Voip).unwrap();
        encoder.set_bitrate(audiopus::Bitrate::BitsPerSecond(32_000)).unwrap();
        let mut decoder = audiopus::coder::Decoder::new(audiopus::SampleRate::Hz48000, audiopus::Channels::Mono).unwrap();
        let rms = |pcm: &[i16]| (pcm.iter().map(|s| (*s as f32 / 32768.0).powi(2)).sum::<f32>() / pcm.len() as f32).sqrt();
        let (mut phase, mut packet, mut heard) = (0f32, vec![0u8; 1500], vec![0i16; OPUS_FRAME]);
        let (mut last, mut loud) = (0i16, Vec::new());
        for n in 0..50 {
            let frame = tone_frame(&mut phase);
            assert_eq!(frame.len(), OPUS_FRAME);
            // A quarter of full scale as a sine: 0.25 / sqrt(2).
            assert!((rms(&frame) - 0.177).abs() < 0.005, "frame {n} went in at {}", rms(&frame));
            if n > 0 {
                assert!((frame[0] - last).abs() < 600, "a step of {} between frames {} and {n}", frame[0] - last, n - 1);
            }
            last = frame[OPUS_FRAME - 1];
            let len = encoder.encode(&frame, &mut packet).unwrap();
            assert!(len > 2, "frame {n} was encoded as silence ({len} bytes)");
            let got = decoder.decode(Some(audiopus::packet::Packet::try_from(&packet[..len]).unwrap()), audiopus::MutSignals::try_from(&mut heard[..]).unwrap(), false).unwrap();
            loud.push(rms(&heard[..got]));
        }
        // (The first frames are the codec settling.)
        let settled = &loud[10..];
        assert!(settled.iter().all(|level| (0.12..0.24).contains(level)), "{settled:?}");
    }
}

#[cfg(test)]
mod failure_tests {
    use super::*;

    fn audio_shared() -> AudioShared {
        AudioShared {
            frame_tx: mpsc::channel().0,
            playback: Default::default(),
            render_hot: Default::default(),
            muted: Default::default(),
            speaking: Default::default(),
            level: Default::default(),
            stop: Default::default(),
            rtp_ts: Default::default(),
            recorder: None,
        }
    }

    /// In a process of its own, with an ALSA that knows no device and no
    /// PipeWire to ask: a build machine's may give a stand-in.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_missing_microphone_leaves_the_call_its_sound() {
        let nothing = std::env::temp_dir().join(format!("teams-no-sound-{}", std::process::id()));
        std::fs::create_dir_all(&nothing).unwrap();
        std::fs::write(nothing.join("alsa.conf"), "# no devices\n").unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "call::media::failure_tests::audio_opens_with_no_device"])
            .env("ALSA_CONFIG_PATH", nothing.join("alsa.conf"))
            .env("XDG_RUNTIME_DIR", &nothing)
            .env("PIPEWIRE_REMOTE", "none")
            .output()
            .unwrap();
        let _ = std::fs::remove_dir_all(&nothing);
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && said.contains("1 passed"), "{said}");
    }

    #[test]
    #[ignore = "run by a_missing_microphone_leaves_the_call_its_sound"]
    fn audio_opens_with_no_device() {
        for host in cpal::available_hosts().into_iter().filter_map(|id| cpal::host_from_id(id).ok()) {
            let opened = open_audio_streams(&host, MicSource::Default, None, None, &audio_shared());
            assert!(opened.is_ok(), "{:?}: {:#}", host.id(), opened.err().unwrap());
        }
    }

    #[test]
    fn a_still_screen_answers_a_keyframe_request() {
        let (frames, frames_rx) = mpsc::sync_channel(2);
        let (out, sent) = mpsc::channel();
        let (wanted, stop) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let (w, s) = (wanted.clone(), stop.clone());
        let encoder = std::thread::spawn(move || screen_encode_loop(frames_rx, 2, out, Default::default(), w, s, None));
        frames.send(crate::call::screen::ScreenFrame { width: 64, height: 48, rgb: vec![9; 64 * 48 * 3] }).unwrap();
        sent.recv_timeout(Duration::from_secs(5)).expect("the first frame");
        assert!(sent.recv_timeout(Duration::from_millis(500)).is_err(), "nothing changed and nobody asked");
        wanted.store(true, Ordering::Relaxed);
        let again = sent.recv_timeout(Duration::from_secs(5));
        stop.store(true, Ordering::Relaxed);
        encoder.join().unwrap().unwrap();
        let again = again.expect("a keyframe of the screen as it still is");
        // An IDR slice is NAL type 5.
        assert!(again.data.windows(4).any(|w| w[..3] == [0, 0, 1] && w[3] & 0x1f == 5), "not a keyframe");
    }

    #[test]
    fn an_unreachable_address_does_not_end_the_media_socket() {
        use std::io::ErrorKind;
        assert!([ErrorKind::WouldBlock, ErrorKind::TimedOut, ErrorKind::ConnectionReset, ErrorKind::Interrupted].into_iter().all(passing));
        assert!(!passing(ErrorKind::NotConnected));
    }

    #[test]
    fn a_stun_answer_cut_inside_its_padding_is_no_address() {
        assert_eq!(stun_mapped_address(&[0x80, 0x22, 0, 1, b'x'], &[0; 12]), None);
    }
}
