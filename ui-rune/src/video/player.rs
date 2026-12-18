//! teams-call's player (`crates/call/src/player.rs`) as the window's
//! [`Playback`], its pictures handed as NV12 to a [`NativeSurface`] as
//! they come due: the luma plane and the interleaved chroma pushed as they
//! are, BT.601 limited range as the decoders give them, converted on the
//! GPU. A surface the window hasn't drawn for a quarter of a second while
//! pictures went to it (the window hidden or minimised, the tile out of
//! view) is pushed nothing more until it draws again.

use std::path::Path;
use std::time::{Duration, Instant};

use rune::NativeSurface;
use rune::native_surface::{ByteFrame, ColorInfo, Format, Matrix, Transfer};
use teams_call::player::{Nv12Frame, Nv12Sink, Player};

use super::{Handed, Playback, PlaybackSpeed};

impl Playback for Player {
    fn set_speed(&mut self, speed: PlaybackSpeed) {
        Player::set_speed(self, speed)
    }
    fn position(&self) -> Duration {
        Player::position(self)
    }
    fn duration(&self) -> Duration {
        Player::duration(self)
    }
    fn is_playing(&self) -> bool {
        Player::is_playing(self)
    }
    fn has_ended(&self) -> bool {
        Player::has_ended(self)
    }
    fn is_muted(&self) -> bool {
        Player::is_muted(self)
    }
    fn error(&self) -> Option<String> {
        Player::error(self)
    }
    fn play(&mut self) {
        Player::play(self)
    }
    fn pause(&mut self) {
        Player::pause(self)
    }
    fn seek(&mut self, to: Duration) {
        Player::seek(self, to)
    }
    fn set_muted(&mut self, muted: bool) {
        Player::set_muted(self, muted)
    }
    fn set_volume(&mut self, volume: f32) {
        Player::set_volume(self, volume)
    }
}

/// A shared file read into memory (`bytes`), playing at once.
pub fn open_bytes(bytes: Vec<u8>, surface: &NativeSurface, pictured: &Handed) -> Result<Box<dyn Playback>, String> {
    match Player::open_bytes_nv12(bytes, sink(surface.clone(), pictured.clone())) {
        Ok(p) => Ok(Box::new(p)),
        Err(e) => Err(format!("The video wouldn't play: {e:#}. Open it in the browser.")),
    }
}

/// A call recorded on this computer, in `dir`, paused at its start.
pub fn open_recording(dir: &Path, surface: &NativeSurface, pictured: &Handed) -> Result<Box<dyn Playback>, String> {
    match Player::open_recording_nv12(dir, sink(surface.clone(), pictured.clone())) {
        Ok(p) => Ok(Box::new(p)),
        Err(e) => Err(format!("{e:#}")),
    }
}

/// How long a surface goes undrawn while pictures go to it before they
/// stop.
const UNSEEN: Duration = Duration::from_millis(250);

/// Where the player's pictures go: `surface`, `pictured` told of each.
fn sink(surface: NativeSurface, pictured: Handed) -> Nv12Sink {
    // The surface's draws when it last drew, and when that was seen.
    let mut seen: Option<(u64, Instant)> = None;
    Box::new(move |frame: Option<Nv12Frame>| {
        let Some(frame) = frame else {
            surface.clear();
            pictured.cleared();
            seen = None;
            return;
        };
        let drawn = surface.counts().0;
        match seen {
            // Not drawn for a while: nobody sees it.
            Some((at, since)) if at == drawn && since.elapsed() > UNSEEN && !frame.seek_preview => return,
            Some((at, _)) if at == drawn => {}
            _ => seen = Some((drawn, Instant::now())),
        }
        let seq = frame.seq;
        let bytes = ByteFrame {
            width: frame.width,
            height: frame.height,
            format: Format::Nv12Video,
            color: ColorInfo { matrix: Matrix::Bt601, transfer: Transfer::Srgb, gamut: rune::image::ColorGamut::Srgb },
            planes: [frame.y, frame.uv],
        };
        match surface.push_bytes(bytes, seq) {
            Ok(()) => pictured.pushed(seq),
            Err(e) => log::warn!("video picture {seq} refused by the surface: {e}"),
        }
    })
}
