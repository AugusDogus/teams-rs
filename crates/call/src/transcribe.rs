//! A transcript of a recorded call (see `call::record`), made after the
//! call on this machine: whisper.cpp over each audio track, the speech
//! found first by energy so silence (most of the mic track) is never fed
//! to the model, what the others said given the speaker the SFU named
//! dominant at the time, what we said given our own name; the cues in
//! time order as `transcript.vtt` with `<v Name>` voice tags, the form
//! Teams' own transcripts take, so the app reads it like one of those.
//!
//! Each recording is transcribed when its call ends, one at a time (they
//! share the GPU) on a worker thread of their own, which stops for as
//! long as any call is on (`call::media::in_call`: placed, joined or
//! answered, recorded or not), the model let go meanwhile; a card reads
//! where one is through
//! [`progress`]. The model ([`Model`]: whisper.cpp's large-v3-turbo,
//! small.en on an Intel Mac, unless the machine is told another) is
//! fetched once into the data
//! directory, in the background as soon as recording is turned on, so a
//! call's end never waits on it. The GPU is used through Vulkan where
//! there is one (MoltenVK on an Intel Mac), Metal on Apple silicon.
//!
//! Until 2026-12-02 the model was small.en decoded greedily, which heard
//! fast speech wrong ("I wouldn't rush it" as "went to Russia"). Now the
//! larger model searches five beams, is told the meeting's title and who
//! is in it (names are what a model alone spells worst), and a stretch
//! in which the SFU names a new speaker is cut there.

use anyhow::{Context as _, Result};
use std::collections::{BTreeMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

/// A whisper.cpp model, from its own files on Hugging Face.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Model {
    /// large-v3-turbo, 1.6 GB: large-v3's hearing with a decoder a
    /// seventh the size. For a machine with a GPU to run it on.
    LargeTurbo,
    /// The same quantized to five bits, 574 MB: a little less exact,
    /// a third of the memory.
    LargeTurboQ5,
    /// small.en, 488 MB: what every machine ran until 2026-12-02. Quick
    /// on a CPU alone, and wrong about fast speech and names.
    SmallEn,
}

impl Model {
    const fn file(self) -> &'static str {
        match self {
            Model::LargeTurbo => "ggml-large-v3-turbo.bin",
            Model::LargeTurboQ5 => "ggml-large-v3-turbo-q5_0.bin",
            Model::SmallEn => "ggml-small.en.bin",
        }
    }

    const fn sha256(self) -> &'static str {
        match self {
            Model::LargeTurbo => "1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69",
            Model::LargeTurboQ5 => "394221709cd5ad1f40c46e6031ca61bce88931e6e088c188294c6d5a55ffa7e2",
            Model::SmallEn => "c6138d6d58ecc8322097e0f987c32f1be8bb0a18532a3f88f734d1bbf9c41e5d",
        }
    }

    const fn bytes(self) -> u64 {
        match self {
            Model::LargeTurbo => 1_624_555_275,
            Model::LargeTurboQ5 => 574_041_195,
            Model::SmallEn => 487_614_201,
        }
    }

    fn url(self) -> String {
        format!("https://huggingface.co/ggerganov/whisper.cpp/resolve/main/{}", self.file())
    }

    /// The model `TEAMS_TRANSCRIBE_MODEL` names, by the name it goes by.
    fn named(name: &str) -> Option<Model> {
        match name.trim() {
            "large-v3-turbo" => Some(Model::LargeTurbo),
            "large-v3-turbo-q5" => Some(Model::LargeTurboQ5),
            "small.en" => Some(Model::SmallEn),
            _ => None,
        }
    }

    /// The model a machine of this kind runs when it is told none:
    /// large-v3-turbo, but small.en on an Intel Mac, whose GPU is reached
    /// through MoltenVK. Three minutes of a call (both tracks, five
    /// beams, 2026-12-02): 10 s for large-v3-turbo and 6 s for small.en
    /// on an RTX 3070 Ti; on a 2019 MacBook Pro (i9-9980HK, Radeon Pro
    /// Vega 20) 343 s for large-v3-turbo, slower than the call itself,
    /// 599 s for its quantized form and 88 s for small.en. That is its
    /// Radeon; its processor alone ([`Device::Cpu`]) took 103 s with
    /// small.en and 428 s with large-v3-turbo, eight cores busy
    /// throughout. Apple silicon has not been measured.
    const fn default_here() -> Model {
        if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
            Model::SmallEn
        } else {
            Model::LargeTurbo
        }
    }

    /// This machine's model: the one `TEAMS_TRANSCRIBE_MODEL` names
    /// (`large-v3-turbo`, `large-v3-turbo-q5` or `small.en`), else its
    /// kind's ([`Model::default_here`]). A name that is none of those is
    /// said in the log and the default taken.
    pub fn of_this_machine() -> Model {
        match std::env::var("TEAMS_TRANSCRIBE_MODEL") {
            Ok(name) => Model::named(&name).unwrap_or_else(|| {
                let default = Model::default_here();
                log::warn!("transcribe: TEAMS_TRANSCRIBE_MODEL is {name:?}, which is not large-v3-turbo, large-v3-turbo-q5 or small.en; using {}", default.file());
                default
            }),
            Err(_) => Model::default_here(),
        }
    }
}

/// What the model is run on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Device {
    /// The GPU the build reaches (Vulkan, or Metal on Apple silicon),
    /// where there is one; whisper.cpp falls back to the processor itself.
    Gpu,
    /// The processor alone.
    Cpu,
}

impl Device {
    /// `TEAMS_TRANSCRIBE_DEVICE` as a device (`gpu` or `cpu`).
    fn named(name: &str) -> Option<Device> {
        match name.trim() {
            "gpu" => Some(Device::Gpu),
            "cpu" => Some(Device::Cpu),
            _ => None,
        }
    }

    /// This machine's: the one `TEAMS_TRANSCRIBE_DEVICE` names, else the
    /// GPU. A name that is neither is said in the log and the GPU taken.
    pub fn of_this_machine() -> Device {
        match std::env::var("TEAMS_TRANSCRIBE_DEVICE") {
            Ok(name) => Device::named(&name).unwrap_or_else(|| {
                log::warn!("transcribe: TEAMS_TRANSCRIBE_DEVICE is {name:?}, which is not gpu or cpu; using the GPU");
                Device::Gpu
            }),
            Err(_) => Device::Gpu,
        }
    }
}

/// How many beams the decoder keeps (whisper's own default for a search;
/// one beam is the greedy decoding that misheard fast speech).
const BEAMS: i32 = 5;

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

fn model_path(model: Model) -> PathBuf {
    crate::store::data_dir().join("models").join(model.file())
}

fn have_model() -> bool {
    let model = Model::of_this_machine();
    model_path(model).metadata().map(|m| m.len()).unwrap_or(0) == model.bytes()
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
    let model = Model::of_this_machine();
    let path = model_path(model);
    if have_model() {
        return Ok(path);
    }
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().context("a runtime for the download")?;
    queue().fetching = Some((0, model.bytes()));
    let fetched = rt.block_on(download(model, &path));
    queue().fetching = None;
    fetched?;
    log::info!("transcribe: model at {}", path.display());
    Ok(path)
}

async fn download(model: Model, path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let part = path.with_extension("part");
    let mut resp = reqwest::Client::new().get(model.url()).send().await.context("fetching the model")?;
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
        queue().fetching = Some((got, model.bytes()));
    }
    file.flush().await?;
    drop(file);
    let digest = format!("{:x}", hasher.finalize());
    if digest != model.sha256() {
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
    // The dominant speakers, ourselves left out: they name the others'
    // track, which our own voice is not on.
    let speakers: Vec<(u64, String)> = read_speakers(&dir.join("speakers.jsonl")).into_iter().filter(|(_, name)| *name != me).collect();
    let talkers = read_talkers(&dir.join("talkers.jsonl"), &meta);
    let names = participants_of(&meta);
    let prompt = prompt_of(&meta);
    let started = std::time::Instant::now();
    let others = read_track(&dir.join("others.wav"))?;
    let mine = read_track(&dir.join("me.wav"))?;
    let total_ms = (others.len().max(mine.len()) as u64) * 1000 / 16_000;

    let device = Device::of_this_machine();
    // The model, loaded when there is a stretch to hear and let go while
    // a call is on (it holds the GPU's memory as well as its time).
    let mut engine: Option<whisper_rs::WhisperState> = None;
    let mut cues: Vec<Cue> = Vec::new();
    let mut done_ms = 0u64;
    let percent = |done_ms: u64| (done_ms * 100 / total_ms.max(1)).min(99) as u8;
    for (track, name_at) in [(&others, None), (&mine, Some(me.as_str()))] {
        for (from, to) in voiced_regions(track) {
            let offset_ms = from as u64 * 1000 / 16_000;
            // A call has the machine: one that starts stops the stretch
            // being heard, and the transcript goes on from that stretch's
            // start when the call ends (a meeting straight after the one
            // recorded had the two competing, 2026-11-06).
            let segments = loop {
                if crate::call::media::in_call() {
                    engine = None;
                    set(dir, Progress::Paused(percent(done_ms)));
                    log::info!("transcribe: paused at {}% for a call", percent(done_ms));
                    while crate::call::media::in_call() {
                        std::thread::sleep(std::time::Duration::from_millis(500));
                    }
                    log::info!("transcribe: the call is over; going on");
                    set(dir, Progress::Transcribing(percent(done_ms)));
                }
                let state = match &mut engine {
                    Some(state) => state,
                    empty => {
                        let mut on = whisper_rs::WhisperContextParameters::default();
                        if device == Device::Cpu {
                            on.use_gpu(false);
                        }
                        let ctx = whisper_rs::WhisperContext::new_with_params(model, on).context("loading the model")?;
                        empty.insert(ctx.create_state().context("whisper state")?)
                    }
                };
                match transcribe_region(state, &track[from..to], &prompt, name_at.is_none())? {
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
                if recites_names(&segment.text, &names) {
                    continue;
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
    log::info!(
        "transcribe: {} cues for {} ({} s of audio in {:.0} s, {} at {BEAMS} beams, {device:?})",
        cues.len(),
        dir.display(),
        total_ms / 1000,
        started.elapsed().as_secs_f32(),
        model.file_name().and_then(|n| n.to_str()).unwrap_or("?"),
    );
    Ok(())
}

/// What the model is told before it listens: the meeting's title and who
/// is in it, as a line of text it takes for what was said before. It
/// spells what it hears the way that line does, names above all.
fn prompt_of(meta: &serde_json::Value) -> String {
    let title = meta.get("title").and_then(|v| v.as_str()).unwrap_or("").trim();
    let names = participants_of(meta);
    match (title.is_empty(), names.is_empty()) {
        (true, true) => String::new(),
        (false, true) => format!("{title}."),
        (true, false) => format!("{}.", names.join(", ")),
        (false, false) => format!("{title}. {}.", names.join(", ")),
    }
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

/// A word whisper heard, with the space before it, and when.
#[derive(Debug, Clone, PartialEq)]
struct Word {
    start_ms: u64,
    end_ms: u64,
    text: String,
}

/// One of whisper's segments of a stretch: its words too, where they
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

/// Whether `text` is the model reciting the names it was told instead
/// of hearing speech (it does over noise: "Augie Luebbers, Graham Holloway,
/// Augie Luebbers, Graham Holloway" three times in the call of 2026-12-02):
/// four words or more, four in five of them words of the names.
fn recites_names(text: &str, names: &[String]) -> bool {
    let plain = |s: &str| s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase();
    let known: Vec<String> = names.iter().flat_map(|n| n.split_whitespace()).map(plain).filter(|w| !w.is_empty()).collect();
    let words: Vec<String> = text.split_whitespace().map(plain).filter(|w| !w.is_empty()).collect();
    words.len() >= 4 && words.iter().filter(|w| known.contains(w)).count() * 5 >= words.len() * 4
}

/// What came of hearing a stretch.
enum Heard {
    Segments(Vec<Segment>),
    /// A call started while it was being heard: nothing of it is kept.
    Interrupted,
}

/// Whisper's segments of one stretch, timed in ms from the stretch's
/// start; with `words`, each segment's words and their times too. The
/// model is stopped the moment a call is on (`media::in_call`).
fn transcribe_region(state: &mut whisper_rs::WhisperState, audio: &[f32], prompt: &str, words: bool) -> Result<Heard> {
    let mut params = whisper_rs::FullParams::new(whisper_rs::SamplingStrategy::BeamSearch { beam_size: BEAMS, patience: -1.0 });
    params.set_language(Some("en"));
    if !prompt.is_empty() {
        params.set_initial_prompt(prompt);
    }
    params.set_token_timestamps(words);
    params.set_print_progress(false);
    params.set_print_special(false);
    params.set_print_realtime(false);
    params.set_print_timestamps(false);
    params.set_suppress_blank(true);
    params.set_n_threads((std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4) / 2).clamp(2, 8) as i32);
    // Whether this run was stopped for a call. A static, because the
    // closure below must capture nothing (see `stop_when`: a flag
    // captured here was never set, and its write went astray). One
    // stretch is heard at a time, on the one worker.
    static STOPPED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    STOPPED.store(false, std::sync::atomic::Ordering::Relaxed);
    stop_when(&mut params, || {
        let call = crate::call::media::in_call();
        if call {
            STOPPED.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        call
    });
    let heard = state.full(params, audio);
    // A run stopped for a call ends as a failure or with what it had got
    // to: neither is the stretch.
    if STOPPED.load(std::sync::atomic::Ordering::Relaxed) {
        return Ok(Heard::Interrupted);
    }
    heard.context("whisper")?;
    let mut out = Vec::new();
    for segment in state.as_iter() {
        let text = segment.to_str_lossy().map(|t| t.trim().to_string()).unwrap_or_default();
        // Bracketed notes ("[BLANK_AUDIO]", "(laughs)") and what the model
        // itself thinks is not speech are left out.
        if text.is_empty() || text.starts_with('[') || text.starts_with('(') || segment.no_speech_probability() > 0.8 {
            continue;
        }
        let start_ms = segment.start_timestamp().max(0) as u64 * 10;
        let end_ms = segment.end_timestamp().max(0) as u64 * 10;
        let tokens = if words { segment.n_tokens() } else { 0 };
        let pieces = (0..tokens).filter_map(|i| segment.get_token(i)).filter_map(|token| {
            let data = token.token_data();
            Some((data.t0.max(0) as u64 * 10, data.t1.max(0) as u64 * 10, token.to_str_lossy().ok()?.into_owned()))
        });
        out.push(Segment { start_ms, end_ms, text, words: words_of(pieces, start_ms, end_ms) });
    }
    Ok(Heard::Segments(out))
}

/// Have whisper stop a run when `stop` says so. `stop` must capture
/// nothing, which is checked as the app or a probe is built (this
/// crate's tests alone never reach it, so they would not say):
/// whisper-rs 0.16's
/// `set_abort_callback_safe` calls a pointer to the closure's box as the
/// closure itself (its issue 277, open with a fix in pull request 278 as
/// of 2026-12-02), so a captured value would be read and written at the
/// wrong address. A closure of no size has nothing to read there, and is
/// called as it should be. Once a release has the fix this check can go.
fn stop_when<F: FnMut() -> bool + 'static>(params: &mut whisper_rs::FullParams, stop: F) {
    const { assert!(std::mem::size_of::<F>() == 0, "the abort callback must capture nothing (whisper-rs issue 277)") };
    params.set_abort_callback_safe(stop);
}

/// A segment's tokens (start, end, text) as words: a token that starts
/// with a space starts a word, the model's own marks ("[_BEG_]",
/// "[_TT_150]") are no part of one, and a time outside the segment or
/// before the word ahead of it is brought back in.
fn words_of(tokens: impl Iterator<Item = (u64, u64, String)>, start_ms: u64, end_ms: u64) -> Vec<Word> {
    let mut words: Vec<Word> = Vec::new();
    for (t0, t1, text) in tokens {
        if text.starts_with("[_") || text.is_empty() {
            continue;
        }
        let floor = words.last().map_or(start_ms, |w| w.start_ms);
        let t0 = t0.clamp(floor, end_ms.max(floor));
        let t1 = t1.clamp(t0, end_ms.max(t0));
        match words.last_mut() {
            Some(word) if !text.starts_with(' ') => {
                word.text.push_str(&text);
                word.end_ms = word.end_ms.max(t1);
            }
            _ => words.push(Word { start_ms: t0, end_ms: t1, text }),
        }
    }
    words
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
    fn names_recited_over_noise_are_not_speech() {
        let names = ["Julian Ashford", "Henry Langford", "Augie Luebbers", "Graham Holloway"].map(String::from);
        assert!(recites_names("Augie Luebbers, Graham Holloway, Augie Luebbers, Graham Holloway,", &names));
        assert!(recites_names("Julian Ashford, Henry Langford, Augie Luebbers, Graham Holloway, Augie Luebbers, Lee K.", &names));
        assert!(!recites_names("Speaking of Augie,", &names));
        assert!(!recites_names("Julian Ashford", &names));
        assert!(!recites_names("If not, I need Augie and Lee for OneTrust.", &names));
    }

    #[test]
    fn tokens_join_into_words_with_times_inside_the_segment() {
        let tokens = [
            (0, 0, "[_BEG_]"),
            (100, 300, " I"),
            (300, 500, " wouldn"),
            (500, 600, "'t"),
            (250, 900, " rush"),
            (900, 5_000, " it"),
            (5_000, 5_000, "."),
            (1_000, 1_000, "[_TT_50]"),
        ];
        let words = words_of(tokens.iter().map(|(a, b, s)| (*a, *b, s.to_string())), 100, 1_000);
        assert_eq!(words, [word(100, 300, " I"), word(300, 600, " wouldn't"), word(300, 900, " rush"), word(900, 1_000, " it.")]);
    }

    #[test]
    fn the_model_is_told_the_meeting_and_who_is_in_it() {
        let meta = serde_json::json!({"title": "App Dev Scrum", "participants": ["Julian Ashford", "", "Iris Halden"]});
        assert_eq!(prompt_of(&meta), "App Dev Scrum. Julian Ashford, Iris Halden.");
        assert_eq!(prompt_of(&serde_json::json!({"title": "Julian Ashford"})), "Julian Ashford.");
        assert_eq!(prompt_of(&serde_json::json!({"participants": ["Henry Langford"]})), "Henry Langford.");
        assert_eq!(prompt_of(&serde_json::json!({})), "");
    }

    #[test]
    fn a_model_goes_by_its_name() {
        assert_eq!((Device::named("cpu"), Device::named(" gpu\n"), Device::named("metal")), (Some(Device::Cpu), Some(Device::Gpu), None));
        assert_eq!(Model::named("large-v3-turbo"), Some(Model::LargeTurbo));
        assert_eq!(Model::named(" large-v3-turbo-q5\n"), Some(Model::LargeTurboQ5));
        assert_eq!(Model::named("small.en"), Some(Model::SmallEn));
        assert_eq!(Model::named("large"), None);
        for model in [Model::LargeTurbo, Model::LargeTurboQ5, Model::SmallEn] {
            assert!(model.url().ends_with(model.file()) && model.sha256().len() == 64 && model.bytes() > 400_000_000);
        }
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
