//! Dev utility: open a camera through the call's preview path for a few
//! seconds and report the frames it delivers, the last saved as a PPM if
//! asked. Usage: camera-probe [index] [out.ppm]
use std::time::{Duration, Instant};

use teams_call::call::{background::Background, media};

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("teams_call=debug")).init();
    for cam in media::list_cameras() {
        println!("camera {}: {}", cam.index, cam.name);
    }
    let index = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(0);
    let preview = media::CameraPreview::start(media::CameraSource::Device(index), Background::Off);
    let started = Instant::now();
    let mut last = 0;
    while started.elapsed() < Duration::from_secs(6) {
        std::thread::sleep(Duration::from_millis(500));
        let frame = preview.frame();
        let seq = frame.as_ref().map_or(0, |f| f.seq);
        println!(
            "t={:.1}s frame={:?} (+{} since last)",
            started.elapsed().as_secs_f32(),
            frame.as_ref().map(|f| (f.width, f.height, f.bgra.len())),
            seq - last
        );
        last = seq;
    }
    if let (Some(path), Some(f)) = (std::env::args().nth(2), preview.frame()) {
        let mut ppm = format!("P6 {} {} 255\n", f.width, f.height).into_bytes();
        ppm.extend(f.bgra.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]));
        std::fs::write(&path, ppm).expect("write the frame");
        println!("last frame written to {path}");
    }
}
