//! Keep the Rust AEC3 pipeline on the encode thread. The WASAPI callback
//! never waits for it. Drain every available reference on each capture,
//! including when the device delivered several 10 ms periods together.

use std::sync::mpsc;

use aec3::{nodes::audio::AudioFormat, pipelines::linear};
use anyhow::Result;

use super::{DENOISE_FRAME, SAMPLE_RATE};

type Frame = [f32; DENOISE_FRAME];
pub(super) type Render = mpsc::SyncSender<Frame>;
pub(super) type Capture = mpsc::Receiver<Frame>;

pub(super) struct Aec {
    pipeline: linear::LinearPipeline,
    reference: Capture,
}

impl Aec {
    pub(super) fn processor() -> Result<(Render, Capture)> {
        Ok(mpsc::sync_channel(10))
    }

    pub(super) fn render(tx: &Render, frame: &mut Frame) {
        let _ = tx.try_send(*frame);
    }

    pub(super) fn new(reference: Capture) -> Result<Self> {
        let format = AudioFormat::ten_ms(SAMPLE_RATE, 1);
        let pipeline = linear::builder(format, format)
            .enable_noise_suppression(false)
            .enable_gain_controller2(false)
            .build()?;
        Ok(Self { pipeline, reference })
    }

    pub(super) fn process(&mut self, near: &mut Frame) {
        for frame in self.reference.try_iter() {
            if let Err(e) = self.pipeline.handle_render_frame(&frame) {
                log::debug!("aec render: {e}");
            }
        }
        let mut output = [0.; DENOISE_FRAME];
        match self.pipeline.process_capture_frame(near, &mut output) {
            Ok(_) => *near = output,
            Err(e) => log::debug!("aec capture: {e}"),
        }
    }

    pub(super) fn residual_echo_likelihood(&self) -> Option<f64> {
        // This implementation exposes ERL in dB, not a probability.
        None
    }
}
