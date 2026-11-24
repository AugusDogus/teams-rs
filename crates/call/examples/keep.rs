//! A thing kept with the caller, tried on one frame: SAM 2 outlines what
//! the points given are on, and the camera's background is blurred with
//! and without that outline added to the caller's mask.
//!
//! cargo run -p teams-call --release --example keep -- MODULE.wasm MODELS_DIR FRAME.rgb W H OUT X,Y...
//!
//! Writes OUT-alpha.gray (the outline), OUT-plain.rgb and OUT-kept.rgb.
use anyhow::Context as _;
use teams_matting::sam2::{Files, Mark, Point, Tracker};
use teams_slimcv::native::track::Segmenter;

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    anyhow::ensure!(args.len() >= 8, "keep MODULE.wasm MODELS_DIR FRAME.rgb W H OUT X,Y...");
    let (w, h): (usize, usize) = (args[4].parse()?, args[5].parse()?);
    let frame = std::fs::read(&args[3])?;
    anyhow::ensure!(frame.len() == w * h * 3, "the frame is not {w}x{h}");
    let side = teams_matting::SIDE;
    let mut points = Vec::new();
    for arg in &args[7..] {
        let (x, y) = arg.split_once(',').context("a point is X,Y")?;
        points.push(Point { x: x.parse::<f32>()? * side as f32 / w as f32, y: y.parse::<f32>()? * side as f32 / h as f32, mark: Mark::Person });
    }

    teams_matting::init_runtime();
    let mut tracker = Tracker::load(&Files::in_dir(std::path::Path::new(&args[2])), side, &[], None)?;
    let (mut square, mut image) = (Vec::new(), Vec::new());
    teams_matting::frame::squash(&frame, w, h, side, &mut square);
    teams_matting::frame::normalise(&square, side, &mut image);
    let started = std::time::Instant::now();
    let alpha = tracker.start(&image, &points)?;
    println!("outlined in {} ms", started.elapsed().as_millis());
    let a = tracker.geometry().alpha();
    // To the frame's size, between the alpha's pixels.
    let mut kept = vec![0u8; w * h];
    for y in 0..h {
        let fy = ((y as f32 + 0.5) * a as f32 / h as f32 - 0.5).clamp(0., (a - 1) as f32);
        let (y0, ty) = (fy as usize, fy.fract());
        let y1 = (y0 + 1).min(a - 1);
        for x in 0..w {
            let fx = ((x as f32 + 0.5) * a as f32 / w as f32 - 0.5).clamp(0., (a - 1) as f32);
            let (x0, tx) = (fx as usize, fx.fract());
            let x1 = (x0 + 1).min(a - 1);
            let top = alpha[y0 * a + x0] * (1. - tx) + alpha[y0 * a + x1] * tx;
            let bottom = alpha[y1 * a + x0] * (1. - tx) + alpha[y1 * a + x1] * tx;
            kept[y * w + x] = ((top * (1. - ty) + bottom * ty).clamp(0., 1.) * 255.) as u8;
        }
    }
    std::fs::write(format!("{}-alpha.gray", args[6]), &kept)?;

    // Followed: the picture slides right a few pixels a frame, and the
    // outline should slide with it.
    let centre = |alpha: &[f32]| {
        let (mut sx, mut n) = (0f32, 0f32);
        for (i, v) in alpha.iter().enumerate() {
            sx += (i % a) as f32 * v;
            n += v;
        }
        (sx / n.max(1e-6), n)
    };
    let (x0, n0) = centre(&alpha);
    println!("frame 0: the outline's middle is at {x0:.1} of {a}, {n0:.0} cells");
    for step in 1..=5usize {
        let by = step * 6;
        let mut slid = frame.clone();
        for y in 0..h {
            for x in by..w {
                let (to, from) = ((y * w + x) * 3, (y * w + x - by) * 3);
                slid[to..to + 3].copy_from_slice(&frame[from..from + 3]);
            }
        }
        teams_matting::frame::squash(&slid, w, h, side, &mut square);
        teams_matting::frame::normalise(&square, side, &mut image);
        let started = std::time::Instant::now();
        let next = tracker.next(&image, None)?;
        let (x, n) = centre(&next.alpha);
        println!("frame {step}: slid {:.1} cells, the outline's middle moved {:.1}, {n:.0} cells, score {:.1}, {} ms", by as f32 * a as f32 / w as f32, x - x0, next.score, started.elapsed().as_millis());
    }

    let mut segmenter = Segmenter::load(&std::fs::read(&args[1])?)?;
    let (mut out, mut mask) = (Vec::new(), Vec::new());
    for _ in 0..8 {
        segmenter.process(&frame, 3, w, h, &mut out, &mut mask)?;
    }
    std::fs::write(format!("{}-plain.rgb", args[6]), &out)?;
    segmenter.set_kept(Some(kept));
    segmenter.process(&frame, 3, w, h, &mut out, &mut mask)?;
    std::fs::write(format!("{}-kept.rgb", args[6]), &out)?;
    Ok(())
}
