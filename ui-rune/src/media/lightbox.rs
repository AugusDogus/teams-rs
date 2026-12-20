//! A message's picture over the whole window (the GPUI app's
//! `render_lightbox`): the full-size rendition once it comes, the inline
//! one until then (a picture shared as a file: the file), fitted into 92%
//! of the window and never enlarged, on a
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
use crate::state::{Pane, Teams};

/// How far the lightbox zooms past the fit (the GPUI app's 20x).
pub const MAX_ZOOM: f32 = 20.0;
/// What of the window a picture is fitted into.
const FIT: f32 = 0.92;

/// What the lightbox, and a picture's menu, are for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Viewed {
    /// A message's picture, by its AMS object id: its full size asked for.
    Message(String),
    /// A picture shared as a file, by its link (the GPUI app's
    /// `file:<url>`).
    File(String),
    /// Local composer bytes. The thumbnail key is not an AMS object id.
    Staged { pane: Pane, id: String },
    /// A linked picture already decoded for an edit.
    Remote(String),
}

impl Viewed {
    /// What is drawn, best first: the full size, then the inline one.
    fn pics(&self) -> Vec<Pic> {
        match self {
            Viewed::Message(oid) => vec![Pic::FullMessage(oid.clone()), Pic::Message(oid.clone())],
            Viewed::File(url) => vec![Pic::SharedFile(url.clone())],
            Viewed::Staged { id, .. } => vec![Pic::Message(id.clone())],
            Viewed::Remote(url) => vec![Pic::Remote(url.clone())],
        }
    }

    /// The picture to draw, the best there is.
    fn picture(&self, media: &super::Media) -> Option<super::Picture> {
        self.pics().iter().find_map(|p| media.picture(p))
    }
}

/// The picture open in the lightbox.
#[derive(Clone, Debug, PartialEq)]
pub struct Lightbox {
    pub of: Viewed,
    /// How it is zoomed and panned.
    pub view: ZoomPan,
    /// Where the press now held on the picture went down, in window points
    /// (a click toggles the zoom about it).
    pub pressed_at: (f32, f32),
}

impl Lightbox {
    /// A message picture's object id, when it shows one.
    pub fn oid(&self) -> Option<&str> {
        match &self.of {
            Viewed::Message(oid) => Some(oid),
            Viewed::File(_) | Viewed::Staged { .. } | Viewed::Remote(_) => None,
        }
    }
}

/// A picture's menu (the GPUI app's `image_menu`): over the lightbox or a
/// message's picture, at the right click.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageMenu {
    pub of: Viewed,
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
        self.open_lightbox_on(Viewed::Message(oid.to_owned()));
    }

    /// Open `viewed` in the lightbox, fitted, asking for what it draws.
    pub fn open_lightbox_on(&mut self, viewed: Viewed) {
        let pics = viewed.pics();
        if matches!(viewed, Viewed::Message(_) | Viewed::File(_)) {
            for pic in &pics {
                self.want_picture(pic);
            }
        }
        self.m.write().media.show(Region::Lightbox, pics);
        self.ui.layers.lightbox = Some(Lightbox { of: viewed, view: ZoomPan::new(MAX_ZOOM), pressed_at: (0.0, 0.0) });
    }

    /// The lightbox closed (`Teams::close_layer`): its pictures may go.
    pub(crate) fn lightbox_closed(&mut self) {
        self.m.write().media.show(Region::Lightbox, Vec::new());
    }

    /// The picture's size as drawn from (the full size once it is here),
    /// or the GPUI app's guess before any is.
    fn lightbox_picture_size(&self, viewed: &Viewed) -> (f32, f32) {
        match viewed.picture(&self.m.read().media).map(|p| p.size()) {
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
        self.open_image_menu_on(Viewed::Message(oid.to_owned()), at);
    }

    /// Open the menu of `viewed` at `at`.
    pub fn open_image_menu_on(&mut self, viewed: Viewed, at: (f32, f32)) {
        self.close_layer(Layer::ReactionPicker);
        self.close_layer(Layer::MsgMenu);
        self.ui.layers.image_menu = Some(ImageMenu { of: viewed, at });
    }

    /// Copy `viewed`: a message's picture as [`Teams::copy_image`] does, a
    /// picture shared as a file fetched again (the pictures keep it
    /// decoded only), up to its cap.
    pub fn copy_viewed(&mut self, viewed: &Viewed) {
        let url = match viewed {
            Viewed::Message(oid) => return self.copy_image(oid),
            Viewed::File(url) => url.clone(),
            Viewed::Staged { pane, id } => {
                let images = &self.composer(*pane).staged.images;
                if let Some(image) = images.iter().find(|image| image.id == *id) {
                    self.copy_picture_bytes(id, true, image.bytes.to_vec());
                } else {
                    self.notify("The attachment is no longer in the draft.");
                }
                return;
            }
            Viewed::Remote(_) => return,
        };
        let key = url.clone();
        let asked = self.svc.spawn(
            move |client| async move {
                match client.share_file(&url, teams_model::preview::PreviewKind::Image.cap()).await? {
                    (_, Some(bytes)) => Ok(bytes),
                    (_, None) => Err(anyhow::anyhow!("it is too big to copy here")),
                }
            },
            move |s: &mut Teams, result: anyhow::Result<Vec<u8>>, _| s.on_image_for_copy(&key, result.map(|bytes| (bytes, true)).map_err(|e| format!("{e:#}"))),
        );
        if asked {
            self.notify("Fetching the image…");
        } else {
            self.notify("Couldn't copy the image: this window is offline.");
        }
    }

    /// Copy message picture `oid` at its full size: from the GPUI app's
    /// cache when it holds it, else the service's (the inline one when
    /// there is no full size), on the clipboard as it is on Wayland, else
    /// made PNG off this thread and put there by the poll
    /// (`Teams::copy_picture_bytes`, `Teams::play_media`).
    pub fn copy_image(&mut self, oid: &str) {
        let (full, inline) = (Pic::FullMessage(oid.to_owned()), Pic::Message(oid.to_owned()));
        let cached = self.m.read().media.cached_bytes(&full);
        if let Some(bytes) = cached {
            self.copy_picture_bytes(oid, true, bytes);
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
        } else if let Some(bytes) = { self.m.read().media.cached_bytes(&inline) } {
            self.copy_picture_bytes(oid, false, bytes);
        } else {
            self.notify("Couldn't copy the image: it isn't loaded, and this window is offline.");
        }
    }

    /// The service's picture for a copy of `oid` (and whether it is the
    /// full size): on the clipboard as [`Teams::copy_image`] puts it.
    pub fn on_image_for_copy(&mut self, oid: &str, result: Result<(Vec<u8>, bool), String>) -> bool {
        match result {
            Ok((bytes, full)) => {
                self.copy_picture_bytes(oid, full, bytes);
                false
            }
            Err(why) => {
                self.notify_private(format!("Couldn't copy the image: {why}"), "Could not copy the image. Try again.");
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
            Err(why) => self.notify_private(format!("Couldn't copy the image: {why}"), "Could not copy the image. Try again."),
        }
    }
}

/// The lightbox over a window `size` points large, while one is open.
pub fn view(s: &Teams, size: [f32; 2]) -> Option<El> {
    let open = s.ui.layers.lightbox.as_ref()?;
    let picture = open.of.picture(&s.m.read().media);
    // It arrives as the kit's dialogs do: the dark and the picture fade in
    // on the overlay spring, with no rise; it goes at once, as every exit
    // (rune hands Escape to its modal with no commit to make instant).
    let k = &Look::current().kit;
    let mut backdrop = col()
        .key("lightbox")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .transition(rune::Transition::opacity().springs(rune::SpringPair::new(k.motion.overlay, rune::Spring::NONE)))
        .fill(Color { r: 0.0, g: 0.0, b: 0.0, a: 0.75 })
        .clip_rounded(0.0)
        // rune hands Escape to the active modal: the topmost layer closes,
        // which is this one unless one is open over it.
        .modal(false, Teams::dismiss_top_layer)
        .on_press(|s: &mut Teams, tx: &mut Tx| {
            tx.instant();
            s.close_layer(Layer::Lightbox);
        })
        .cursor(rune::Cursor::Default)
        .on_wheel(move |s: &mut Teams, e, tx| {
            s.lightbox_wheel(crate::zoom::wheel_dy(&e), (e.x, e.y), size);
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
        let ((w, h), (left, top)) = placed(&open.view, s.lightbox_picture_size(&open.of), size);
        let cursor = if open.view.dragging() {
            Cursor::Grabbing
        } else if open.view.zoomed() {
            Cursor::Grab
        } else {
            Cursor::Pointer
        };
        let viewed = open.of.clone();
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
            .on_press(move |s: &mut Teams, tx: &mut rune::Tx| {
                s.lightbox_click(size);
                tx.instant();
            });
        let image = if matches!(viewed, Viewed::Remote(_)) {
            image
        } else {
            image.on_secondary_press(move |s: &mut Teams, p: PointerPress, tx: &mut Tx| {
                s.open_image_menu_on(viewed.clone(), (p.x, p.y));
                // The lightbox is itself a modal. Give its nested menu focus without a pointer focus ring.
                tx.focus("image-menu", false);
            })
        };
        backdrop = backdrop.child(image);
    }
    Some(backdrop.children(menu_view(s, size)).children(crate::notice::view(s, 12.0)))
}

/// A picture's menu, while open: Copy image, rune_kit's Menu
/// (`menus::kit_menu`, keyed `image`: its surface `image-menu`) at the
/// click, kept inside the window.
pub fn menu_view(s: &Teams, size: [f32; 2]) -> Option<El> {
    let open = s.ui.layers.image_menu.as_ref()?;
    let t = Look::current();
    let viewed = open.of.clone();
    let copy = rune_kit::MenuItem::new("Copy image").icon(t.kit.glyph.copy).on_select_tx(move |s: &mut Teams, tx: &mut rune::Tx| {
        tx.instant();
        s.close_layer(Layer::ImageMenu);
        s.copy_viewed(&viewed);
    });
    const W: f32 = 150.0;
    const H: f32 = 32.0;
    let x = open.at.0.min(size[0] - W - 8.0).max(8.0);
    let y = open.at.1.min(size[1] - H - 8.0).max(8.0);
    Some(crate::menus::kit_menu("image", crate::menus::Place::At(x, y), |s: &mut Teams| s.close_layer(Layer::ImageMenu), |menu| menu.min_width(W).item(copy)))
}
