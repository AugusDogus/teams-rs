//! The first-frame prompt: MediaPipe's selfie segmentation, which tells a
//! person from a room without being told which person. Its probability map
//! seeds SAM 2's tracker and later checks that the tracker still follows the
//! caller.

use anyhow::{Context as _, Result};
use ort::ep::ExecutionProviderDispatch;
use ort::session::Session;
use ort::value::Tensor;

/// The model (Apache-2.0; see `assets/licenses/mediapipe-selfie-segmentation`).
pub const MODEL: &[u8] = include_bytes!("../assets/selfie_segmentation.onnx");
/// Its square: RGB in 0..1 in, a probability per pixel out.
pub const SIDE: usize = 256;

pub struct Prompt {
    session: Session,
    input: Vec<f32>,
    prob: Vec<f32>,
}

impl Prompt {
    pub fn load(providers: &[ExecutionProviderDispatch], cache: Option<&crate::sam2::EngineCache>) -> Result<Self> {
        // The bundled model is written out beside the compiled forms so a
        // provider can keep its engine for it too.
        let session = match cache {
            Some(cache) => {
                let _ = std::fs::create_dir_all(&cache.dir);
                let path = cache.dir.join("selfie_segmentation.onnx");
                if std::fs::read(&path).ok().as_deref() != Some(MODEL) {
                    std::fs::write(&path, MODEL).with_context(|| format!("writing {}", path.display()))?;
                }
                crate::sam2::session(&path, providers, Some(cache))?
            }
            None => crate::sam2::builder(providers)?.commit_from_memory(MODEL).context("loading the selfie segmentation model")?,
        };
        Ok(Self { session, input: vec![0.; 3 * SIDE * SIDE], prob: Vec::new() })
    }

    /// The person's probability per pixel of `rgb_square` (`side` by
    /// `side`), at [`SIDE`] by [`SIDE`].
    pub fn probability(&mut self, rgb_square: &[u8], side: usize) -> Result<&[f32]> {
        anyhow::ensure!(rgb_square.len() >= side * side * 3, "the frame isn't {side}x{side}");
        let n = SIDE * SIDE;
        // Down (or up) to the model's square by cell averages.
        for oy in 0..SIDE {
            let y0 = oy * side / SIDE;
            let y1 = ((oy + 1) * side / SIDE).max(y0 + 1).min(side);
            for ox in 0..SIDE {
                let x0 = ox * side / SIDE;
                let x1 = ((ox + 1) * side / SIDE).max(x0 + 1).min(side);
                let (mut sum, mut count) = ([0u32; 3], 0u32);
                for y in y0..y1 {
                    for px in rgb_square[(y * side + x0) * 3..(y * side + x1) * 3].chunks_exact(3) {
                        sum[0] += u32::from(px[0]);
                        sum[1] += u32::from(px[1]);
                        sum[2] += u32::from(px[2]);
                        count += 1;
                    }
                }
                let scale = 1. / (count.max(1) as f32 * 255.);
                let at = oy * SIDE + ox;
                self.input[at] = sum[0] as f32 * scale;
                self.input[n + at] = sum[1] as f32 * scale;
                self.input[2 * n + at] = sum[2] as f32 * scale;
            }
        }
        let input = Tensor::from_array((vec![1i64, 3, SIDE as i64, SIDE as i64], self.input.clone())).context("the prompt's input")?;
        let out = self.session.run(vec![("pixel_values".to_string(), input.into_dyn())]).context("running the selfie segmentation")?;
        let (_, prob) = out["alphas"].try_extract_tensor::<f32>().context("the selfie segmentation's output")?;
        anyhow::ensure!(prob.len() == n, "the selfie segmentation's output isn't {SIDE}x{SIDE}");
        self.prob.clear();
        self.prob.extend(prob.iter().map(|p| p.clamp(0., 1.)));
        Ok(&self.prob)
    }
}
