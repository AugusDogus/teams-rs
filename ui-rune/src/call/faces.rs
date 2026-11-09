//! A call's reaction faces, animated as the official client's are (the
//! GPUI app's `call_reaction_face` and `fetch_call_reaction_anims`): each
//! reaction's CDN strip, its 50 pixel frames for the React picker's 24
//! point faces and its 100 pixel ones for the 56 point float over the
//! stage (sharp at twice the scale), wanted as the picker opens, read
//! from the cache else fetched (public, no token), and kept in the cache
//! by the live copy only (`store::persists`); a face is drawn still (the
//! reaction's art, or its glyph) until its strip is in. They play while
//! the picker shows or the reaction floats.

use rune::{El, SurfaceFit, el};
use teams_model::call::CALL_REACTIONS;

use crate::media::{Pic, Region};
use crate::state::Teams;

/// The picker's faces and the float's.
pub const PICKER_FACE: f32 = 24.0;
pub const FLOAT_FACE: f32 = 56.0;

/// The strip's frames, in pixels, for a face `size` points across.
fn strip_px(size: f32) -> u32 {
    if size <= 25.0 { 50 } else { 100 }
}

/// Reaction `name`'s strip for a face `size` points across.
pub fn pic(name: &str, size: f32) -> Pic {
    Pic::CallReaction(name.to_owned(), strip_px(size))
}

/// Where reaction `name`'s strip of `px` pixel frames is on the CDN.
pub fn strip_url(name: &str, px: u32) -> String {
    teams_model::html::emoticon_asset_url(&teams_model::emoji::reaction_art_key(name), &format!("{px}_anim_f"))
}

/// Reaction `name`'s face, `size` points across: its strip playing once
/// it is in, else still.
pub fn face(s: &Teams, name: &str, size: f32) -> El {
    let m = s.m.read();
    match m.media.animation(&pic(name, size)) {
        Some(frames) => el().role("image").label(name).size(size, size).pixels_fit(&frames, SurfaceFit::Fit),
        None => crate::reactions::chips::face(name, size, &m.emoji, &m.media),
    }
}

impl Teams {
    /// The React picker opened: every reaction's strips are wanted, for
    /// its faces and for the float, once each, and the still face each is
    /// until its strip plays (the classic six's bundled, as the GPUI app's
    /// `reaction_face` has them from the start).
    pub fn want_call_reaction_faces(&mut self) {
        for name in CALL_REACTIONS {
            self.want_picture(&crate::reactions::reaction_pic(name));
        }
        for size in [PICKER_FACE, FLOAT_FACE] {
            for name in CALL_REACTIONS {
                let pic = pic(name, size);
                if self.m.write().media.anims.want_strip(&pic) {
                    self.load_call_strip(pic);
                }
            }
        }
        self.sync_call_reaction_faces();
    }

    /// A strip from the cache, else from the CDN (kept in the cache by the
    /// live copy); offline nothing goes out, and it stays still.
    fn load_call_strip(&mut self, pic: Pic) {
        let cached = self.m.read().media.cached_bytes(&pic);
        if let Some(bytes) = cached {
            return self.m.write().media.strip_fetched(&pic, Ok(bytes));
        }
        let Pic::CallReaction(name, px) = &pic else { return };
        let url = strip_url(name, *px);
        let keep = (self.svc.live() && teams_core::store::persists()).then(|| pic.cache_name()).flatten();
        self.svc.spawn(
            move |client| async move { client.fetch_public(&url).await },
            move |s: &mut Teams, result, _| {
                if let (Ok(bytes), Some(name)) = (&result, &keep) {
                    teams_core::store::save_image(name, bytes);
                }
                s.m.write().media.strip_fetched(&pic, result.map_err(|e| format!("{e:#}")));
                false
            },
        );
    }

    /// The faces that play: the picker's while it is open, the floating
    /// reaction's while it floats.
    pub(crate) fn sync_call_reaction_faces(&mut self) {
        let mut playing = Vec::new();
        {
            let m = self.m.read();
            if m.call.ui.popover.as_ref().is_some_and(|p| p.kind() == "reactions") {
                playing.extend(CALL_REACTIONS.iter().map(|name| pic(name, PICKER_FACE)));
            }
            if let Some((name, _)) = m.call.call.as_ref().and_then(|c| c.reaction.as_ref()) {
                playing.push(pic(name, FLOAT_FACE));
            }
        }
        self.m.write().media.show_animations(Region::CallReactions, playing);
    }
}
