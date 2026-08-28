//! Pure-Rust media plane for Teams calls: `str0m` (ICE/DTLS-SRTP/RTP),
//! `cpal` (mic + speaker), `audiopus` (Opus, libopus built in-crate),
//! `nnnoiseless` (RNNoise ML denoise), `rubato` (resampling). No system
//! GStreamer needed; `cargo build` is the whole story.
//!
//! Shape: three threads and a couple of channels.
//! - **net**: owns the `Rtc` and the UDP socket, and is the only thing that
//!   mutates the engine (str0m's single-mutation invariant). Sends encoded mic
//!   frames it receives over a channel, decodes incoming Opus into the
//!   playback ring.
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
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use str0m::change::SdpAnswer;
use str0m::format::Codec;
use str0m::media::{Direction, Frequency, MediaKind, MediaTime, Mid, Pt};
use str0m::net::Receive;
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc};

/// Everything runs at 48 kHz mono internally (Opus' native rate).
pub const SAMPLE_RATE: u32 = 48_000;
/// RNNoise frame: 10 ms.
const DENOISE_FRAME: usize = 480;
/// Opus frame: 20 ms.
const OPUS_FRAME: usize = 960;
/// Opus payload type we offer (Teams' answer keeps it).
const OPUS_PT: u8 = 111;
/// RNNoise voice probability above which a 10 ms frame counts as speech.
const VAD_THRESHOLD: f32 = 0.5;
/// Frames (10 ms each) to keep transmitting after speech stops.
const VAD_HANGOVER_FRAMES: u32 = 30;

/// How to feed the send side.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MicSource {
    /// Default system input device.
    Default,
    /// Send nothing (headless probing without a mic).
    Silence,
}

enum Cmd {
    Answer(String),
    Stop,
}

/// An encoded Opus frame with its RTP timestamp (48 kHz units).
struct Frame {
    rtp_ts: u32,
    data: Vec<u8>,
}

/// A live media session. Drop to stop everything.
pub struct RustMedia {
    offer: String,
    cmd_tx: mpsc::Sender<Cmd>,
    connected: Arc<AtomicBool>,
    muted: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
}

impl RustMedia {
    /// Bind a socket, build the `Rtc`, create the SDP offer (with our host
    /// candidate inline), and start the network + audio threads.
    pub fn new(mic: MicSource) -> Result<Self> {
        let local_ip = local_ip()?;
        let socket = UdpSocket::bind(SocketAddr::new(local_ip, 0)).context("binding media socket")?;
        socket
            .set_read_timeout(Some(Duration::from_millis(20)))
            .context("socket read timeout")?;
        let local_addr = socket.local_addr().context("socket local addr")?;

        let mut rtc = Rtc::builder()
            .clear_codecs()
            .enable_opus(true)
            .set_ice_lite(false)
            .build(Instant::now());
        let cand = Candidate::host(local_addr, "udp").context("host candidate")?;
        rtc.add_local_candidate(cand);
        let mut change = rtc.sdp_api();
        let mid = change.add_media(MediaKind::Audio, Direction::SendRecv, None, None, None);
        let (offer, pending) = change.apply().context("no SDP changes to offer")?;
        let offer_text = offer.to_sdp_string();
        log::info!("str0m offer: {} bytes, mid={mid}", offer_text.len());

        let (cmd_tx, cmd_rx) = mpsc::channel::<Cmd>();
        let (frame_tx, frame_rx) = mpsc::channel::<Frame>();
        let connected = Arc::new(AtomicBool::new(false));
        let muted = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let playback: Arc<Mutex<VecDeque<f32>>> = Arc::new(Mutex::new(VecDeque::new()));

        // Network engine thread.
        {
            let connected = connected.clone();
            let stop = stop.clone();
            let playback = playback.clone();
            std::thread::Builder::new()
                .name("teams-media-net".into())
                .spawn(move || {
                    net_loop(rtc, socket, mid, Some(pending), cmd_rx, frame_rx, playback, connected, stop)
                })
                .context("spawning net thread")?;
        }
        // Audio I/O + encode thread (owns the cpal streams; they aren't Send).
        {
            let muted = muted.clone();
            let stop = stop.clone();
            let playback = playback.clone();
            std::thread::Builder::new()
                .name("teams-media-audio".into())
                .spawn(move || {
                    if let Err(e) = audio_loop(mic, frame_tx, playback, muted, stop) {
                        log::warn!("audio loop ended: {e:#}");
                    }
                })
                .context("spawning audio thread")?;
        }

        Ok(Self {
            offer: offer_text,
            cmd_tx,
            connected,
            muted,
            stop,
        })
    }

    /// The raw WebRTC offer (feed through `sdp::to_teams_offer`).
    pub fn create_offer(&self) -> Result<String> {
        Ok(self.offer.clone())
    }

    /// Apply the (templated) answer.
    pub fn set_answer(&self, answer_sdp: &str) -> Result<()> {
        self.cmd_tx
            .send(Cmd::Answer(answer_sdp.to_string()))
            .map_err(|_| anyhow::anyhow!("media engine is gone"))
    }

    pub fn is_connected(&self) -> bool {
        self.connected.load(Ordering::Relaxed)
    }

    pub fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::Relaxed);
    }
}

impl Drop for RustMedia {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.cmd_tx.send(Cmd::Stop);
    }
}

/// The IP a default-route socket would source from (our host candidate).
fn local_ip() -> Result<IpAddr> {
    let probe = UdpSocket::bind("0.0.0.0:0").context("probe socket")?;
    probe
        .connect("52.115.0.1:3478")
        .context("probe connect (no default route?)")?;
    Ok(probe.local_addr().context("probe local addr")?.ip())
}

#[allow(clippy::too_many_arguments)]
fn net_loop(
    mut rtc: Rtc,
    socket: UdpSocket,
    mid: Mid,
    mut pending: Option<str0m::change::SdpPendingOffer>,
    cmd_rx: mpsc::Receiver<Cmd>,
    frame_rx: mpsc::Receiver<Frame>,
    playback: Arc<Mutex<VecDeque<f32>>>,
    connected: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
) {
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

    // Drain helper: run poll_output until Timeout, honouring the single-mutation
    // invariant. Returns the next deadline.
    let drain = |rtc: &mut Rtc,
                     decoder: &mut audiopus::coder::Decoder,
                     pcm: &mut Vec<i16>|
     -> Instant {
        loop {
            match rtc.poll_output() {
                Ok(Output::Timeout(t)) => return t,
                Ok(Output::Transmit(t)) => {
                    if let Err(e) = socket.send_to(&t.contents, t.destination) {
                        log::debug!("send_to {}: {e}", t.destination);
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
                                let (t, pk, sm) = rx_stats.get();
                                rx_stats.set((t, pk + 1, sm + n));
                                if t.elapsed() >= Duration::from_secs(2) {
                                    log::info!("rx: {} audio pkts, {} samples decoded", pk + 1, sm + n);
                                    rx_stats.set((Instant::now(), 0, 0));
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
    let mut last_ts: Option<u32> = None;
    while !stop.load(Ordering::Relaxed) && rtc.is_alive() {
        // Commands (answer / stop).
        while let Ok(cmd) = cmd_rx.try_recv() {
            match cmd {
                Cmd::Stop => return,
                Cmd::Answer(text) => {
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
                    match rtc.sdp_api().accept_answer(p, answer) {
                        Ok(()) => log::info!("answer accepted"),
                        Err(e) => log::warn!("accept_answer: {e}"),
                    }
                    // Teams' SFU sends audio on the SSRC(s) from its
                    // `x-ssrc-range` (translated to `a=ssrc` lines by
                    // `sdp::from_teams_answer`) and never sets the `mid` RTP
                    // header extension, so str0m can't map the stream
                    // dynamically. Declare each SSRC as an expected rx stream
                    // explicitly, or every incoming packet is dropped.
                    let mut declared: Vec<u32> = text
                        .lines()
                        .filter_map(|l| l.strip_prefix("a=ssrc:"))
                        .filter_map(|l| l.split_whitespace().next()?.parse::<u32>().ok())
                        .collect();
                    declared.dedup();
                    for ssrc in declared {
                        if rtc.direct_api().stream_rx(&ssrc.into()).is_none() {
                            rtc.direct_api().expect_stream_rx(ssrc.into(), None, mid, None);
                        }
                        let known = rtc.direct_api().stream_rx(&ssrc.into()).is_some();
                        log::info!("rx stream ssrc {ssrc}: {}", if known { "expected" } else { "NOT mapped" });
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
            last_ts = Some(f.rtp_ts);
            if let Err(e) = writer.write(p, Instant::now(), rtp_time, f.data) {
                log::debug!("writer.write: {e}");
            }
            deadline = drain(&mut rtc, &mut decoder, &mut pcm);
        }
        // Network input or timeout.
        let now = Instant::now();
        let wait = deadline.saturating_duration_since(now).min(Duration::from_millis(20));
        let _ = socket.set_read_timeout(Some(wait.max(Duration::from_millis(1))));
        match socket.recv_from(&mut buf) {
            Ok((n, source)) => {
                let recv = Receive {
                    proto: str0m::net::Protocol::Udp,
                    source,
                    destination: local_addr,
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
            Err(e)
                if e.kind() == std::io::ErrorKind::WouldBlock
                    || e.kind() == std::io::ErrorKind::TimedOut =>
            {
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
    let _ = last_ts;
    log::info!("media net loop ended");
}

/// Capture + denoise + encode, and playback. Owns the cpal streams.
fn audio_loop(
    mic: MicSource,
    frame_tx: mpsc::Sender<Frame>,
    playback: Arc<Mutex<VecDeque<f32>>>,
    muted: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
) -> Result<()> {
    let host = cpal::default_host();

    // ---- Playback ----
    let _out_stream = match host.default_output_device() {
        Some(dev) => {
            let cfg = pick_config(&dev, false)?;
            let channels = cfg.channels() as usize;
            let rate = cfg.sample_rate();
            log::info!(
                "speaker: {} ({} ch, {} Hz, {:?})",
                dev.to_string(),
                channels,
                rate,
                cfg.sample_format()
            );
            let mut resampler = Resampler::new(SAMPLE_RATE, rate)?;
            let ring = playback.clone();
            let mut pending: VecDeque<f32> = VecDeque::new();
            let stream = dev
                .build_output_stream(
                    cfg.config(),
                    move |out: &mut [f32], _| {
                        let frames = out.len() / channels.max(1);
                        // Pull 48k mono, resample to device rate, fan out.
                        while pending.len() < frames {
                            let chunk: Vec<f32> = {
                                let mut r = ring.lock().unwrap();
                                (0..DENOISE_FRAME).map(|_| r.pop_front().unwrap_or(0.0)).collect()
                            };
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
            Some(stream)
        }
        None => {
            log::warn!("no default output device; no playback");
            None
        }
    };

    // ---- Capture ----
    let _in_stream = if mic == MicSource::Default {
        let dev = host
            .default_input_device()
            .context("no default input device")?;
        let cfg = pick_config(&dev, true)?;
        let channels = cfg.channels() as usize;
        let rate = cfg.sample_rate();
        log::info!(
            "mic: {} ({} ch, {} Hz, {:?})",
            dev.to_string(),
            channels,
            rate,
            cfg.sample_format()
        );
        let (raw_tx, raw_rx) = mpsc::channel::<Vec<f32>>();
        // Encode thread: keeps the RT callback trivial.
        {
            let frame_tx = frame_tx.clone();
            let muted = muted.clone();
            let stop = stop.clone();
            std::thread::Builder::new()
                .name("teams-media-encode".into())
                .spawn(move || {
                    if let Err(e) = encode_loop(raw_rx, rate, channels, frame_tx, muted, stop) {
                        log::warn!("encode loop ended: {e:#}");
                    }
                })
                .context("spawning encode thread")?;
        }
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
        Some(stream)
    } else {
        None
    };

    // Park until stopped; the streams live as long as this thread.
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

/// Raw device samples → 48 kHz mono → RNNoise → Opus → frames to `net`.
fn encode_loop(
    raw_rx: mpsc::Receiver<Vec<f32>>,
    rate: u32,
    channels: usize,
    frame_tx: mpsc::Sender<Frame>,
    muted: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
) -> Result<()> {
    let mut resampler = Resampler::new(rate, SAMPLE_RATE)?;
    let mut denoise = nnnoiseless::DenoiseState::new();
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

    let mut mono48: VecDeque<f32> = VecDeque::new();
    let mut clean: Vec<f32> = Vec::new();
    let mut first_denoise = true;
    let mut hangover: u32 = 0;
    let mut rtp_ts: u32 = rand::random();
    let mut opus_out = vec![0u8; 1500];
    let mut denoise_in = [0f32; DENOISE_FRAME];
    let mut denoise_out = [0f32; DENOISE_FRAME];
    // Periodic diagnostics: input level, VAD, how much we actually send.
    let mut st = (Instant::now(), 0f32, 0f32, 0u32, 0u32, 0u32, 0usize); // (t, sumsq, maxvad, frames, gated, sent, bytes)

    while !stop.load(Ordering::Relaxed) {
        let raw = match raw_rx.recv_timeout(Duration::from_millis(100)) {
            Ok(r) => r,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        // Downmix to mono, resample to 48k.
        let mono: Vec<f32> = raw
            .chunks(channels.max(1))
            .map(|fr| fr.iter().sum::<f32>() / fr.len() as f32)
            .collect();
        mono48.extend(resampler.process(&mono));

        // Denoise in 10 ms frames (RNNoise wants i16-range floats).
        while mono48.len() >= DENOISE_FRAME {
            for s in denoise_in.iter_mut() {
                *s = mono48.pop_front().unwrap_or(0.0) * 32767.0;
            }
            st.1 += denoise_in.iter().map(|x| (x / 32767.0).powi(2)).sum::<f32>();
            st.3 += 1;
            let vad = denoise.process_frame(&mut denoise_out, &denoise_in);
            st.2 = st.2.max(vad);
            if first_denoise {
                first_denoise = false; // RNNoise's first frame is warm-up garbage.
                continue;
            }
            // Gate on RNNoise's ML voice-activity probability (with a short
            // hangover so word endings aren't clipped). Denoised silence still
            // carries a little residual that keeps Opus DTX from engaging, so
            // zero non-speech frames outright: that's what makes us go quiet on
            // the wire like the real client.
            if vad > VAD_THRESHOLD {
                hangover = VAD_HANGOVER_FRAMES;
            } else if hangover > 0 {
                hangover -= 1;
            }
            if hangover > 0 {
                clean.extend(denoise_out.iter().map(|s| (s / 32767.0).clamp(-1.0, 1.0)));
            } else {
                st.4 += 1;
                clean.extend(std::iter::repeat(0.0f32).take(DENOISE_FRAME));
            }
            if st.0.elapsed() >= Duration::from_secs(2) && st.3 > 0 {
                let rms_db = 10.0 * (st.1 / (st.3 as f32 * DENOISE_FRAME as f32)).max(1e-12).log10();
                log::info!(
                    "mic: rms {rms_db:.0} dBFS, max vad {:.2}, gated {}/{} frames, sent {} pkts ({} B)",
                    st.2, st.4, st.3, st.5, st.6
                );
                st = (Instant::now(), 0.0, 0.0, 0, 0, 0, 0);
            }
        }

        // Encode in 20 ms frames.
        while clean.len() >= OPUS_FRAME {
            let frame: Vec<i16> = clean
                .drain(..OPUS_FRAME)
                .map(|s| (s * 32767.0) as i16)
                .collect();
            let ts = rtp_ts;
            rtp_ts = rtp_ts.wrapping_add(OPUS_FRAME as u32);
            if muted.load(Ordering::Relaxed) {
                continue; // muted: send nothing at all (like Electron)
            }
            let n = encoder.encode(&frame, &mut opus_out).context("opus encode")?;
            // DTX frames are 1–2 bytes: don't transmit them.
            if n <= 2 {
                continue;
            }
            st.5 += 1;
            st.6 += n;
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
        .map(|r| r.clone().with_sample_rate(SAMPLE_RATE));
    match pick {
        Some(c) => Ok(c),
        None => if input {
            dev.default_input_config().context("input config")
        } else {
            dev.default_output_config().context("output config")
        },
    }
}
