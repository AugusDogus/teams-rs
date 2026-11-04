//! A transcript of a recorded call (see `call::record`), made after the
//! call on this machine: whisper.cpp over each audio track, the speech
//! found first by energy so silence (most of the mic track) is never fed
//! to the model, what the others said given the speaker the SFU named
//! dominant at the time, what we said given our own name; the cues in
//! time order as `transcript.vtt` with `<v Name>` voice tags, the form
//! Teams' own transcripts take, so the app reads it like one of those.
//!
//! Each recording is transcribed when its call ends, one at a time (they
//! share the GPU) on a worker thread of their own; a card reads where
//! one is through [`progress`]. The model (whisper.cpp's ggml small.en,
//! 487 MB) is fetched once into the data directory, in the background
//! as soon as recording is turned on, so a call's end never waits on it.
//! The GPU is used through Vulkan where there is one (MoltenVK on an
//! Intel Mac), Metal on Apple silicon.

use anyhow::{Context as _, Result};
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

const MODEL_NAME: &str = "ggml-small.en.bin";
const MODEL_URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.en.bin";
const MODEL_SHA256: &str = "c6138d6d58ecc8322097e0f987c32f1be8bb0a18532a3f88f734d1bbf9c41e5d";
const MODEL_BYTES: u64 = 487_614_201;

/// Where a recording's transcript is, for a card to show.
#[derive(Debug, Clone, PartialEq)]
pub enum Progress {
    /// Waiting for the one before it.
    Queued,
    /// Waiting for the model: bytes of it fetched so far, of the whole.
    Downloading(u64, u64),
    /// Percent of the audio done.
    Transcribing(u8),
    Failed(String),
}

enum Job {
    Model,
    Transcribe(PathBuf),
}

/// The work asked for, and where each recording in it is. A recording
/// leaves `status` when its transcript is written.
struct Queue {
    jobs: VecDeque<Job>,
    status: BTreeMap<PathBuf, Progress>,
    /// The model's download under way: bytes so far, of the whole.
    fetching: Option<(u64, u64)>,
    worker: bool,
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue { jobs: VecDeque::new(), status: BTreeMap::new(), fetching: None, worker: false });

fn queue() -> MutexGuard<'static, Queue> {
    QUEUE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The transcript file a recording directory gets.
pub fn transcript_path(dir: &Path) -> PathBuf {
    dir.join("transcript.vtt")
}

fn model_path() -> PathBuf {
    crate::store::data_dir().join("models").join(MODEL_NAME)
}

fn have_model() -> bool {
    model_path().metadata().map(|m| m.len()).unwrap_or(0) == MODEL_BYTES
}

/// Fetch the model in the background, unless it is here or on its way.
pub fn fetch_model() {
    if have_model() || queue().jobs.iter().any(|j| matches!(j, Job::Model)) {
        return;
    }
    push(Job::Model);
}

/// Transcribe the recording in `dir` (again, if it has a transcript)
/// once the ones before it are done. Asking for one already waiting or
/// under way does nothing.
pub fn transcribe(dir: PathBuf) {
    {
        let mut q = queue();
        if matches!(q.status.get(&dir), Some(Progress::Queued | Progress::Downloading(..) | Progress::Transcribing(_))) {
            return;
        }
        q.status.insert(dir.clone(), Progress::Queued);
    }
    push(Job::Transcribe(dir));
}

/// At start: fetch the model, and transcribe every recording left
/// without a transcript (the app closed before one was made).
pub fn catch_up() {
    fetch_model();
    for entry in crate::call::record::entries() {
        if !entry.has_transcript && entry.seconds > 0 {
            transcribe(entry.dir);
        }
    }
}

/// Where the recording in `dir` is, when it is waiting, under way or
/// failed; `None` once its transcript is written (or never asked for).
pub fn progress(dir: &Path) -> Option<Progress> {
    let q = queue();
    match (q.status.get(dir)?, q.fetching) {
        (Progress::Queued, Some((got, all))) => Some(Progress::Downloading(got, all)),
        (p, _) => Some(p.clone()),
    }
}

/// Every recording's [`progress`], for noticing a change.
pub fn snapshot() -> Vec<(PathBuf, Progress)> {
    queue().status.iter().map(|(d, p)| (d.clone(), p.clone())).collect()
}

fn push(job: Job) {
    let mut q = queue();
    q.jobs.push_back(job);
    if q.worker {
        return;
    }
    q.worker = true;
    drop(q);
    // A worker that cannot start leaves the jobs queued for the next ask.
    if let Err(e) = std::thread::Builder::new().name("teams-transcribe".into()).spawn(work) {
        log::warn!("transcribe: cannot start the worker: {e}");
        queue().worker = false;
    }
}

fn set(dir: &Path, p: Progress) {
    queue().status.insert(dir.to_path_buf(), p);
}

fn work() {
    // whisper.cpp and ggml print to stderr, which nothing keeps when the
    // app is opened from Finder or the launcher: their warnings and
    // errors (a failed GPU command buffer, say) go to the log instead.
    whisper_rs::install_logging_hooks();
    loop {
        let job = {
            let mut q = queue();
            match q.jobs.pop_front() {
                Some(job) => job,
                None => {
                    q.worker = false;
                    return;
                }
            }
        };
        match job {
            Job::Model => {
                if let Err(e) = ensure_model() {
                    log::warn!("transcribe: fetching the model: {e:#}");
                }
            }
            Job::Transcribe(dir) => match ensure_model().and_then(|model| run(&dir, &model)) {
                Ok(()) => {
                    queue().status.remove(&dir);
                }
                Err(e) => {
                    log::warn!("transcribing {}: {e:#}", dir.display());
                    set(&dir, Progress::Failed(format!("{e:#}")));
                }
            },
        }
    }
}

/// The model file, fetched and checked if it is not here already.
fn ensure_model() -> Result<PathBuf> {
    let path = model_path();
    if have_model() {
        return Ok(path);
    }
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().context("a runtime for the download")?;
    queue().fetching = Some((0, MODEL_BYTES));
    let fetched = rt.block_on(download(&path));
    queue().fetching = None;
    fetched?;
    log::info!("transcribe: model at {}", path.display());
    Ok(path)
}

async fn download(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let part = path.with_extension("part");
    let mut resp = reqwest::Client::new().get(MODEL_URL).send().await.context("fetching the model")?;
    if !resp.status().is_success() {
        anyhow::bail!("the model download answered {}", resp.status());
    }
    use sha2::Digest as _;
    use tokio::io::AsyncWriteExt as _;
    let mut file = tokio::fs::File::create(&part).await?;
    let mut hasher = sha2::Sha256::new();
    let mut got = 0u64;
    while let Some(chunk) = resp.chunk().await.context("reading the model download")? {
        file.write_all(&chunk).await?;
        hasher.update(&chunk);
        got += chunk.len() as u64;
        queue().fetching = Some((got, MODEL_BYTES));
    }
    file.flush().await?;
    drop(file);
    let digest = format!("{:x}", hasher.finalize());
    if digest != MODEL_SHA256 {
        let _ = tokio::fs::remove_file(&part).await;
        anyhow::bail!("the model download did not match its checksum; try again");
    }
    tokio::fs::rename(&part, path).await?;
    Ok(())
}

/// A spoken stretch of a track and who spoke it.
struct Cue {
    start_ms: u64,
    end_ms: u64,
    speaker: String,
    text: String,
}

fn run(dir: &Path, model: &Path) -> Result<()> {
    set(dir, Progress::Transcribing(0));
    let meta: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("meta.json")).context("meta.json")?)?;
    let me = meta.get("me").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).unwrap_or("Me").to_string();
    let speakers = read_speakers(&dir.join("speakers.jsonl"));
    let others = read_track(&dir.join("others.wav"))?;
    let mine = read_track(&dir.join("me.wav"))?;
    let total_ms = (others.len().max(mine.len()) as u64) * 1000 / 16_000;

    let ctx = whisper_rs::WhisperContext::new_with_params(model, whisper_rs::WhisperContextParameters::default()).context("loading the model")?;
    let mut state = ctx.create_state().context("whisper state")?;
    let mut cues: Vec<Cue> = Vec::new();
    let mut done_ms = 0u64;
    for (track, name_at) in [(&others, None), (&mine, Some(me.as_str()))] {
        for (from, to) in voiced_regions(track) {
            let offset_ms = from as u64 * 1000 / 16_000;
            let segments = transcribe_region(&mut state, &track[from..to])?;
            for (t0, t1, text) in segments {
                let start_ms = offset_ms + t0;
                let end_ms = offset_ms + t1;
                let speaker = match name_at {
                    Some(me) => me.to_string(),
                    None => speaker_at(&speakers, (start_ms + end_ms) / 2),
                };
                cues.push(Cue { start_ms, end_ms, speaker, text });
            }
            done_ms += (to - from) as u64 * 1000 / 16_000;
            set(dir, Progress::Transcribing((done_ms * 100 / total_ms.max(1)).min(99) as u8));
        }
    }
    cues.sort_by_key(|c| c.start_ms);
    std::fs::write(transcript_path(dir), vtt(&cues)).context("writing transcript.vtt")?;
    log::info!("transcribe: {} cues for {}", cues.len(), dir.display());
    Ok(())
}

/// Whisper's segments of one stretch: start and end in ms from the
/// stretch's start, and the text.
fn transcribe_region(state: &mut whisper_rs::WhisperState, audio: &[f32]) -> Result<Vec<(u64, u64, String)>> {
    let mut params = whisper_rs::FullParams::new(whisper_rs::SamplingStrategy::Greedy { best_of: 1 });
    params.set_language(Some("en"));
    params.set_print_progress(false);
    params.set_print_special(false);
    params.set_print_realtime(false);
    params.set_print_timestamps(false);
    params.set_suppress_blank(true);
    params.set_n_threads((std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4) / 2).clamp(2, 8) as i32);
    state.full(params, audio).context("whisper")?;
    let mut out = Vec::new();
    for segment in state.as_iter() {
        let text = segment.to_str_lossy().map(|t| t.trim().to_string()).unwrap_or_default();
        // Bracketed notes ("[BLANK_AUDIO]", "(laughs)") and what the model
        // itself thinks is not speech are left out.
        if text.is_empty() || text.starts_with('[') || text.starts_with('(') || segment.no_speech_probability() > 0.8 {
            continue;
        }
        let t0 = segment.start_timestamp().max(0) as u64 * 10;
        let t1 = segment.end_timestamp().max(0) as u64 * 10;
        out.push((t0, t1, text));
    }
    Ok(out)
}

/// A WAV track as 16 kHz mono f32, what whisper takes: the recording's
/// 48 kHz low-passed (a windowed sinc) and decimated by three.
fn read_track(path: &Path) -> Result<Vec<f32>> {
    let mut reader = hound::WavReader::open(path).with_context(|| path.display().to_string())?;
    let spec = reader.spec();
    let samples: Vec<f32> = reader.samples::<i16>().map(|s| s.map(|s| f32::from(s) / 32768.0)).collect::<Result<_, _>>()?;
    if spec.sample_rate != 48_000 {
        anyhow::bail!("{} is {} Hz, not 48000", path.display(), spec.sample_rate);
    }
    Ok(decimate3(&samples))
}

fn decimate3(x: &[f32]) -> Vec<f32> {
    // 31 taps, cutoff a third of Nyquist, Hamming window.
    const TAPS: usize = 31;
    let mid = (TAPS / 2) as isize;
    let fc = 1.0 / 3.0;
    let mut h: Vec<f32> = (0..TAPS as isize)
        .map(|i| {
            let n = (i - mid) as f32;
            let sinc = if n == 0.0 { fc } else { (std::f32::consts::PI * fc * n).sin() / (std::f32::consts::PI * n) };
            let w = 0.54 - 0.46 * (2.0 * std::f32::consts::PI * i as f32 / (TAPS - 1) as f32).cos();
            sinc * w
        })
        .collect();
    let sum: f32 = h.iter().sum();
    for v in &mut h {
        *v /= sum;
    }
    let mut out = Vec::with_capacity(x.len() / 3 + 1);
    let mut i = 0usize;
    while i < x.len() {
        let mut acc = 0.0f32;
        for (k, hk) in h.iter().enumerate() {
            let j = i as isize + k as isize - mid;
            if j >= 0 && (j as usize) < x.len() {
                acc += hk * x[j as usize];
            }
        }
        out.push(acc);
        i += 3;
    }
    out
}

/// Stretches of `audio` (16 kHz) with sound in them: 20 ms frames above
/// -45 dBFS, runs joined across gaps under 600 ms, padded 300 ms either
/// side, those under 400 ms dropped.
fn voiced_regions(audio: &[f32]) -> Vec<(usize, usize)> {
    const FRAME: usize = 320;
    let frames: Vec<bool> = audio
        .chunks(FRAME)
        .map(|f| {
            let sumsq: f32 = f.iter().map(|x| x * x).sum();
            10.0 * (sumsq / f.len().max(1) as f32).max(1e-12).log10() > -45.0
        })
        .collect();
    let mut regions: Vec<(usize, usize)> = Vec::new();
    let mut run: Option<(usize, usize)> = None;
    let gap = 30; // frames: 600 ms
    for (i, &on) in frames.iter().enumerate() {
        match (on, run) {
            (true, None) => run = Some((i, i + 1)),
            (true, Some((s, _))) => run = Some((s, i + 1)),
            (false, Some((s, e))) if i >= e + gap => {
                regions.push((s, e));
                run = None;
            }
            _ => {}
        }
    }
    if let Some(r) = run {
        regions.push(r);
    }
    regions
        .into_iter()
        .filter(|(s, e)| e - s >= 20)
        .map(|(s, e)| (s.saturating_sub(15) * FRAME, ((e + 15) * FRAME).min(audio.len())))
        .collect()
}

fn read_speakers(path: &Path) -> Vec<(u64, String)> {
    let Ok(text) = std::fs::read_to_string(path) else { return Vec::new() };
    text.lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter_map(|v| Some((v.get("t_ms")?.as_u64()?, v.get("name")?.as_str()?.to_string())))
        .filter(|(_, n)| !n.is_empty())
        .collect()
}

/// Who the SFU last named dominant before `t_ms` (the dominant-speaker
/// history runs a little behind speech, so a cue's middle is asked).
fn speaker_at(speakers: &[(u64, String)], t_ms: u64) -> String {
    speakers.iter().rev().find(|(t, _)| *t <= t_ms + 300).map(|(_, n)| n.clone()).unwrap_or_else(|| "Unknown".into())
}

fn stamp(ms: u64) -> String {
    format!("{:02}:{:02}:{:02}.{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

fn vtt(cues: &[Cue]) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for (i, c) in cues.iter().enumerate() {
        let end = c.end_ms.max(c.start_ms + 100);
        out.push_str(&format!("{}\n{} --> {}\n<v {}>{}</v>\n\n", i + 1, stamp(c.start_ms), stamp(end), c.speaker, c.text));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voiced_regions_find_sound_and_pad_it() {
        let mut audio = vec![0.0f32; 16_000 * 4];
        for s in &mut audio[16_000..32_000] {
            *s = 0.3;
        }
        let regions = voiced_regions(&audio);
        assert_eq!(regions.len(), 1);
        let (s, e) = regions[0];
        assert!(s < 16_000 && s >= 16_000 - 320 * 16, "{s}");
        assert!(e > 32_000 && e <= 32_000 + 320 * 16, "{e}");
        assert!(voiced_regions(&vec![0.0f32; 16_000]).is_empty());
    }

    #[test]
    fn decimation_keeps_a_low_tone_and_the_length() {
        let x: Vec<f32> = (0..48_000).map(|i| (2.0 * std::f32::consts::PI * 440.0 * i as f32 / 48_000.0).sin()).collect();
        let y = decimate3(&x);
        assert_eq!(y.len(), 16_000);
        let peak = y[8000..].iter().fold(0.0f32, |m, v| m.max(v.abs()));
        assert!(peak > 0.9 && peak <= 1.01, "{peak}");
    }

    #[test]
    fn the_vtt_reads_back_with_speakers() {
        let cues = vec![
            Cue { start_ms: 1500, end_ms: 3000, speaker: "Julian Ashford".into(), text: "Will take a look.".into() },
            Cue { start_ms: 3200, end_ms: 3200, speaker: "Augie".into(), text: "Thanks".into() },
        ];
        let text = vtt(&cues);
        assert!(text.contains("00:00:01.500 --> 00:00:03.000\n<v Julian Ashford>Will take a look.</v>"), "{text}");
        let parsed = crate::util::parse_vtt(&text);
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].speaker.as_deref(), Some("Julian Ashford"));
        assert_eq!(parsed[1].text, "Thanks");
        assert_eq!(speaker_at(&[(1000, "A".into()), (2500, "B".into())], 2000), "A");
        assert_eq!(speaker_at(&[(1000, "A".into()), (2500, "B".into())], 2300), "B");
    }
}
