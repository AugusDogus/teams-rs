//! Recording a call to disk, for a transcript later: what everyone else
//! said (the mixer's one stream) and what we said, each a mono WAV, the
//! shared screen (theirs or ours, the H.264 as it went over the wire) a
//! Matroska file, and who the SFU named dominant speaker when, a line
//! each. One directory per call under the data directory's `recordings`.
//!
//! The media threads hand what they have to a writer thread over a
//! channel and never wait on the disk; the writer ends when the last
//! handle goes, which is the call's end, and the transcript is made
//! from what it wrote (`transcribe`). Nothing is announced to the
//! call: this is the user's own OBS, made convenient, off by default.

use crate::call::media::{SAMPLE_RATE, SPEECH_DB, SPEECH_HOLD_FRAMES};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

/// A recording to make: where, and what the call is.
#[derive(Debug, Clone)]
pub struct Request {
    pub dir: PathBuf,
    pub title: String,
    /// The meeting chat's thread id, when known at the start.
    pub thread: Option<String>,
    /// Our own name, for the transcript's cues of what we said.
    pub me: String,
}

/// The directory a call starting now records into: the start stamped,
/// the title made safe for a path and short enough for a file system's
/// names (255 bytes; `meta.json` has it whole).
pub fn dir_for(title: &str) -> PathBuf {
    let stamp = chrono::Local::now().format("%Y-%m-%d %H.%M");
    let safe: String = title.chars().take(50).map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' { c } else { '_' }).collect();
    let safe = safe.trim();
    let name = if safe.is_empty() { stamp.to_string() } else { format!("{stamp} {safe}") };
    crate::store::data_dir().join("recordings").join(name)
}

/// The sound of a call as its two sides, each mono 48 kHz.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// Everyone else, mixed by the server.
    Others,
    /// Our microphone, as sent (silence while muted).
    Me,
}

enum Tap {
    Connected,
    Audio { side: Side, t_ms: u64, pcm: Vec<i16> },
    /// One H.264 access unit of the shared screen (Annex B), decoded
    /// size given.
    Share { t_ms: u64, width: u32, height: u32, data: Vec<u8> },
    Speaker { t_ms: u64, source: i64, name: String },
    /// Whose voices the others' audio holds from now on, by audio source.
    Talkers { t_ms: u64, sources: Vec<u32> },
    Participants(Vec<String>),
    /// Whose audio source is whose.
    Sources(Vec<(i64, String)>),
}

/// A handle the media threads record through. Cloned freely; the writer
/// stops once every clone is gone.
#[derive(Debug, Clone)]
pub struct Recorder {
    sink: Arc<std::sync::RwLock<Option<Sink>>>,
    pub(super) cloud: Option<Arc<CloudPlan>>,
}

pub(super) struct CloudPlan {
    pub request: Request,
    pub fallback: bool,
    superseded: std::sync::Mutex<bool>,
    notify: Notify,
}

impl std::fmt::Debug for CloudPlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CloudPlan").field("fallback", &self.fallback).finish_non_exhaustive()
    }
}

#[derive(Debug)]
struct Sink {
    tx: mpsc::Sender<Tap>,
    started: Instant,
}

impl Recorder {
    pub(super) fn writing(&self) -> bool {
        self.sink.read().is_ok_and(|slot| slot.is_some())
    }

    /// Only install the media tap when a technical failure permits fallback.
    /// Until then no audio or video is copied, buffered or written.
    fn send(&self, tap: impl FnOnce(u64) -> Tap) {
        if let Ok(slot) = self.sink.read() {
            if let Some(sink) = slot.as_ref() {
                let _ = sink.tx.send(tap(sink.started.elapsed().as_millis() as u64));
            }
        }
    }

    pub(super) fn report(&self, status: Status) {
        if let Some(plan) = &self.cloud {
            if let Ok(mut slot) = self.sink.write() {
                *slot = None;
            }
            if let Ok(mut superseded) = plan.superseded.lock() {
                *superseded = true;
            }
            (plan.notify)(status);
        }
    }

    pub(super) fn fallback(&self) {
        let Some(plan) = &self.cloud else { return };
        if !plan.fallback || self.writing() { return; }
        // Preserve writer failures through finalization, unless a later Teams
        // confirmation or policy change has superseded this local recording.
        (plan.notify)(Status::Fallback);
        let request = plan.request.clone();
        let plan = plan.clone();
        let started = writer(request, Arc::new(move |status| {
            if let Ok(superseded) = plan.superseded.lock() {
                if !*superseded { (plan.notify)(status); }
            }
        }));
        if let Ok(mut slot) = self.sink.write() {
            *slot = started;
        }
        self.connected();
    }

    /// A declined or unanswered ring should never raise a missing-audio alert.
    pub(super) fn connected(&self) {
        self.send(|_| Tap::Connected);
    }

    pub fn audio(&self, side: Side, pcm: &[i16]) {
        self.send(|t_ms| Tap::Audio { side, t_ms, pcm: pcm.to_vec() });
    }

    pub fn share(&self, width: u32, height: u32, data: &[u8]) {
        self.send(|t_ms| Tap::Share { t_ms, width, height, data: data.to_vec() });
    }

    pub fn speaker(&self, source: i64, name: &str) {
        self.send(|t_ms| Tap::Speaker { t_ms, source, name: name.to_string() });
    }

    /// Whose voices are in the others' audio from now on: the sources
    /// the mixer names in each packet (its CSRCs), given when they change.
    /// It is exact to the packet, where the dominant speaker
    /// ([`Recorder::speaker`]) is named up to four seconds late.
    pub fn talkers(&self, sources: &[u32]) {
        self.send(|t_ms| Tap::Talkers { t_ms, sources: sources.to_vec() });
    }

    pub fn participants(&self, names: Vec<String>) {
        self.send(|_| Tap::Participants(names));
    }

    /// The people in the call by their audio sources, what `talkers` names.
    pub fn sources(&self, sources: Vec<(i64, String)>) {
        self.send(|_| Tap::Sources(sources));
    }
}

/// Only a flushed WAV counts as local recording. A disk error stays visible
/// even if the other track is still writable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Teams,
    TeamsStopped,
    Restricted,
    Unconfirmed,
    Fallback,
    Recording,
    NoAudio,
    Failed,
}

type Notify = Arc<dyn Fn(Status) + Send + Sync>;

struct Report {
    notify: Notify,
    status: Option<Status>,
    connected: Option<Instant>,
    last_audio: Option<Instant>,
}

impl Report {
    fn set(&mut self, status: Status) {
        if self.status == Some(Status::Failed) || self.status == Some(status) {
            return;
        }
        match status {
            Status::Recording => log::info!("recording: writing call audio"),
            Status::NoAudio => log::error!("recording: no audio frames are reaching the recording"),
            _ => {}
        }
        self.status = Some(status);
        (self.notify)(status);
    }

    fn check<T, E: std::fmt::Display>(&mut self, what: &str, result: Result<T, E>) -> Option<T> {
        result.map_err(|e| {
            log::error!("recording: {what}: {e}");
            self.set(Status::Failed);
        }).ok()
    }

    fn check_audio(&mut self, now: Instant) {
        if let Some(connected) = self.connected {
            if now.duration_since(self.last_audio.unwrap_or(connected).max(connected)) >= Duration::from_secs(10) {
                self.set(Status::NoAudio);
            }
        }
    }
}

// Calls can reconnect within the same minute. Never truncate the previous take.
fn reserve_dir(dir: &Path) -> std::io::Result<PathBuf> {
    if let Some(parent) = dir.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut candidate = dir.to_owned();
    let mut n = 1;
    loop {
        match std::fs::create_dir(&candidate) {
            Ok(()) => return Ok(candidate),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                n += 1;
                let Some(name) = dir.file_name() else { return Err(e) };
                let mut name = name.to_owned();
                name.push(format!(" ({n})"));
                candidate.set_file_name(name);
            }
            Err(e) => return Err(e),
        }
    }
}

/// Status goes to the window without keeping a recorder alive. The last
/// media handle dropping still ends the recording.
pub fn start(request: Request, notify: impl Fn(Status) + Send + Sync + 'static) -> Option<Recorder> {
    let sink = writer(request, Arc::new(notify))?;
    Some(Recorder { sink: Arc::new(std::sync::RwLock::new(Some(sink))), cloud: None })
}

/// Ask the meeting service to record. The call session alone can attach
/// the optional local writer once it knows the outcome and meeting policy.
pub fn teams(request: Request, fallback: bool, notify: impl Fn(Status) + Send + Sync + 'static) -> Recorder {
    Recorder {
        sink: Arc::default(),
        cloud: Some(Arc::new(CloudPlan { request, fallback, superseded: Default::default(), notify: Arc::new(notify) })),
    }
}

/// The directories recordings are being written to.
static WRITING: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

/// A recording being written, until this is dropped.
pub(crate) struct Writing(PathBuf);

impl Writing {
    pub(crate) fn begin(dir: &Path) -> Writing {
        WRITING.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).push(dir.to_owned());
        Writing(dir.to_owned())
    }

    pub(crate) fn is_on(dir: &Path) -> bool {
        WRITING.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).iter().any(|at| at == dir)
    }
}

impl Drop for Writing {
    fn drop(&mut self) {
        WRITING.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).retain(|at| *at != self.0);
    }
}

fn writer(mut request: Request, notify: Notify) -> Option<Sink> {
    let mut report = Report { notify: notify.clone(), status: None, connected: None, last_audio: None };
    request.dir = report.check("creating recording directory", reserve_dir(&request.dir))?;
    let (tx, rx) = mpsc::channel();
    let started = Instant::now();
    let spawned = std::thread::Builder::new().name("teams-record".into()).spawn(move || {
        let dir = request.dir.clone();
        let writing = Writing::begin(&dir);
        let mut writer = Writer::open(request, report);
        loop {
            match rx.recv_timeout(Duration::from_secs(1)) {
                Ok(tap) => writer.take(tap),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
            writer.report.check_audio(Instant::now());
        }
        let heard = writer.finish();
        drop(writing);
        if heard {
            crate::transcribe::transcribe(dir);
        }
    });
    if let Err(e) = spawned {
        log::error!("recording: cannot start the writer: {e}");
        notify(Status::Failed);
        return None;
    }
    Some(Sink { tx, started })
}

/// One mono WAV track, kept on the recording's clock: a gap in what
/// arrives (Opus sends nothing in silence) is written as silence, so the
/// tracks line up with each other and the video.
struct Track {
    wav: hound::WavWriter<std::io::BufWriter<std::fs::File>>,
    written: u64,
    flushed_at: Option<u64>,
}

impl Track {
    fn open(path: &Path) -> hound::Result<Track> {
        let spec = hound::WavSpec { channels: 1, sample_rate: SAMPLE_RATE, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        Ok(Track { wav: hound::WavWriter::create(path, spec)?, written: 0, flushed_at: None })
    }

    /// Pad gaps with silence. Flush the first frame and checkpoint the
    /// WAV header every second so a partial recording remains playable.
    fn write(&mut self, t_ms: u64, pcm: &[i16]) -> hound::Result<bool> {
        let ends_at = t_ms * u64::from(SAMPLE_RATE) / 1000;
        let starts_at = ends_at.saturating_sub(pcm.len() as u64);
        if starts_at > self.written + 2 * 960 {
            for _ in self.written..starts_at {
                self.wav.write_sample(0i16)?;
            }
            self.written = starts_at;
        }
        for s in pcm {
            self.wav.write_sample(*s)?;
        }
        self.written += pcm.len() as u64;
        if self.flushed_at.is_none_or(|last| t_ms.saturating_sub(last) >= 1000) {
            self.wav.flush()?;
            self.flushed_at = Some(t_ms);
            return Ok(true);
        }
        Ok(false)
    }
}

enum Share {
    Waiting,
    Writing(Mkv),
    Failed,
}

struct Writer {
    dir: PathBuf,
    meta: serde_json::Value,
    report: Report,
    others: Option<Track>,
    me: Option<Track>,
    share: Share,
    speakers: Option<std::io::BufWriter<std::fs::File>>,
    talkers: Option<std::io::BufWriter<std::fs::File>>,
    participants: Vec<String>,
    /// Each audio source's name, for `talkers.jsonl`'s readers.
    sources: std::collections::BTreeMap<i64, String>,
    /// When the share's picture (`share.png`) was last taken.
    thumb_at: Option<u64>,
}

impl Writer {
    fn open(request: Request, mut report: Report) -> Writer {
        let dir = request.dir;
        let meta = serde_json::json!({
            "title": request.title,
            "thread": request.thread,
            "me": request.me,
            "started": chrono::Local::now().to_rfc3339(),
            "audio": {"others": "others.wav", "me": "me.wav", "sample_rate": SAMPLE_RATE},
            "share": "share.mkv",
            "speakers": "speakers.jsonl",
            "talkers": "talkers.jsonl",
        });
        let mut w = Writer {
            others: report.check("others.wav", Track::open(&dir.join("others.wav"))),
            me: report.check("me.wav", Track::open(&dir.join("me.wav"))),
            share: Share::Waiting,
            speakers: report.check("speakers.jsonl", std::fs::File::create(dir.join("speakers.jsonl"))).map(std::io::BufWriter::new),
            talkers: report.check("talkers.jsonl", std::fs::File::create(dir.join("talkers.jsonl"))).map(std::io::BufWriter::new),
            participants: Vec::new(),
            sources: Default::default(),
            thumb_at: None,
            report,
            dir,
            meta,
        };
        w.write_meta();
        w
    }

    fn write_meta(&mut self) {
        let mut meta = self.meta.clone();
        meta["participants"] = serde_json::json!(self.participants);
        meta["sources"] = self.sources.iter().map(|(source, name)| (source.to_string(), serde_json::json!(name))).collect::<serde_json::Map<_, _>>().into();
        if let Some(bytes) = self.report.check("encoding meta.json", serde_json::to_vec_pretty(&meta)) {
            self.report.check("meta.json", crate::store::write_private_atomic(&self.dir.join("meta.json"), &bytes));
        }
    }

    fn take(&mut self, tap: Tap) {
        match tap {
            Tap::Connected => self.report.connected = Some(Instant::now()),
            Tap::Audio { side, t_ms, pcm } => {
                let (track, name) = match side {
                    Side::Me => (&mut self.me, "me.wav"),
                    Side::Others => (&mut self.others, "others.wav"),
                };
                let Some(active) = track else { return };
                if pcm.is_empty() {
                    return;
                }
                match self.report.check(name, active.write(t_ms, &pcm)) {
                    Some(true) => {
                        self.report.last_audio = Some(Instant::now());
                        self.report.set(Status::Recording);
                    }
                    Some(false) => {}
                    None => *track = None,
                }
            }
            Tap::Share { t_ms, width, height, data } => {
                if matches!(self.share, Share::Waiting) {
                    if !is_keyframe(&data) {
                        return;
                    }
                    // An IDR without parameter sets cannot open the track.
                    // Keep waiting for a complete keyframe in that case.
                    let Some(header) = avcc(&data) else {
                        log::warn!("recording: waiting for video parameter sets");
                        return;
                    };
                    self.share = match self.report.check("share.mkv", Mkv::create(&self.dir.join("share.mkv"), width, height, &header)) {
                        Some(mkv) => Share::Writing(mkv),
                        None => Share::Failed,
                    };
                }
                let Share::Writing(mkv) = &mut self.share else { return };
                if self.report.check("share.mkv", mkv.frame(t_ms, &data)).is_none() {
                    self.share = Share::Failed;
                    return;
                }
                // A picture of the share for its card: the first keyframe,
                // then a fresh one every five minutes.
                if is_keyframe(&data) && self.thumb_at.is_none_or(|t| t_ms.saturating_sub(t) >= 300_000) {
                    if let Some(png) = decode_png(&data) {
                        if std::fs::write(self.dir.join("share.png"), png).is_ok() {
                            self.thumb_at = Some(t_ms);
                        }
                    }
                }
            }
            Tap::Speaker { t_ms, source, name } => {
                if let Some(f) = self.speakers.as_mut() {
                    if self.report.check("speakers.jsonl", writeln!(f, "{}", serde_json::json!({"t_ms": t_ms, "source": source, "name": name}))).is_none() {
                        self.speakers = None;
                    }
                }
            }
            Tap::Talkers { t_ms, sources } => {
                if let Some(f) = self.talkers.as_mut() {
                    if self.report.check("talkers.jsonl", writeln!(f, "{}", serde_json::json!({"t_ms": t_ms, "sources": sources}))).is_none() {
                        self.talkers = None;
                    }
                }
            }
            Tap::Sources(sources) => self.sources.extend(sources),
            Tap::Participants(names) => {
                for n in names {
                    if !self.participants.contains(&n) {
                        self.participants.push(n);
                    }
                }
            }
        }
    }

    fn finish(mut self) -> bool {
        self.meta["ended"] = serde_json::json!(chrono::Local::now().to_rfc3339());
        self.write_meta();
        for (name, track) in [("others.wav", self.others), ("me.wav", self.me)] {
            if let Some(track) = track {
                self.report.check(name, track.wav.finalize());
            }
        }
        if let Share::Writing(mkv) = self.share {
            self.report.check("share.mkv", mkv.finish());
        }
        for (name, file) in [("speakers.jsonl", self.speakers), ("talkers.jsonl", self.talkers)] {
            if let Some(mut file) = file {
                self.report.check(name, file.flush());
            }
        }
        if self.report.last_audio.is_none() {
            if self.report.connected.is_some() {
                self.report.set(Status::NoAudio);
            }
            log::warn!("recording ended without audio");
            return false;
        }
        if self.report.status == Some(Status::Recording) {
            log::info!("recording finished in {}", self.dir.display());
        } else {
            log::warn!("recording may be incomplete in {}", self.dir.display());
        }
        true
    }
}

/// A keyframe decoded and encoded as PNG, for a thumbnail.
fn decode_png(keyframe: &[u8]) -> Option<Vec<u8>> {
    use openh264::formats::YUVSource as _;
    let mut dec = openh264::decoder::Decoder::new().ok()?;
    let yuv = dec.decode(keyframe).ok()??;
    let (w, h) = yuv.dimensions();
    let mut rgb = vec![0u8; w * h * 3];
    yuv.write_rgb8(&mut rgb);
    let img = image::RgbImage::from_raw(w as u32, h as u32, rgb)?;
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

// What a recording directory holds, and finding them, are teams-core's
// (`teams_core::recordings`): readers that decode nothing.
pub use teams_core::recordings::{dir_of, entries, entries_in, entry, Entry};

/// Who was talking when, as the call showed it: the dominant speaker the
/// SFU named, as it changed, and whether each side's sound was active, one
/// flag per 20 ms frame by the call's own rule.
#[derive(Debug, Default)]
pub struct Talk {
    dominant: Vec<(u64, String)>,
    others: Vec<bool>,
    me: Vec<bool>,
}

const TALK_FRAME_MS: u64 = 20;

impl Talk {
    /// Read from a recording's directory: whatever is missing reads as
    /// nobody talking.
    pub fn read(dir: &Path) -> Talk {
        let dominant = std::fs::read_to_string(dir.join("speakers.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
            .filter_map(|v| Some((v.get("t_ms")?.as_u64()?, v.get("name")?.as_str()?.to_string())))
            .collect();
        Talk { dominant, others: activity(&dir.join("others.wav")), me: activity(&dir.join("me.wav")) }
    }

    /// The last dominant speaker named by `ms`.
    pub fn dominant_at(&self, ms: u64) -> Option<&str> {
        let n = self.dominant.partition_point(|(t, _)| *t <= ms);
        n.checked_sub(1).map(|i| self.dominant[i].1.as_str())
    }

    /// Whether anyone else's sound was active at `ms`.
    pub fn others_at(&self, ms: u64) -> bool {
        self.others.get((ms / TALK_FRAME_MS) as usize).copied().unwrap_or(false)
    }

    /// Whether our own sound was active at `ms` (silence while muted).
    pub fn me_at(&self, ms: u64) -> bool {
        self.me.get((ms / TALK_FRAME_MS) as usize).copied().unwrap_or(false)
    }
}

/// A track's activity, a flag per 20 ms frame.
fn activity(path: &Path) -> Vec<bool> {
    let Ok(mut reader) = hound::WavReader::open(path) else { return Vec::new() };
    let frame = (reader.spec().sample_rate as u64 * TALK_FRAME_MS / 1000).max(1) as usize;
    let mut out = Vec::with_capacity(reader.duration() as usize / frame + 1);
    let (mut sumsq, mut n, mut hold) = (0f32, 0usize, 0u8);
    for sample in reader.samples::<i16>() {
        let Ok(sample) = sample else { break };
        let x = f32::from(sample) / 32768.0;
        sumsq += x * x;
        n += 1;
        if n == frame {
            let db = 10.0 * (sumsq / n as f32).max(1e-12).log10();
            hold = if db > SPEECH_DB { SPEECH_HOLD_FRAMES } else { hold.saturating_sub(1) };
            out.push(hold > 0);
            (sumsq, n) = (0.0, 0);
        }
    }
    out
}

/// The shared screen at `t_ms` into the recording, as PNG: the blocks of
/// `share.mkv` from the keyframe before that time up to it, decoded in
/// order. `None` when the share has nothing by then.
pub fn share_frame(dir: &Path, t_ms: u64) -> Option<Vec<u8>> {
    use openh264::formats::YUVSource as _;
    let data = std::fs::read(dir.join("share.mkv")).ok()?;
    let blocks = read_blocks(&data);
    let last = blocks.iter().rposition(|(t, _, _)| *t <= t_ms)?;
    let first = blocks[..=last].iter().rposition(|(_, key, _)| *key)?;
    let mut dec = openh264::decoder::Decoder::new().ok()?;
    let mut picture: Option<(usize, usize, Vec<u8>)> = None;
    for (_, _, units) in &blocks[first..=last] {
        // Back to Annex B for the decoder.
        let mut annex = Vec::new();
        for u in units {
            annex.extend_from_slice(&[0, 0, 0, 1]);
            annex.extend_from_slice(u);
        }
        if let Ok(Some(yuv)) = dec.decode(&annex) {
            let (w, h) = yuv.dimensions();
            let mut rgb = vec![0u8; w * h * 3];
            yuv.write_rgb8(&mut rgb);
            picture = Some((w, h, rgb));
        }
    }
    let (w, h, rgb) = picture?;
    let img = image::RgbImage::from_raw(w as u32, h as u32, rgb)?;
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

/// The blocks of a file this module wrote: (time ms, keyframe, NAL
/// units). Reads the shape `Mkv` writes (8-byte sizes, unknown-size
/// segment and clusters), nothing more general. A file that ends inside
/// one (the disk filled, the app was killed) has the blocks before it.
pub(crate) fn read_blocks(data: &[u8]) -> Vec<(u64, bool, Vec<Vec<u8>>)> {
    fn vint(d: &[u8], at: usize) -> Option<(u64, usize)> {
        let first = *d.get(at)?;
        let len = first.leading_zeros() as usize + 1;
        if len > 8 {
            return None;
        }
        // An 8-byte vint keeps no bits of its first byte.
        let mut v = u64::from(first) & (0xFFu64 >> len);
        for i in 1..len {
            v = (v << 8) | u64::from(*d.get(at + i)?);
        }
        Some((v, len))
    }
    fn id_len(d: &[u8], at: usize) -> Option<usize> {
        let first = *d.get(at)?;
        let len = first.leading_zeros() as usize + 1;
        (len <= 4).then_some(len)
    }
    const UNKNOWN: u64 = 0x00FF_FFFF_FFFF_FFFF;
    let mut out = Vec::new();
    let mut at = 0usize;
    let mut cluster_t = 0u64;
    while at < data.len() {
        let Some(id_len) = id_len(data, at) else { break };
        let Some(id) = data.get(at..at + id_len) else { break };
        let id = id.iter().fold(0u32, |a, b| (a << 8) | u32::from(*b));
        let Some((size, size_len)) = vint(data, at + id_len) else { break };
        let body = at + id_len + size_len;
        let whole = usize::try_from(size).ok().and_then(|size| data.get(body..body.checked_add(size)?));
        match id {
            // Segment and Cluster: step into them.
            0x18538067 | 0x1F43B675 => at = body,
            0xE7 => {
                let Some(b) = whole else { break };
                cluster_t = b.iter().fold(0u64, |a, b| (a << 8) | u64::from(*b));
                at = body + b.len();
            }
            0xA3 => {
                let Some(b) = whole else { break };
                if b.len() >= 4 {
                    let rel = u16::from_be_bytes([b[1], b[2]]);
                    let key = b[3] & 0x80 != 0;
                    let mut units = Vec::new();
                    let mut p = 4;
                    while p + 4 <= b.len() {
                        let n = u32::from_be_bytes([b[p], b[p + 1], b[p + 2], b[p + 3]]) as usize;
                        p += 4;
                        if p + n > b.len() {
                            break;
                        }
                        units.push(b[p..p + n].to_vec());
                        p += n;
                    }
                    out.push((cluster_t + u64::from(rel), key, units));
                }
                at = body + b.len();
            }
            _ if size == UNKNOWN => at = body,
            _ => {
                let Some(b) = whole else { break };
                at = body + b.len();
            }
        }
    }
    out
}

/// The NAL units of an Annex B access unit (start codes stripped).
fn nal_units(data: &[u8]) -> Vec<&[u8]> {
    let mut starts: Vec<usize> = Vec::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut out = Vec::new();
    for (k, &s) in starts.iter().enumerate() {
        let mut end = starts.get(k + 1).map(|n| n - 3).unwrap_or(data.len());
        // The start code may be four bytes: the zero before it belongs
        // to the code, not the unit.
        while end > s && data[end - 1] == 0 {
            end -= 1;
        }
        if end > s {
            out.push(&data[s..end]);
        }
    }
    out
}

fn nal_type(nal: &[u8]) -> u8 {
    nal.first().map(|b| b & 0x1f).unwrap_or(0)
}

fn is_keyframe(data: &[u8]) -> bool {
    nal_units(data).iter().any(|n| nal_type(n) == 5)
}

/// A Matroska file with one H.264 track, written as it goes: the segment
/// and its clusters are of unknown size (a live stream's shape, which
/// players take), frames are SimpleBlocks in length-prefixed form, and a
/// cluster starts on every keyframe and at least every 20 s.
struct Mkv {
    out: std::io::BufWriter<std::fs::File>,
    cluster_t: Option<u64>,
}

const UNKNOWN_SIZE: [u8; 8] = [0x01, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];

fn ebml_id(id: u32) -> Vec<u8> {
    let b = id.to_be_bytes();
    let skip = b.iter().position(|x| *x != 0).unwrap_or(3);
    b[skip..].to_vec()
}

/// An element with its size written as an 8-byte vint (legal for any
/// size, and simplest).
fn element(id: u32, body: &[u8]) -> Vec<u8> {
    let mut v = ebml_id(id);
    let size = body.len() as u64;
    v.push(0x01);
    v.extend_from_slice(&size.to_be_bytes()[1..]);
    v.extend_from_slice(body);
    v
}

fn uint(id: u32, n: u64) -> Vec<u8> {
    let b = n.to_be_bytes();
    let skip = b.iter().position(|x| *x != 0).unwrap_or(7);
    element(id, &b[skip..])
}

fn string(id: u32, s: &str) -> Vec<u8> {
    element(id, s.as_bytes())
}

/// The `avcC` record the track header carries, from the SPS and PPS of
/// a keyframe.
fn avcc(keyframe: &[u8]) -> Option<Vec<u8>> {
    let units = nal_units(keyframe);
    let sps = units.iter().find(|n| nal_type(n) == 7)?;
    let pps = units.iter().find(|n| nal_type(n) == 8)?;
    let mut v = vec![1, *sps.get(1)?, *sps.get(2)?, *sps.get(3)?, 0xFF, 0xE1];
    v.extend_from_slice(&(sps.len() as u16).to_be_bytes());
    v.extend_from_slice(sps);
    v.push(1);
    v.extend_from_slice(&(pps.len() as u16).to_be_bytes());
    v.extend_from_slice(pps);
    Some(v)
}

impl Mkv {
    fn create(path: &Path, width: u32, height: u32, avcc: &[u8]) -> std::io::Result<Mkv> {
        let file = std::fs::File::create(path)?;
        let mut out = std::io::BufWriter::new(file);
        let header = [
            uint(0x4286, 1),
            uint(0x42F7, 1),
            uint(0x42F2, 4),
            uint(0x42F3, 8),
            string(0x4282, "matroska"),
            uint(0x4287, 4),
            uint(0x4285, 2),
        ]
        .concat();
        out.write_all(&element(0x1A45DFA3, &header))?;
        let mut segment = ebml_id(0x18538067);
        segment.extend_from_slice(&UNKNOWN_SIZE);
        out.write_all(&segment)?;
        let info = [uint(0x2AD7B1, 1_000_000), string(0x4D80, "teams-client"), string(0x5741, "teams-client")].concat();
        out.write_all(&element(0x1549A966, &info))?;
        let video = [uint(0xB0, u64::from(width)), uint(0xBA, u64::from(height))].concat();
        let track = [
            uint(0xD7, 1),
            uint(0x73C5, 1),
            uint(0x83, 1),
            string(0x86, "V_MPEG4/ISO/AVC"),
            element(0x63A2, avcc),
            element(0xE0, &video),
        ]
        .concat();
        out.write_all(&element(0x1654AE6B, &element(0xAE, &track)))?;
        Ok(Mkv { out, cluster_t: None })
    }

    fn frame(&mut self, t_ms: u64, data: &[u8]) -> std::io::Result<()> {
        let key = is_keyframe(data);
        let new_cluster = match self.cluster_t {
            None => true,
            Some(t0) => key || t_ms.saturating_sub(t0) >= 20_000,
        };
        if new_cluster {
            let mut cluster = ebml_id(0x1F43B675);
            cluster.extend_from_slice(&UNKNOWN_SIZE);
            cluster.extend_from_slice(&uint(0xE7, t_ms));
            self.out.write_all(&cluster)?;
            self.cluster_t = Some(t_ms);
        }
        let rel = (t_ms - self.cluster_t.unwrap_or(t_ms)) as u16;
        let mut block = vec![0x81];
        block.extend_from_slice(&rel.to_be_bytes());
        block.push(if key { 0x80 } else { 0x00 });
        for nal in nal_units(data) {
            block.extend_from_slice(&(nal.len() as u32).to_be_bytes());
            block.extend_from_slice(nal);
        }
        self.out.write_all(&element(0xA3, &block))
    }

    fn finish(mut self) -> std::io::Result<()> {
        self.out.flush()
    }
}

#[cfg(test)]
#[path = "record_tests.rs"]
mod record_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_share_file_cut_short_keeps_its_whole_blocks() {
        let block = |rel: u8| element(0xA3, &[0x81, 0, rel, 0x80, 0, 0, 0, 1, 0x65]);
        let mut data = element(0xE7, &[5]);
        data.extend(block(0));
        let whole = data.len();
        data.extend(block(40));
        assert_eq!(read_blocks(&data).iter().map(|b| b.0).collect::<Vec<_>>(), [5, 45]);
        for end in whole..data.len() {
            assert_eq!(read_blocks(&data[..end]).len(), 1, "cut at {end}");
        }
        data.extend([0x1F, 0x43]); // half of a cluster's four-byte id
        assert_eq!(read_blocks(&data).len(), 2);
    }

    #[test]
    fn a_long_title_still_makes_a_directory_name() {
        let dir = dir_for(&"会".repeat(120));
        let name = dir.file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.len() + " (99)".len() <= 255, "{} bytes", name.len());
    }

    #[test]
    fn talk_lights_a_side_while_it_sounds_and_names_the_dominant_speaker() {
        let dir = std::env::temp_dir().join(format!("teams-talk-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let spec = hound::WavSpec { channels: 1, sample_rate: SAMPLE_RATE, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        // Others: a second of silence, a second of sound, a second of silence.
        let mut w = hound::WavWriter::create(dir.join("others.wav"), spec).unwrap();
        for i in 0..SAMPLE_RATE * 3 {
            let loud = (SAMPLE_RATE..SAMPLE_RATE * 2).contains(&i);
            w.write_sample(if loud { if i % 2 == 0 { 8000i16 } else { -8000 } } else { 0 }).unwrap();
        }
        w.finalize().unwrap();
        std::fs::write(dir.join("speakers.jsonl"), "{\"t_ms\":900,\"source\":1,\"name\":\"Celeste\"}\n{\"t_ms\":2500,\"source\":2,\"name\":\"Bo\"}\n").unwrap();
        let talk = Talk::read(&dir);
        assert!(!talk.others_at(500));
        assert!(talk.others_at(1500));
        assert!(talk.others_at(2200), "held 300 ms after the sound stops");
        assert!(!talk.others_at(2400));
        assert!(!talk.me_at(1500), "no track of ours reads as silent");
        assert_eq!(talk.dominant_at(800), None);
        assert_eq!(talk.dominant_at(1500), Some("Celeste"));
        assert_eq!(talk.dominant_at(2600), Some("Bo"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn annex_b_units_are_split_on_either_start_code() {
        let data = [0, 0, 0, 1, 0x67, 1, 2, 0, 0, 1, 0x68, 3, 0, 0, 0, 1, 0x65, 9, 9];
        let units = nal_units(&data);
        assert_eq!(units, vec![&[0x67, 1, 2][..], &[0x68, 3][..], &[0x65, 9, 9][..]]);
        assert!(is_keyframe(&data));
        assert!(!is_keyframe(&[0, 0, 1, 0x61, 5]));
    }

    #[test]
    fn a_track_pads_the_silence_before_late_sound() {
        let dir = std::env::temp_dir().join(format!("teams-record-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("t.wav");
        let mut track = Track::open(&path).unwrap();
        track.write(20, &[1i16; 960]).unwrap();
        // Half a second later: the gap is written as silence first.
        track.write(520, &[2i16; 960]).unwrap();
        track.wav.finalize().unwrap();
        let samples: Vec<i16> = hound::WavReader::open(&path).unwrap().samples::<i16>().map(|s| s.unwrap()).collect();
        assert_eq!(samples.len(), 520 * 48);
        assert_eq!(samples[0], 1);
        assert_eq!(samples[960], 0);
        assert_eq!(samples[519 * 48 + 10], 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A few encoded frames through the writer make a file ffprobe reads
    /// as an H.264 video of the right size; skipped where there is no
    /// ffprobe.
    #[test]
    fn the_share_file_is_a_matroska_video_ffprobe_reads() {
        use openh264::encoder::{Encoder, EncoderConfig};
        use openh264::formats::{RgbSliceU8, YUVBuffer};
        let Ok(mut enc) = Encoder::with_api_config(openh264::OpenH264API::from_source(), EncoderConfig::new()) else { return };
        let (w, h) = (64usize, 48usize);
        let dir = std::env::temp_dir().join(format!("teams-mkv-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("share.mkv");
        let mut mkv: Option<Mkv> = None;
        for i in 0..6u8 {
            let rgb = vec![i * 40; w * h * 3];
            let yuv = YUVBuffer::from_rgb8_source(RgbSliceU8::new(&rgb, (w, h)));
            let data = enc.encode(&yuv).unwrap().to_vec();
            if mkv.is_none() {
                assert!(is_keyframe(&data), "the first frame is an IDR");
                mkv = Some(Mkv::create(&path, w as u32, h as u32, &avcc(&data).unwrap()).unwrap());
                assert!(mkv.is_some());
            }
            mkv.as_mut().unwrap().frame(u64::from(i) * 66, &data).unwrap();
        }
        mkv.unwrap().finish().unwrap();
        let Ok(probe) = std::process::Command::new("ffprobe").args(["-v", "error", "-show_entries", "stream=codec_name,width,height,nb_read_frames", "-count_frames", "-of", "csv=p=0"]).arg(&path).output() else {
            let _ = std::fs::remove_dir_all(&dir);
            return;
        };
        let text = String::from_utf8_lossy(&probe.stdout).trim().to_string();
        // Our own reader finds the same six blocks, the first a keyframe,
        // and a frame at 200 ms decodes to the right size.
        let blocks = read_blocks(&std::fs::read(&path).unwrap());
        assert_eq!(blocks.iter().map(|(t, ..)| *t).collect::<Vec<_>>(), vec![0, 66, 132, 198, 264, 330]);
        assert!(blocks[0].1);
        let png = share_frame(&dir, 200).expect("a frame");
        let img = image::load_from_memory(&png).unwrap();
        assert_eq!((img.width(), img.height()), (64, 48));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(text, "h264,64,48,6", "{}", String::from_utf8_lossy(&probe.stderr));
    }
}
