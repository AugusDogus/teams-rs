//! Desktop-notification support: the notification sound (Teams' own, from
//! its CDN, decoded once) and playing it through the default output device.
//! The notifications themselves go through gpui's system-notification API
//! (XDG notifications over D-Bus on Linux).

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

/// Post a desktop notification without gpui, whose notifications need a
/// running app: for a copy that exits before it has one. It goes to the
/// notification service on the session bus
/// (`org.freedesktop.Notifications.Notify`) under the app's name and
/// icon, waiting at most `wait` for an answer, so a missing or stuck
/// service can't hold up the exit. It names no desktop entry: clicked,
/// the shell would start the app from it, another copy that would be
/// turned away in turn.
#[cfg(target_os = "linux")]
pub fn post_without_window(summary: &str, body: &str, wait: std::time::Duration) -> Result<()> {
    let (summary, body) = (summary.to_string(), body.to_string());
    waiting_at_most(wait, move || futures::executor::block_on(notify_over_dbus(&summary, &body)))
}

#[cfg(target_os = "linux")]
async fn notify_over_dbus(summary: &str, body: &str) -> Result<()> {
    use std::collections::HashMap;
    use zbus::zvariant::Value;
    let bus = zbus::Connection::session().await.context("connecting to the session bus for the desktop notification")?;
    let hints: HashMap<&str, Value<'_>> = HashMap::new();
    bus.call_method(
        Some("org.freedesktop.Notifications"),
        "/org/freedesktop/Notifications",
        Some("org.freedesktop.Notifications"),
        "Notify",
        // The app's name, no notification replaced, its icon, the text, no
        // actions, no hints, and the server's own timeout.
        &("Microsoft Teams", 0u32, "teams-client", summary, body, Vec::<&str>::new(), hints, -1i32),
    )
    .await
    .context("posting the desktop notification (org.freedesktop.Notifications.Notify)")?;
    Ok(())
}

/// Run `post` on a thread of its own and wait at most `wait` for it; one
/// that hasn't answered by then is left behind, and its process can exit.
#[cfg(target_os = "linux")]
fn waiting_at_most(wait: std::time::Duration, post: impl FnOnce() -> Result<()> + Send + 'static) -> Result<()> {
    use std::sync::mpsc::RecvTimeoutError;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new()
        .name("desktop-notification".into())
        .spawn(move || {
            let _ = tx.send(post());
        })
        .context("starting the thread that posts the desktop notification")?;
    match rx.recv_timeout(wait) {
        Ok(posted) => posted,
        Err(RecvTimeoutError::Timeout) => anyhow::bail!("the notification service didn't answer within {} s", wait.as_secs_f64()),
        Err(RecvTimeoutError::Disconnected) => anyhow::bail!("the thread posting the desktop notification ended without an answer"),
    }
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

    #[cfg(target_os = "linux")]
    #[test]
    fn a_notification_service_that_never_answers_doesnt_hold_up_the_exit() {
        use std::time::{Duration, Instant};
        let start = Instant::now();
        let stuck = super::waiting_at_most(Duration::from_millis(200), || {
            std::thread::sleep(Duration::from_secs(5));
            Ok(())
        });
        assert!(start.elapsed() < Duration::from_secs(2), "waited {:?}", start.elapsed());
        let error = stuck.expect_err("no answer within the wait");
        assert_eq!(error.to_string(), "the notification service didn't answer within 0.2 s");

        assert!(super::waiting_at_most(Duration::from_secs(2), || Ok(())).is_ok());
        let refused = super::waiting_at_most(Duration::from_secs(2), || anyhow::bail!("ServiceUnknown"));
        assert_eq!(refused.map_err(|e| e.to_string()), Err("ServiceUnknown".to_string()));
    }
}

/// The size the avatar goes out at: the shell draws it around 48 px.
const AVATAR_PX: u32 = 96;

/// A person's picture for a notification: `bytes` (a PNG or JPEG as the
/// service serves them) scaled to a small square and cut round, so it
/// shows as the round avatar the chat draws.
pub fn notification_avatar(bytes: &[u8]) -> Option<gpui::SystemNotificationImage> {
    let picture = image::load_from_memory(bytes).ok()?;
    let mut rgba = picture.resize_to_fill(AVATAR_PX, AVATAR_PX, image::imageops::FilterType::Triangle).to_rgba8();
    let centre = AVATAR_PX as f32 / 2.0;
    let radius = centre - 0.5;
    for (x, y, pixel) in rgba.enumerate_pixels_mut() {
        let (dx, dy) = (x as f32 + 0.5 - centre, y as f32 + 0.5 - centre);
        let distance = (dx * dx + dy * dy).sqrt();
        // A pixel-wide soft edge.
        let coverage = (radius + 0.5 - distance).clamp(0.0, 1.0);
        pixel[3] = (pixel[3] as f32 * coverage).round() as u8;
    }
    Some(gpui::SystemNotificationImage::Rgba { width: AVATAR_PX, height: AVATAR_PX, data: rgba.into_raw() })
}

#[cfg(test)]
mod avatar_tests {
    #[test]
    fn a_notification_avatar_is_a_small_round_cut() {
        let mut png = Vec::new();
        let picture = image::RgbaImage::from_pixel(8, 8, image::Rgba([200, 30, 30, 255]));
        image::DynamicImage::ImageRgba8(picture).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let Some(gpui::SystemNotificationImage::Rgba { width, height, data }) = super::notification_avatar(&png) else {
            panic!("no avatar");
        };
        assert_eq!((width, height), (96, 96));
        assert_eq!(data.len(), 96 * 96 * 4);
        let alpha = |x: usize, y: usize| data[(y * 96 + x) * 4 + 3];
        assert_eq!(alpha(48, 48), 255, "centre opaque");
        assert_eq!(alpha(0, 0), 0, "corner cut away");
        assert_eq!(&data[(48 * 96 + 48) * 4..(48 * 96 + 48) * 4 + 3], &[200, 30, 30]);
        assert!(super::notification_avatar(b"not a picture").is_none());
    }
}
