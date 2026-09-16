//! Frames, alphas and prompts written out for a look at what the engine
//! saw and did, when `TEAMS_MATTING_DUMP` names a directory.

use crate::prompt;

/// Frames, alphas and prompts written out for a look, when
/// `TEAMS_MATTING_DUMP` names a directory: every thirtieth frame (or every
/// `TEAMS_MATTING_DUMP_EVERY`th) as a PPM with its alpha as a PGM, and each
/// prompt (the segmentation and the mask made of it) as PGMs.
pub(crate) struct Dump {
    dir: std::path::PathBuf,
    every: u64,
    frames: u64,
    prompts: u64,
}

impl Dump {
    pub(crate) fn from_env() -> Option<Self> {
        let dir = std::path::PathBuf::from(std::env::var_os("TEAMS_MATTING_DUMP")?);
        std::fs::create_dir_all(&dir).ok()?;
        log::info!("matting: dumping frames, alphas and prompts to {}", dir.display());
        let every = std::env::var("TEAMS_MATTING_DUMP_EVERY").ok().and_then(|e| e.parse().ok()).filter(|e| *e > 0).unwrap_or(30);
        Some(Self { dir, every, frames: 0, prompts: 0 })
    }

    fn pgm(&self, name: &str, plane: &[f32], side: usize) {
        let mut out = format!("P5\n{side} {side}\n255\n").into_bytes();
        out.extend(plane.iter().map(|v| (v.clamp(0., 1.) * 255.).round() as u8));
        let _ = std::fs::write(self.dir.join(name), out);
    }

    pub(crate) fn frame(&mut self, rgb: &[u8], side: usize, alpha: &[f32], alpha_side: usize) {
        self.frames += 1;
        if self.frames % self.every != 1 % self.every {
            return;
        }
        let mut out = format!("P6\n{side} {side}\n255\n").into_bytes();
        out.extend_from_slice(&rgb[..side * side * 3]);
        let _ = std::fs::write(self.dir.join(format!("frame{:05}.ppm", self.frames)), out);
        self.pgm(&format!("alpha{:05}.pgm", self.frames), alpha, alpha_side);
    }

    /// A line in the dump's `events.log`, with the frame count.
    pub(crate) fn event(&mut self, what: &str) {
        use std::io::Write as _;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(self.dir.join("events.log")) {
            let _ = writeln!(f, "frame {}: {what}", self.frames);
        }
    }

    pub(crate) fn prompt(&mut self, prob: &[f32], mask: &[f32]) {
        self.prompts += 1;
        self.pgm(&format!("prompt{:03}-segmentation.pgm", self.prompts), prob, prompt::SIDE);
        self.pgm(&format!("prompt{:03}-mask.pgm", self.prompts), mask, prompt::SIDE);
    }
}
