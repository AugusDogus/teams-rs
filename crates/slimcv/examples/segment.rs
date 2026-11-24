//! Frames through the official segmentation module, outside a browser:
//!
//! ```text
//! segment MODULE.wasm LOADER.js WIDTH HEIGHT blur|replace OUT_DIR FRAME.rgba...
//! ```
//!
//! Each frame's composited picture and mask are written to `OUT_DIR`
//! (`rs-frame-N.rgba`, `rs-mask-N.gray`), and the time each took printed.

use anyhow::{Context as _, Result};
use teams_slimcv::{Effect, Segmenter};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    anyhow::ensure!(args.len() >= 7, "segment MODULE.wasm LOADER.js WIDTH HEIGHT blur|replace OUT_DIR FRAME.rgba...");
    let module = std::fs::read(&args[0]).with_context(|| format!("reading {}", args[0]))?;
    let loader = std::fs::read_to_string(&args[1]).with_context(|| format!("reading {}", args[1]))?;
    let (width, height): (usize, usize) = (args[2].parse()?, args[3].parse()?);
    let started = std::time::Instant::now();
    let mut segmenter = Segmenter::load(&module, &loader)?;
    println!("loaded in {:.0} ms", started.elapsed().as_secs_f64() * 1000.);
    if args[4] == "replace" {
        // A plain green room.
        let green: Vec<u8> = [32u8, 160, 64, 255].iter().copied().cycle().take(width * height * 4).collect();
        segmenter.set_effect(Effect::Replacement)?;
        segmenter.set_background(&green, width, height)?;
    } else {
        segmenter.set_effect(Effect::Blur)?;
    }
    // (SLIMCV_SUB_SAMPLE: the web client's own setting is 2.)
    if let Some(every) = std::env::var("SLIMCV_SUB_SAMPLE").ok().and_then(|v| v.parse().ok()) {
        segmenter.set_frame_sub_sample(every)?;
    }
    let (mut out, mut mask, mut times) = (Vec::new(), Vec::new(), Vec::new());
    for (n, path) in args[6..].iter().enumerate() {
        let frame = std::fs::read(path).with_context(|| format!("reading {path}"))?;
        let started = std::time::Instant::now();
        segmenter.process(&frame, width, height, &mut out, &mut mask)?;
        times.push(started.elapsed().as_secs_f64() * 1000.);
        std::fs::write(format!("{}/rs-frame-{n}.rgba", args[5]), &out)?;
        std::fs::write(format!("{}/rs-mask-{n}.gray", args[5]), &mask)?;
    }
    let (segmentation, effect) = segmenter.durations()?;
    let mut sorted = times.clone();
    sorted.sort_by(f64::total_cmp);
    println!(
        "{} frames: first {:.1} ms, median {:.1} ms, worst after the first {:.1} ms; the module's own count for the last: segmentation {segmentation} ms, effect {effect} ms",
        times.len(),
        times[0],
        sorted[sorted.len() / 2],
        times[1..].iter().copied().fold(0., f64::max)
    );
    Ok(())
}
