//! Dev utility: play a local video through the in-app player for a few
//! seconds and report what it decodes. Usage: video-probe <file>
use std::time::{Duration, Instant};

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let path = std::env::args().skip(1).find(|a| !a.starts_with("--")).unwrap_or_else(|| "/tmp/probe-video.mp4".into());
    // `--fetch` forces the app's own ffmpeg to be fetched, as a first run
    // without one on PATH would.
    let ffmpeg = if std::env::args().any(|a| a == "--fetch") {
        teams_client::player::fetch_ffmpeg().expect("ffmpeg fetch")
    } else {
        teams_client::player::ffmpeg_binary().unwrap_or_else(|| teams_client::player::fetch_ffmpeg().expect("ffmpeg"))
    };
    println!("ffmpeg: {}", ffmpeg.display());
    let mut player = teams_client::player::Player::open(&ffmpeg, std::path::Path::new(&path)).expect("open");
    // Quiet: this is a check of the pictures, not a listen.
    player.set_muted(true);
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(4) {
        std::thread::sleep(Duration::from_millis(250));
        player.poll();
        let frame = player.latest_frame();
        println!(
            "t={:.2}s pos={:?} dur={:?} playing={} ended={} frame={:?} err={:?}",
            started.elapsed().as_secs_f32(),
            player.position(),
            player.duration(),
            player.is_playing(),
            player.has_ended(),
            frame.as_ref().map(|f| (f.width, f.height, f.seq)),
            player.error()
        );
    }
    player.seek(Duration::from_millis(500));
    std::thread::sleep(Duration::from_millis(600));
    println!("after seek: pos={:?} frame={:?} err={:?}", player.position(), player.latest_frame().map(|f| f.seq), player.error());
}
