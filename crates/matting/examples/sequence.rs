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
    let mut tracker = teams_matting::sam2::Tracker::load(&teams_matting::sam2::Files::in_dir(models), side, &[], None)?;
    let coords = read_f32(&seq.join("point_coords.f32"));
    let labels: Vec<i32> = std::fs::read(seq.join("point_labels.i32"))?.chunks_exact(4).map(|c| i32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    let points: Vec<teams_matting::sam2::Point> = labels
        .iter()
        .enumerate()
        .filter(|(_, l)| **l >= 0)
        .map(|(i, l)| teams_matting::sam2::Point {
            x: coords[i * 2],
            y: coords[i * 2 + 1],
            mark: match l {
                1 => teams_matting::sam2::Mark::Person,
                2 => teams_matting::sam2::Mark::BoxTopLeft,
                3 => teams_matting::sam2::Mark::BoxBottomRight,
                _ => teams_matting::sam2::Mark::Room,
            },
        })
        .collect();
    let started = std::time::Instant::now();
    for t in 0..frames {
        let image = read_f32(&seq.join(format!("seq_image{t}.f32")));
        let alpha = if t == 0 { tracker.start(&image, &points)? } else { tracker.next(&image, None)?.alpha };
        std::fs::write(seq.join(format!("rust_alpha{t}.f32")), alpha.iter().flat_map(|a| a.to_le_bytes()).collect::<Vec<u8>>())?;
        println!("frame {t} in {:.0} ms", started.elapsed().as_millis());
    }
    Ok(())
}
