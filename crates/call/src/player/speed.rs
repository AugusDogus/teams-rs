//! Keep media time continuous when the playback rate changes. With audio the
//! clock counts source frames consumed. Without a device it uses wall time.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct WallClock {
    elapsed: Duration,
    running: Option<(Instant, u8)>,
}

impl WallClock {
    pub fn start(&mut self, quarters: u8) {
        if self.running.is_none() {
            self.running = Some((Instant::now(), quarters));
        }
    }

    pub fn pause(&mut self) {
        if let Some((start, quarters)) = self.running.take() {
            self.elapsed += start.elapsed() * u32::from(quarters) / 4;
        }
    }

    pub fn millis(&mut self, quarters: u8) -> u64 {
        if let Some((start, previous)) = &mut self.running {
            let now = Instant::now();
            self.elapsed += (now - *start) * u32::from(*previous) / 4;
            *start = now;
            *previous = quarters;
        }
        self.elapsed.as_millis() as u64
    }
}

#[derive(Default)]
pub(super) struct Sound {
    pub samples: VecDeque<f32>,
    // Crossfades can span device callbacks. Finish one even on a speed change.
    splice: Option<Splice>,
    // Requested minus played source time, in quarter frames.
    balance: i32,
    quarters: u8,
}

struct Splice {
    lag: usize,
    offset: usize,
    stretch: bool,
}

impl Sound {
    pub fn clear(&mut self) {
        self.samples.clear();
        self.splice = None;
        self.balance = 0;
    }

    /// Alternate unmodified audio with 2x or half-speed stretches. Both
    /// crossfade similar adjacent windows at the original pitch, using
    /// one offset for all channels and no allocations on the audio thread.
    pub fn render(&mut self, buf: &mut [f32], channels: usize, rate: u32, gain: f32, quarters: u8) -> u64 {
        if self.quarters != quarters {
            self.balance = 0;
            self.quarters = quarters;
        }
        let mut played = 0;
        for frame in buf.chunks_exact_mut(channels) {
            if self.samples.len() < channels {
                frame.fill(0.0);
                continue;
            }
            let compress = quarters > 4 && self.balance >= 0;
            let stretch = quarters < 4 && self.balance <= 0;
            if self.splice.is_none() && (compress || stretch) {
                let lag = self.match_length(channels, rate);
                if lag > 0 {
                    self.splice = Some(Splice { lag, offset: 0, stretch });
                }
            }
            let Some(splice) = &mut self.splice else {
                for slot in frame {
                    *slot = gain * self.samples.pop_front().unwrap_or_default();
                }
                played += 1;
                // A short tail cannot be spliced. Don't carry a deficit
                // from an underrun into the next batch of audio.
                self.balance = if compress || stretch { 0 } else { self.balance + i32::from(quarters) - 4 };
                continue;
            };

            let Splice { lag, offset, stretch } = *splice;
            // Compress two windows into one by fading forward. To stretch,
            // play the first window, then fade back into it from the next.
            let i = offset % lag;
            let mix = if !stretch {
                i as f32 / lag as f32
            } else if offset < lag {
                0.0
            } else {
                1.0 - i as f32 / lag as f32
            };
            for (channel, slot) in frame.iter_mut().enumerate() {
                let current = self.samples[i * channels + channel];
                let next = self.samples[(i + lag) * channels + channel];
                *slot = gain * (current + mix * (next - current));
            }
            let advance = if stretch { offset % 2 } else { 2 };
            played += advance as u64;
            self.balance += i32::from(quarters) - 4 * advance as i32;
            splice.offset += 1;
            let length = if stretch { 2 * lag } else { lag };
            if splice.offset == length {
                let consumed = if stretch { lag } else { 2 * lag };
                self.samples.drain(..consumed * channels);
                self.splice = None;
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
