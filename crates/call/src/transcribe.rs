//! A transcript of a recorded call (see `call::record`), made after the
//! call on this machine: NVIDIA's Parakeet, run by transcribe.cpp, over
//! each audio track, the speech found first by energy so silence (most
//! of the mic track) is never fed to the model, what the others said
//! given whoever the mixer named as talking, what we said given our own
//! name; the cues in time order as `transcript.vtt` with `<v Name>` voice
//! tags, the form Teams' own transcripts take, so the app reads it like
//! one of those.
//!
//! Each recording is transcribed when its call ends, one at a time on a
//! worker thread of their own, which stops for as long as any call is on
//! (`call::media::in_call`: placed, joined or answered, recorded or not),
//! the model let go meanwhile; a card reads where one is through
//! [`progress`]. The model (731 MB) is fetched once into the data
//! directory, in the background as soon as recording is turned on, so a
//! call's end never waits on it. It runs on the GPU through Vulkan, on
//! Metal on Apple silicon, and on the processor of an Intel Mac, which is
//! quick enough for it.
//!
//! Until 2026-12-02 this was whisper.cpp: small.en decoded greedily, which
//! heard fast speech wrong ("I wouldn't rush it" as "went to Russia"), and
//! for a day large-v3-turbo, which an Intel Mac ran slower than the call
//! itself. Parakeet is what Hex and Handy transcribe with; on the App Dev
//! Scrum of that day it was nearer a large-v3 reference than either, in
//! half large-v3-turbo's time on the desktop and a fifth of small.en's on
//! the MacBook (see AGENTS.md).

use anyhow::{Context as _, Result};
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

/// The speech model: Parakeet Unified English (0.6 B weights at eight
/// bits) as a GGUF file for transcribe.cpp, the build Handy publishes and
/// Hex ships, at the revision Hex pins.
const MODEL_FILE: &str = "parakeet-unified-en-0.6b-Q8_0.gguf";
const MODEL_URL: &str = "https://huggingface.co/handy-computer/parakeet-unified-en-0.6b-gguf/resolve/7e948f21b7bdbac698d3318db9d350f1096f3b6c/parakeet-unified-en-0.6b-Q8_0.gguf";
const MODEL_SHA256: &str = "4b50b6dd862bf6e346929aaf4f5eaacec003bfa3f56462d6c874b41ef2f38795";
/// The model file's size, for saying how big the download is.
pub const MODEL_BYTES: u64 = 731_357_568;

/// whisper.cpp's models, which a build before 2026-12-02 fetched into the
/// same directory (up to 2.7 GB of them): removed once this one is here.
const OLD_MODELS: [&str; 3] = ["ggml-small.en.bin", "ggml-large-v3-turbo.bin", "ggml-large-v3-turbo-q5_0.bin"];

/// What the model is run on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Device {
    /// The best the build reaches: the GPU through Vulkan, Metal on Apple
    /// silicon, else the processor (an Intel Mac's build has no GPU path).
    Best,
    /// The processor alone.
    Cpu,
}

impl Device {
    /// `TEAMS_TRANSCRIBE_DEVICE` as a device (`gpu` or `cpu`).
    fn named(name: &str) -> Option<Device> {
        match name.trim() {
            "gpu" => Some(Device::Best),
            "cpu" => Some(Device::Cpu),
            _ => None,
        }
    }

    /// This machine's: the one `TEAMS_TRANSCRIBE_DEVICE` names, else the
    /// best it has. A name that is neither is said in the log and the
    /// best taken.
    pub fn of_this_machine() -> Device {
        match std::env::var("TEAMS_TRANSCRIBE_DEVICE") {
            Ok(name) => Device::named(&name).unwrap_or_else(|| {
                log::warn!("transcribe: TEAMS_TRANSCRIBE_DEVICE is {name:?}, which is not gpu or cpu; using the best this machine has");
                Device::Best
            }),
            Err(_) => Device::Best,
        }
    }

    fn backend(self) -> transcribe_cpp::Backend {
        match self {
            Device::Best => transcribe_cpp::Backend::Auto,
            Device::Cpu => transcribe_cpp::Backend::Cpu,
        }
    }
}

/// The run being heard is stopped through this when a call starts.
static STOP: std::sync::LazyLock<transcribe_cpp::CancelToken> = std::sync::LazyLock::new(transcribe_cpp::CancelToken::new);

/// A call has started (`call::media::InCall`): stop the stretch being
/// heard at once. The worker sees the call and waits it out.
pub(crate) fn stop_for_call() {
    STOP.cancel();
}

/// Where a recording's transcript is, for a card to show.
#[derive(Debug, Clone, PartialEq)]
pub enum Progress {
    /// Waiting for the one before it.
    Queued,
    /// Waiting for the model: bytes of it fetched so far, of the whole.
    Downloading(u64, u64),
    /// Percent of the audio done.
    Transcribing(u8),
    /// Stopped at that percent while a call is on; it goes on when the
    /// call ends.
    Paused(u8),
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
    /// Why the model's last download failed, until another is tried.
    fetch_failed: Option<String>,
    worker: bool,
}

static QUEUE: Mutex<Queue> = Mutex::new(Queue { jobs: VecDeque::new(), status: BTreeMap::new(), fetching: None, fetch_failed: None, worker: false });

fn queue() -> MutexGuard<'static, Queue> {
    QUEUE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The transcript file a recording directory gets (teams-core's, for the
/// readers that don't transcribe).
pub use teams_core::recordings::transcript_path;

fn model_path() -> PathBuf {
    crate::store::data_dir().join("models").join(MODEL_FILE)
}

fn have_model() -> bool {
    model_path().metadata().map(|m| m.len()).unwrap_or(0) == MODEL_BYTES
}

/// Where the speech model is, for Settings to say.
#[derive(Debug, Clone, PartialEq)]
pub enum ModelState {
    /// In the data directory, whole.
    Here,
    /// Asked for; its download has not begun.
    Waiting,
    /// Downloading: bytes so far, of the whole.
    Fetching(u64, u64),
    /// Its last download failed, and why. Asking again ([`fetch_model`],
    /// or a recording to transcribe) tries again.
    Failed(String),
    /// Not here and not asked for.
    Missing,
}

pub fn model_state() -> ModelState {
    let q = queue();
    if let Some((got, all)) = q.fetching {
        return ModelState::Fetching(got, all);
    }
    if q.jobs.iter().any(|j| matches!(j, Job::Model)) {
        return ModelState::Waiting;
    }
    let failed = q.fetch_failed.clone();
    drop(q);
    match failed {
        _ if have_model() => ModelState::Here,
        Some(why) => ModelState::Failed(why),
        None => ModelState::Missing,
    }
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
        if matches!(q.status.get(&dir), Some(Progress::Queued | Progress::Downloading(..) | Progress::Transcribing(_) | Progress::Paused(_))) {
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
    // transcribe.cpp and ggml print to stderr, which nothing keeps when
    // the app is opened from Finder or the launcher: their warnings and
    // errors (a failed GPU command buffer, say) go to the log instead.
    static LOGGING: std::sync::Once = std::sync::Once::new();
    LOGGING.call_once(transcribe_cpp::init_logging);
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
    if !have_model() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().context("a runtime for the download")?;
        {
            let mut q = queue();
            q.fetching = Some((0, MODEL_BYTES));
            q.fetch_failed = None;
        }
        let fetched = rt.block_on(download(&path));
        {
            let mut q = queue();
            q.fetching = None;
            q.fetch_failed = fetched.as_ref().err().map(|e| format!("{e:#}"));
        }
        fetched?;
        log::info!("transcribe: model at {}", path.display());
    }
    for old in OLD_MODELS {
        let old = path.with_file_name(old);
        if old.is_file() {
            match std::fs::remove_file(&old) {
                Ok(()) => log::info!("transcribe: removed {}, a model this build no longer runs", old.display()),
                Err(e) => log::warn!("transcribe: could not remove the unused model {}: {e}; it only takes up room, and can be deleted by hand", old.display()),
            }
        }
    }
    Ok(path)
}

async fn download(path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await.with_context(|| format!("the folder for it, {}, could not be made", parent.display()))?;
    }
    let part = path.with_extension("part");
    let mut resp = reqwest::Client::new().get(MODEL_URL).send().await.context("fetching the model")?;
    if !resp.status().is_success() {
        anyhow::bail!("the server answered {} for {MODEL_URL}", resp.status());
    }
    use sha2::Digest as _;
    use tokio::io::AsyncWriteExt as _;
    let mut file = tokio::fs::File::create(&part).await.with_context(|| format!("{} could not be written", part.display()))?;
    let mut hasher = sha2::Sha256::new();
    let mut got = 0u64;
    while let Some(chunk) = resp.chunk().await.context("reading the model download")? {
        file.write_all(&chunk).await.with_context(|| format!("{} could not be written", part.display()))?;
        hasher.update(&chunk);
        got += chunk.len() as u64;
        queue().fetching = Some((got, MODEL_BYTES));
    }
    file.flush().await?;
    drop(file);
    let digest = format!("{:x}", hasher.finalize());
    if digest != MODEL_SHA256 {
        let _ = tokio::fs::remove_file(&part).await;
        anyhow::bail!("what was downloaded from {MODEL_URL} did not match the model's checksum, so it was discarded");
    }
    tokio::fs::rename(&part, path).await.with_context(|| format!("the download could not be moved to {}", path.display()))?;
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
    // Its sound so far would be all the transcript ever had: the end of the
    // call asks for one, and finds this one made.
    if crate::call::record::Writing::is_on(dir) {
        anyhow::bail!("This call is still being recorded. Its transcript is made when it ends.");
    }
    let me = meta.get("me").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).unwrap_or("Me").to_string();
    // The dominant speakers, ourselves left out: they name the others'
    // track, which our own voice is not on.
    let speakers: Vec<(u64, String)> = read_speakers(&dir.join("speakers.jsonl")).into_iter().filter(|(_, name)| *name != me).collect();
    let talkers = read_talkers(&dir.join("talkers.jsonl"), &meta);
    let names = names_to_listen_for(&participants_of(&meta));
    let started = std::time::Instant::now();
    // (A recording goes on with one side when the other can't be written.)
    let side = |name: &str| {
        let path = dir.join(name);
        if path.exists() { read_track(&path) } else { Ok(Vec::new()) }
    };
    if !["others.wav", "me.wav"].iter().any(|name| dir.join(name).exists()) {
        anyhow::bail!("The recording's sound is no longer there, so it cannot be transcribed. A transcript made before is unchanged.");
    }
    let (others, mine) = (side("others.wav")?, side("me.wav")?);
    let total_ms = (others.len().max(mine.len()) as u64) * 1000 / 16_000;

    let device = Device::of_this_machine();
    // The model, loaded when there is a stretch to hear and let go while
    // a call is on (it holds the GPU's memory as well as its time).
    let mut engine: Option<transcribe_cpp::Session> = None;
    let mut ran_on = String::new();
    let mut cues: Vec<Cue> = Vec::new();
    let mut done_ms = 0u64;
    let percent = |done_ms: u64| (done_ms * 100 / total_ms.max(1)).min(99) as u8;
    for (track, name_at) in [(&others, None), (&mine, Some(me.as_str()))] {
        for (from, to) in voiced_regions(track) {
            let offset_ms = from as u64 * 1000 / 16_000;
            // A call has the machine: one that starts stops the stretch
            // being heard (`stop_for_call`), and the transcript goes on
            // from that stretch's start when the call ends (a meeting
            // straight after the one recorded had the two competing,
            // 2026-11-06). The stop is cleared before the call is looked
            // for, so a call that starts in between is seen by one or
            // the other.
            let segments = loop {
                STOP.reset();
                if crate::call::media::in_call() {
                    engine = None;
                    set(dir, Progress::Paused(percent(done_ms)));
                    log::info!("transcribe: paused at {}% for a call", percent(done_ms));
                    while crate::call::media::in_call() {
                        std::thread::sleep(std::time::Duration::from_millis(500));
                    }
                    log::info!("transcribe: the call is over; going on");
                    set(dir, Progress::Transcribing(percent(done_ms)));
                    continue;
                }
                let session = match &mut engine {
                    Some(session) => session,
                    empty => {
                        let loaded = transcribe_cpp::Model::load_with(model, &transcribe_cpp::ModelOptions { backend: device.backend(), ..Default::default() }).context("loading the model")?;
                        ran_on = loaded.backend();
                        // On a processor, half its threads (eight at most): the rest are the user's.
                        let threads = (std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4) / 2).clamp(2, 8) as i32;
                        let mut session = loaded.session_with(&transcribe_cpp::SessionOptions { n_threads: threads, ..Default::default() }).context("a session of the model")?;
                        session.set_cancel_token(&STOP);
                        empty.insert(session)
                    }
                };
                match hear(session, &track[from..to], &names)? {
                    Heard::Segments(segments) => break segments,
                    Heard::Interrupted => continue,
                }
            };
            for mut segment in segments {
                segment.start_ms += offset_ms;
                segment.end_ms += offset_ms;
                for word in &mut segment.words {
                    word.start_ms += offset_ms;
                    word.end_ms += offset_ms;
                }
                match (name_at, cut_by_talkers(&segment, &talkers)) {
                    (None, Some(cut)) => cues.extend(cut),
                    (name, _) => {
                        let speaker = name.map(str::to_string).unwrap_or_else(|| speaker_at(&speakers, (segment.start_ms + segment.end_ms) / 2));
                        cues.push(Cue { start_ms: segment.start_ms, end_ms: segment.end_ms, speaker, text: segment.text });
                    }
                }
            }
            done_ms += (to - from) as u64 * 1000 / 16_000;
            set(dir, Progress::Transcribing(percent(done_ms)));
        }
    }
    cues.sort_by_key(|c| c.start_ms);
    std::fs::write(transcript_path(dir), vtt(&cues)).context("writing transcript.vtt")?;
    log::info!("transcribe: {} cues for {} ({} s of audio in {:.0} s, Parakeet on {ran_on})", cues.len(), dir.display(), total_ms / 1000, started.elapsed().as_secs_f32());
    Ok(())
}

/// The names the model is asked to listen for: each participant's whole
/// name and first name. It writes a name it does not know by its sound
/// ("Aggie" for Augie); a word it is told of is favoured where the sound
/// fits.
fn names_to_listen_for(participants: &[String]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for name in participants {
        for term in [Some(name.as_str()), name.split_whitespace().next()].into_iter().flatten() {
            if !names.iter().any(|n| n == term) {
                names.push(term.to_string());
            }
        }
    }
    names
}

/// Who the recording says was in the call.
fn participants_of(meta: &serde_json::Value) -> Vec<String> {
    meta.get("participants")
        .and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|v| v.as_str()).map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).collect())
        .unwrap_or_default()
}

/// `talkers.jsonl` with its sources as names (`meta.json`'s `sources`):
/// who was in the others' audio from each time on. A source with no name
/// is left out. Empty for a recording made before 2026-12-02, which has
/// no such file.
fn read_talkers(path: &Path, meta: &serde_json::Value) -> Vec<(u64, Vec<String>)> {
    let Ok(text) = std::fs::read_to_string(path) else { return Vec::new() };
    let name_of = |source: &serde_json::Value| Some(meta.get("sources")?.get(source.as_u64()?.to_string())?.as_str()?.to_string());
    text.lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .filter_map(|v| Some((v.get("t_ms")?.as_u64()?, v.get("sources")?.as_array()?.iter().filter_map(name_of).collect())))
        .collect()
}

/// A word the model heard, with the space before it, and when.
#[derive(Debug, Clone, PartialEq)]
struct Word {
    start_ms: u64,
    end_ms: u64,
    text: String,
}

/// One of the model's segments of a stretch: its words too, where they
/// were asked for.
#[derive(Debug, Clone, PartialEq)]
struct Segment {
    start_ms: u64,
    end_ms: u64,
    text: String,
    words: Vec<Word>,
}

/// The others' segment as cues: cut wherever its words pass from one
/// talker to another, by `talkers` (who the mixer named in the audio
/// from each time on, see `call::record::Recorder::talkers`). A word is
/// its talker at its middle; while several talk at once it stays with
/// whoever had the words before, and one word alone between two runs of
/// someone else's is theirs (a word's time is not exact). `None` where
/// the segment has no words or nobody known is named in it: the caller
/// names it as a whole.
fn cut_by_talkers(segment: &Segment, talkers: &[(u64, Vec<String>)]) -> Option<Vec<Cue>> {
    let at = |ms: u64| talkers.iter().rev().find(|(t, _)| *t <= ms).map(|(_, names)| names.as_slice()).unwrap_or(&[]);
    let mut who: Vec<Option<&str>> = Vec::with_capacity(segment.words.len());
    for word in &segment.words {
        let names = at((word.start_ms + word.end_ms) / 2);
        let before = who.last().copied().flatten();
        who.push(match before {
            Some(before) if names.iter().any(|n| n == before) => Some(before),
            before => names.first().map(String::as_str).or(before),
        });
    }
    // Words before anyone is named are the first one named's.
    let first = who.iter().copied().flatten().next()?;
    let mut who: Vec<&str> = who.into_iter().map(|w| w.unwrap_or(first)).collect();
    for i in 1..who.len().saturating_sub(1) {
        if who[i - 1] == who[i + 1] && who[i] != who[i - 1] && (i < 2 || who[i - 2] == who[i - 1]) {
            who[i] = who[i - 1];
        }
    }
    let mut cues: Vec<Cue> = Vec::new();
    for (word, speaker) in segment.words.iter().zip(who) {
        match cues.last_mut() {
            Some(cue) if cue.speaker == speaker => {
                cue.text.push_str(&word.text);
                cue.end_ms = word.end_ms;
            }
            _ => cues.push(Cue { start_ms: word.start_ms, end_ms: word.end_ms, speaker: speaker.to_string(), text: word.text.trim_start().to_string() }),
        }
    }
    Some(cues)
}

/// What came of hearing a stretch.
enum Heard {
    Segments(Vec<Segment>),
    /// A call started while it was being heard: nothing of it is kept.
    Interrupted,
}

/// The model's segments of one stretch with their words, timed in ms from
/// the stretch's start. A run a call stopped is `Interrupted`; one the
/// model itself cut short (it ran out of room, or fell to repeating) is
/// taken as far as it got, and said in the log.
fn hear(session: &mut transcribe_cpp::Session, audio: &[f32], names: &[String]) -> Result<Heard> {
    let options = transcribe_cpp::RunOptions {
        timestamps: transcribe_cpp::TimestampKind::Word,
        language: Some("en".into()),
        vocabulary: names.to_vec(),
        ..Default::default()
    };
    match session.run(audio, &options) {
        Ok(transcript) => Ok(Heard::Segments(segments_of(&transcript))),
        Err(transcribe_cpp::Error::Aborted { .. }) => Ok(Heard::Interrupted),
        Err(e) => match e.partial() {
            Some(partial) => {
                log::warn!("transcribe: a stretch of {} s was not heard to its end ({e}); what was heard of it is kept", audio.len() / 16_000);
                Ok(Heard::Segments(segments_of(partial)))
            }
            None => Err(e).context("hearing a stretch"),
        },
    }
}

/// A transcript's segments as ours, each with its words (a word is given
/// the space before it, as `cut_by_talkers` joins them).
fn segments_of(transcript: &transcribe_cpp::Transcript) -> Vec<Segment> {
    let ms = |t: i64| t.max(0) as u64;
    transcript
        .segments
        .iter()
        .filter(|segment| !segment.text.trim().is_empty())
        .map(|segment| {
            let first = segment.first_word.max(0) as usize;
            let words = transcript.words.iter().skip(first).take(segment.n_words.max(0) as usize);
            Segment {
                start_ms: ms(segment.t0_ms),
                end_ms: ms(segment.t1_ms),
                text: segment.text.trim().to_string(),
                words: words.filter(|w| !w.text.trim().is_empty()).map(|w| Word { start_ms: ms(w.t0_ms), end_ms: ms(w.t1_ms).max(ms(w.t0_ms)), text: format!(" {}", w.text.trim()) }).collect(),
            }
        })
        .collect()
}

/// A WAV track as 16 kHz mono f32, what the model takes: the recording's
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
    fn a_recording_still_being_made_is_left_to_its_own_end() {
        let dir = std::env::temp_dir().join(format!("teams-unfinished-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("meta.json"), r#"{"me":"Theo Hartley"}"#).unwrap();
        let spec = hound::WavSpec { channels: 1, sample_rate: 48_000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        for name in ["others.wav", "me.wav"] {
            let mut w = hound::WavWriter::create(dir.join(name), spec).unwrap();
            for i in 0..48_000 { w.write_sample(if i % 200 < 100 { 8000i16 } else { -8000 }).unwrap(); }
            w.finalize().unwrap();
        }
        let _writing = crate::call::record::Writing::begin(&dir);
        let (tx, rx) = std::sync::mpsc::channel();
        let at = dir.clone();
        std::thread::spawn(move || { let _ = tx.send(run(&at, Path::new("/nonexistent")).is_err()); });
        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(5)), Ok(true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_transcript_outlives_its_recordings_sound() {
        let dir = std::env::temp_dir().join(format!("teams-soundless-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("meta.json"), r#"{"me":"Theo Hartley","ended":"2026-12-01T10:00:00Z"}"#).unwrap();
        std::fs::write(dir.join("transcript.vtt"), "WEBVTT").unwrap();
        assert!(run(&dir, Path::new("/nonexistent")).is_err());
        assert_eq!(std::fs::read_to_string(dir.join("transcript.vtt")).unwrap(), "WEBVTT");
        let _ = std::fs::remove_dir_all(&dir);
    }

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

    fn word(start_ms: u64, end_ms: u64, text: &str) -> Word {
        Word { start_ms, end_ms, text: text.into() }
    }

    fn said(cues: &[Cue]) -> Vec<(u64, &str, &str)> {
        cues.iter().map(|c| (c.start_ms, c.speaker.as_str(), c.text.as_str())).collect()
    }

    fn talkers(at: &[(u64, &[&str])]) -> Vec<(u64, Vec<String>)> {
        at.iter().map(|(t, names)| (*t, names.iter().map(|n| n.to_string()).collect())).collect()
    }

    #[test]
    fn a_segment_is_cut_where_its_words_pass_to_another_talker() {
        let words = vec![
            word(65_400, 65_700, " I'm"),
            word(65_800, 67_900, " picking up what you're laying down."),
            word(68_100, 68_600, " All"),
            word(68_600, 69_300, " right, Mark."),
            word(70_800, 71_100, " Yeah,"),
            word(71_100, 73_900, " yesterday."),
        ];
        let segment = Segment { start_ms: 65_400, end_ms: 73_900, text: "whole".into(), words };
        // Henry, then Julian over the end of Henry (the mixer names both), then Mark.
        let heard = talkers(&[(60_000, &["Henry"]), (67_800, &["Henry", "Julian"]), (68_000, &["Julian"]), (70_500, &["Mark"])]);
        assert_eq!(
            said(&cut_by_talkers(&segment, &heard).unwrap_or_default()),
            [(65_400, "Henry", "I'm picking up what you're laying down."), (68_100, "Julian", "All right, Mark."), (70_800, "Mark", "Yeah, yesterday.")]
        );
    }

    #[test]
    fn a_word_alone_in_anothers_run_is_theirs_and_nobody_named_cuts_nothing() {
        let words = vec![word(1_000, 1_400, " So"), word(1_400, 1_800, " the"), word(1_800, 2_200, " plan"), word(2_200, 2_600, " is"), word(2_600, 3_000, " this.")];
        let segment = Segment { start_ms: 1_000, end_ms: 3_000, text: "So the plan is this.".into(), words };
        // A cough of Henry's lands on one word of Julian's.
        let heard = talkers(&[(0, &[]), (1_100, &["Julian"]), (1_900, &["Henry"]), (2_150, &["Julian"])]);
        assert_eq!(said(&cut_by_talkers(&segment, &heard).unwrap_or_default()), [(1_000, "Julian", "So the plan is this.")]);
        // Nobody named (an older recording, or a source without a name): the caller's to name.
        assert!(cut_by_talkers(&segment, &[]).is_none());
        assert!(cut_by_talkers(&segment, &talkers(&[(0, &[])])).is_none());
        assert!(cut_by_talkers(&Segment { words: Vec::new(), ..segment }, &heard).is_none());
    }

    #[test]
    fn talkers_are_read_by_their_names() {
        let dir = std::env::temp_dir().join(format!("teams-talkers-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("talkers.jsonl");
        std::fs::write(&path, "{\"t_ms\":10,\"sources\":[1053]}\n{\"t_ms\":900,\"sources\":[627,1053,77]}\n{\"t_ms\":950,\"sources\":[]}\n").unwrap();
        let meta = serde_json::json!({"sources": {"1053": "Julian Ashford", "627": "Iris Halden"}});
        assert_eq!(read_talkers(&path, &meta), talkers(&[(10, &["Julian Ashford"]), (900, &["Iris Halden", "Julian Ashford"]), (950, &[])]));
        assert!(read_talkers(&dir.join("none.jsonl"), &meta).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_model_listens_for_whole_names_and_first_names() {
        let people = ["Julian Ashford".to_string(), "Iris Halden".to_string(), "Graham Holloway".to_string(), "Augie".to_string()];
        assert_eq!(names_to_listen_for(&people), ["Julian Ashford", "Julian", "Iris Halden", "Iris", "Graham Holloway", "Graham", "Augie"]);
        assert!(names_to_listen_for(&[]).is_empty());
        assert_eq!((Device::named("cpu"), Device::named(" gpu\n"), Device::named("metal")), (Some(Device::Cpu), Some(Device::Best), None));
    }

    #[test]
    fn a_transcripts_segments_take_their_own_words() {
        let word = |t0_ms, t1_ms, seg_index, text: &str| transcribe_cpp::Word { t0_ms, t1_ms, seg_index, text: text.into(), ..Default::default() };
        let segment = |t0_ms, t1_ms, first_word, n_words, text: &str| transcribe_cpp::Segment { t0_ms, t1_ms, first_word, n_words, text: text.into(), ..Default::default() };
        let transcript = transcribe_cpp::Transcript {
            segments: vec![segment(100, 900, 0, 2, " All right."), segment(1_000, 1_000, 2, 0, "  "), segment(1_200, 2_000, 2, 1, "Yeah.")],
            words: vec![word(100, 400, 0, "All"), word(400, 900, 0, " right."), word(1_200, 2_000, 2, "Yeah.")],
            ..Default::default()
        };
        let segments = segments_of(&transcript);
        assert_eq!(segments.len(), 2);
        assert_eq!((segments[0].start_ms, segments[0].end_ms, segments[0].text.as_str()), (100, 900, "All right."));
        assert_eq!(segments[0].words, [Word { start_ms: 100, end_ms: 400, text: " All".into() }, Word { start_ms: 400, end_ms: 900, text: " right.".into() }]);
        assert_eq!(segments[1].words, [Word { start_ms: 1_200, end_ms: 2_000, text: " Yeah.".into() }]);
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
