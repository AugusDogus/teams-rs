//! Invented recordings for scenes and tests, written as the recorder
//! writes a call (`teams_call::call::record`): `meta.json`, the two sides'
//! sound (48 kHz mono WAV, a tone while each "talks"), who the call named
//! speaking when, a transcript, and a shared screen's picture. Nobody in
//! them is real.

use std::path::{Path, PathBuf};

/// The signed-in user in the fixtures' calls (the fixtures' own user).
pub const FIXTURE_ME: &str = "Alex Fixture";

/// One invented call.
struct Call {
    dir: &'static str,
    title: &'static str,
    started: &'static str,
    people: &'static [&'static str],
    /// Its length, in ms.
    ms: u64,
    /// When everyone else's sound and ours was active, in ms.
    others: &'static [(u64, u64)],
    me: &'static [(u64, u64)],
    /// Who the call named speaking, from when.
    speakers: &'static [(u64, &'static str)],
    /// The transcript's lines (start, speaker, words); `None`: none made.
    transcript: Option<&'static [(&'static str, &'static str, &'static str)]>,
    /// The shared screen's picture.
    share: bool,
}

const CALLS: [Call; 3] = [
    Call {
        dir: "2026-10-28 09.30 Fixture design sync",
        title: "Fixture design sync",
        started: "2026-10-28T09:30:00+00:00",
        people: &["Alex Fixture", "Mira Fixture", "Sam Fixture"],
        ms: 6_000,
        others: &[(0, 1_800), (4_000, 5_800)],
        me: &[(2_000, 3_800)],
        speakers: &[(0, "Mira Fixture"), (4_000, "Sam Fixture")],
        transcript: Some(&[
            ("0:00:00", "Mira Fixture", "Morning, the build is green again."),
            ("0:00:02", "Alex Fixture", "Then the release train can leave on Friday."),
            ("0:00:04", "Sam Fixture", "I'll write the notes for it."),
        ]),
        share: true,
    },
    Call {
        dir: "2026-10-27 14.00 Fixture standup",
        title: "Fixture standup",
        started: "2026-10-27T14:00:00+00:00",
        people: &["Alex Fixture", "Mira Fixture"],
        ms: 3_000,
        others: &[(0, 1_500)],
        me: &[(1_500, 3_000)],
        speakers: &[],
        transcript: None,
        share: false,
    },
    Call {
        dir: "2026-10-21 11.15 Fixture 1_1",
        title: "Fixture 1:1",
        started: "2026-10-21T11:15:00+00:00",
        people: &["Alex Fixture", "Sam Fixture"],
        ms: 2_000,
        others: &[],
        me: &[],
        speakers: &[],
        transcript: Some(&[]),
        share: false,
    },
];

/// The fixtures' recordings, written under `root` (made if missing); the
/// ids, newest first.
pub fn write_fixture(root: &Path) -> std::io::Result<Vec<String>> {
    for call in &CALLS {
        let dir = root.join(call.dir);
        std::fs::create_dir_all(&dir)?;
        let meta = serde_json::json!({
            "title": call.title,
            "me": FIXTURE_ME,
            "started": call.started,
            "ended": call.started,
            "participants": call.people,
        });
        std::fs::write(dir.join("meta.json"), meta.to_string())?;
        std::fs::write(dir.join("others.wav"), wav(call.ms, call.others))?;
        std::fs::write(dir.join("me.wav"), wav(call.ms, call.me))?;
        let speakers: String = call.speakers.iter().map(|(t, name)| format!("{}\n", serde_json::json!({ "t_ms": t, "name": name }))).collect();
        std::fs::write(dir.join("speakers.jsonl"), speakers)?;
        if let Some(lines) = call.transcript {
            std::fs::write(dir.join("transcript.vtt"), vtt(lines))?;
        }
        if call.share {
            std::fs::write(dir.join("share.png"), crate::fixture_art::landscape("fx-share", 640, 400))?;
        }
    }
    Ok(CALLS.iter().map(|c| c.dir.to_owned()).collect())
}

/// A fresh directory of the fixtures' recordings under the system's
/// temporary directory, named for `tag`, this process and the call (tests
/// running at once each get their own).
pub fn fixture_root(tag: &str) -> std::io::Result<PathBuf> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!("teams-rune-recordings-{tag}-{}-{n}", std::process::id()));
    if root.exists() {
        std::fs::remove_dir_all(&root)?;
    }
    write_fixture(&root)?;
    Ok(root)
}

/// `ms` of 48 kHz mono 16-bit sound, a 220 Hz tone through each of
/// `active` and silence elsewhere.
fn wav(ms: u64, active: &[(u64, u64)]) -> Vec<u8> {
    const RATE: u32 = 48_000;
    let n = (ms * u64::from(RATE) / 1000) as u32;
    let mut out = Vec::with_capacity(44 + n as usize * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + n * 2).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&RATE.to_le_bytes());
    out.extend_from_slice(&(RATE * 2).to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(n * 2).to_le_bytes());
    for i in 0..n {
        let t = u64::from(i) * 1000 / u64::from(RATE);
        let on = active.iter().any(|(a, b)| (*a..*b).contains(&t));
        let v = if on { (8000.0 * (i as f32 * 220.0 * std::f32::consts::TAU / RATE as f32).sin()) as i16 } else { 0 };
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

/// A transcript as the transcriber writes one: WebVTT with voice tags.
fn vtt(lines: &[(&str, &str, &str)]) -> String {
    let mut out = String::from("WEBVTT\n\n");
    for (n, (start, who, words)) in lines.iter().enumerate() {
        out.push_str(&format!("{}\n0{start}.000 --> 0{start}.900\n<v {who}>{words}</v>\n\n", n + 1));
    }
    out
}
