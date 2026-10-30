//! A message's picture over the whole window (the GPUI app's
//! `render_lightbox`): the full-size rendition once it comes, the inline
//! one until then, fitted into 92% of the window and never enlarged, on a
//! dark backdrop. The wheel (or a pinch) zooms about the pointer up to
//! twenty times the fit, a drag pans, a click on the picture toggles the
//! fit and twice it about the click, as the GPUI app's does (teams-model's
//! `ZoomPan`); a right click opens its menu, whose Copy image puts the
//! full size on the clipboard. It is the layer stack's `Layer::Lightbox`:
//! a press on the backdrop closes it, and Escape the topmost layer.

use rune::{Color, Cursor, Drag, El, Phase, PointerPress, SurfaceFit, Tx, col, el};
use teams_model::zoom::ZoomPan;

use super::{Pic, Region};
use crate::layers::Layer;
use crate::look::Look;
use crate::state::Teams;

/// How far the lightbox zooms past the fit (the GPUI app's 20x).
pub const MAX_ZOOM: f32 = 20.0;
/// What of the window a picture is fitted into.
const FIT: f32 = 0.92;

/// The picture open in the lightbox.
#[derive(Clone, Debug, PartialEq)]
pub struct Lightbox {
    /// Its AMS object id.
    pub oid: String,
    /// How it is zoomed and panned.
    pub view: ZoomPan,
    /// Where the press now held on the picture went down, in window points
    /// (a click toggles the zoom about it).
    pub pressed_at: (f32, f32),
}

/// A picture's menu (the GPUI app's `image_menu`): over the lightbox or a
/// message's picture, at the right click.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageMenu {
    pub oid: String,
    /// Where it opens, in window points.
    pub at: (f32, f32),
}

/// A picture `(iw, ih)` big fitted into a window `size` big, then zoomed:
/// its size, and its top left in window points with `view`'s pan.
pub fn placed(view: &ZoomPan, (iw, ih): (f32, f32), size: [f32; 2]) -> ((f32, f32), (f32, f32)) {
    let fit = (size[0] * FIT / iw).min(size[1] * FIT / ih).min(1.0);
    let scale = fit * view.zoom;
    let (w, h) = (iw * scale, ih * scale);
    ((w, h), ((size[0] - w) / 2.0 + view.pan.0, (size[1] - h) / 2.0 + view.pan.1))
}

impl Teams {
    /// Open message picture `oid` in the lightbox, fitted, asking for its
    /// full size.
    pub fn open_lightbox(&mut self, oid: &str) {
        let (inline, full) = (Pic::Message(oid.to_owned()), Pic::FullMessage(oid.to_owned()));
        self.want_picture(&full);
        self.m.media.show(Region::Lightbox, vec![inline, full]);
        self.ui.layers.lightbox = Some(Lightbox { oid: oid.to_owned(), view: ZoomPan::new(MAX_ZOOM), pressed_at: (0.0, 0.0) });
    }

    /// The lightbox closed (`Teams::close_layer`): its pictures may go.
    pub(crate) fn lightbox_closed(&mut self) {
        self.m.media.show(Region::Lightbox, Vec::new());
    }

    /// The picture's size as drawn from (the full size once it is here),
    /// or the GPUI app's guess before any is.
    fn lightbox_picture_size(&self, oid: &str) -> (f32, f32) {
        let media = &self.m.media;
        let picture = media.picture(&Pic::FullMessage(oid.to_owned())).or_else(|| media.picture(&Pic::Message(oid.to_owned())));
        match picture.map(|p| p.size()) {
            Some((w, h)) if w > 0.0 && h > 0.0 => (w, h),
            _ => (1280.0, 960.0),
        }
    }

    /// The wheel over the lightbox, `dy` points (positive away from the
    /// user), the pointer at `at` in a window `size` big: zoom about it.
    pub fn lightbox_wheel(&mut self, dy: f32, at: (f32, f32), size: [f32; 2]) {
        if let Some(lb) = self.ui.layers.lightbox.as_mut() {
            lb.view.wheel(dy, at, (0.0, 0.0), (size[0], size[1]));
        }
    }

    /// A pinch over the lightbox: zoom by `1 + delta` about `at`.
    pub fn lightbox_pinch(&mut self, delta: f32, at: (f32, f32), size: [f32; 2]) {
        if let Some(lb) = self.ui.layers.lightbox.as_mut() {
            let zoom = lb.view.zoom * (1.0 + delta);
            lb.view.set_zoom(zoom, Some(at), (0.0, 0.0), (size[0], size[1]));
        }
    }

    /// A drag on the picture: it follows the pointer; a press that doesn't
    /// move is a click. `origin` is the picture's top left as drawn.
    fn lightbox_drag(&mut self, d: &Drag, origin: (f32, f32)) {
        let Some(lb) = self.ui.layers.lightbox.as_mut() else { return };
        match d.phase {
            Phase::Down => {
                lb.pressed_at = (origin.0 + d.x, origin.1 + d.y);
                lb.view.begin_drag((0.0, 0.0));
            }
            Phase::Move => {
                lb.view.drag_to((d.dx, d.dy));
            }
            Phase::Up => lb.view.end_drag(),
        }
    }

    /// A click on the picture: the fit, or twice it about the click; a
    /// drag that ends there is a pan, not a click.
    fn lightbox_click(&mut self, size: [f32; 2]) {
        let Some(lb) = self.ui.layers.lightbox.as_mut() else { return };
        lb.view.end_drag();
        if !lb.view.dragged {
            lb.view.toggle(lb.pressed_at, (0.0, 0.0), (size[0], size[1]));
        }
        lb.view.dragged = false;
    }

    /// Open the menu of message picture `oid` at `at`.
    pub fn open_image_menu(&mut self, oid: &str, at: (f32, f32)) {
        self.close_layer(Layer::ReactionPicker);
        self.close_layer(Layer::MsgMenu);
        self.ui.layers.image_menu = Some(ImageMenu { oid: oid.to_owned(), at });
    }

    /// Copy message picture `oid` at its full size: from the GPUI app's
    /// cache when it holds it, else the service's (the inline one when
    /// there is no full size), made PNG off this thread; the poll puts it
    /// on the clipboard (`Teams::play_media`).
    pub fn copy_image(&mut self, oid: &str) {
        let (full, inline) = (Pic::FullMessage(oid.to_owned()), Pic::Message(oid.to_owned()));
        if let Some(bytes) = self.m.media.cached_bytes(&full) {
            self.m.media.make_png(oid, true, bytes);
            return;
        }
        let id = oid.to_owned();
        let asked = self.svc.spawn(
            move |client| async move {
                match client.fetch_object_image_fullsize(&id).await? {
                    Some(bytes) => Ok((bytes, true)),
                    None => client.fetch_object_image(&id).await?.map(|b| (b, false)).ok_or_else(|| anyhow::anyhow!("the service has no picture for it")),
                }
            },
            {
                let oid = oid.to_owned();
                move |s: &mut Teams, result: anyhow::Result<(Vec<u8>, bool)>, _| s.on_image_for_copy(&oid, result.map_err(|e| format!("{e:#}")))
            },
        );
        if asked {
            self.notify("Fetching the full-size image…");
        } else if let Some(bytes) = self.m.media.cached_bytes(&inline) {
            self.m.media.make_png(oid, false, bytes);
        } else {
            self.notify("Couldn't copy the image: it isn't loaded, and this window is offline.");
        }
    }

    /// The service's picture for a copy of `oid` (and whether it is the
    /// full size): made PNG off this thread.
    pub fn on_image_for_copy(&mut self, oid: &str, result: Result<(Vec<u8>, bool), String>) -> bool {
        match result {
            Ok((bytes, full)) => {
                self.m.media.make_png(oid, full, bytes);
                false
            }
            Err(why) => {
                self.notify(format!("Couldn't copy the image: {why}"));
                true
            }
        }
    }

    /// A PNG made for Copy image: on the clipboard, and the toast says so.
    pub(crate) fn on_png_for_copy(&mut self, full: bool, result: Result<Vec<u8>, String>, tx: &mut Tx) {
        let image = result.and_then(|png| rune::clipboard::ClipboardImage::from_png(png).ok_or_else(|| "the picture is too large for the clipboard".to_owned()));
        match image {
            Ok(image) => {
                tx.copy_rich(rune::clipboard::ClipboardContent::new("").with_image(image));
                self.notify(if full { "Image copied" } else { "Image copied at preview size; there is no full-size rendition" });
            }
            Err(why) => self.notify(format!("Couldn't copy the image: {why}")),
        }
    }
}

/// The lightbox over a window `size` points large, while one is open.
pub fn view(s: &Teams, size: [f32; 2]) -> Option<El> {
    let open = s.ui.layers.lightbox.as_ref()?;
    let media = &s.m.media;
    let picture = media.picture(&Pic::FullMessage(open.oid.clone())).or_else(|| media.picture(&Pic::Message(open.oid.clone())));
    let mut backdrop = col()
        .key("lightbox")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(Color { r: 0.0, g: 0.0, b: 0.0, a: 0.75 })
        .clip_rounded(0.0)
        // rune hands Escape to the active modal: the topmost layer closes,
        // which is this one unless one is open over it.
        .modal(false, Teams::dismiss_top_layer)
        .on_press(|s: &mut Teams| s.close_layer(Layer::Lightbox))
        .on_wheel(move |s: &mut Teams, e, tx| {
            s.lightbox_wheel(e.dy, (e.x, e.y), size);
            tx.instant();
            true
        })
        .on_magnify(move |s: &mut Teams, e, tx| {
            s.lightbox_pinch(e.delta, (e.x, e.y), size);
            tx.instant();
            true
        });
    if open.view.dragging() {
        backdrop = backdrop.cursor(Cursor::Grabbing);
    }
    if let Some(picture) = picture {
        let ((w, h), (left, top)) = placed(&open.view, s.lightbox_picture_size(&open.oid), size);
        let cursor = if open.view.dragging() {
            Cursor::Grabbing
        } else if open.view.zoomed() {
            Cursor::Grab
        } else {
            Cursor::Pointer
        };
        let oid = open.oid.clone();
        let image = el()
            .key("lightbox-img")
            .role("image")
            .size(w, h)
            .pin(Some(left), Some(top), None, None)
            .radius(6.0)
            .cursor(cursor)
            .pixels_fit(picture.pixels(), SurfaceFit::Fit)
            .on_drag(move |s: &mut Teams, d: &mut Drag, tx: &mut Tx| {
                s.lightbox_drag(d, (left, top));
                tx.instant();
            })
            .on_press_tx(move |s: &mut Teams, tx| {
                s.lightbox_click(size);
                tx.instant();
            })
            .on_secondary_press(move |s: &mut Teams, p: PointerPress, _| s.open_image_menu(&oid, (p.x, p.y)));
        backdrop = backdrop.child(image);
    }
    Some(backdrop.children(crate::notice::view(s, 12.0)))
}

/// A picture's menu, while open: Copy image.
pub fn menu_view(s: &Teams, size: [f32; 2]) -> Option<El> {
    let open = s.ui.layers.image_menu.as_ref()?;
    let t = Look::current();
    let oid = open.oid.clone();
    let copy = crate::float::menu_row("image-menu-copy", "Copy image", &t).on_press_tx(move |s: &mut Teams, tx| {
        tx.instant();
        s.close_layer(Layer::ImageMenu);
        s.copy_image(&oid);
    });
    // At the click, kept inside the window.
    const W: f32 = 150.0;
    const H: f32 = 36.0;
    let x = open.at.0.min(size[0] - W - 8.0).max(8.0);
    let y = open.at.1.min(size[1] - H - 8.0).max(8.0);
    let menu = crate::float::menu_panel(&t).key("image-menu").min_w(W).pin(Some(x), Some(y), None, None).child(copy);
    Some(crate::float::popover("image-menu-scrim", Layer::ImageMenu, menu))
}
