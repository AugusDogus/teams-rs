//! The notification sound (Teams' own, from its CDN, decoded once) and
//! playing it through the default output device; and the call sounds the
//! web client plays, by name.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};

/// Teams' basic notification sound, as the web client fetches it.
pub const SOUND_URL: &str =
    "https://teams.public.onecdn.static.microsoft/evergreen-assets/audio/00_teams_basic_notification_r4_default.mp3";

/// The call sounds the web client plays, by name: joining a meeting,
/// leaving one, and a call ending.
pub const CALL_SOUNDS: [(&str, &str); 4] = [
    ("meeting-join", "https://teams.public.onecdn.static.microsoft/evergreen-assets/audio/Teams_Meet_Up_Jump_In.mp3"),
    ("meeting-leave", "https://teams.public.onecdn.static.microsoft/evergreen-assets/audio/Teams_Meet_Up_Leave.mp3"),
    ("call-ended", "https://teams.public.onecdn.static.microsoft/evergreen-assets/audio/Teams_Call_Ended.mp3"),
    // The ring an incoming call plays (the web app's).
    ("ring", "https://teams.public.onecdn.static.microsoft/evergreen-assets/audio/ring.mp3"),
];

/// A sound that plays while this is kept ([`Sound::play_held`]): dropped,
/// the sound fades out at once. A ring's tone, which is seconds long and
/// must not play on over the call it rang for.
#[must_use = "the sound stops when this is dropped"]
pub struct Held(Arc<AtomicBool>);

impl Drop for Held {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// A decoded sound: interleaved f32 samples.
pub struct Sound {
    samples: Arc<Vec<f32>>,
    rate: u32,
    channels: u16,
}

impl Sound {
    /// Decode an mp3.
    pub fn from_mp3(bytes: Vec<u8>) -> Result<Self> {
        use symphonia::core::audio::SampleBuffer;
        use symphonia::core::codecs::DecoderOptions;
        use symphonia::core::formats::FormatOptions;
        use symphonia::core::io::MediaSourceStream;
        use symphonia::core::meta::MetadataOptions;
        use symphonia::core::probe::Hint;

        let stream = MediaSourceStream::new(Box::new(std::io::Cursor::new(bytes)), Default::default());
        let mut hint = Hint::new();
        hint.with_extension("mp3");
        let probed = symphonia::default::get_probe()
            .format(&hint, stream, &FormatOptions::default(), &MetadataOptions::default())
            .context("not an audio file the decoder recognises")?;
        let mut format = probed.format;
        let track = format.default_track().context("no audio track")?;
        let track_id = track.id;
        let rate = track.codec_params.sample_rate.unwrap_or(44_100);
        let channels = track.codec_params.channels.map(|c| c.count() as u16).unwrap_or(2);
        let mut decoder = symphonia::default::get_codecs()
            .make(&track.codec_params, &DecoderOptions::default())
            .context("no decoder for the track")?;
        let mut samples: Vec<f32> = Vec::new();
        let mut buf: Option<SampleBuffer<f32>> = None;
        loop {
            let packet = match format.next_packet() {
                Ok(p) => p,
                Err(symphonia::core::errors::Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
                Err(symphonia::core::errors::Error::ResetRequired) => break,
                Err(e) => return Err(e).context("reading audio packet"),
            };
            if packet.track_id() != track_id {
                continue;
            }
            match decoder.decode(&packet) {
                Ok(audio) => {
                    let sb = buf.get_or_insert_with(|| SampleBuffer::new(audio.capacity() as u64, *audio.spec()));
                    sb.copy_interleaved_ref(audio);
                    samples.extend_from_slice(sb.samples());
                }
                Err(symphonia::core::errors::Error::DecodeError(_)) => continue,
                Err(e) => return Err(e).context("decoding audio"),
            }
        }
        if samples.is_empty() {
            anyhow::bail!("the sound decoded to nothing");
        }
        Ok(Self { samples: Arc::new(samples), rate, channels })
    }

    pub fn duration(&self) -> std::time::Duration {
        let frames = self.samples.len() as f64 / self.channels.max(1) as f64;
        std::time::Duration::from_secs_f64(frames / self.rate as f64)
    }

    /// Play once through the default output device, on its own thread (the
    /// stream lives until the sound has been heard).
    pub fn play(&self) {
        self.start(Arc::new(AtomicBool::new(false)));
    }

    /// Play once as [`Self::play`] does, for as long as what is returned
    /// is kept.
    pub fn play_held(&self) -> Held {
        let stop = Arc::new(AtomicBool::new(false));
        self.start(stop.clone());
        Held(stop)
    }

    fn start(&self, stop: Arc<AtomicBool>) {
        let samples = self.samples.clone();
        let (rate, channels) = (self.rate, self.channels);
        let duration = self.duration();
        std::thread::Builder::new()
            .name("notification-sound".into())
            .spawn(move || {
                if let Err(e) = play_blocking(samples, rate, channels, duration, &stop) {
                    log::warn!("notification sound: {e:#}");
                }
            })
            .ok();
    }
}

/// How long a sound told to stop takes to fade to nothing (cut dead, it
/// clicks).
const FADE: Duration = Duration::from_millis(20);

fn play_blocking(samples: Arc<Vec<f32>>, rate: u32, channels: u16, duration: Duration, stop: &Arc<AtomicBool>) -> Result<()> {
    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    let host = cpal::default_host();
    let device = host.default_output_device().context("no output device")?;
    let config = device.default_output_config().context("output config")?;
    let out_rate = config.sample_rate() as f64;
    let out_channels = config.channels() as usize;
    let in_channels = channels.max(1) as usize;
    let step = rate as f64 / out_rate;
    // Position in input frames, advanced per output frame (linear resample).
    let mut pos = 0.0f64;
    let frames_in = samples.len() / in_channels;
    let fade_step = (1.0 / (out_rate * FADE.as_secs_f64())) as f32;
    let mut gain = 1.0f32;
    let stopped = stop.clone();
    let stream = device.build_output_stream(
        config.config(),
        move |out: &mut [f32], _| {
            let fading = stopped.load(Ordering::Relaxed);
            for frame in out.chunks_mut(out_channels) {
                if fading {
                    gain = (gain - fade_step).max(0.0);
                }
                let i = pos.floor() as usize;
                let frac = (pos - i as f64) as f32;
                for (c, slot) in frame.iter_mut().enumerate() {
                    let ic = c.min(in_channels - 1);
                    let a = samples.get(i * in_channels + ic).copied().unwrap_or(0.0);
                    let b = samples.get((i + 1) * in_channels + ic).copied().unwrap_or(a);
                    *slot = if i < frames_in { (a + (b - a) * frac) * gain } else { 0.0 };
                }
                pos += step;
            }
        },
        |e| log::warn!("notification sound stream: {e}"),
        None,
    )?;
    stream.play()?;
    let end = Instant::now() + duration + Duration::from_millis(150);
    while Instant::now() < end {
        if stop.load(Ordering::Relaxed) {
            // The fade, and the device's own buffer of it.
            std::thread::sleep(FADE + Duration::from_millis(80));
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::Sound;

    #[test]
    fn decodes_the_cached_teams_sound_if_present() {
        // The sound is fetched at runtime; the test only runs against a copy
        // dropped next to the build (see README's dev notes).
        let Ok(bytes) = std::fs::read("/tmp/teams-notification.mp3") else { return };
        let s = Sound::from_mp3(bytes).expect("decodes");
        assert!(s.duration().as_millis() > 200, "{:?}", s.duration());
    }
}
