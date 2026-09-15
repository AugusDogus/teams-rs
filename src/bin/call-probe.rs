//! End-to-end native-call probe: a thin CLI over [`teams_client::call::session`].
//! Joins a meeting, prints state + roster changes, holds the call, then leaves.
//!
//! Usage: call-probe <meeting-link | thread-id | callee-mri>
//!   e.g. call-probe 'https://teams.microsoft.com/meet/2883...?p=6TBj...'  (meeting)
//!        call-probe 19:meeting_XXXX@thread.v2                            (thread)
//!        call-probe 8:orgid:<guid>                                       (1:1)
//!
//! Env: PROBE_MIC=silence to send nothing (default: real mic), PROBE_HOLD (seconds).

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};

use teams_client::auth::{Session, TokenManager};
use teams_client::call::media::{MediaOptions, MicSource};
use teams_client::call::session::{join_call, CallState, Target};

#[tokio::main]
async fn main() -> Result<()> {
    env_logger::init();
    // Two rustls providers are in the graph; pick ring (see main.rs).
    let _ = rustls::crypto::ring::default_provider().install_default();
    let target = Target::parse(
        &std::env::args()
            .nth(1)
            .context("usage: call-probe <meeting-link | thread-id | callee-mri>")?,
    )?;

    let session = Session::load()?.context("no saved session; sign in with the app first")?;
    let my_id = session.user_id.clone();
    let my_name = session.display_name.clone().unwrap_or_default();
    let tokens = Arc::new(TokenManager::new(session));

    let mic = MediaOptions {
        mic: match std::env::var("PROBE_MIC").as_deref() {
            Ok("silence") => MicSource::Silence,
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
    let warm = teams_client::call::CallingSession::new();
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
    let camera: Option<teams_client::call::media::CameraSource> = std::env::var("PROBE_CAMERA").ok().map(|v| {
        if v == "test" {
            teams_client::call::media::CameraSource::TestPattern
        } else {
            teams_client::call::media::CameraSource::Device(v.parse().unwrap_or(0))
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
                call.set_camera(camera_on.then(|| (camera.clone().unwrap_or(teams_client::call::media::CameraSource::TestPattern), Default::default())));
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
