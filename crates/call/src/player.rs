//! A video player for shared files, pure Rust: symphonia demuxes the MP4
//! and decodes its AAC, rusty_h264-decoder decodes the H.264, and the
//! sound plays through cpal. The sound drives the clock when there is any
//! (the wall clock otherwise); frames are shown as their time comes.
//! Playing, pausing and seeking are asked of the decode thread, which
//! owns everything. A call recorded on this computer plays through the
//! same player: its two sound tracks mixed, its shared screen decoded by
//! openh264 (as the recorder's thumbnails are).
//!
//! The pictures are kept as BGRA for [`Player::latest_frame`] (gpui draws
//! that), or handed as they come due to a sink as NV12 (the decoder's
//! 4:2:0 planes repacked, no colour conversion: a UI that converts on the
//! GPU, such as rune's `NativeSurface`, takes that).

use std::collections::VecDeque;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;
#[cfg(test)]
use std::time::Instant;

use anyhow::{bail, Context, Result};
use symphonia::core::codecs::CODEC_TYPE_NULL;
use symphonia::core::formats::FormatReader;

mod seek;
mod speed;
#[cfg(test)]
mod speed_tests;

use speed::{Sound, WallClock};
use teams_model::call::PlaybackSpeed;

use crate::call::media::{VideoFrame, SAMPLE_RATE};

/// What the UI reads of the player.
#[derive(Default)]
struct Shared {
    frame: Mutex<Option<VideoFrame>>,
    position_ms: AtomicU64,
    duration_ms: AtomicU64,
    playing: AtomicBool,
    /// File playback is requested, but the first sound and pictures aren't ready together yet.
    buffering: AtomicBool,
    speed_quarters: AtomicU8,
    ended: AtomicBool,
    muted: AtomicBool,
    /// Loudness 0..=1, as f32 bits.
    volume: AtomicU32,
    error: Mutex<Option<String>>,
}

impl Shared {
    fn speed(&self) -> u8 {
        match self.speed_quarters.load(Ordering::Relaxed) {
            0 => PlaybackSpeed::Normal as u8,
            quarters => quarters,
        }
    }
}

enum Ctrl {
    Play,
    Pause,
    Seek(u64),
    Stop,
}

/// A picture as NV12: the luma plane, then the chroma interleaved (Cb,
/// Cr), each row tightly packed. Both sides are even: a picture of an odd
/// width or height loses its last column or row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Nv12Frame {
    pub width: u32,
    pub height: u32,
    pub y: Vec<u8>,
    pub uv: Vec<u8>,
    /// Counts up from 1 with each picture shown.
    pub seq: u64,
    /// A paused seek may deliver only one picture. Always show it.
    pub seek_preview: bool,
}

/// Where the pictures go as their time comes, called on the player's
/// thread (so keep it short: hand the frame on). `None`: nothing is to
/// show now (a recording sought to before its share began).
pub type Nv12Sink = Box<dyn FnMut(Option<Nv12Frame>) + Send>;

/// What the decode thread makes of each picture.
enum Output {
    /// BGRA, kept for [`Player::latest_frame`].
    Bgra,
    /// NV12, handed to the sink.
    Nv12(Nv12Sink),
}

/// A picture on its way to being shown, as [`Output`] wants it.
enum Picture {
    Bgra(VideoFrame),
    Nv12(Nv12Frame),
}

impl Output {
    /// A decoded 4:2:0 picture, `w` by `h`, its planes `strides` apart
    /// (luma, then each chroma), as this output takes it. `None` when its
    /// planes are shorter than its size says.
    fn picture(&self, w: usize, h: usize, planes: (&[u8], &[u8], &[u8]), strides: (usize, usize, usize), seq: u64) -> Option<Picture> {
        match self {
            Output::Bgra => {
                let bgra = i420_to_bgra(w, h, planes, strides);
                Some(Picture::Bgra(VideoFrame { width: w as u32, height: h as u32, bgra: Arc::new(bgra), seq }))
            }
            Output::Nv12(_) => i420_to_nv12(w, h, planes, strides, seq).map(Picture::Nv12),
        }
    }

    /// [`Output::picture`] for a picture handed over whole, its planes
    /// tightly packed (rusty_h264's): for NV12 the luma plane is taken as
    /// it is, not copied, when the sides are even.
    fn tight_picture(&self, w: usize, h: usize, y: Vec<u8>, u: &[u8], v: &[u8], seq: u64) -> Option<Picture> {
        let cw = w.div_ceil(2);
        match self {
            Output::Nv12(_) => tight_i420_to_nv12(w, h, y, u, v, seq).map(Picture::Nv12),
            Output::Bgra => self.picture(w, h, (&y, u, v), (w, cw, cw), seq),
        }
    }

    /// Show `picture`: kept for the UI to read, or handed to the sink.
    fn show(&mut self, shared: &Shared, picture: Picture, seek_preview: bool) {
        match (self, picture) {
            (Output::Nv12(sink), Picture::Nv12(mut frame)) => {
                frame.seek_preview = seek_preview;
                sink(Some(frame));
            }
            (_, Picture::Bgra(frame)) => *shared.frame.lock().unwrap_or_else(|p| p.into_inner()) = Some(frame),
            // A picture made for the other output: none is.
            (Output::Bgra, Picture::Nv12(_)) => {}
        }
    }

    /// Nothing is to show now.
    fn clear(&mut self, shared: &Shared) {
        match self {
            Output::Bgra => *shared.frame.lock().unwrap_or_else(|p| p.into_inner()) = None,
            Output::Nv12(sink) => sink(None),
        }
    }
}

/// A file being played. Dropping it stops playback.
pub struct Player {
    shared: Arc<Shared>,
    ctrl: mpsc::Sender<Ctrl>,
}

impl Player {
    /// Start playing the file at `path` at once.
    pub fn open(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path).context("reading the video")?;
        Self::open_bytes(bytes)
    }

    /// Start playing a file read into memory (`bytes`) at once.
    pub fn open_bytes(bytes: Vec<u8>) -> Result<Self> {
        Self::start_file(bytes, Output::Bgra)
    }

    /// [`Player::open_bytes`], each picture handed to `sink` as NV12 as its
    /// time comes rather than kept for [`Player::latest_frame`].
    pub fn open_bytes_nv12(bytes: Vec<u8>, sink: Nv12Sink) -> Result<Self> {
        Self::start_file(bytes, Output::Nv12(sink))
    }

    fn start_file(bytes: Vec<u8>, out: Output) -> Result<Self> {
        let shared = Arc::new(Shared::default());
        shared.buffering.store(true, Ordering::Relaxed);
        shared.playing.store(true, Ordering::Relaxed);
        shared.volume.store(1.0f32.to_bits(), Ordering::Relaxed);
        let (ctrl, rx) = mpsc::channel();
        let worker = shared.clone();
        std::thread::Builder::new()
            .name("video-player".into())
            .spawn(move || {
                if let Err(e) = run(bytes, worker.clone(), rx, out) {
                    log::warn!("video player: {e:#}");
                    *worker.error.lock().unwrap_or_else(|p| p.into_inner()) = Some(format!("{e:#}"));
                    worker.playing.store(false, Ordering::Relaxed);
                }
            })
            .context("player thread")?;
        Ok(Self { shared, ctrl })
    }

    /// Play a call recorded on this computer (`call::record`): what
    /// everyone else said and what we said mixed, and the shared screen,
    /// on the sound's clock. Starts paused at the beginning.
    pub fn open_recording(dir: &Path) -> Result<Self> {
        Self::start_recording(dir, Output::Bgra)
    }

    /// [`Player::open_recording`], the shared screen's pictures handed to
    /// `sink` as NV12 as their time comes.
    pub fn open_recording_nv12(dir: &Path, sink: Nv12Sink) -> Result<Self> {
        Self::start_recording(dir, Output::Nv12(sink))
    }

    fn start_recording(dir: &Path, out: Output) -> Result<Self> {
        let recording = Recording::open(dir)?;
        let shared = Arc::new(Shared::default());
        shared.volume.store(1.0f32.to_bits(), Ordering::Relaxed);
        shared.duration_ms.store(recording.duration_ms, Ordering::Relaxed);
        let (ctrl, rx) = mpsc::channel();
        let worker = shared.clone();
        std::thread::Builder::new()
            .name("recording-player".into())
            .spawn(move || {
                if let Err(e) = run_recording(recording, worker.clone(), rx, out) {
                    log::warn!("recording player: {e:#}");
                    *worker.error.lock().unwrap_or_else(|p| p.into_inner()) = Some(format!("{e:#}"));
                    worker.playing.store(false, Ordering::Relaxed);
                }
            })
            .context("player thread")?;
        Ok(Self { shared, ctrl })
    }

    /// Nothing to do on a tick; the thread keeps the state fresh.
    pub fn poll(&mut self) {}

    pub fn latest_frame(&self) -> Option<VideoFrame> {
        self.shared.frame.lock().ok()?.clone()
    }

    pub fn position(&self) -> Duration {
        Duration::from_millis(self.shared.position_ms.load(Ordering::Relaxed))
    }

    pub fn duration(&self) -> Duration {
        Duration::from_millis(self.shared.duration_ms.load(Ordering::Relaxed))
    }

    pub fn is_playing(&self) -> bool {
        self.shared.playing.load(Ordering::Relaxed)
    }

    pub fn has_ended(&self) -> bool {
        self.shared.ended.load(Ordering::Relaxed)
    }

    pub fn is_muted(&self) -> bool {
        self.shared.muted.load(Ordering::Relaxed)
    }

    pub fn error(&self) -> Option<String> {
        self.shared.error.lock().ok()?.clone()
    }

    pub fn play(&mut self) {
        let _ = self.ctrl.send(Ctrl::Play);
    }

    pub fn pause(&mut self) {
        let _ = self.ctrl.send(Ctrl::Pause);
    }

    pub fn toggle(&mut self) {
        if self.is_playing() {
            self.pause();
        } else {
            self.play();
        }
    }

    pub fn seek(&mut self, to: Duration) {
        let duration = self.duration();
        let ms = if duration.is_zero() { to } else { to.min(duration) }.as_millis() as u64;
        // A slider release immediately reads the position again, before
        // the worker has necessarily received the command.
        self.shared.position_ms.store(ms, Ordering::Relaxed);
        self.shared.ended.store(false, Ordering::Relaxed);
        let _ = self.ctrl.send(Ctrl::Seek(ms));
    }

    pub fn set_speed(&self, speed: PlaybackSpeed) {
        self.shared.speed_quarters.store(speed as u8, Ordering::Relaxed);
    }

    pub fn set_muted(&self, muted: bool) {
        self.shared.muted.store(muted, Ordering::Relaxed);
    }

    /// Loudness, 0 (silent) to 1 (as recorded).
    pub fn volume(&self) -> f32 {
        f32::from_bits(self.shared.volume.load(Ordering::Relaxed))
    }

    pub fn set_volume(&self, volume: f32) {
        self.shared.volume.store(volume.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.ctrl.send(Ctrl::Stop);
    }
}

/// The H.264 decoder configuration from the file's `avcC` box: the SPS and
/// PPS as Annex B units, and how many bytes prefix each unit in samples.
struct AvcConfig {
    parameter_sets: Vec<u8>,
    length_size: usize,
}

fn find_avc_config(bytes: &[u8]) -> Option<AvcConfig> {
    let mut from = 0;
    while let Some(i) = bytes[from..].windows(4).position(|w| w == b"avcC").map(|i| i + from) {
        from = i + 4;
        let rec = &bytes[i + 4..];
        if rec.len() < 7 || rec[0] != 1 {
            continue;
        }
        let length_size = (rec[4] & 0x03) as usize + 1;
        let mut out = Vec::new();
        let mut p = 6;
        let sps_count = (rec[5] & 0x1F) as usize;
        let mut take = |p: &mut usize, count: usize| -> Option<()> {
            for _ in 0..count {
                let len = u16::from_be_bytes([*rec.get(*p)?, *rec.get(*p + 1)?]) as usize;
                *p += 2;
                out.extend_from_slice(&[0, 0, 0, 1]);
                out.extend_from_slice(rec.get(*p..*p + len)?);
                *p += len;
            }
            Some(())
        };
        take(&mut p, sps_count)?;
        let pps_count = *rec.get(p)? as usize;
        p += 1;
        take(&mut p, pps_count)?;
        if !out.is_empty() {
            return Some(AvcConfig { parameter_sets: out, length_size });
        }
    }
    None
}

/// A length-prefixed sample as Annex B: each unit behind a start code.
/// Returns whether the sample holds an IDR picture.
fn annex_b(sample: &[u8], length_size: usize, out: &mut Vec<u8>) -> bool {
    let mut idr = false;
    let mut p = 0;
    while p + length_size <= sample.len() {
        let mut len = 0usize;
        for b in &sample[p..p + length_size] {
            len = (len << 8) | *b as usize;
        }
        p += length_size;
        let Some(unit) = sample.get(p..p + len) else { break };
        if unit.first().map(|b| b & 0x1F) == Some(5) {
            idr = true;
        }
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(unit);
        p += len;
    }
    idr
}

/// A 4:2:0 picture, its planes `strides` apart, as BGRA (BT.601, limited
/// range).
fn i420_to_bgra(w: usize, h: usize, (py, pu, pv): (&[u8], &[u8], &[u8]), (ys, us, vs): (usize, usize, usize)) -> Vec<u8> {
    let mut out = vec![0u8; w * h * 4];
    for y in 0..h {
        let Some(row_y) = py.get(y * ys..y * ys + w) else { break };
        let (urow, vrow) = ((y / 2) * us, (y / 2) * vs);
        let out_row = &mut out[y * w * 4..(y + 1) * w * 4];
        for x in 0..w {
            let (ui, vi) = (urow + x / 2, vrow + x / 2);
            let (u, v) = (pu.get(ui).copied().unwrap_or(128) as i32 - 128, pv.get(vi).copied().unwrap_or(128) as i32 - 128);
            let c = (row_y[x] as i32 - 16) * 298;
            let r = (c + 409 * v + 128) >> 8;
            let g = (c - 100 * u - 208 * v + 128) >> 8;
            let b = (c + 516 * u + 128) >> 8;
            let px = &mut out_row[x * 4..x * 4 + 4];
            px[0] = b.clamp(0, 255) as u8;
            px[1] = g.clamp(0, 255) as u8;
            px[2] = r.clamp(0, 255) as u8;
            px[3] = 255;
        }
    }
    out
}

/// A 4:2:0 picture, its planes `strides` apart, as NV12: the luma rows,
/// then each chroma row's Cb and Cr interleaved, all tightly packed and
/// cut to even sides. `None` when a plane is shorter than the size says,
/// or the picture is under 2 by 2.
fn i420_to_nv12(w: usize, h: usize, (py, pu, pv): (&[u8], &[u8], &[u8]), (ys, us, vs): (usize, usize, usize), seq: u64) -> Option<Nv12Frame> {
    let (w, h) = (w & !1, h & !1);
    if w == 0 || h == 0 {
        return None;
    }
    let mut y = Vec::with_capacity(w * h);
    for row in 0..h {
        y.extend_from_slice(py.get(row * ys..row * ys + w)?);
    }
    let mut uv = Vec::with_capacity(w * h / 2);
    for row in 0..h / 2 {
        let (cb, cr) = (pu.get(row * us..row * us + w / 2)?, pv.get(row * vs..row * vs + w / 2)?);
        for (b, r) in cb.iter().zip(cr) {
            uv.push(*b);
            uv.push(*r);
        }
    }
    Some(Nv12Frame { width: w as u32, height: h as u32, y, uv, seq, seek_preview: false })
}

/// [`i420_to_nv12`] of a tightly packed picture, `y` taken as NV12's luma
/// when it is whole and the sides even (only the chroma interleaved),
/// else copied as a strided one is.
fn tight_i420_to_nv12(w: usize, h: usize, y: Vec<u8>, u: &[u8], v: &[u8], seq: u64) -> Option<Nv12Frame> {
    let cw = w.div_ceil(2);
    if w == 0 || h == 0 || !w.is_multiple_of(2) || !h.is_multiple_of(2) || y.len() != w * h {
        return i420_to_nv12(w, h, (&y, u, v), (w, cw, cw), seq);
    }
    let chroma = cw * (h / 2);
    let (u, v) = (u.get(..chroma)?, v.get(..chroma)?);
    let mut uv = Vec::with_capacity(chroma * 2);
    for (b, r) in u.iter().zip(v) {
        uv.push(*b);
        uv.push(*r);
    }
    Some(Nv12Frame { width: w as u32, height: h as u32, y, uv, seq, seek_preview: false })
}

/// Decoded sound on its way to the device: interleaved at the device's
/// rate and channel count; the callback counts what it played.
struct AudioOut {
    ring: Mutex<Sound>,
    played_frames: AtomicU64,
    channels: usize,
    rate: u32,
}

/// Linear resampling from the track's rate and channels to the device's.
struct Resampler {
    step: f64,
    pos: f64,
    in_channels: usize,
    out_channels: usize,
    pending: Vec<f32>,
}

impl Resampler {
    fn push(&mut self, samples: &[f32], out: &mut Vec<f32>) {
        self.pending.extend_from_slice(samples);
        let frames = self.pending.len() / self.in_channels;
        if frames < 2 {
            return;
        }
        while (self.pos.floor() as usize) + 1 < frames {
            let i = self.pos.floor() as usize;
            let frac = (self.pos - i as f64) as f32;
            for c in 0..self.out_channels {
                let ic = c.min(self.in_channels - 1);
                let a = self.pending[i * self.in_channels + ic];
                let b = self.pending[(i + 1) * self.in_channels + ic];
                out.push(a + (b - a) * frac);
            }
            self.pos += self.step;
        }
        let consumed = self.pos.floor() as usize;
        self.pending.drain(..consumed * self.in_channels);
        self.pos -= consumed as f64;
    }

    /// Take the sound as the decoder gives it, `channels` at `rate`, to
    /// the device's `out_rate`. A track's header can leave its channels out
    /// (a mono AAC track then reads as stereo, its samples taken in pairs,
    /// so the sound and the clock on it ran at half speed); what comes out
    /// of the decoder is the truth.
    fn take_input(&mut self, rate: u32, channels: usize, out_rate: u32) {
        let step = rate as f64 / out_rate as f64;
        if channels.max(1) != self.in_channels || step != self.step {
            self.in_channels = channels.max(1);
            self.step = step;
            self.clear();
        }
    }

    fn clear(&mut self) {
        self.pending.clear();
        self.pos = 0.0;
    }
}

/// Pictures come out of the decoder in decode order; B-pictures are shown
/// out of that order. A few are held back and released by picture order
/// count, each taking the next packet time in turn (the times climb
/// evenly, so the n-th shown picture gets the n-th time).
struct Reorder<T> {
    held: Vec<(i32, T)>,
    times: VecDeque<u64>,
    depth: usize,
}

impl<T> Reorder<T> {
    fn push(&mut self, poc: i32, frame: T, out: &mut VecDeque<(u64, T)>) {
        self.held.push((poc, frame));
        self.held.sort_by_key(|(p, _)| *p);
        while self.held.len() > self.depth {
            self.release_one(out);
        }
    }

    fn release_one(&mut self, out: &mut VecDeque<(u64, T)>) {
        if self.held.is_empty() {
            return;
        }
        let (_, frame) = self.held.remove(0);
        let ts = self.times.pop_front().unwrap_or(0);
        out.push_back((ts, frame));
    }

    fn flush(&mut self, out: &mut VecDeque<(u64, T)>) {
        while !self.held.is_empty() {
            self.release_one(out);
        }
    }

    fn clear(&mut self) {
        self.held.clear();
        self.times.clear();
    }
}

/// The default output device, playing what goes into the ring while
/// `shared` says playing, fed at `in_rate` with `in_channels`. `None`
/// (logged) when there is no device to play on.
fn open_output(shared: &Arc<Shared>, in_rate: u32, in_channels: usize) -> Option<(Arc<AudioOut>, cpal::Stream, Resampler)> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let device = cpal::default_host().default_output_device()?;
    let config = device.default_output_config().ok()?;
    let channels = config.channels() as usize;
    let rate = config.sample_rate();
    let audio_out = Arc::new(AudioOut { ring: Mutex::new(Sound::default()), played_frames: AtomicU64::new(0), channels, rate });
    let cb = audio_out.clone();
    let shared_cb = shared.clone();
    let built = device.build_output_stream(
        config.config(),
        move |buf: &mut [f32], _| {
            let muted = shared_cb.muted.load(Ordering::Relaxed);
            // Perceived loudness follows the square of the slider.
            let gain = if muted { 0.0 } else { f32::from_bits(shared_cb.volume.load(Ordering::Relaxed)).powi(2) };
            if !shared_cb.playing.load(Ordering::Relaxed) || shared_cb.buffering.load(Ordering::Relaxed) {
                // Paused or priming: silence without advancing the audio clock.
                buf.fill(0.0);
                return;
            }
            let mut ring = cb.ring.lock().unwrap_or_else(|p| p.into_inner());
            let played = ring.render(buf, cb.channels, cb.rate, gain, shared_cb.speed());
            cb.played_frames.fetch_add(played, Ordering::Relaxed);
        },
        |e| log::warn!("video player audio stream: {e}"),
        None,
    );
    match built {
        Ok(stream) => {
            let _ = stream.play();
            let resampler = Resampler { step: in_rate as f64 / rate as f64, pos: 0.0, in_channels, out_channels: channels, pending: Vec::new() };
            Some((audio_out, stream, resampler))
        }
        Err(e) => {
            log::warn!("video player: no audio output: {e}");
            None
        }
    }
}

/// Leave room for a slow frame before the device drains the ring. Bound
/// startup on both tracks for files with uneven packet interleaving.
const AUDIO_LEAD_MS: u64 = 180;
const MAX_AUDIO_MS: u64 = 500;
const MAX_PICTURES: usize = 8;

fn ready_to_start(video: bool, pictures: usize, audio_ms: Option<u64>, eof: bool) -> bool {
    eof || pictures >= MAX_PICTURES || match audio_ms {
        Some(ms) => ms >= MAX_AUDIO_MS || (ms >= AUDIO_LEAD_MS && (!video || pictures >= 2)),
        None => pictures >= 3,
    }
}

fn run(bytes: Vec<u8>, shared: Arc<Shared>, ctrl: mpsc::Receiver<Ctrl>, mut output: Output) -> Result<()> {
    use symphonia::core::audio::SampleBuffer;
    use symphonia::core::codecs::DecoderOptions;
    use symphonia::core::formats::FormatOptions;
    use symphonia::core::io::MediaSourceStream;
    use symphonia::core::meta::MetadataOptions;
    use symphonia::core::probe::Hint;

    let avc = find_avc_config(&bytes);
    let stream = MediaSourceStream::new(Box::new(std::io::Cursor::new(bytes)), Default::default());
    let mut hint = Hint::new();
    hint.with_extension("mp4");
    let probed = symphonia::default::get_probe()
        .format(&hint, stream, &FormatOptions::default(), &MetadataOptions::default())
        .context("not a video file the player recognises")?;
    let mut format = probed.format;

    // The tracks: the video one is what symphonia has no codec for (its
    // samples still come through); the sound is whatever it can decode.
    let video = format.tracks().iter().find(|t| t.codec_params.codec == CODEC_TYPE_NULL).map(|t| (t.id, t.codec_params.clone()));
    let audio = format.tracks().iter().find(|t| t.codec_params.codec != CODEC_TYPE_NULL).map(|t| (t.id, t.codec_params.clone()));
    if video.is_none() && audio.is_none() {
        bail!("nothing playable in the file");
    }
    let avc = match (&video, avc) {
        (Some(_), Some(avc)) => Some(avc),
        (Some(_), None) => bail!("the video isn't H.264 (no avcC), which is all the player decodes so far"),
        (None, _) => None,
    };
    for (_, params) in video.iter().chain(audio.iter()) {
        if let (Some(tb), Some(n)) = (params.time_base, params.n_frames) {
            let t = tb.calc_time(n);
            let ms = (t.seconds as f64 * 1000.0 + t.frac * 1000.0) as u64;
            shared.duration_ms.fetch_max(ms, Ordering::Relaxed);
        }
    }
    let video_time_base = video.as_ref().and_then(|(_, p)| p.time_base);
    let audio_id = audio.as_ref().map(|(id, _)| *id);
    let video_id = video.as_ref().map(|(id, _)| *id);

    let audio_decoder = match &audio {
        Some((_, params)) => symphonia::default::get_codecs().make(params, &DecoderOptions::default()).ok(),
        None => None,
    };
    let out = match (&audio, audio_decoder.is_some()) {
        (Some((_, params)), true) => open_output(&shared, params.sample_rate.unwrap_or(48_000), params.channels.map(|c| c.count()).unwrap_or(2).max(1)),
        _ => None,
    };
    let has_audio = out.is_some();

    let decoder = avc.as_ref().map(|_| rusty_h264_decoder::Decoder::new());
    let need_parameter_sets = true;
    let mut annexb = Vec::new();
    let mut seq = 0u64;
    let mut sample_buf: Option<SampleBuffer<f32>> = None;
    let mut resampled = Vec::new();
    let reorder = Reorder { held: Vec::new(), times: VecDeque::new(), depth: 3 };
    let ready: VecDeque<(u64, Picture)> = VecDeque::new();

    // The clock: `base` (the last seek) plus what has played since, in
    // audio frames or wall time.
    let mut base_ms: u64 = 0;
    let mut wall = WallClock::default();
    let mut ended = false;
    let mut at_eof = false;
    let mut decoding = Decoding { decoder, audio_decoder, out, reorder, ready, need_parameter_sets };
    let mut preview = false;

    loop {
        let playing = shared.playing.load(Ordering::Relaxed);
        let request = if preview || (playing && !ended) { ctrl.try_recv().ok() } else { ctrl.recv_timeout(Duration::from_millis(200)).ok() };
        match request {
            Some(Ctrl::Stop) => return Ok(()),
            Some(Ctrl::Play) => {
                if ended {
                    shared.buffering.store(true, Ordering::Relaxed);
                    decoding.seek_to(&mut *format, 0, video_id, audio_id, avc.as_ref())?;
                    base_ms = 0;
                    wall = WallClock::default();
                    ended = false;
                    at_eof = false;
                    shared.ended.store(false, Ordering::Relaxed);
                }
                shared.playing.store(true, Ordering::Relaxed);
                if !has_audio && !shared.buffering.load(Ordering::Relaxed) {
                    wall.start(shared.speed());
                }
            }
            Some(Ctrl::Pause) => {
                shared.playing.store(false, Ordering::Relaxed);
                wall.pause();
            }
            Some(Ctrl::Seek(ms)) => {
                shared.buffering.store(true, Ordering::Relaxed);
                shared.position_ms.store(ms, Ordering::Relaxed);
                preview = video_id.is_some();
                decoding.seek_to(&mut *format, ms, video_id, audio_id, avc.as_ref())?;
                base_ms = ms;
                wall = WallClock::default();
                ended = false;
                at_eof = false;
                shared.ended.store(false, Ordering::Relaxed);
            }
            None => {}
        }
        // Discard preroll in display order. Keep the frame covering the
        // requested instant, even at the end or when playback is paused.
        if preview {
            while decoding.ready.get(1).is_some_and(|(t, _)| *t <= base_ms) {
                decoding.ready.pop_front();
            }
            if at_eof || decoding.ready.len() > 1 || decoding.ready.front().is_some_and(|(t, _)| *t >= base_ms) {
                if let Some((_, picture)) = decoding.ready.pop_front() {
                    output.show(&shared, picture, true);
                }
                preview = false;
            }
        }
        if !preview && (!shared.playing.load(Ordering::Relaxed) || ended) {
            continue;
        }

        let audio_ms = decoding.out.as_ref().map(|(a, _, _)| {
            let samples = a.ring.lock().unwrap_or_else(|p| p.into_inner()).samples.len();
            (samples / a.channels) as u64 * 1000 / u64::from(a.rate)
        });
        if !preview && shared.buffering.load(Ordering::Relaxed) && ready_to_start(video_id.is_some(), decoding.ready.len(), audio_ms, at_eof) {
            if !has_audio {
                wall.start(shared.speed());
            }
            shared.buffering.store(false, Ordering::Relaxed);
        }

        // Pictures and sound start together after decoding ahead, including
        // after a seek. Don't sleep on a timestamp while the clock is held.
        if let Some((pts, _)) = decoding.ready.front().filter(|_| !shared.buffering.load(Ordering::Relaxed)) {
            // Decode ahead for sound, but don't queue an entire silent
            // tail after a seek past the last audio packet. Let wall time
            // carry the clock while there are only pictures to play.
            let speed = shared.speed();
            let can_read = !at_eof && decoding.ready.len() < MAX_PICTURES;
            let mut now = base_ms;
            if let Some((a, _, _)) = &decoding.out {
                now += a.played_frames.load(Ordering::Relaxed) * 1000 / u64::from(a.rate);
                if audio_ms != Some(0) {
                    wall.pause();
                } else if !can_read {
                    wall.start(speed);
                }
            }
            now += wall.millis(speed);
            let starved = can_read && audio_ms.is_some_and(|ms| ms < AUDIO_LEAD_MS);
            if *pts > now + 2 && !starved {
                std::thread::sleep(Duration::from_millis((*pts - now).min(15)));
                continue;
            }
            if *pts <= now + 2 {
                if let Some((pts, picture)) = decoding.ready.pop_front() {
                    output.show(&shared, picture, false);
                    shared.position_ms.store(pts, Ordering::Relaxed);
                }
                continue;
            }
        }

        // Sound buffered well ahead: let it drain before decoding on.
        if !preview && audio_ms.is_some_and(|ms| ms >= MAX_AUDIO_MS) {
            std::thread::sleep(Duration::from_millis(8));
            continue;
        }

        if at_eof {
            let drained = decoding.out.as_ref().is_none_or(|(a, _, _)| a.ring.lock().map(|r| r.samples.is_empty()).unwrap_or(true));
            if !drained {
                std::thread::sleep(Duration::from_millis(20));
                continue;
            }
            ended = true;
            shared.ended.store(true, Ordering::Relaxed);
            shared.playing.store(false, Ordering::Relaxed);
            let end = shared.duration_ms.load(Ordering::Relaxed).max(shared.position_ms.load(Ordering::Relaxed));
            shared.position_ms.store(end, Ordering::Relaxed);
            continue;
        }

        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(symphonia::core::errors::Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                decoding.reorder.flush(&mut decoding.ready);
                at_eof = true;
                continue;
            }
            Err(symphonia::core::errors::Error::ResetRequired) => {
                decoding.reorder.flush(&mut decoding.ready);
                at_eof = true;
                continue;
            }
            Err(e) => return Err(e).context("reading the file"),
        };

        if Some(packet.track_id()) == audio_id {
            let (Some(dec), Some((audio_out, _, resampler))) = (decoding.audio_decoder.as_mut(), decoding.out.as_mut()) else { continue };
            if base_ms > 0 {
                let ts = audio.as_ref().and_then(|(_, p)| p.time_base).map(|tb| {
                    let t = tb.calc_time(packet.ts());
                    (t.seconds as f64 * 1000.0 + t.frac * 1000.0) as u64
                });
                if ts.is_some_and(|ts| ts < base_ms) {
                    continue;
                }
            }
            match dec.decode(&packet) {
                Ok(decoded) => {
                    let sb = sample_buf.get_or_insert_with(|| SampleBuffer::new(decoded.capacity() as u64, *decoded.spec()));
                    let spec = *decoded.spec();
                    sb.copy_interleaved_ref(decoded);
                    resampler.take_input(spec.rate, spec.channels.count(), audio_out.rate);
                    resampled.clear();
                    resampler.push(sb.samples(), &mut resampled);
                    if let Ok(mut ring) = audio_out.ring.lock() {
                        ring.samples.extend(resampled.iter().copied());
                    }
                }
                Err(symphonia::core::errors::Error::DecodeError(e)) => log::debug!("aac: {e}"),
                Err(e) => return Err(e).context("decoding the sound"),
            }
        } else if Some(packet.track_id()) == video_id {
            let (Some(dec), Some(avc)) = (decoding.decoder.as_mut(), avc.as_ref()) else { continue };
            annexb.clear();
            if decoding.need_parameter_sets {
                annexb.extend_from_slice(&avc.parameter_sets);
                decoding.need_parameter_sets = false;
            }
            let idr = annex_b(packet.buf(), avc.length_size, &mut annexb);
            let pts_ms = video_time_base
                .map(|tb| {
                    let t = tb.calc_time(packet.ts());
                    (t.seconds as f64 * 1000.0 + t.frac * 1000.0) as u64
                })
                .unwrap_or(0);
            if idr {
                // A new group of pictures: what's held is complete.
                decoding.reorder.flush(&mut decoding.ready);
            }
            match dec.decode(&annexb) {
                Ok(Some(yuv)) => {
                    decoding.reorder.times.push_back(pts_ms);
                    seq += 1;
                    match output.tight_picture(yuv.width, yuv.height, yuv.y, &yuv.u, &yuv.v, seq) {
                        Some(picture) => decoding.reorder.push(dec.last_poc(), picture, &mut decoding.ready),
                        // Too small to show: its time goes with it.
                        None => {
                            decoding.reorder.times.pop_back();
                        }
                    }
                }
                Ok(None) => {}
                Err(e) => {
                    // After a seek into the middle of a group, or a damaged
                    // picture: the decoder wants its parameter sets again
                    // and picks up at the next IDR.
                    log::debug!("h264: {e}");
                    decoding.need_parameter_sets = true;
                }
            }
        }
    }
}

/// The decoders and what they hold between packets, reset together by a
/// seek.
struct Decoding {
    decoder: Option<rusty_h264_decoder::Decoder>,
    audio_decoder: Option<Box<dyn symphonia::core::codecs::Decoder>>,
    /// The device, when there is sound to play.
    out: Option<(Arc<AudioOut>, cpal::Stream, Resampler)>,
    reorder: Reorder<Picture>,
    /// Pictures in display order, not yet due.
    ready: VecDeque<(u64, Picture)>,
    need_parameter_sets: bool,
}

impl Decoding {
    /// Jump to `ms`: the demuxer to the sample, the decoders fresh, held
    /// pictures and buffered sound dropped.
    fn seek_to(&mut self, format: &mut dyn FormatReader, ms: u64, video_id: Option<u32>, audio_id: Option<u32>, avc: Option<&AvcConfig>) -> Result<()> {
        seek::to_keyframe(format, ms, video_id, audio_id, avc)?;
        if self.decoder.is_some() {
            self.decoder = Some(rusty_h264_decoder::Decoder::new());
            self.need_parameter_sets = true;
        }
        if let Some(d) = self.audio_decoder.as_mut() {
            d.reset();
        }
        if let Some((audio_out, _, resampler)) = self.out.as_mut() {
            if let Ok(mut ring) = audio_out.ring.lock() {
                ring.clear();
            }
            audio_out.played_frames.store(0, Ordering::Relaxed);
            resampler.clear();
        }
        self.reorder.clear();
        self.ready.clear();
        Ok(())
    }
}

/// A recording's sound, both tracks read as they play, and its share's
/// blocks.
struct Recording {
    tracks: Vec<hound::WavReader<std::io::BufReader<std::fs::File>>>,
    blocks: Vec<(u64, bool, Vec<Vec<u8>>)>,
    duration_ms: u64,
}

impl Recording {
    fn open(dir: &Path) -> Result<Self> {
        let mut tracks = Vec::new();
        for name in ["others.wav", "me.wav"] {
            let path = dir.join(name);
            if !path.is_file() {
                continue;
            }
            let reader = hound::WavReader::open(&path).with_context(|| format!("reading {name}"))?;
            let spec = reader.spec();
            if spec.sample_rate != SAMPLE_RATE || spec.channels != 1 || spec.bits_per_sample != 16 {
                bail!("{name} is not the 48 kHz mono 16-bit sound the recorder writes");
            }
            tracks.push(reader);
        }
        let blocks = std::fs::read(dir.join("share.mkv")).map(|d| crate::call::record::read_blocks(&d)).unwrap_or_default();
        if tracks.is_empty() && blocks.is_empty() {
            bail!("the recording has no sound or shared screen to play");
        }
        let sound_ms = tracks.iter().map(|t| u64::from(t.duration()) * 1000 / u64::from(SAMPLE_RATE)).max().unwrap_or(0);
        let duration_ms = sound_ms.max(blocks.last().map(|b| b.0).unwrap_or(0));
        Ok(Recording { tracks, blocks, duration_ms })
    }

    /// The next `n` samples of sound, the tracks mixed, into `out`; fewer
    /// near the end, none after it.
    fn read(&mut self, n: usize, out: &mut Vec<f32>) {
        let mut mix = vec![0i32; n];
        let mut got = 0;
        for track in &mut self.tracks {
            let mut k = 0;
            for sample in track.samples::<i16>().take(n) {
                let Ok(sample) = sample else { break };
                mix[k] += i32::from(sample);
                k += 1;
            }
            got = got.max(k);
        }
        out.clear();
        out.extend(mix[..got].iter().map(|v| (*v).clamp(-32768, 32767) as f32 / 32768.0));
    }

    fn seek(&mut self, ms: u64) {
        for track in &mut self.tracks {
            let at = (ms * u64::from(SAMPLE_RATE) / 1000).min(u64::from(track.duration())) as u32;
            if let Err(e) = track.seek(at) {
                log::warn!("recording player: seeking the sound: {e}");
            }
        }
    }
}

/// The shared screen as it plays: the next block to decode, and the
/// decoder, fresh from a keyframe after each seek.
struct ShareVideo {
    blocks: Vec<(u64, bool, Vec<Vec<u8>>)>,
    next: usize,
    decoder: Option<openh264::decoder::Decoder>,
    seq: u64,
}

impl ShareVideo {
    /// Decode every block up to `ms` and show the last picture.
    fn show_until(&mut self, ms: u64, shared: &Shared, output: &mut Output, seek_preview: bool) {
        use openh264::formats::YUVSource as _;
        let Some(decoder) = self.decoder.as_mut() else { return };
        let mut annex = Vec::new();
        while let Some((t, _, units)) = self.blocks.get(self.next) {
            if *t > ms {
                break;
            }
            self.next += 1;
            // Only the last picture due is shown, so only it is converted.
            let last = self.blocks.get(self.next).is_none_or(|b| b.0 > ms);
            annex.clear();
            for unit in units {
                annex.extend_from_slice(&[0, 0, 0, 1]);
                annex.extend_from_slice(unit);
            }
            match decoder.decode(&annex) {
                Ok(Some(yuv)) if last => {
                    let (w, h) = yuv.dimensions();
                    self.seq += 1;
                    let picture = match output {
                        Output::Bgra => {
                            let mut bgra = vec![0u8; w * h * 4];
                            yuv.write_rgba8(&mut bgra);
                            for px in bgra.chunks_exact_mut(4) {
                                px.swap(0, 2);
                            }
                            Some(Picture::Bgra(VideoFrame { width: w as u32, height: h as u32, bgra: Arc::new(bgra), seq: self.seq }))
                        }
                        Output::Nv12(_) => i420_to_nv12(w, h, (yuv.y(), yuv.u(), yuv.v()), yuv.strides(), self.seq).map(Picture::Nv12),
                    };
                    if let Some(picture) = picture {
                        output.show(shared, picture, seek_preview);
                    }
                }
                Ok(_) => {}
                Err(e) => log::debug!("recording player: h264: {e}"),
            }
        }
    }

    /// Go to `ms`: decode from the keyframe before it, or show nothing
    /// when the share had not started by then.
    fn seek(&mut self, ms: u64, shared: &Shared, output: &mut Output) {
        self.decoder = openh264::decoder::Decoder::new().ok();
        match self.blocks.iter().rposition(|(t, key, _)| *key && *t <= ms) {
            Some(i) => self.next = i,
            None => {
                self.next = self.blocks.partition_point(|b| b.0 <= ms);
                output.clear(shared);
            }
        }
        self.show_until(ms, shared, output, true);
    }
}

fn run_recording(mut recording: Recording, shared: Arc<Shared>, ctrl: mpsc::Receiver<Ctrl>, mut output: Output) -> Result<()> {
    let mut out = if recording.tracks.is_empty() { None } else { open_output(&shared, SAMPLE_RATE, 1) };
    let mut share = ShareVideo { blocks: std::mem::take(&mut recording.blocks), next: 0, decoder: None, seq: 0 };
    share.seek(0, &shared, &mut output);
    let duration_ms = recording.duration_ms;
    // The clock, as the file player's: the last seek plus what has played
    // since, in sound or (with no device) wall time.
    let mut base_ms = 0u64;
    let mut wall = WallClock::default();
    let mut at_eof = false;
    let mut ended = false;
    let mut mixed = Vec::new();
    let mut resampled = Vec::new();
    loop {
        let request = if shared.playing.load(Ordering::Relaxed) { ctrl.try_recv().ok() } else { ctrl.recv_timeout(Duration::from_millis(200)).ok() };
        let mut seek_to = None;
        match request {
            Some(Ctrl::Stop) => return Ok(()),
            Some(Ctrl::Play) => {
                if ended {
                    seek_to = Some(0);
                }
                shared.playing.store(true, Ordering::Relaxed);
                if out.is_none() {
                    wall.start(shared.speed());
                }
            }
            Some(Ctrl::Pause) => {
                shared.playing.store(false, Ordering::Relaxed);
                wall.pause();
            }
            Some(Ctrl::Seek(ms)) => seek_to = Some(ms.min(duration_ms)),
            None => {}
        }
        if let Some(ms) = seek_to {
            recording.seek(ms);
            share.seek(ms, &shared, &mut output);
            if let Some((audio_out, _, resampler)) = out.as_mut() {
                if let Ok(mut ring) = audio_out.ring.lock() {
                    ring.clear();
                }
                audio_out.played_frames.store(0, Ordering::Relaxed);
                resampler.clear();
            }
            base_ms = ms;
            wall = WallClock::default();
            if out.is_none() && shared.playing.load(Ordering::Relaxed) {
                wall.start(shared.speed());
            }
            at_eof = false;
            ended = false;
            shared.ended.store(false, Ordering::Relaxed);
            shared.position_ms.store(ms, Ordering::Relaxed);
        }
        if !shared.playing.load(Ordering::Relaxed) || ended {
            continue;
        }
        let now = match &out {
            Some((audio_out, _, _)) => base_ms + audio_out.played_frames.load(Ordering::Relaxed) * 1000 / u64::from(audio_out.rate),
            None => base_ms + wall.millis(shared.speed()),
        };
        shared.position_ms.store(now.min(duration_ms), Ordering::Relaxed);
        share.show_until(now, &shared, &mut output, false);
        match out.as_mut() {
            Some((audio_out, _, resampler)) => {
                let buffered = audio_out.ring.lock().map(|r| r.samples.len()).unwrap_or(0) / audio_out.channels.max(1);
                if at_eof {
                    if buffered == 0 {
                        ended = true;
                    } else {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                } else if buffered < audio_out.rate as usize / 2 {
                    recording.read(SAMPLE_RATE as usize / 10, &mut mixed);
                    if mixed.is_empty() {
                        at_eof = true;
                    } else {
                        resampled.clear();
                        resampler.push(&mixed, &mut resampled);
                        if let Ok(mut ring) = audio_out.ring.lock() {
                            ring.samples.extend(resampled.iter().copied());
                        }
                    }
                } else {
                    std::thread::sleep(Duration::from_millis(8));
                }
            }
            None if now >= duration_ms => ended = true,
            None => std::thread::sleep(Duration::from_millis(10)),
        }
        if ended {
            shared.ended.store(true, Ordering::Relaxed);
            shared.playing.store(false, Ordering::Relaxed);
            shared.position_ms.store(duration_ms, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn avc_config_and_annex_b() {
        // An avcC record: one 3-byte SPS, one 2-byte PPS, 4-byte lengths.
        let mut file = b"junkavcC".to_vec();
        file.extend_from_slice(&[1, 66, 0, 30, 0xFF, 0xE1, 0, 3, 0x67, 1, 2, 1, 0, 2, 0x68, 9]);
        let avc = find_avc_config(&file).expect("avcC");
        assert_eq!(avc.length_size, 4);
        assert_eq!(avc.parameter_sets, vec![0, 0, 0, 1, 0x67, 1, 2, 0, 0, 0, 1, 0x68, 9]);
        let mut out = Vec::new();
        let idr = annex_b(&[0, 0, 0, 2, 0x65, 7, 0, 0, 0, 1, 0x41], 4, &mut out);
        assert!(idr);
        assert_eq!(out, vec![0, 0, 0, 1, 0x65, 7, 0, 0, 0, 1, 0x41]);
    }

    #[test]
    fn i420_repacks_to_nv12_cut_to_even_sides() {
        // 4x2: luma 0..8, one chroma row of two (Cb 100, 101; Cr 200, 201),
        // the rows 6 and 3 bytes apart.
        let y = [0, 1, 2, 3, 9, 9, 4, 5, 6, 7, 9, 9];
        let (u, v) = ([100, 101, 9], [200, 201, 9]);
        let f = i420_to_nv12(4, 2, (&y, &u, &v), (6, 3, 3), 7).expect("a picture");
        assert_eq!((f.width, f.height, f.seq), (4, 2, 7));
        assert_eq!(f.y, [0, 1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(f.uv, [100, 200, 101, 201]);
        // 3x3 loses its last column and row.
        let y: Vec<u8> = (0..9).collect();
        let f = i420_to_nv12(3, 3, (&y, &[50, 51], &[60, 61]), (3, 2, 2), 1).expect("a picture");
        assert_eq!((f.width, f.height), (2, 2));
        assert_eq!(f.y, [0, 1, 3, 4]);
        assert_eq!(f.uv, [50, 60]);
        // Too small, or planes shorter than the size says.
        assert!(i420_to_nv12(1, 1, (&[0], &[0], &[0]), (1, 1, 1), 1).is_none());
        assert!(i420_to_nv12(4, 4, (&[0; 8], &[0; 4], &[0; 4]), (4, 2, 2), 1).is_none());
    }

    #[test]
    fn a_tight_pictures_luma_is_taken_not_copied() {
        let y: Vec<u8> = (0..8).collect();
        let at = y.as_ptr();
        let f = tight_i420_to_nv12(4, 2, y, &[100, 101], &[200, 201], 3).expect("a picture");
        assert_eq!(f.y.as_ptr(), at, "the same buffer");
        assert_eq!((f.width, f.height, f.seq), (4, 2, 3));
        assert_eq!(f.y, [0, 1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(f.uv, [100, 200, 101, 201]);
        // Odd sides are cut to even, as a strided picture is.
        let f = tight_i420_to_nv12(3, 3, (0..9).collect(), &[50, 51, 52, 53], &[60, 61, 62, 63], 1).expect("a picture");
        assert_eq!((f.width, f.height, f.y), (2, 2, vec![0, 1, 3, 4]));
        assert_eq!(f.uv, [50, 60]);
        assert!(tight_i420_to_nv12(4, 2, vec![0; 8], &[1], &[2, 2], 1).is_none(), "a short chroma plane");
    }

    #[test]
    fn i420_to_bgra_reads_strided_planes() {
        // Mid grey, the luma row padded to 4: every pixel the same.
        let bgra = i420_to_bgra(2, 2, (&[126, 126, 0, 0, 126, 126, 0, 0], &[128], &[128]), (4, 1, 1));
        assert!(bgra.chunks(4).all(|px| px == [128, 128, 128, 255]), "{bgra:?}");
    }

    #[test]
    fn resampler_keeps_time() {
        let mut r = Resampler { step: 2.0, pos: 0.0, in_channels: 1, out_channels: 2, pending: Vec::new() };
        let mut out = Vec::new();
        r.push(&[0.0, 1.0, 2.0, 3.0, 4.0], &mut out);
        assert_eq!(out, vec![0.0, 0.0, 2.0, 2.0]);
        assert_eq!(r.pending, vec![4.0]);
    }

    #[test]
    fn mono_sound_is_taken_as_the_decoder_gives_it() {
        // Set up from a header that said nothing of channels: stereo.
        let mut r = Resampler { step: 1.0, pos: 0.0, in_channels: 2, out_channels: 2, pending: Vec::new() };
        let mono: Vec<f32> = (0..1024).map(|i| i as f32).collect();
        let mut out = Vec::new();
        r.take_input(48_000, 1, 48_000);
        r.push(&mono, &mut out);
        // Every mono sample is a frame on both channels: the sound keeps
        // its length (it was half, taken in pairs).
        assert_eq!(out.len(), 1023 * 2);
        assert_eq!(&out[..4], &[0.0, 0.0, 1.0, 1.0]);
    }

    #[test]
    fn seeking_a_paused_file_shows_the_target_frame_and_resumes_there() {
        let clip = include_bytes!("../../../ui-rune/tests/fixtures/test-clip.mp4");
        let (tx, rx) = mpsc::channel();
        let mut player = Player::open_bytes_nv12(clip.to_vec(), Box::new(move |picture| {
            if let Some(frame) = picture {
                let _ = tx.send(frame);
            }
        })).unwrap();
        player.set_muted(true);
        let wait = Duration::from_secs(3);
        let first = rx.recv_timeout(wait).unwrap();
        player.pause();
        let start = Instant::now();
        while player.is_playing() && start.elapsed() < wait {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!player.is_playing());
        let mut before = first.seq;
        while let Ok(frame) = rx.try_recv() {
            before = frame.seq;
        }
        player.seek(Duration::from_millis(2150));
        let later = rx.recv_timeout(wait).expect("a paused seek should show the new frame");
        assert!(later.seek_preview && first.y != later.y);
        // The clip has an IDR at 2 s. Don't decode all 64 preceding frames.
        assert!(later.seq - before < 30, "decoded {} frames", later.seq - before);
        assert!(!player.is_playing());
        player.play();
        rx.recv_timeout(wait).unwrap();
        assert!(player.position() >= Duration::from_secs(2));
        player.seek(Duration::from_millis(450));
        let start = Instant::now();
        while !rx.recv_timeout(wait).unwrap().seek_preview {
            assert!(start.elapsed() < wait, "backward seek never landed");
        }
        rx.recv_timeout(wait).expect("playing continues after the backward seek");
        assert!((400..900).contains(&player.position().as_millis()), "{:?}", player.position());
        assert!(player.is_playing());
    }

    #[test]
    fn playback_waits_for_sound_and_reordered_pictures_without_stranding_short_clips() {
        assert!(!ready_to_start(true, 0, Some(200), false));
        assert!(!ready_to_start(true, 3, Some(20), false));
        assert!(ready_to_start(true, 3, Some(200), false));
        assert!(ready_to_start(true, 1, Some(20), true));
        assert!(!ready_to_start(true, 1, None, false));
        assert!(ready_to_start(true, 3, None, false));
        assert!(ready_to_start(false, 0, Some(200), false));
        assert!(ready_to_start(true, 0, Some(500), false));
        assert!(ready_to_start(true, 8, Some(0), false));
    }

    #[test]
    fn reorder_releases_by_picture_order() {
        let frame = |seq| VideoFrame { width: 1, height: 1, bgra: Arc::new(vec![0; 4]), seq };
        let mut r = Reorder { held: Vec::new(), times: (0..10).map(|i| i * 40).collect(), depth: 2 };
        let mut out = VecDeque::new();
        // Decode order I0 P4 B2 B1 B3, POCs 0 8 4 2 6.
        for (poc, seq) in [(0, 1), (8, 2), (4, 3), (2, 4), (6, 5)] {
            r.push(poc, frame(seq), &mut out);
        }
        r.flush(&mut out);
        let seqs: Vec<u64> = out.iter().map(|(_, f)| f.seq).collect();
        assert_eq!(seqs, vec![1, 4, 3, 5, 2]);
        let times: Vec<u64> = out.iter().map(|(t, _)| *t).collect();
        assert_eq!(times, vec![0, 40, 80, 120, 160]);
    }

    #[test]
    fn a_recording_plays_both_sides_mixed_and_seeks() {
        let dir = std::env::temp_dir().join(format!("teams-replay-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let spec = hound::WavSpec { channels: 1, sample_rate: SAMPLE_RATE, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        for (name, value, len) in [("others.wav", 1000i16, 4800), ("me.wav", 500, 2400)] {
            let mut w = hound::WavWriter::create(dir.join(name), spec).unwrap();
            for _ in 0..len {
                w.write_sample(value).unwrap();
            }
            w.finalize().unwrap();
        }
        let mut rec = Recording::open(&dir).expect("opens");
        assert_eq!(rec.duration_ms, 100);
        let mut out = Vec::new();
        rec.read(4800, &mut out);
        assert_eq!(out.len(), 4800);
        assert_eq!(out[0], 1500.0 / 32768.0);
        assert_eq!(out[4799], 1000.0 / 32768.0);
        rec.read(4800, &mut out);
        assert!(out.is_empty());
        rec.seek(75);
        rec.read(4800, &mut out);
        assert_eq!(out.len(), 1200);
        assert_eq!(out[0], 1000.0 / 32768.0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Against a real file when one is around (see the dev notes): frames
    /// decode, time advances, a seek lands, pause holds.
    #[test]
    fn plays_a_local_fixture() {
        let path = std::path::PathBuf::from("/tmp/probe-video.mp4");
        if !path.exists() {
            return;
        }
        let mut player = Player::open(&path).expect("opens");
        // Quiet: this is a check of the pictures, not a listen.
        player.set_muted(true);
        let started = Instant::now();
        while player.latest_frame().is_none() && started.elapsed() < Duration::from_secs(5) {
            if let Some(e) = player.error() {
                panic!("player: {e}");
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let frame = player.latest_frame().expect("a frame");
        assert!(frame.width > 0 && frame.height > 0);
        std::thread::sleep(Duration::from_millis(1200));
        assert!(player.duration() > Duration::from_secs(1), "{:?}", player.duration());
        let seq = player.latest_frame().map(|f| f.seq).unwrap_or(0);
        assert!(seq > 15, "only {seq} frames in a second");
        assert!(player.position() >= Duration::from_millis(600), "{:?}", player.position());
        player.seek(Duration::from_millis(100));
        std::thread::sleep(Duration::from_millis(500));
        assert!(player.position() < Duration::from_millis(900), "{:?}", player.position());
        player.pause();
        std::thread::sleep(Duration::from_millis(100));
        let held = player.position();
        std::thread::sleep(Duration::from_millis(400));
        assert!(player.position() <= held + Duration::from_millis(60), "{:?} vs {held:?}", player.position());
        assert!(player.error().is_none());
        // The same file to a sink as NV12: pictures come, none kept.
        let (tx, rx) = mpsc::channel();
        let sink: Nv12Sink = Box::new(move |f| {
            let _ = tx.send(f);
        });
        let player = Player::open_bytes_nv12(std::fs::read(&path).expect("reads"), sink).expect("opens");
        player.set_muted(true);
        let frame = rx.recv_timeout(Duration::from_secs(5)).expect("a picture").expect("not a clear");
        assert!(frame.width % 2 == 0 && frame.y.len() == (frame.width * frame.height) as usize && frame.uv.len() == frame.y.len() / 2);
        assert!(player.latest_frame().is_none());
    }
}
