//! What the live copy keeps of what it fetches, where the GPUI app keeps
//! it, so the next start (of either app) draws it without asking:
//! profile pictures (refreshed after a week, `Pic::fresh_for`), messages'
//! pictures and their full-size renditions, recordings' thumbnails and
//! reactions' art in teams-core's `img/` under the names the GPUI app
//! uses (`Pic::cache_name`); a lone emoji's animation as the GPUI app's
//! GIF matted on the canvas (`emojianim-<key>-d` or `-l`); and beside
//! them the reactions' use counts (`reaction-usage.json`), the emoji
//! catalog (`emoji-catalog.json`, asked for when a week old) and the
//! tenant's custom emoji (`custom-emoji.json`).
//!
//! Only the live copy keeps anything, and only where teams-core's store
//! persists (not a read-only copy, not `TEAMS_NO_PERSIST`): an observer
//! beside the GPUI app, a headless copy and every scene write nothing. A
//! test hands its window a [`Keeper::Memory`] and judges it as the live
//! copy (`Services::offline_mode`) to see what would be kept.

use std::cell::RefCell;
use std::collections::HashMap;

use serde::Serialize;
use teams_core::api::Mode;
use teams_core::store;

use super::Pic;
use crate::state::Teams;

/// Where what is kept goes.
#[derive(Default)]
pub enum Keeper {
    /// teams-core's store: the GPUI app's cache directory and its `img/`.
    #[default]
    Store,
    /// Memory, for tests: each file kept, by name (a picture's as
    /// `img/<key>`).
    Memory(RefCell<HashMap<String, Vec<u8>>>),
}

impl Keeper {
    /// A keeper in memory, holding nothing yet.
    pub fn memory() -> Keeper {
        Keeper::Memory(RefCell::default())
    }

    /// What a [`Keeper::Memory`] holds as `name`.
    pub fn kept(&self, name: &str) -> Option<Vec<u8>> {
        match self {
            Keeper::Store => None,
            Keeper::Memory(files) => files.borrow().get(name).cloned(),
        }
    }

    fn image(&self, key: &str, bytes: &[u8]) {
        match self {
            Keeper::Store => store::save_image(key, bytes),
            Keeper::Memory(files) => {
                files.borrow_mut().insert(format!("img/{key}"), bytes.to_vec());
            }
        }
    }

    fn emoji_image(&self, key: &str, bytes: &[u8]) {
        match self {
            Keeper::Store => {
                if !store::persists() {
                    return;
                }
                let dir = store::cache_dir().join("emoji");
                if let Err(e) = std::fs::create_dir_all(&dir) {
                    log::warn!("emoji cache dir not created: {e}");
                    return;
                }
                let path = dir.join(store::conv_key(key));
                if let Err(e) = std::fs::write(&path, bytes) {
                    log::warn!("emoji cache write failed: {e}");
                }
            }
            Keeper::Memory(files) => {
                files.borrow_mut().insert(format!("emoji/{key}"), bytes.to_vec());
            }
        }
    }

    fn json<T: Serialize>(&self, name: &str, value: &T) {
        match self {
            // `store::save` itself writes nothing where the store doesn't
            // persist.
            Keeper::Store => store::save(name, value),
            Keeper::Memory(files) => match serde_json::to_vec(value) {
                Ok(bytes) => {
                    files.borrow_mut().insert(name.to_owned(), bytes);
                }
                Err(e) => log::warn!("{name} not kept: {e}"),
            },
        }
    }
}

/// Whether a copy keeps what it fetches: the live one where the store
/// persists.
fn keeps(live: bool, persists: bool) -> bool {
    live && persists
}

impl Teams {
    /// Whether this copy keeps what it fetches: the live copy, where the
    /// store persists; for a keeper in memory, a window judged as the live
    /// copy.
    pub fn keeps_fetched(&self) -> bool {
        match &self.m.read().media.keep {
            Keeper::Store => keeps(self.svc.live(), store::persists()),
            Keeper::Memory(_) => self.svc.live() || (!self.svc.online() && self.svc.offline_mode == Mode::Live),
        }
    }

    /// `pic`'s bytes as the service gave them, kept under the GPUI app's
    /// name for it when it keeps one (a lone emoji's still frame it
    /// doesn't, nor a link's or a video's picture).
    pub(super) fn keep_picture(&self, pic: &Pic, bytes: &[u8]) {
        let kept = matches!(pic, Pic::Avatar(_) | Pic::Message(_) | Pic::FullMessage(_) | Pic::Reaction(_) | Pic::CustomEmoji(_) | Pic::RecordingThumb(_));
        if !kept || !self.keeps_fetched() {
            return;
        }
        if let Some(name) = pic.cache_name() {
            if pic.is_public_emoji() {
                self.m.read().media.keep.emoji_image(&name, bytes);
            } else {
                self.m.read().media.keep.image(&name, bytes);
            }
        }
    }

    /// A lone emoji's animation, as the GPUI app keeps it: `gif`, the
    /// strip made a GIF on the canvas of the look it was made for.
    pub(super) fn keep_emoji_animation(&self, key: &str, dark: bool, gif: &[u8]) {
        if self.keeps_fetched() {
            self.m.read().media.keep.image(&emoji_animation_name(key, dark), gif);
        }
    }

    /// The JSON file `name` (`reaction-usage.json`, `emoji-catalog.json`,
    /// `custom-emoji.json`) holding `value`.
    pub(crate) fn keep_json<T: Serialize>(&self, name: &str, value: &T) {
        if self.keeps_fetched() {
            self.m.read().media.keep.json(name, value);
        }
    }
}

/// The name the GPUI app keeps emoji `key`'s animation under, made on a
/// dark canvas or a light one.
pub fn emoji_animation_name(key: &str, dark: bool) -> String {
    format!("emojianim-{key}-{}", if dark { "d" } else { "l" })
}

/// A Teams emoticon's strip (a tall PNG of stacked square frames) as the
/// GPUI app keeps it (its `emoji_strip_to_gif`): an animated GIF, a frame
/// per square at 40 ms, each matted onto `matte` (the canvas), as a GIF's
/// alpha is one bit and would fringe the soft edges.
pub fn emoji_strip_to_gif(strip: &[u8], matte: [u8; 3]) -> anyhow::Result<Vec<u8>> {
    use image::codecs::gif::{GifEncoder, Repeat};
    let img = image::load_from_memory(strip)?.to_rgba8();
    let (w, h) = img.dimensions();
    if w == 0 || h < w {
        anyhow::bail!("emoji strip has unexpected dimensions {w}x{h}");
    }
    let mut out = Vec::new();
    {
        let mut enc = GifEncoder::new_with_speed(&mut out, 10);
        enc.set_repeat(Repeat::Infinite)?;
        for i in 0..h / w {
            let sub = image::imageops::crop_imm(&img, 0, i * w, w, w).to_image();
            let mut frame = image::RgbaImage::from_pixel(w, w, image::Rgba([matte[0], matte[1], matte[2], 255]));
            image::imageops::overlay(&mut frame, &sub, 0, 0);
            enc.encode_frame(image::Frame::from_parts(frame, 0, 0, image::Delay::from_numer_denom_ms(40, 1)))?;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_live_copy_keeps_and_only_where_the_store_persists() {
        assert!(keeps(true, true));
        assert!(!keeps(true, false), "a read-only or TEAMS_NO_PERSIST live copy");
        assert!(!keeps(false, true), "an observer, or offline");
        assert!(!keeps(false, false));
    }

    #[test]
    fn the_live_copy_keeps_an_emoji_animation_under_the_gpui_apps_name() {
        let mut s = crate::testing::fixtures();
        s.m.write().media.keep = Keeper::memory();
        s.keep_emoji_animation("laugh", true, b"GIF89a");
        assert!(s.m.read().media.keep.kept("img/emojianim-laugh-d").is_none(), "an observer keeps nothing");
        s.svc.offline_mode = Mode::Live;
        s.keep_emoji_animation("laugh", false, b"GIF89a");
        assert_eq!(s.m.read().media.keep.kept("img/emojianim-laugh-l").as_deref(), Some(&b"GIF89a"[..]));
    }

    #[test]
    fn the_gpui_apps_kept_animation_plays_before_any_strip_is_asked_for() {
        let dir = std::env::temp_dir().join(format!("teams-rune-kept-anim-{}", std::process::id()));
        let written = std::fs::create_dir_all(&dir)
            .and_then(|_| std::fs::write(dir.join(teams_core::store::conv_key("emojianim-laugh-d")), crate::fixture_art::animated_gif("laugh", 40, 40, 4, 40)))
            .and_then(|_| std::fs::write(dir.join(teams_core::store::conv_key("emojianim-fire-d")), b"not a gif"));
        assert!(written.is_ok(), "{written:?}");
        let media = crate::media::Media::quiet(Some(dir.clone()), crate::media::Limits::DEFAULT);
        assert!(media.kept_emoji_animation("laugh", true).is_some(), "the dark canvas's");
        assert!(media.kept_emoji_animation("laugh", false).is_none(), "none kept for a light one");
        assert!(media.kept_emoji_animation("fire", true).is_none(), "only a GIF");
        let mut s = crate::testing::fixtures();
        s.m.write().media = media;
        let pic = crate::media::Pic::Emoji("laugh".to_owned());
        s.want_strip(&pic);
        s.m.read().media.wait_decoding();
        s.take_decoded_pictures();
        assert!(s.m.read().media.animation(&pic).is_some(), "its frames from the kept GIF, offline");
        let _cleanup = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_strip_becomes_the_gpui_apps_gif_on_its_canvas() {
        let mut strip = image::RgbaImage::new(4, 12);
        strip.put_pixel(0, 4, image::Rgba([10, 20, 30, 255]));
        let mut png = Vec::new();
        let written = image::DynamicImage::ImageRgba8(strip).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png);
        assert!(written.is_ok(), "{written:?}");
        let gif = emoji_strip_to_gif(&png, [1, 2, 3]);
        assert!(gif.as_ref().is_ok_and(|g| g.starts_with(b"GIF89a")), "{gif:?}");
        let frames = gif.ok().and_then(|g| {
            use image::AnimationDecoder;
            image::codecs::gif::GifDecoder::new(std::io::Cursor::new(g)).ok()?.into_frames().collect_frames().ok()
        });
        let frames = frames.unwrap_or_default();
        assert_eq!(frames.len(), 3, "a frame per square");
        // The second frame's corner, drawn; the rest of it the canvas (to
        // within what the GIF's palette makes of them).
        let near = |got: [u8; 4], want: [u8; 3]| got[..3].iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 8);
        let second = frames[1].buffer();
        assert!(near(second.get_pixel(0, 0).0, [10, 20, 30]), "{:?}", second.get_pixel(0, 0));
        assert!(near(second.get_pixel(3, 3).0, [1, 2, 3]), "{:?}", second.get_pixel(3, 3));
        assert_eq!(emoji_animation_name("laugh", true), "emojianim-laugh-d");
        assert!(emoji_strip_to_gif(b"not a png", [0, 0, 0]).is_err());
    }
}
