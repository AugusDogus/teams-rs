//! Keeping things with you on camera: a microphone in front of you, say,
//! which the background takes for the room. "Keep an object" turns a
//! camera preview into a picker: the camera's picture as it is (the room
//! unblurred, shown here and sent nowhere), each thing found in it
//! outlined, the one under the pointer filled in. A click keeps it with
//! you, a click on a kept one lets it go, and a click where nothing is
//! outlined outlines what is there. The background stays on throughout
//! for anyone on a call. The official client has nothing like it; the
//! finding and following is `crate::call::background`'s (`keep.rs` there).

use std::sync::Arc;

use gpui::{div, px, AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, StatefulInteractiveElement as _, Styled as _, StyledImage as _};

use super::AppRoot;
use crate::call::background::{keep_clear, keep_close, keep_fetched, keep_look, keep_looked, keep_pick, keep_pick_at, keep_state, Background, KeepStatus, Look, KEPT_MOST};
use crate::theme::Theme;

/// The picker's pictures are this wide at most: a preview is smaller.
const WIDE: usize = 640;
/// No thing at a pixel.
const NONE: u16 = u16::MAX;

/// Where a click at (`x`, `y`) of a box `bw` by `bh` falls in a picture of
/// `fw` by `fh` drawn to cover the box (scaled to fill it, centred, its
/// overhang cut off): across and down the picture, each 0..1.
fn in_picture((x, y): (f32, f32), (bw, bh): (f32, f32), (fw, fh): (f32, f32)) -> Option<(f32, f32)> {
    if bw <= 0. || bh <= 0. || fw <= 0. || fh <= 0. {
        return None;
    }
    let scale = (bw / fw).max(bh / fh);
    let (shown_w, shown_h) = (fw * scale, fh * scale);
    let at = ((x + (shown_w - bw) / 2.) / shown_w, (y + (shown_h - bh) / 2.) / shown_h);
    ((0. ..=1.).contains(&at.0) && (0. ..=1.).contains(&at.1)).then_some(at)
}

/// A thing's alpha (`side` by `side`, laid over the whole picture) as the
/// pixels of a `w` by `h` picture it covers.
fn covered(alpha: &[f32], side: usize, w: usize, h: usize) -> Vec<bool> {
    let at = |fx: f32, fy: f32| {
        let (fx, fy) = (fx.clamp(0., (side - 1) as f32), fy.clamp(0., (side - 1) as f32));
        let (x, tx, y, ty) = (fx as usize, fx.fract(), fy as usize, fy.fract());
        let (nx, ny) = ((x + 1).min(side - 1), (y + 1).min(side - 1));
        let top = alpha[y * side + x] * (1. - tx) + alpha[y * side + nx] * tx;
        let bottom = alpha[ny * side + x] * (1. - tx) + alpha[ny * side + nx] * tx;
        top * (1. - ty) + bottom * ty
    };
    let mut inside = Vec::with_capacity(w * h);
    for y in 0..h {
        let fy = (y as f32 + 0.5) * side as f32 / h as f32 - 0.5;
        inside.extend((0..w).map(|x| at((x as f32 + 0.5) * side as f32 / w as f32 - 0.5, fy) >= 0.5));
    }
    inside
}

/// Which thing each pixel is: where things overlap, the smallest (a part
/// can be reached though the whole it is part of covers it too).
fn owners(things: &[Vec<bool>], pixels: usize) -> Vec<u16> {
    let mut by_size: Vec<(usize, usize)> = things.iter().enumerate().map(|(n, inside)| (inside.iter().filter(|i| **i).count(), n)).collect();
    by_size.sort_unstable_by(|a, b| b.cmp(a));
    let mut owner = vec![NONE; pixels];
    for (_, n) in by_size {
        for (slot, inside) in owner.iter_mut().zip(&things[n]) {
            if *inside {
                *slot = n as u16;
            }
        }
    }
    owner
}

/// A colour as the four bytes of a picture's pixel (blue first), at `alpha`.
fn pixel(colour: gpui::Hsla, alpha: f32) -> [u8; 4] {
    let c = gpui::Rgba::from(colour);
    let byte = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    [byte(c.b), byte(c.g), byte(c.r), byte(alpha)]
}

/// The things' outlines over a clear `w` by `h` picture: a line two pixels
/// wide along each edge, dark beside it so it shows on a light wall too,
/// and a kept thing tinted whole.
fn outlines(things: &[(&[bool], bool)], w: usize, h: usize, line: [u8; 4], kept: [u8; 4], tint: [u8; 4]) -> Vec<u8> {
    let mut out = vec![0u8; w * h * 4];
    let put = |out: &mut [u8], p: usize, colour: [u8; 4]| out[p * 4..p * 4 + 4].copy_from_slice(&colour);
    for (inside, is_kept) in things {
        if *is_kept {
            for (p, _) in inside.iter().enumerate().filter(|(_, i)| **i) {
                put(&mut out, p, tint);
            }
        }
    }
    let mut edge = vec![false; w * h];
    for (inside, is_kept) in things {
        let colour = if *is_kept { kept } else { line };
        for y in 0..h {
            for x in 0..w {
                let p = y * w + x;
                let across = x + 1 < w && inside[p] != inside[p + 1];
                let down = y + 1 < h && inside[p] != inside[p + w];
                for q in [(across || down).then_some(p), across.then_some(p + 1), down.then_some(p + w)].into_iter().flatten() {
                    put(&mut out, q, colour);
                    edge[q] = true;
                }
            }
        }
    }
    for y in 0..h {
        for x in 0..w {
            let p = y * w + x;
            let beside = (x > 0 && edge[p - 1]) || (x + 1 < w && edge[p + 1]) || (y > 0 && edge[p - w]) || (y + 1 < h && edge[p + w]);
            if !edge[p] && beside {
                put(&mut out, p, [0, 0, 0, 110]);
            }
        }
    }
    out
}

fn picture(pixels: Vec<u8>, w: usize, h: usize) -> Option<Arc<gpui::RenderImage>> {
    Some(Arc::new(gpui::RenderImage::new(vec![image::Frame::new(image::RgbaImage::from_raw(w as u32, h as u32, pixels)?)])))
}

/// The picker's pictures for one state of a look.
pub(in crate::ui) struct KeepView {
    scene: u64,
    number: u64,
    w: usize,
    h: usize,
    still: Arc<gpui::RenderImage>,
    lines: Arc<gpui::RenderImage>,
    inside: Vec<Vec<bool>>,
    kept: Vec<bool>,
    owner: Vec<u16>,
    /// The thing under the pointer, filled in.
    fill: Option<(usize, Arc<gpui::RenderImage>)>,
}

impl KeepView {
    /// The thing at a point of the picture (each 0..1).
    fn thing_at(&self, (x, y): (f32, f32)) -> Option<usize> {
        let p = ((y * self.h as f32) as usize).min(self.h - 1) * self.w + ((x * self.w as f32) as usize).min(self.w - 1);
        Some(self.owner[p]).filter(|n| *n != NONE).map(usize::from)
    }
}

impl AppRoot {
    /// Whether keeping is offered: a background is on, and the tracker
    /// that follows what is picked has its weights on this machine.
    pub(in crate::ui) fn keep_offered(&self) -> bool {
        self.prefs.camera_background != Background::Off && keep_fetched()
    }

    /// How many things are kept.
    pub(in crate::ui) fn keep_count(&self) -> usize {
        keep_state().0
    }

    /// What the button that opens the picker says.
    pub(in crate::ui) fn keep_label(&self) -> &'static str {
        match (self.keep_picking, self.keep_count()) {
            (true, _) => "Done",
            (false, 0) => "Keep an object",
            (false, _) => "Keep more",
        }
    }

    /// Open the picker over the camera preview that is showing, or close it.
    pub(in crate::ui) fn keep_toggle(&mut self, cx: &mut Context<Self>) {
        if self.keep_picking {
            self.keep_stop();
        } else {
            self.keep_picking = true;
            keep_look();
        }
        cx.notify();
    }

    /// Close the picker: its picture of the room as it is goes with it.
    pub(in crate::ui) fn keep_stop(&mut self) {
        if !std::mem::take(&mut self.keep_picking) {
            return;
        }
        keep_close();
        self.keep_hover = None;
        if let Some(view) = self.keep_view.take() {
            self.retired_images.extend([view.still, view.lines].into_iter().chain(view.fill.map(|(_, fill)| fill)));
        }
    }

    pub(in crate::ui) fn keep_forget(&mut self, cx: &mut Context<Self>) {
        keep_clear();
        cx.notify();
    }

    /// The picker's pictures brought up to `look`.
    fn keep_view_for(&mut self, look: &Look, t: Theme) {
        if self.keep_view.as_ref().is_some_and(|view| view.number == look.number) {
            return;
        }
        let w = WIDE.min(look.width).max(1);
        let h = (w * look.height / look.width.max(1)).max(1);
        // The picture itself only when it is a new one.
        let still = match self.keep_view.as_ref().filter(|view| view.scene == look.scene && (view.w, view.h) == (w, h)) {
            Some(view) => Some(view.still.clone()),
            None => image::RgbImage::from_raw(look.width as u32, look.height as u32, look.rgb.to_vec()).and_then(|rgb| {
                let small = image::imageops::resize(&rgb, w as u32, h as u32, image::imageops::FilterType::Triangle);
                picture(small.pixels().flat_map(|p| [p[2], p[1], p[0], 255]).collect(), w, h)
            }),
        };
        let inside: Vec<Vec<bool>> = look.things.iter().map(|thing| covered(&thing.alpha, look.side, w, h)).collect();
        let kept: Vec<bool> = look.things.iter().map(|thing| thing.kept).collect();
        let things: Vec<(&[bool], bool)> = inside.iter().map(Vec::as_slice).zip(kept.iter().copied()).collect();
        let lines = picture(outlines(&things, w, h, pixel(gpui::white(), 0.92), pixel(t.accent, 1.), pixel(t.accent, 0.3)), w, h);
        let (Some(still), Some(lines)) = (still, lines) else { return };
        let owner = owners(&inside, w * h);
        if let Some(old) = self.keep_view.replace(KeepView { scene: look.scene, number: look.number, w, h, still: still.clone(), lines, inside, kept, owner, fill: None }) {
            self.retired_images.extend([old.lines].into_iter().chain(old.fill.map(|(_, fill)| fill)).chain((!Arc::ptr_eq(&old.still, &still)).then_some(old.still)));
        }
    }

    /// The thing under the pointer filled in: made when the pointer comes
    /// onto it.
    fn keep_fill(&mut self, t: Theme) -> Option<Arc<gpui::RenderImage>> {
        let hover = self.keep_hover;
        let view = self.keep_view.as_mut()?;
        let n = hover.filter(|n| *n < view.inside.len())?;
        if let Some((_, fill)) = view.fill.as_ref().filter(|(of, _)| *of == n) {
            return Some(fill.clone());
        }
        // A kept thing under the pointer is about to be let go.
        let colour = if view.kept[n] { pixel(t.danger, 0.45) } else { pixel(t.accent, 0.5) };
        let pixels = view.inside[n].iter().flat_map(|inside| if *inside { colour } else { [0; 4] }).collect();
        let fill = picture(pixels, view.w, view.h)?;
        if let Some((_, old)) = view.fill.replace((n, fill.clone())) {
            self.retired_images.push(old);
        }
        Some(fill)
    }

    /// What lies over a camera preview's picture: while the picker is
    /// open, the picker; otherwise a word when what is kept is not in the
    /// picture.
    pub(in crate::ui) fn keep_layer(&mut self, t: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pill = |text: &'static str, colour: gpui::Hsla| div().absolute().top(px(8.)).right(px(8.)).px(px(8.)).py(px(3.)).rounded(px(6.)).bg(gpui::black().opacity(0.7)).text_size(px(11.)).text_color(colour).child(text);
        if !self.keep_picking {
            let (count, status) = keep_state();
            let (text, colour) = match status {
                _ if count == 0 || !self.keep_offered() => return None,
                KeepStatus::Loading | KeepStatus::Looking => ("Finding what you kept…", gpui::white()),
                KeepStatus::Lost => ("What you kept isn't in view", gpui::white()),
                KeepStatus::Failed => ("Nothing can be kept (see the log)", t.danger),
                KeepStatus::Off | KeepStatus::Following => return None,
            };
            return Some(pill(text, colour).into_any_element());
        }
        let look = keep_looked();
        if let Some(look) = &look {
            self.keep_view_for(look, t);
        }
        let fill = self.keep_fill(t);
        let view = self.keep_view.as_ref();
        let hovered_kept = self.keep_hover.and_then(|n| view.and_then(|view| view.kept.get(n).copied()));
        let says = match (&look, keep_state().1, hovered_kept) {
            (_, KeepStatus::Failed, _) => "Nothing can be kept (see the log)",
            (None, ..) => "Taking a look…",
            (Some(look), ..) if look.note.is_some() => look.note.unwrap_or_default(),
            (_, _, Some(true)) => "Click to let it go",
            (_, _, Some(false)) if keep_state().0 >= KEPT_MOST => "Six things at most can be kept",
            (_, _, Some(false)) => "Click to keep it with you",
            (Some(look), ..) if !look.done => "Finding things…",
            (Some(look), ..) if look.things.is_empty() => "Click a thing to keep it with you",
            _ => "Click a thing to keep it, or anything else",
        };
        let cover = |image: Arc<gpui::RenderImage>| gpui::img(image).absolute().top_0().left_0().size_full().object_fit(gpui::ObjectFit::Cover);
        // Where the layer is in the window, known once it is laid out.
        let zone: std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>> = Default::default();
        let (record, moved, pressed) = (zone.clone(), zone.clone(), zone);
        let shape = view.map(|view| (view.w as f32, view.h as f32));
        let here = move |zone: &std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>>, position: gpui::Point<gpui::Pixels>| {
            let (bounds, shape) = (zone.get()?, shape?);
            in_picture((f32::from(position.x - bounds.origin.x), f32::from(position.y - bounds.origin.y)), (f32::from(bounds.size.width), f32::from(bounds.size.height)), shape)
        };
        let scene = look.as_ref().map(|look| look.scene);
        Some(
            div()
                .id("keep-layer")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .cursor(gpui::CursorStyle::Crosshair)
                // (Until the look comes, the preview shows through.)
                .children(view.map(|view| cover(view.still.clone())))
                .children(view.map(|view| cover(view.lines.clone())))
                .children(fill.map(cover))
                .child(gpui::canvas(move |bounds, _, _| record.set(Some(bounds)), |_, _, _, _| {}).absolute().size_full())
                .child(pill(says, gpui::white()))
                .child(
                    div()
                        .id("keep-done")
                        .absolute()
                        .top(px(8.))
                        .left(px(8.))
                        .px(px(10.))
                        .py(px(3.))
                        .rounded(px(6.))
                        .bg(t.accent)
                        .hover(|d| d.opacity(0.85))
                        .cursor_pointer()
                        .text_size(px(11.))
                        .text_color(gpui::white())
                        .child("Done")
                        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.keep_stop();
                            cx.notify();
                        })),
                )
                .on_mouse_move(cx.listener(move |this, event: &gpui::MouseMoveEvent, _, cx| {
                    let over = here(&moved, event.position).and_then(|at| this.keep_view.as_ref().and_then(|view| view.thing_at(at)));
                    if over != this.keep_hover {
                        this.keep_hover = over;
                        cx.notify();
                    }
                }))
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        let (Some(scene), Some(at)) = (scene, here(&pressed, event.position)) else { return };
                        match this.keep_view.as_ref().and_then(|view| view.thing_at(at)) {
                            Some(thing) => keep_pick(scene, thing),
                            None => keep_pick_at(scene, at.0, at.1),
                        }
                        cx.notify();
                    }),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_on_a_covering_picture_is_found_in_the_picture() {
        let near = |a: Option<(f32, f32)>, b: (f32, f32)| a.is_some_and(|a| (a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4);
        // The picture's shape is the box's: a click is where it looks.
        assert!(near(in_picture((240., 135.), (480., 270.), (1280., 720.)), (0.5, 0.5)));
        assert!(near(in_picture((120., 27.), (480., 270.), (1280., 720.)), (0.25, 0.1)));
        // A wider box (348x150 over 16:9): the picture is 348x195.75, its
        // top and bottom cut off, so the box's top edge is some way down it.
        assert!(near(in_picture((174., 0.), (348., 150.), (1280., 720.)), (0.5, 22.875 / 195.75)));
        // A narrower box: the sides are cut off instead.
        assert!(near(in_picture((0., 50.), (100., 100.), (200., 100.)), (0.25, 0.5)));
        assert_eq!(in_picture((1., 1.), (0., 10.), (10., 10.)), None);
    }

    #[test]
    fn a_pixel_is_the_smallest_thing_that_covers_it_and_outlines_run_along_the_edges() {
        // A 4x4 alpha: the left half, and its top-left cell alone.
        let half: Vec<f32> = (0..16).map(|i| if i % 4 < 2 { 1. } else { 0. }).collect();
        let corner: Vec<f32> = (0..16).map(|i| if i == 0 { 1. } else { 0. }).collect();
        let things = [covered(&half, 4, 8, 8), covered(&corner, 4, 8, 8)];
        assert_eq!(things[0].iter().filter(|i| **i).count(), 32);
        let owner = owners(&things, 64);
        assert_eq!((owner[0], owner[3 * 8 + 2], owner[3 * 8 + 6]), (1, 0, NONE));
        // The half's edge is the line between columns 3 and 4: both drawn,
        // the columns beside them shaded, the rest clear.
        let (line, kept, tint) = ([1, 1, 1, 255], [2, 2, 2, 255], [3, 3, 3, 80]);
        let out = outlines(&[(&things[0], false)], 8, 8, line, kept, tint);
        let at = |x: usize, y: usize| <[u8; 4]>::try_from(&out[(y * 8 + x) * 4..(y * 8 + x) * 4 + 4]).unwrap();
        assert_eq!((at(3, 4), at(4, 4), at(2, 4), at(5, 4), at(0, 4), at(7, 4)), (line, line, [0, 0, 0, 110], [0, 0, 0, 110], [0; 4], [0; 4]));
        // Kept: its own line, and tinted whole.
        let out = outlines(&[(&things[0], true)], 8, 8, line, kept, tint);
        assert_eq!((&out[(4 * 8 + 3) * 4..(4 * 8 + 3) * 4 + 4], &out[(4 * 8) * 4..(4 * 8) * 4 + 4]), (&kept[..], &tint[..]));
    }
}
