//! Symphonia seeks MP4 tracks to a sample, which need not be a keyframe.
//! Scan compressed samples near the target, then start both tracks at the
//! last IDR. Only that group of pictures needs to go through the decoder.

use super::{annex_b, AvcConfig};
use anyhow::{Context, Result};
use symphonia::core::errors::{Error, SeekErrorKind};
use symphonia::core::formats::{FormatReader, SeekMode, SeekTo};
use symphonia::core::units::Time;

// An MP4 seek positions every track. Even a valid video timestamp can
// run past the end of a shorter track while looking for its next sample.
fn past_end(error: &Error) -> bool {
    matches!(error, Error::SeekError(SeekErrorKind::OutOfRange))
        || matches!(error, Error::IoError(e) if e.kind() == std::io::ErrorKind::UnexpectedEof)
}

pub(super) fn to_keyframe(format: &mut dyn FormatReader, ms: u64, video_id: Option<u32>, audio_id: Option<u32>, avc: Option<&AvcConfig>) -> Result<()> {
    let time = |at: u64| Time::new(at / 1000, (at % 1000) as f64 / 1000.0);
    let (Some(track_id), Some(avc)) = (video_id, avc) else {
        format.seek(SeekMode::Coarse, SeekTo::Time { time: time(ms), track_id: audio_id }).context("seeking audio")?;
        return Ok(());
    };
    let tb = format.tracks().iter().find(|t| t.id == track_id)
        .and_then(|t| t.codec_params.time_base).context("missing video time base")?;
    let target = tb.calc_timestamp(time(ms));
    let mut scratch = Vec::new();
    let mut span = 2000u64;
    let mut until = target;
    loop {
        let start = tb.calc_timestamp(time(ms.saturating_sub(span)));
        let seek = |reader: &mut dyn FormatReader, ts| reader.seek(SeekMode::Coarse, SeekTo::TimeStamp { ts, track_id });
        match seek(format, start) {
            Err(e) if start > 0 && past_end(&e) => {
                span = span.saturating_mul(2);
                continue;
            }
            result => result.context("seeking video")?,
        };
        if target == 0 {
            return Ok(());
        }
        let mut key = None;
        loop {
            let packet = match format.next_packet() {
                Ok(packet) => packet,
                Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
                Err(e) => return Err(e).context("looking for a video keyframe"),
            };
            if packet.track_id() != track_id {
                continue;
            }
            if packet.ts() > until {
                break;
            }
            scratch.clear();
            if annex_b(packet.buf(), avc.length_size, &mut scratch) {
                key = Some(packet.ts());
            }
        }
        if let Some(ts) = key {
            match seek(format, ts) {
                Ok(_) => return Ok(()),
                Err(e) if past_end(&e) => {}
                Err(e) => return Err(e).context("seeking to video keyframe"),
            }
        }
        if start == 0 {
            seek(format, 0).context("seeking to video start")?;
            return Ok(());
        }
        until = start;
        span = span.saturating_mul(2);
    }
}
