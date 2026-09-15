//! Run the tracker over a dumped frame sequence (see scripts/matting) on the
//! CPU and write each frame's alpha, for comparison with the reference.
//!
//! cargo run -p teams-matting --release --example sequence -- <models dir> <sequence dir> <frames>
use std::path::Path;

fn read_f32(path: &Path) -> Vec<f32> {
    let b = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    b.chunks_exact(4).map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect()
}

fn main() -> anyhow::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let (models, seq, frames) = (Path::new(&args[1]), Path::new(&args[2]), args[3].parse::<usize>()?);
    teams_matting::init_runtime();
    let side = teams_matting::SIDE;
    let mut tracker = teams_matting::sam2::Tracker::load(&teams_matting::sam2::Files::in_dir(models), side, &[])?;
    let prob = read_f32(&seq.join("mask256.f32"));
    let started = std::time::Instant::now();
    for t in 0..frames {
        let image = read_f32(&seq.join(format!("seq_image{t}.f32")));
        let alpha = if t == 0 { tracker.start(&image, &prob)? } else { tracker.next(&image)?.alpha };
        std::fs::write(seq.join(format!("rust_alpha{t}.f32")), alpha.iter().flat_map(|a| a.to_le_bytes()).collect::<Vec<u8>>())?;
        println!("frame {t} in {:.0} ms", started.elapsed().as_millis());
    }
    Ok(())
}
