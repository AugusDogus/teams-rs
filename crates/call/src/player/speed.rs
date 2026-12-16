//! Keep media time continuous when a hold starts or ends. With audio the
//! clock counts source frames consumed. Without a device it uses wall time.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct WallClock {
    elapsed: Duration,
    running: Option<(Instant, bool)>,
}

impl WallClock {
    pub fn start(&mut self, fast: bool) {
        if self.running.is_none() {
            self.running = Some((Instant::now(), fast));
        }
    }

    pub fn pause(&mut self) {
        if let Some((start, fast)) = self.running.take() {
            self.elapsed += start.elapsed() * if fast { 2 } else { 1 };
        }
    }

    pub fn millis(&mut self, fast: bool) -> u64 {
        if let Some((start, previous)) = &mut self.running {
            let now = Instant::now();
            self.elapsed += (now - *start) * if *previous { 2 } else { 1 };
            *start = now;
            *previous = fast;
        }
        self.elapsed.as_millis() as u64
    }
}

#[derive(Default)]
pub(super) struct Sound {
    pub samples: VecDeque<f32>,
    // Crossfades can span device callbacks. Finish one even on release.
    overlap: usize,
    offset: usize,
}

impl Sound {
    pub fn clear(&mut self) {
        self.samples.clear();
        self.overlap = 0;
        self.offset = 0;
    }

    /// At 2x, overlap two similar adjacent stretches at their original
    /// sample rate. This keeps speech at its normal pitch. Use the same
    /// splice for every channel and allocate nothing on the audio thread.
    pub fn render(&mut self, buf: &mut [f32], channels: usize, rate: u32, gain: f32, fast: bool) -> u64 {
        let mut played = 0;
        for frame in buf.chunks_exact_mut(channels) {
            if self.samples.len() < channels {
                frame.fill(0.0);
                continue;
            }
            if fast && self.overlap == 0 {
                self.overlap = self.match_length(channels, rate);
            }
            if self.overlap == 0 {
                for slot in frame {
                    *slot = gain * self.samples.pop_front().unwrap_or_default();
                }
                played += 1;
                continue;
            }

            let mix = self.offset as f32 / self.overlap as f32;
            for slot in frame {
                let next = self.samples[self.overlap * channels];
                let current = self.samples.pop_front().unwrap_or_default();
                *slot = gain * (current + mix * (next - current));
            }
            played += 2;
            self.offset += 1;
            if self.offset == self.overlap {
                self.samples.drain(..self.overlap * channels);
                self.overlap = 0;
                self.offset = 0;
            }
        }
        played
    }

    // Compare the waveform at candidate offsets 5–15 ms ahead. Sample
    // the first channel at about 4 kHz to bound work per splice.
    fn match_length(&self, channels: usize, rate: u32) -> usize {
        let min = (rate as usize / 200).max(1);
        let max = (min * 3).min(self.samples.len() / channels / 2);
        let stride = (rate as usize / 4000).max(1);
        let mut best = 0;
        let mut score = f32::INFINITY;
        for lag in min..=max {
            let mut error = 0.0;
            for i in (0..lag).step_by(stride) {
                error += (self.samples[i * channels] - self.samples[(i + lag) * channels]).abs();
            }
            error /= lag.div_ceil(stride) as f32;
            if error < score {
                score = error;
                best = lag;
            }
        }
        best
    }
}
