//! The native pipeline over a whole run, against the module's own answers
//! (`scripts/slimcv/e2e-golden.js`, which writes the frames, a digest of
//! what the module gave back for each step, and a few steps in full):
//!
//! ```text
//! native_run MODULE.wasm GOLDEN/e2e-TAG...
//! ```
use teams_slimcv::native::track::{Effect, Segmenter};

fn digest(bytes: &[u8]) -> String {
    format!("{:08x}", bytes.iter().fold(0x811c_9dc5u32, |h, b| (h ^ *b as u32).wrapping_mul(16_777_619)))
}

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let module = std::fs::read(args.next().expect("the module's file"))?;
    for dir in args {
        let steps = std::fs::read_to_string(format!("{dir}/steps.txt"))?;
        let mut lines = steps.lines();
        let head: Vec<usize> = lines.next().unwrap_or_default().split(' ').filter_map(|n| n.parse().ok()).collect();
        let [w, h, effect, count] = head[..] else { anyhow::bail!("{dir}/steps.txt does not begin with a size, an effect and a count") };
        let frames: Vec<Vec<u8>> = (0..count).map(|k| std::fs::read(format!("{dir}/frame-{k}.rgba"))).collect::<Result<_, _>>()?;
        let mut segmenter = Segmenter::load(&module)?;
        if effect == 16 {
            segmenter.set_effect(Effect::Replacement);
            segmenter.set_background(&std::fs::read(format!("{dir}/bg.rgba"))?, 4, w, h)?;
        }
        let (mut out, mut mask) = (Vec::new(), Vec::new());
        let (mut same_frames, mut same_masks, mut total, mut first_off) = (0, 0, 0, None);
        let mut spent = std::time::Duration::ZERO;
        for (step, line) in lines.enumerate() {
            let fields: Vec<&str> = line.split(' ').collect();
            let frame = &frames[fields[0].parse::<usize>()?];
            let started = std::time::Instant::now();
            segmenter.process(frame, 4, w, h, &mut out, &mut mask)?;
            spent += started.elapsed();
            let (frame_same, mask_same) = (digest(&out) == fields[1], digest(&mask) == fields[2]);
            total += 1;
            same_frames += frame_same as usize;
            same_masks += mask_same as usize;
            if !(frame_same && mask_same) && first_off.is_none() {
                first_off = Some(step);
                // Where a step is kept in full, say how far off it is.
                if let (Ok(theirs), Ok(their_mask)) = (std::fs::read(format!("{dir}/out-{step}.rgba")), std::fs::read(format!("{dir}/mask-{step}.bin"))) {
                    let off = |a: &[u8], b: &[u8]| (a.iter().zip(b).filter(|(a, b)| a != b).count(), a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0), a.iter().zip(b).position(|(a, b)| a != b));
                    println!("  step {step}: frame {:?}, mask {:?} (bytes off, worst, first at)", off(&out, &theirs), off(&mask, &their_mask));
                }
            }
        }
        let parts = segmenter.spent();
        let ms = |d: std::time::Duration| d.as_secs_f64() * 1000. / parts.frames.max(1) as f64;
        println!(
            "  a frame: converting {:.1} ms, scene {:.1}, input {:.1}, network {:.1}, cleaning {:.1}, refining {:.1}, effect {:.1}",
            ms(parts.converting),
            ms(parts.scene),
            ms(parts.input),
            ms(parts.network),
            ms(parts.cleaning),
            ms(parts.refining),
            ms(parts.effect)
        );
        println!(
            "{dir}: {w}x{h}, effect {effect}: {same_frames} of {total} frames and {same_masks} of {total} masks the module's to the byte{} ({:.1} ms a frame)",
            first_off.map(|s| format!("; first off at step {s}")).unwrap_or_default(),
            spent.as_secs_f64() * 1000. / total.max(1) as f64
        );
    }
    Ok(())
}
