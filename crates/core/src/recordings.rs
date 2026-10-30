//! The calls recorded on this computer, as a reader finds them: one
//! directory per call under the data directory's `recordings`, each with
//! its `meta.json`, its audio tracks, the shared screen when one was
//! saved and the transcript once made. Nothing here records, decodes
//! video or transcribes (that is teams-call's); these read the files, so
//! the MCP server and a recordings list need nothing heavier.

use std::path::{Path, PathBuf};

/// What a recording directory holds, for a card or an agent.
#[derive(Debug, Clone, serde::Serialize)]
pub struct Entry {
    /// The directory's name: the recording's id.
    pub id: String,
    #[serde(skip)]
    pub dir: PathBuf,
    pub title: String,
    pub thread: Option<String>,
    /// Our own name in the call.
    pub me: String,
    pub started: String,
    pub ended: Option<String>,
    pub participants: Vec<String>,
    /// Length in seconds, from the longer audio track.
    pub seconds: u64,
    pub has_share: bool,
    pub has_transcript: bool,
}

/// Every recording under the data directory, newest first.
pub fn entries() -> Vec<Entry> {
    entries_in(&crate::store::data_dir().join("recordings"))
}

/// Every recording in `root` (a directory of them, as the data
/// directory's `recordings`), newest first; none when it can't be read.
pub fn entries_in(root: &Path) -> Vec<Entry> {
    let Ok(read) = std::fs::read_dir(root) else { return Vec::new() };
    let mut out: Vec<Entry> = read
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_dir())
        .filter_map(|e| entry(&e.path()))
        .collect();
    out.sort_by(|a, b| b.started.cmp(&a.started));
    out
}

/// The recording in `dir`, when it has a `meta.json`.
pub fn entry(dir: &Path) -> Option<Entry> {
    let meta: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(dir.join("meta.json")).ok()?).ok()?;
    let seconds = ["others.wav", "me.wav"]
        .iter()
        .filter_map(|f| hound::WavReader::open(dir.join(f)).ok())
        .map(|r| u64::from(r.duration()) / u64::from(r.spec().sample_rate.max(1)))
        .max()
        .unwrap_or(0);
    Some(Entry {
        id: dir.file_name()?.to_string_lossy().to_string(),
        dir: dir.to_path_buf(),
        title: meta.get("title").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        thread: meta.get("thread").and_then(|v| v.as_str()).map(String::from),
        me: meta.get("me").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        started: meta.get("started").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        ended: meta.get("ended").and_then(|v| v.as_str()).map(String::from),
        participants: meta.get("participants").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect()).unwrap_or_default(),
        seconds,
        has_share: dir.join("share.mkv").is_file(),
        has_transcript: dir.join("transcript.vtt").is_file(),
    })
}

/// The directory of the recording with `id` (a name, never a path).
pub fn dir_of(id: &str) -> Option<PathBuf> {
    if id.is_empty() || id.contains('/') || id.contains('\\') || id.starts_with('.') {
        return None;
    }
    let dir = crate::store::data_dir().join("recordings").join(id);
    dir.is_dir().then_some(dir)
}

/// The transcript file a recording directory gets.
pub fn transcript_path(dir: &Path) -> PathBuf {
    dir.join("transcript.vtt")
}
