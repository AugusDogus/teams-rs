//! Desktop-notification support: the notification sound (Teams' own, from
//! its CDN, decoded once) and playing it through the default output device.
//! The notifications themselves go through gpui's system-notification API
//! (XDG notifications over D-Bus on Linux).

use std::sync::Arc;

use anyhow::{Context, Result};

/// Teams' basic notification sound, as the web client fetches it.
pub const SOUND_URL: &str =
    "https://teams.public.onecdn.static.microsoft/evergreen-assets/audio/00_teams_basic_notification_r4_default.mp3";

/// The call sounds the web client plays, by name: joining a meeting,
/// leaving one, and a call ending.
pub const CALL_SOUNDS: [(&str, &str); 5] = [
    ("meeting-join", "https://teams.public.onecdn.static.microsoft/evergreen-assets/audio/Teams_Meet_Up_Jump_In.mp3"),
    // Teams' meet-up reminder chime, for a meeting reminder card (the web
    // client, which has no reminder toast, plays it on entering a lobby).
    ("meeting-reminder", "https://teams.public.onecdn.static.microsoft/evergreen-assets/audio/Teams_Meet_Up_Reminder.mp3"),
    ("meeting-leave", "https://teams.public.onecdn.static.microsoft/evergreen-assets/audio/Teams_Meet_Up_Leave.mp3"),
    ("call-ended", "https://teams.public.onecdn.static.microsoft/evergreen-assets/audio/Teams_Call_Ended.mp3"),
    // The ring an incoming call plays (the web app's).
    ("ring", "https://teams.public.onecdn.static.microsoft/evergreen-assets/audio/ring.mp3"),
];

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
        let samples = self.samples.clone();
        let (rate, channels) = (self.rate, self.channels);
        let duration = self.duration();
        std::thread::Builder::new()
            .name("notification-sound".into())
            .spawn(move || {
                if let Err(e) = play_blocking(samples, rate, channels, duration) {
                    log::warn!("notification sound: {e:#}");
                }
            })
            .ok();
    }
}

fn play_blocking(samples: Arc<Vec<f32>>, rate: u32, channels: u16, duration: std::time::Duration) -> Result<()> {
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
    let stream = device.build_output_stream(
        config.config(),
        move |out: &mut [f32], _| {
            for frame in out.chunks_mut(out_channels) {
                let i = pos.floor() as usize;
                let frac = (pos - i as f64) as f32;
                for (c, slot) in frame.iter_mut().enumerate() {
                    let ic = c.min(in_channels - 1);
                    let a = samples.get(i * in_channels + ic).copied().unwrap_or(0.0);
                    let b = samples.get((i + 1) * in_channels + ic).copied().unwrap_or(a);
                    *slot = if i < frames_in { a + (b - a) * frac } else { 0.0 };
                }
                pos += step;
            }
        },
        |e| log::warn!("notification sound stream: {e}"),
        None,
    )?;
    stream.play()?;
    std::thread::sleep(duration + std::time::Duration::from_millis(150));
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

/// Where the app's icon is installed for the desktop (`ensure_desktop_entry`
/// puts it there): the XDG data dir's hicolor theme.
pub fn installed_icon_path() -> Option<std::path::PathBuf> {
    let share = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::Path::new(&h).join(".local/share")))?;
    Some(share.join("icons/hicolor/scalable/apps/teams-client.svg"))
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
