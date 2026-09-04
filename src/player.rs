//! A video player for shared files, on an ffmpeg child process: ffmpeg
//! demuxes and decodes (any codec it knows), and streams the picture to
//! us as BGRA frames and the sound as raw floats over pipes. One process
//! per stream, both started at the same point; a seek restarts them
//! there. The sound plays through cpal and drives the clock when there is
//! any (the wall clock otherwise); frames are shown as their time comes.
//!
//! The binary is the app's own, fetched once into its data directory
//! (`ffmpeg_binary`, `fetch_ffmpeg`), or one on PATH when there is one.

use std::collections::VecDeque;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use ffmpeg_sidecar::command::FfmpegCommand;
use ffmpeg_sidecar::event::FfmpegEvent;

use crate::call::media::VideoFrame;

/// The ffmpeg the player runs: the app's own copy when it has one, else
/// one on PATH, else none (see `fetch_ffmpeg`).
pub fn ffmpeg_binary() -> Option<PathBuf> {
    let own = own_ffmpeg_path();
    if own.exists() {
        return Some(own);
    }
    let on_path = Command::new("ffmpeg").arg("-version").stdout(Stdio::null()).stderr(Stdio::null()).status().map(|s| s.success()).unwrap_or(false);
    on_path.then(|| PathBuf::from("ffmpeg"))
}

fn own_ffmpeg_path() -> PathBuf {
    crate::store::data_dir().join("bin").join("ffmpeg")
}

/// Fetch a static ffmpeg build into the app's data directory (about
/// 80 MB, once). Blocking: run it off the UI thread.
pub fn fetch_ffmpeg() -> Result<PathBuf> {
    let dir = crate::store::data_dir().join("bin");
    std::fs::create_dir_all(&dir).context("creating the bin directory")?;
    let url = ffmpeg_sidecar::download::ffmpeg_download_url().context("no ffmpeg build for this platform")?;
    log::info!("fetching ffmpeg from {url}");
    let archive = ffmpeg_sidecar::download::download_ffmpeg_package(url, &dir).context("downloading ffmpeg")?;
    ffmpeg_sidecar::download::unpack_ffmpeg_without_extras(&archive, &dir).context("unpacking ffmpeg")?;
    let _ = std::fs::remove_file(&archive);
    let path = own_ffmpeg_path();
    if !path.exists() {
        anyhow::bail!("ffmpeg didn't land at {}", path.display());
    }
    Ok(path)
}

/// What the UI reads of the player, and what the threads share.
struct Shared {
    frame: Mutex<Option<VideoFrame>>,
    position_ms: AtomicU64,
    duration_ms: AtomicU64,
    paused: AtomicBool,
    muted: AtomicBool,
    ended: AtomicBool,
    error: Mutex<Option<String>>,
    /// Bumped by every seek and the stop: threads of an older run quit.
    generation: AtomicU64,
    stopped: AtomicBool,
}

/// Decoded sound on its way to the device, interleaved at the device's
/// rate and channels; the callback counts what it played.
struct AudioOut {
    ring: Mutex<VecDeque<f32>>,
    played_frames: AtomicU64,
    channels: usize,
    rate: u32,
    /// The stream of the run reached its end (the ring may still hold some).
    finished: AtomicBool,
}

/// A file being played. Dropping it stops playback.
pub struct Player {
    ffmpeg: PathBuf,
    path: PathBuf,
    shared: Arc<Shared>,
    audio: Option<Arc<AudioOut>>,
    _stream: Option<cpal::Stream>,
    /// Where the current run started (its frames' times add to it).
    base_ms: Arc<AtomicU64>,
    wall: Arc<Mutex<WallClock>>,
}

/// Time kept by hand when the file has no sound: what ran before the
/// current stretch, and when the current stretch began.
#[derive(Default)]
struct WallClock {
    elapsed_ms: u64,
    since: Option<Instant>,
}

impl Player {
    /// Start playing the file at `path` with `ffmpeg` at once.
    pub fn open(ffmpeg: &Path, path: &Path) -> Result<Self> {
        let shared = Arc::new(Shared {
            frame: Mutex::new(None),
            position_ms: AtomicU64::new(0),
            duration_ms: AtomicU64::new(0),
            paused: AtomicBool::new(false),
            muted: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            error: Mutex::new(None),
            generation: AtomicU64::new(0),
            stopped: AtomicBool::new(false),
        });
        let has_audio = probe_has_audio(ffmpeg, path);
        let (audio, stream) = if has_audio { open_audio_device(&shared).map(|(a, s)| (Some(a), Some(s))).unwrap_or((None, None)) } else { (None, None) };
        let mut player = Self {
            ffmpeg: ffmpeg.to_path_buf(),
            path: path.to_path_buf(),
            shared,
            audio,
            _stream: stream,
            base_ms: Arc::new(AtomicU64::new(0)),
            wall: Arc::new(Mutex::new(WallClock { elapsed_ms: 0, since: Some(Instant::now()) })),
        };
        player.start_run(0);
        Ok(player)
    }

    /// Start ffmpeg at `start_ms` for the picture (and the sound), under a
    /// new generation; the previous run's threads see it and quit.
    fn start_run(&mut self, start_ms: u64) {
        let generation = self.shared.generation.fetch_add(1, Ordering::SeqCst) + 1;
        self.base_ms.store(start_ms, Ordering::Relaxed);
        self.shared.ended.store(false, Ordering::Relaxed);
        self.shared.position_ms.store(start_ms, Ordering::Relaxed);
        if let Some(a) = &self.audio {
            if let Ok(mut ring) = a.ring.lock() {
                ring.clear();
            }
            a.played_frames.store(0, Ordering::Relaxed);
            a.finished.store(false, Ordering::Relaxed);
        }
        if let Ok(mut wall) = self.wall.lock() {
            wall.elapsed_ms = 0;
            wall.since = (!self.shared.paused.load(Ordering::Relaxed)).then(Instant::now);
        }
        let start = format!("{}.{:03}", start_ms / 1000, start_ms % 1000);
        // The picture.
        {
            let (ffmpeg, path, shared, audio, base, wall) =
                (self.ffmpeg.clone(), self.path.clone(), self.shared.clone(), self.audio.clone(), self.base_ms.clone(), self.wall.clone());
            std::thread::Builder::new()
                .name("video-frames".into())
                .spawn(move || video_run(&ffmpeg, &path, &start, generation, shared, audio, base, wall))
                .ok();
        }
        // The sound.
        if let Some(audio) = self.audio.clone() {
            let (ffmpeg, path, shared) = (self.ffmpeg.clone(), self.path.clone(), self.shared.clone());
            std::thread::Builder::new()
                .name("video-sound".into())
                .spawn(move || audio_run(&ffmpeg, &path, &start_ms_string(start_ms), generation, shared, audio))
                .ok();
        }
    }

    /// Nothing to do on a tick; the threads keep the state fresh.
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
        !self.shared.paused.load(Ordering::Relaxed) && !self.shared.ended.load(Ordering::Relaxed)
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
        if self.shared.ended.load(Ordering::Relaxed) {
            self.shared.paused.store(false, Ordering::Relaxed);
            self.start_run(0);
            return;
        }
        self.shared.paused.store(false, Ordering::Relaxed);
        if let Ok(mut wall) = self.wall.lock() {
            if wall.since.is_none() {
                wall.since = Some(Instant::now());
            }
        }
    }

    pub fn pause(&mut self) {
        self.shared.paused.store(true, Ordering::Relaxed);
        if let Ok(mut wall) = self.wall.lock() {
            if let Some(since) = wall.since.take() {
                wall.elapsed_ms += since.elapsed().as_millis() as u64;
            }
        }
    }

    pub fn toggle(&mut self) {
        if self.is_playing() {
            self.pause();
        } else {
            self.play();
        }
    }

    pub fn seek(&mut self, to: Duration) {
        let to = to.as_millis() as u64;
        let duration = self.shared.duration_ms.load(Ordering::Relaxed);
        let to = if duration > 0 { to.min(duration.saturating_sub(1)) } else { to };
        self.start_run(to);
    }

    pub fn set_muted(&self, muted: bool) {
        self.shared.muted.store(muted, Ordering::Relaxed);
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.shared.stopped.store(true, Ordering::Relaxed);
        self.shared.generation.fetch_add(1, Ordering::SeqCst);
    }
}

fn start_ms_string(ms: u64) -> String {
    format!("{}.{:03}", ms / 1000, ms % 1000)
}

/// Whether the file has a sound stream, by ffmpeg's own account of it.
fn probe_has_audio(ffmpeg: &Path, path: &Path) -> bool {
    let Ok(out) = Command::new(ffmpeg).args(["-hide_banner", "-i"]).arg(path).stdout(Stdio::null()).stderr(Stdio::piped()).output() else { return false };
    let text = String::from_utf8_lossy(&out.stderr);
    text.lines().any(|l| l.contains("Stream #") && l.contains("Audio:"))
}

/// The device the sound goes to, with the ring the decoder fills.
fn open_audio_device(shared: &Arc<Shared>) -> Option<(Arc<AudioOut>, cpal::Stream)> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let device = cpal::default_host().default_output_device()?;
    let config = device.default_output_config().ok()?;
    let channels = config.channels() as usize;
    let rate = config.sample_rate();
    let out = Arc::new(AudioOut { ring: Mutex::new(VecDeque::new()), played_frames: AtomicU64::new(0), channels, rate, finished: AtomicBool::new(false) });
    let cb = out.clone();
    let shared = shared.clone();
    let stream = device
        .build_output_stream(
            config.config(),
            move |buf: &mut [f32], _| {
                let paused = shared.paused.load(Ordering::Relaxed);
                let muted = shared.muted.load(Ordering::Relaxed);
                if paused {
                    buf.fill(0.0);
                    return;
                }
                let mut ring = cb.ring.lock().unwrap_or_else(|p| p.into_inner());
                let mut played = 0u64;
                for frame in buf.chunks_mut(cb.channels) {
                    if ring.len() >= cb.channels {
                        for slot in frame.iter_mut() {
                            let s = ring.pop_front().unwrap_or(0.0);
                            *slot = if muted { 0.0 } else { s };
                        }
                        played += 1;
                    } else {
                        frame.fill(0.0);
                    }
                }
                cb.played_frames.fetch_add(played, Ordering::Relaxed);
            },
            |e| log::warn!("video player audio stream: {e}"),
            None,
        )
        .ok()?;
    stream.play().ok()?;
    Some((out, stream))
}

/// Where playback is now, in ms.
fn clock_ms(base: &AtomicU64, audio: &Option<Arc<AudioOut>>, wall: &Mutex<WallClock>) -> u64 {
    let base = base.load(Ordering::Relaxed);
    match audio {
        Some(a) => base + a.played_frames.load(Ordering::Relaxed) * 1000 / a.rate as u64,
        None => {
            let wall = wall.lock().unwrap_or_else(|p| p.into_inner());
            base + wall.elapsed_ms + wall.since.map(|s| s.elapsed().as_millis() as u64).unwrap_or(0)
        }
    }
}

fn stale(shared: &Shared, generation: u64) -> bool {
    shared.stopped.load(Ordering::Relaxed) || shared.generation.load(Ordering::SeqCst) != generation
}

#[allow(clippy::too_many_arguments)]
fn video_run(ffmpeg: &Path, path: &Path, start: &str, generation: u64, shared: Arc<Shared>, audio: Option<Arc<AudioOut>>, base: Arc<AtomicU64>, wall: Arc<Mutex<WallClock>>) {
    let mut child = match FfmpegCommand::new_with_path(ffmpeg)
        .hide_banner()
        .seek(start)
        .input(path.to_string_lossy())
        .no_audio()
        .args(["-f", "rawvideo", "-pix_fmt", "bgra"])
        .pipe_stdout()
        .spawn()
    {
        Ok(child) => child,
        Err(e) => {
            *shared.error.lock().unwrap_or_else(|p| p.into_inner()) = Some(format!("couldn't start ffmpeg: {e}"));
            return;
        }
    };
    let Ok(events) = child.iter() else { return };
    let mut seq = shared.frame.lock().ok().and_then(|f| f.as_ref().map(|f| f.seq)).unwrap_or(0);
    let mut had_frames = false;
    for event in events {
        if stale(&shared, generation) {
            let _ = child.kill();
            return;
        }
        match event {
            FfmpegEvent::ParsedDuration(d) => {
                shared.duration_ms.store((d.duration * 1000.0) as u64, Ordering::Relaxed);
            }
            FfmpegEvent::OutputFrame(frame) => {
                had_frames = true;
                let pts = base.load(Ordering::Relaxed) + (frame.timestamp.max(0.0) as f64 * 1000.0) as u64;
                // Wait for its time (holding still while paused).
                loop {
                    if stale(&shared, generation) {
                        let _ = child.kill();
                        return;
                    }
                    if shared.paused.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(15));
                        continue;
                    }
                    let now = clock_ms(&base, &audio, &wall);
                    if pts > now + 2 {
                        std::thread::sleep(Duration::from_millis((pts - now).min(15)));
                        continue;
                    }
                    break;
                }
                seq += 1;
                *shared.frame.lock().unwrap_or_else(|p| p.into_inner()) =
                    Some(VideoFrame { width: frame.width, height: frame.height, bgra: Arc::new(frame.data), seq });
                shared.position_ms.store(pts, Ordering::Relaxed);
            }
            FfmpegEvent::Error(e) | FfmpegEvent::Log(ffmpeg_sidecar::event::LogLevel::Fatal, e) => {
                if !had_frames {
                    *shared.error.lock().unwrap_or_else(|p| p.into_inner()) = Some(e);
                }
            }
            FfmpegEvent::Done | FfmpegEvent::LogEOF => break,
            _ => {}
        }
    }
    if stale(&shared, generation) {
        return;
    }
    // The picture is done: the sound finishes, then it's the end.
    if let Some(a) = &audio {
        while !stale(&shared, generation) && !(a.finished.load(Ordering::Relaxed) && a.ring.lock().map(|r| r.is_empty()).unwrap_or(true)) {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    if !stale(&shared, generation) {
        shared.ended.store(true, Ordering::Relaxed);
        let end = shared.duration_ms.load(Ordering::Relaxed).max(shared.position_ms.load(Ordering::Relaxed));
        shared.position_ms.store(end, Ordering::Relaxed);
    }
}

fn audio_run(ffmpeg: &Path, path: &Path, start: &str, generation: u64, shared: Arc<Shared>, audio: Arc<AudioOut>) {
    let mut child = match Command::new(ffmpeg)
        .args(["-hide_banner", "-loglevel", "error", "-ss", start, "-i"])
        .arg(path)
        .args(["-vn", "-f", "f32le", "-ac", &audio.channels.to_string(), "-ar", &audio.rate.to_string(), "-"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            log::warn!("video player sound: couldn't start ffmpeg: {e}");
            audio.finished.store(true, Ordering::Relaxed);
            return;
        }
    };
    let Some(mut stdout) = child.stdout.take() else { return };
    let mut buf = vec![0u8; 16 * 1024];
    let mut carry: Vec<u8> = Vec::new();
    let ahead = audio.rate as usize * audio.channels / 2; // half a second
    loop {
        if stale(&shared, generation) {
            let _ = child.kill();
            return;
        }
        // Keep about half a second buffered, no more.
        if audio.ring.lock().map(|r| r.len()).unwrap_or(0) > ahead {
            std::thread::sleep(Duration::from_millis(10));
            continue;
        }
        let n = match stdout.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) => break,
        };
        carry.extend_from_slice(&buf[..n]);
        let whole = carry.len() / 4 * 4;
        if let Ok(mut ring) = audio.ring.lock() {
            for chunk in carry[..whole].chunks_exact(4) {
                ring.push_back(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
            }
        }
        carry.drain(..whole);
    }
    let _ = child.wait();
    if !stale(&shared, generation) {
        audio.finished.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Against a real file when one is around (see the dev notes) and an
    /// ffmpeg to run: frames decode, time advances, a seek lands.
    #[test]
    fn plays_a_local_fixture() {
        let path = PathBuf::from("/tmp/probe-video.mp4");
        let Some(ffmpeg) = ffmpeg_binary() else { return };
        if !path.exists() {
            return;
        }
        let mut player = Player::open(&ffmpeg, &path).expect("opens");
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
        let held = player.position();
        std::thread::sleep(Duration::from_millis(400));
        assert!(player.position() <= held + Duration::from_millis(60), "{:?} vs {held:?}", player.position());
        assert!(player.error().is_none());
    }
}
