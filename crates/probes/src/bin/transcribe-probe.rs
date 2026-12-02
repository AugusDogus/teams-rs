//! Transcribe a recorded call's directory as the app does, and say how
//! long it took (dev tool, for timing whisper on this machine's GPU).
//! Writes `transcript.vtt` into the directory, so point it at a copy.
//! `TEAMS_TRANSCRIBE_MODEL` picks the model (`large-v3-turbo`, the
//! default, `large-v3-turbo-q5` or `small.en`); one not yet in the data
//! directory is fetched first, and that time is in the total.
//!
//! ```sh
//! cargo run --release --bin transcribe-probe -- <recording dir>
//! cargo run --release --bin transcribe-probe -- <recording dir> --call-at 20 15
//! ```
//!
//! `--call-at <seconds> <seconds>` stands in for a call that starts that
//! long after the transcript does and lasts that long, to see the
//! transcript stop for it and go on after (nothing is called).

use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{bail, Context as _, Result};
use teams_call::transcribe::{self, Progress};

fn main() -> Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("teams_call=info,whisper_rs=warn")).init();
    let dir = std::env::args_os().nth(1).map(PathBuf::from).context("usage: transcribe-probe <recording dir>")?;
    let dir = dir.canonicalize().with_context(|| format!("no recording at {}", dir.display()))?;
    let args: Vec<String> = std::env::args().skip(2).collect();
    let call = match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => None,
        ["--call-at", at, lasting] => Some((at.parse::<f32>().context("--call-at's start, in seconds")?, lasting.parse::<f32>().context("--call-at's length, in seconds")?)),
        _ => bail!("usage: transcribe-probe <recording dir> [--call-at <seconds> <seconds>]"),
    };
    let started = Instant::now();
    transcribe::transcribe(dir.clone());
    if let Some((at, lasting)) = call {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs_f32(at));
            let _call = teams_call::call::media::InCall::begin();
            std::thread::sleep(Duration::from_secs_f32(lasting));
        });
    }
    // How long it stood paused, as its card would have shown.
    let mut paused = Duration::ZERO;
    loop {
        match transcribe::progress(&dir) {
            None => break,
            Some(Progress::Failed(why)) => bail!("transcribing {} failed after {:.1?}: {why}", dir.display(), started.elapsed()),
            Some(Progress::Paused(_)) => {
                std::thread::sleep(Duration::from_millis(200));
                paused += Duration::from_millis(200);
            }
            Some(_) => std::thread::sleep(Duration::from_millis(200)),
        }
    }
    let path = transcribe::transcript_path(&dir);
    let cues = std::fs::read_to_string(&path).with_context(|| format!("reading {}", path.display()))?.matches(" --> ").count();
    println!("{cues} cues in {:.1?} ({paused:.1?} of it paused for a call), written to {}", started.elapsed(), path.display());
    Ok(())
}
