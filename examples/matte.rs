//! The camera background effect over a directory of frames, as the camera
//! loop would apply it, for a look at the result and its timing:
//!
//!   cargo run --example matte -- <frames dir> <out dir> [blur | <picture>]
//!
//! Halfway through, the effect is switched off and back on (and to the
//! picture, if one was given), as the picker would do it mid-call.
//!
//! `TEAMS_MATTING_NV` picks the NVIDIA helper (or `/nonexistent` to force
//! WebGPU); the packs must be in the app's data directory.
use std::time::{Duration, Instant};

use teams_client::call::background::{Background, BackgroundEffect, Matting};

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("usage: matte <frames dir> <out dir> [blur | <picture>]");
        std::process::exit(2);
    }
    let (frames_dir, out_dir) = (&args[1], &args[2]);
    let background = match args.get(3).map(String::as_str) {
        None | Some("blur") => Background::Blur,
        Some(picture) => Background::Image(picture.into()),
    };
    std::fs::create_dir_all(out_dir).unwrap();
    let mut frames: Vec<_> = std::fs::read_dir(frames_dir).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "jpg" || x == "png")).collect();
    frames.sort();
    let mut effect = BackgroundEffect::new(background.clone());
    let started = Instant::now();
    let (mut spent, mut n) = (0f32, 0u32);
    for (i, path) in frames.iter().enumerate() {
        let img = image::open(path).unwrap().to_rgb8();
        let (w, h) = (img.width() as usize, img.height() as usize);
        let mut rgb = img.into_raw();
        if i == 0 {
            // Wait for the model to load and speak on the first frame.
            while !effect.ready() {
                let mut warm = rgb.clone();
                effect.apply(&mut warm, w, h);
                std::thread::sleep(Duration::from_millis(50));
                assert!(started.elapsed() < Duration::from_secs(120), "the model never produced an alpha");
            }
            println!("first alpha after {:.1} s", started.elapsed().as_secs_f32());
        }
        if i == frames.len() / 2 {
            let t = Instant::now();
            effect.set(Background::Off);
            effect.set(background.clone());
            println!("frame {i}: switched off and on in {:.1} ms; alpha ready again: {}", t.elapsed().as_secs_f32() * 1000., effect.ready());
        }
        let t = Instant::now();
        effect.apply(&mut rgb, w, h);
        let ms = t.elapsed().as_secs_f32() * 1000.;
        spent += ms;
        n += 1;
        if i % 25 == 0 || i + 1 == frames.len() {
            image::RgbImage::from_raw(w as u32, h as u32, rgb).unwrap().save(format!("{out_dir}/frame{i:03}.png")).unwrap();
            println!("frame {i}: composite {ms:.1} ms");
        }
        std::thread::sleep(Duration::from_millis(33));
    }
    println!("{n} frames, compositing {:.1} ms a frame on the camera thread", spent / n as f32);
    drop(effect);
    Matting::shutdown();
}
