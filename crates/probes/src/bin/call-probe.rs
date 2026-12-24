//! End-to-end native-call probe: a thin CLI over [`teams_call::call::session`].
//! Joins a meeting, prints state + roster changes, holds the call, then leaves.
//!
//! Usage: call-probe <meeting-link | thread-id | callee-mri>
//!   e.g. call-probe 'https://teams.microsoft.com/meet/2883...?p=6TBj...'  (meeting)
//!        call-probe 19:meeting_XXXX@thread.v2                            (thread)
//!        call-probe 8:orgid:<guid>                                       (1:1)
//!
//! Env: PROBE_MIC=silence to send nothing, tone for a tone made here
//! (default: real mic), PROBE_HOLD (seconds).
//!
//! `call-probe answer` waits for a call placed to the signed-in account,
//! answers it and says whether it held, as one line a check: the ring, the
//! answer, the connection kept for PROBE_HOLD seconds, and audio each way.
//! It exits 0 only if all passed. It runs as a test account and no other:
//!   PROBE_ACCOUNT=<object id>   the account the session must be (required)
//!   PROBE_FROM=<object id>      the one caller it answers (required)
//!   PROBE_RING_WAIT=<secs>      how long a ring is waited for (120)
//!   PROBE_ANSWER_AFTER=<secs>   how long it rings before the answer (2)
//!   PROBE_HOLD=<secs>           how long the call is kept (30)
//!   PROBE_MUTE_AFTER=<secs>     mute that far into the call, and check that
//!                               nothing is sent from then on
//!   PROBE_CAMERA=test           send the test pattern as the camera once
//!                               connected, and check its frames are made
//!   PROBE_SHARE_AFTER=<secs>    share the screen that far into the call (the
//!                               synthetic one, with TEAMS_DEBUG_SHARE=test)
//!   PROBE_EXPECT_VIDEO=1        check that someone's camera arrives
//!   PROBE_EXPECT_SHARE=1        check that someone's shared screen arrives
//! `call-probe place` is the same check of a call we place: it calls the one
//! account PROBE_TO names (an object id; required), waits for it to ring
//! there and be answered, then keeps and checks the call as `answer` does.
//! The session is the one under XDG_CONFIG_HOME, so a test account's is a
//! directory of its own. Its microphone is the tone unless PROBE_MIC says.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};

use teams_core::auth::{Session, TokenManager};
use teams_call::call::media::{MediaOptions, MicSource};
use teams_call::call::session::{join_call, CallState, Target};

#[tokio::main]
async fn main() -> Result<()> {
    env_logger::init();
    // Two rustls providers are in the graph; pick ring (see main.rs).
    let _ = rustls::crypto::ring::default_provider().install_default();
    let first = std::env::args().nth(1).context("usage: call-probe <meeting-link | thread-id | callee-mri> | answer")?;
    if first == "answer" || first == "place" {
        let passed = if first == "answer" { answer().await? } else { place().await? };
        std::process::exit(if passed { 0 } else { 1 });
    }
    let target = Target::parse(&first)?;

    let session = Session::load()?.context("no saved session; sign in with the app first")?;
    let my_id = session.user_id.clone();
    let my_name = session.display_name.clone().unwrap_or_default();
    let recorder = if std::env::var("PROBE_TEAMS_RECORD").as_deref() == Ok("1") {
        use teams_call::call::record;
        anyhow::ensure!(std::env::var("PROBE_ACCOUNT").as_deref() == Ok(my_id.as_str())
            && matches!(&target, Target::Thread { organizer: Some(org), .. } if org.organizer_id == my_id)
            && std::env::var("PROBE_MIC").as_deref() == Ok("tone"),
            "Recording probe requires the test organizer's own meeting and a synthetic microphone");
        let request = record::Request { dir: Default::default(), title: "Recording test".into(), thread: target.thread_id(), me: my_name.clone() };
        Some(record::teams(request, false, |status| println!("[recording] {status:?}")))
    } else { None };
    let tokens = Arc::new(TokenManager::new(session));

    let mic = MediaOptions {
        recorder,
        mic: match std::env::var("PROBE_MIC").as_deref() {
            Ok("silence") => MicSource::Silence,
            Ok("tone") => MicSource::Tone,
            _ => MicSource::Default,
        },
        ..MediaOptions::default()
    };
    let hold_secs: u64 = std::env::var("PROBE_HOLD")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(60);

    // PROBE_WARM=1: prewarm the calling session first, then time the join
    // alone (what the app does after startup).
    let warm = teams_call::call::CallingSession::new();
    if std::env::var("PROBE_WARM").is_ok() {
        let t0 = std::time::Instant::now();
        warm.get(&tokens).await?;
        println!("warm session ready in {:.1}s", t0.elapsed().as_secs_f32());
    }
    println!("joining call…");
    let call = join_call(
        tokio::runtime::Handle::current(),
        tokens,
        my_id,
        my_name,
        target,
        mic,
        Some(warm),
    );

    // PROBE_CAMERA=<index>: turn the camera on once connected (video send test).
    // `test` = synthetic pattern, otherwise a V4L2 index.
    let camera: Option<teams_call::call::media::CameraSource> = std::env::var("PROBE_CAMERA").ok().map(|v| {
        if v == "test" {
            teams_call::call::media::CameraSource::TestPattern
        } else {
            teams_call::call::media::CameraSource::Device(v.parse().unwrap_or(0))
        }
    });
    let mut camera_started = false;
    // PROBE_SHARE=1: start a screen share once connected (with
    // TEAMS_DEBUG_SHARE=test it's a synthetic screen; else the portal picker).
    let share = std::env::var("PROBE_SHARE").is_ok();

    // Report state + roster changes until the hold elapses, then leave.
    let mut state = call.state_watch();
    let mut roster = call.roster_watch();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(hold_secs);
    // PROBE_CAMERA_TOGGLE=<secs>: after the camera is on, turn it off and on
    // again every <secs> (exercises a viewer's re-subscription).
    let toggle_secs: Option<u64> = std::env::var("PROBE_CAMERA_TOGGLE").ok().and_then(|v| v.parse().ok());
    let mut toggle = tokio::time::interval(Duration::from_secs(toggle_secs.unwrap_or(3600)));
    toggle.tick().await;
    let mut camera_on = false;
    // Every two seconds: the video arriving on our receive slots (a viewer's
    // check that a sender's stream is forwarded and decodes).
    let mut watch = tokio::time::interval(Duration::from_secs(2));
    watch.tick().await;
    let mut seen: std::collections::HashMap<usize, u64> = Default::default();
    loop {
        tokio::select! {
            _ = watch.tick() => {
                for (slot, frame) in call.video_frames() {
                    let before = seen.insert(slot, frame.seq).unwrap_or(0);
                    println!("[video] slot {slot}: {}x{} frame {} (+{} in 2s)", frame.width, frame.height, frame.seq, frame.seq.saturating_sub(before));
                }
            }
            _ = state.changed() => {
                let s = state.borrow().clone();
                println!("[state] {s:?}");
                if matches!(s, CallState::Connected) {
                    println!("🎤 In the call — media connected.");
                    if share && !camera_started {
                        println!("starting screen share");
                        call.set_screen_share(true);
                    }
                    if let (Some(src), false) = (camera.clone(), camera_started) {
                        camera_started = true;
                        camera_on = true;
                        println!("turning camera on: {src:?}");
                        call.set_camera(Some((src, Default::default())));
                    }
                }
                if matches!(s, CallState::Ended | CallState::Failed(_)) {
                    break;
                }
            }
            _ = roster.changed() => {
                let names: Vec<String> = roster
                    .borrow()
                    .iter()
                    .filter(|p| p.active)
                    .map(|p| p.name.clone())
                    .collect();
                println!("[roster] in call: {}", names.join(", "));
            }
            _ = toggle.tick(), if toggle_secs.is_some() && camera_started => {
                camera_on = !camera_on;
                println!("camera toggle -> {}", if camera_on { "on" } else { "off" });
                call.set_camera(camera_on.then(|| (camera.clone().unwrap_or(teams_call::call::media::CameraSource::TestPattern), Default::default())));
            }
            _ = tokio::time::sleep_until(deadline) => {
                println!("hold elapsed — leaving");
                break;
            }
        }
    }
    call.leave();
    tokio::time::sleep(Duration::from_millis(500)).await;
    Ok(())
}

/// The object id an account or a caller is named by, from an id or an MRI.
fn object_id(named: &str) -> String {
    named.trim().rsplit(':').next().unwrap_or_default().to_ascii_lowercase()
}

fn env_secs(name: &str, default: u64) -> u64 {
    std::env::var(name).ok().and_then(|s| s.parse().ok()).unwrap_or(default)
}

/// One line of the answer check's result.
struct Check {
    name: &'static str,
    passed: bool,
    detail: String,
}

/// `call-probe answer`: wait for a ring from the one caller named, answer
/// it, keep the call and report. `Ok(true)` when every check passed.
async fn answer() -> Result<bool> {
    let account = std::env::var("PROBE_ACCOUNT").context("PROBE_ACCOUNT is not set: name the test account's object id, so this never answers as anyone else")?;
    let from = object_id(&std::env::var("PROBE_FROM").context("PROBE_FROM is not set: name the object id of the one test account whose call is answered")?);
    let session = Session::load()?.context("no saved session under XDG_CONFIG_HOME; sign the test account in first")?;
    if object_id(&session.user_id) != object_id(&account) {
        anyhow::bail!("the saved session is not the account PROBE_ACCOUNT names; nothing was answered. Point XDG_CONFIG_HOME at the test account's own directory.");
    }
    let (my_id, my_name) = (session.user_id.clone(), session.display_name.clone().unwrap_or_default());
    let tokens = Arc::new(TokenManager::new(session));
    let (ring_wait, answer_after, hold) = (env_secs("PROBE_RING_WAIT", 120), env_secs("PROBE_ANSWER_AFTER", 2), env_secs("PROBE_HOLD", 30));
    let mic = match std::env::var("PROBE_MIC").as_deref() {
        Ok("silence") => MicSource::Silence,
        Ok("default") => MicSource::Default,
        _ => MicSource::Tone,
    };

    let calling = teams_call::call::CallingSession::new();
    let mut rings = calling.watch_incoming(&tokio::runtime::Handle::current(), tokens.clone());
    println!("signed in as {my_name}; waiting up to {ring_wait}s for a ring");
    let mut checks: Vec<Check> = Vec::new();
    let waited = tokio::time::Instant::now() + Duration::from_secs(ring_wait);
    let invite = loop {
        match tokio::time::timeout_at(waited, rings.recv()).await {
            Ok(Some(invite)) if object_id(&invite.caller_mri) == from => break Some(invite),
            Ok(Some(other)) => println!("[ring] from {} ({}): not the caller named, left ringing", other.caller_name, other.caller_mri),
            Ok(None) | Err(_) => break None,
        }
    };
    let Some(invite) = invite else {
        checks.push(Check { name: "ring", passed: false, detail: format!("no ring from the caller named in {ring_wait}s") });
        return Ok(report(&checks));
    };
    let kind = if invite.is_multi_party { "the conference server's (a group call)" } else { "one to one" };
    checks.push(Check { name: "ring", passed: true, detail: format!("from {}, {kind}, call {}", invite.caller_name, invite.call_id) });

    let before = teams_call::call::media::audio_counts();
    let call = join_call(tokio::runtime::Handle::current(), tokens, my_id, my_name, Target::Incoming(Box::new(invite)), MediaOptions { mic, ..MediaOptions::default() }, Some(calling));
    let mut state = call.state_watch();
    tokio::time::sleep(Duration::from_secs(answer_after)).await;
    // The caller may have given up, or the attach failed, while it rang.
    let rung = state.borrow().clone();
    if matches!(rung, CallState::Ended | CallState::Failed(_)) {
        checks.push(Check { name: "answer", passed: false, detail: format!("the call was over before it was answered: {rung:?}") });
        return Ok(report(&checks));
    }
    call.accept();
    if std::env::var("PROBE_CAMERA_EARLY").is_ok() {
        println!("[camera] turning camera on at accept (before connected)");
        call.set_camera(Some((teams_call::call::media::CameraSource::TestPattern, Default::default())));
    }
    let accepted = tokio::time::Instant::now();
    let connected = loop {
        let now = state.borrow().clone();
        match now {
            CallState::Connected => break Ok(accepted.elapsed()),
            CallState::Ended | CallState::Failed(_) => break Err(format!("{now:?}")),
            _ => {}
        }
        if tokio::time::timeout_at(accepted + Duration::from_secs(30), state.changed()).await.is_err() {
            break Err("not connected 30s after the answer".to_string());
        }
    };
    match connected {
        Ok(took) => checks.push(Check { name: "answer", passed: true, detail: format!("connected {:.1}s after the answer", took.as_secs_f32()) }),
        Err(why) => {
            checks.push(Check { name: "answer", passed: false, detail: why });
            call.leave_and_wait().await;
            return Ok(report(&checks));
        }
    }

    Ok(hold_and_report(call, state, checks, before, mic, hold).await)
}

/// `call-probe place`: call the one test account named, wait for its
/// answer, keep the call and report. `Ok(true)` when every check passed.
async fn place() -> Result<bool> {
    let account = std::env::var("PROBE_ACCOUNT").context("PROBE_ACCOUNT is not set: name the test account's object id, so this never calls as anyone else")?;
    let to = object_id(&std::env::var("PROBE_TO").context("PROBE_TO is not set: name the object id of the one test account that is called")?);
    let session = Session::load()?.context("no saved session under XDG_CONFIG_HOME; sign the test account in first")?;
    if object_id(&session.user_id) != object_id(&account) {
        anyhow::bail!("the saved session is not the account PROBE_ACCOUNT names; nobody was called. Point XDG_CONFIG_HOME at the test account's own directory.");
    }
    if to.is_empty() || to == object_id(&account) {
        anyhow::bail!("PROBE_TO names nobody to call (it is empty, or the caller's own account); nobody was called.");
    }
    let (my_id, my_name) = (session.user_id.clone(), session.display_name.clone().unwrap_or_default());
    let tokens = Arc::new(TokenManager::new(session));
    let (answer_wait, hold) = (env_secs("PROBE_RING_WAIT", 60), env_secs("PROBE_HOLD", 30));
    let mic = match std::env::var("PROBE_MIC").as_deref() {
        Ok("silence") => MicSource::Silence,
        Ok("default") => MicSource::Default,
        _ => MicSource::Tone,
    };
    println!("signed in as {my_name}; placing the call");
    let mut checks: Vec<Check> = Vec::new();
    let before = teams_call::call::media::audio_counts();
    let placed = tokio::time::Instant::now();
    let call = join_call(tokio::runtime::Handle::current(), tokens, my_id, my_name, Target::Mri(format!("8:orgid:{to}")), MediaOptions { mic, ..MediaOptions::default() }, Some(teams_call::call::CallingSession::new()));
    if std::env::var("PROBE_CAMERA_EARLY").is_ok() {
        println!("[camera] turning camera on before connect");
        call.set_camera(Some((teams_call::call::media::CameraSource::TestPattern, Default::default())));
    }
    let mut state = call.state_watch();
    // It rings at the other end, then is answered there.
    let mut rang = None;
    let connected = loop {
        let now = state.borrow().clone();
        match now {
            CallState::Ringing if rang.is_none() => rang = Some(placed.elapsed()),
            CallState::Connected => break Ok(placed.elapsed()),
            CallState::Ended | CallState::Failed(_) => break Err(format!("{now:?}")),
            _ => {}
        }
        if tokio::time::timeout_at(placed + Duration::from_secs(answer_wait), state.changed()).await.is_err() {
            break Err(format!("not answered {answer_wait}s after it was placed"));
        }
    };
    checks.push(match rang {
        Some(took) => Check { name: "ring", passed: true, detail: format!("rang at the other end {:.1}s after it was placed", took.as_secs_f32()) },
        None => Check { name: "ring", passed: false, detail: "the other end was never said to be ringing".to_string() },
    });
    match connected {
        Ok(took) => checks.push(Check { name: "answer", passed: true, detail: format!("answered and connected {:.1}s after it was placed", took.as_secs_f32()) }),
        Err(why) => {
            checks.push(Check { name: "answer", passed: false, detail: why });
            call.leave_and_wait().await;
            return Ok(report(&checks));
        }
    }
    Ok(hold_and_report(call, state, checks, before, mic, hold).await)
}

/// The call kept for `hold` seconds: the state each second, the audio
/// counted over the whole of it and over its last ten seconds, and what
/// was asked for on the way (a mute, the camera, a share). Then left, and
/// the checks printed: `true` when all passed.
async fn hold_and_report(call: teams_call::call::CallHandle, state: tokio::sync::watch::Receiver<CallState>, mut checks: Vec<Check>, before: teams_call::call::media::AudioCounts, mic: MicSource, hold: u64) -> bool {
    use teams_call::call::media::{audio_counts, CameraSource, LOCAL_PREVIEW, LOCAL_SHARE, REMOTE_SHARE};
    let at = |name: &str| std::env::var(name).ok().and_then(|s| s.parse::<u64>().ok());
    let (mute_after, share_after) = (at("PROBE_MUTE_AFTER"), at("PROBE_SHARE_AFTER"));
    let camera = std::env::var("PROBE_CAMERA").is_ok();
    let camera_early = std::env::var("PROBE_CAMERA_EARLY").is_ok();
    let camera_schedule: Vec<(u64, bool)> = std::env::var("PROBE_CAMERA_SCHEDULE")
        .unwrap_or_default()
        .split(',')
        .filter_map(|item| {
            let (t, action) = item.trim().split_once(':')?;
            let sec = t.trim().parse::<u64>().ok()?;
            match action.trim() {
                "on" => Some((sec, true)),
                "off" => Some((sec, false)),
                _ => None,
            }
        })
        .collect();
    let video_trace = std::env::var("PROBE_VIDEO_TRACE").is_ok();
    let expect_video = std::env::var("PROBE_EXPECT_VIDEO").is_ok();
    let expect_share = std::env::var("PROBE_EXPECT_SHARE").is_ok();
    if camera && !camera_early {
        call.set_camera(Some((CameraSource::TestPattern, Default::default())));
    }
    let held_from = tokio::time::Instant::now();
    let (mut late, mut at_mute, mut muted_from) = (None, None, None);
    let mut dropped = None;
    // Each video slot's first and newest frame numbers.
    let mut frames: std::collections::HashMap<usize, (u64, u64)> = Default::default();
    let mut prev_seq: std::collections::HashMap<usize, u64> = Default::default();
    let mut shared = false;
    for second in 1..=hold {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let now = state.borrow().clone();
        if now != CallState::Connected {
            dropped = Some(format!("{now:?} after {second}s"));
            break;
        }
        let current_frames = call.video_frames();
        for (slot, frame) in &current_frames {
            frames.entry(*slot).or_insert((frame.seq, frame.seq)).1 = frame.seq;
        }
        if video_trace {
            let mut summary: Vec<String> = current_frames
                .iter()
                .map(|(slot, frame)| {
                    let prev = prev_seq.insert(*slot, frame.seq).unwrap_or(frame.seq);
                    let delta = frame.seq.saturating_sub(prev);
                    format!("slot{slot}={}x{}#{} (+{delta})", frame.width, frame.height, frame.seq)
                })
                .collect();
            summary.sort();
            println!("[vtrace t={second}s] {}", if summary.is_empty() { "none".to_string() } else { summary.join(" ") });
        }
        for &(sec, on) in &camera_schedule {
            if sec == second {
                println!("[camera t={second}s] -> {}", if on { "on" } else { "off" });
                call.set_camera(on.then(|| (CameraSource::TestPattern, Default::default())));
            }
        }
        if mute_after == Some(second) {
            at_mute = Some(audio_counts());
            call.set_muted(true);
        }
        // (Two seconds for what was already on its way out.)
        if mute_after.map(|at| at + 2) == Some(second) {
            muted_from = Some(audio_counts());
        }
        if share_after == Some(second) {
            call.set_screen_share(true);
        }
        shared |= call.is_sharing();
        if second + 10 == hold {
            late = Some(audio_counts());
        }
    }
    let after = audio_counts();
    checks.push(match &dropped {
        None => Check { name: "sustained", passed: true, detail: format!("connected for {:.0}s", held_from.elapsed().as_secs_f32()) },
        Some(why) => Check { name: "sustained", passed: false, detail: why.clone() },
    });
    // A second of audio at least, and some of it in the last ten seconds
    // (where the hold was that long). What we sent is counted to the mute,
    // where there was one.
    let flowed = |all: u64, last: Option<u64>| all >= 50 && last.is_none_or(|last| last > 0);
    let (heard, heard_late) = (after.received - before.received, late.map(|late| after.received - late.received));
    let (sent, sent_late) = match at_mute {
        Some(at_mute) => (at_mute.sent - before.sent, None),
        None => (after.sent - before.sent, late.map(|late| after.sent - late.sent)),
    };
    let said = |all: u64, last: Option<u64>| match last {
        Some(last) => format!("{all} frames of 20 ms, {last} in the last 10s"),
        None => format!("{all} frames of 20 ms"),
    };
    checks.push(Check { name: "audio in", passed: flowed(heard, heard_late), detail: said(heard, heard_late) });
    checks.push(Check { name: "audio out", passed: mic == MicSource::Silence || flowed(sent, sent_late), detail: format!("{} written to the connection; what the other end heard is its own to say", said(sent, sent_late)) });
    if let Some(at) = mute_after {
        checks.push(match muted_from {
            Some(from) => Check { name: "mute", passed: after.sent == from.sent, detail: format!("{} frames written from two seconds after the mute at {at}s", after.sent - from.sent) },
            None => Check { name: "mute", passed: false, detail: format!("the call did not last to the mute at {at}s") },
        });
    }
    let made = |slot: usize| frames.get(&slot).map_or(0, |(first, last)| last - first);
    if camera {
        checks.push(Check { name: "camera out", passed: made(LOCAL_PREVIEW) >= 30, detail: format!("{} frames of the test pattern made", made(LOCAL_PREVIEW)) });
    }
    if let Some(at) = share_after {
        checks.push(Check { name: "share out", passed: shared && made(LOCAL_SHARE) >= 10, detail: format!("sharing {}, {} frames of the screen made from {at}s", if shared { "began" } else { "never began" }, made(LOCAL_SHARE)) });
    }
    if expect_video {
        let theirs = frames.iter().filter(|(slot, _)| ![LOCAL_PREVIEW, LOCAL_SHARE, REMOTE_SHARE].contains(slot)).map(|(slot, (first, last))| (*slot, last - first)).max_by_key(|(_, n)| *n);
        checks.push(match theirs {
            Some((slot, n)) => Check { name: "video in", passed: n >= 30, detail: format!("{n} frames of a camera decoded on slot {slot}") },
            None => Check { name: "video in", passed: false, detail: "no camera's frame was decoded".to_string() },
        });
    }
    if expect_share {
        checks.push(Check { name: "share in", passed: made(REMOTE_SHARE) >= 10, detail: format!("{} frames of a shared screen decoded", made(REMOTE_SHARE)) });
    }
    call.leave_and_wait().await;
    report(&checks)
}

/// Print the checks and the verdict; `true` when all passed.
fn report(checks: &[Check]) -> bool {
    for check in checks {
        println!("{} {}: {}", if check.passed { "PASS" } else { "FAIL" }, check.name, check.detail);
    }
    let passed = checks.iter().all(|check| check.passed);
    println!("RESULT: {}", if passed { "PASS" } else { "FAIL" });
    passed
}
