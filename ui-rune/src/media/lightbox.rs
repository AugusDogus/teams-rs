//! A message's picture over the whole window (the GPUI app's
//! `render_lightbox`): the full-size rendition once it comes, the inline
//! one until then, fitted into 92% of the window and never enlarged, on a
//! dark backdrop. A press on the backdrop or Escape closes it. Zoom and
//! pan come later.

use rune::{Color, El, SurfaceFit, col, el};

use super::{Pic, Region};
use crate::state::Teams;

/// The picture open in the lightbox.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lightbox {
    /// Its AMS object id.
    pub oid: String,
}

impl Teams {
    /// Open message picture `oid` in the lightbox, asking for its full
    /// size.
    pub fn open_lightbox(&mut self, oid: &str) {
        let (inline, full) = (Pic::Message(oid.to_owned()), Pic::FullMessage(oid.to_owned()));
        self.want_picture(&full);
        self.m.media.show(Region::Lightbox, vec![inline, full]);
        self.ui.lightbox = Some(Lightbox { oid: oid.to_owned() });
    }

    pub fn close_lightbox(&mut self) {
        self.ui.lightbox = None;
        self.m.media.show(Region::Lightbox, Vec::new());
    }
}

/// The lightbox over a window `size` points large, while one is open.
pub fn view(s: &Teams, size: [f32; 2]) -> Option<El> {
    let open = s.ui.lightbox.as_ref()?;
    let media = &s.m.media;
    let picture = media.picture(&Pic::FullMessage(open.oid.clone())).or_else(|| media.picture(&Pic::Message(open.oid.clone())));
    let backdrop = col()
        .key("lightbox")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(Color { r: 0.0, g: 0.0, b: 0.0, a: 0.75 })
        .center()
        .modal(false, |s: &mut Teams| s.close_lightbox())
        .on_press(|s: &mut Teams| s.close_lightbox());
    let Some(picture) = picture else { return Some(backdrop) };
    let (iw, ih) = match picture.size() {
        (w, h) if w > 0.0 && h > 0.0 => (w, h),
        _ => (1280.0, 960.0),
    };
    let fit = (size[0] * 0.92 / iw).min(size[1] * 0.92 / ih).min(1.0);
    let image = el()
        .key("lightbox-img")
        .role("image")
        .size(iw * fit, ih * fit)
        .radius(6.0)
        .pixels_fit(picture.pixels(), SurfaceFit::Fit)
        // A press on the picture is its own (zoom, later), not the
        // backdrop's close.
        .on_press(|_: &mut Teams| {});
    Some(backdrop.child(image))
}
