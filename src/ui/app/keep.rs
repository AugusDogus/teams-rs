//! Keeping a thing with you on camera: a microphone in front of you, say,
//! which the background takes for the room. A press of "Keep an object"
//! and then a click on the thing in a camera preview; each click adds to
//! what is kept (`crate::call::background::keep_click`), and Clear lets it
//! all go. The official client has nothing like it.

use gpui::{div, px, AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, Styled as _};

use super::AppRoot;
use crate::call::background::{keep_clear, keep_click, keep_fetched, keep_state, Background, KeepStatus};
use crate::theme::Theme;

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

impl AppRoot {
    /// Whether keeping is offered: a background is on, and the tracker
    /// that follows what is clicked has its weights on this machine.
    pub(in crate::ui) fn keep_offered(&self) -> bool {
        self.prefs.camera_background != Background::Off && keep_fetched()
    }

    /// How many clicks are kept.
    pub(in crate::ui) fn keep_clicks(&self) -> usize {
        keep_state().0
    }

    /// What the button that starts a click says.
    pub(in crate::ui) fn keep_label(&self) -> &'static str {
        match (self.keep_picking, self.keep_clicks()) {
            (true, _) => "Click it in the preview",
            (false, 0) => "Keep an object",
            (false, _) => "Keep more",
        }
    }

    /// The next click on a preview's picture names something to keep; a
    /// second press calls it off.
    pub(in crate::ui) fn keep_pick(&mut self, cx: &mut Context<Self>) {
        self.keep_picking = !self.keep_picking;
        cx.notify();
    }

    pub(in crate::ui) fn keep_forget(&mut self, cx: &mut Context<Self>) {
        self.keep_picking = false;
        keep_clear();
        cx.notify();
    }

    /// What lies over a camera preview's picture (`frame` its size in
    /// pixels): while a click is awaited, a layer that takes it; otherwise
    /// a word when what was clicked is not being kept.
    pub(in crate::ui) fn keep_layer(&self, frame: Option<(u32, u32)>, t: Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pill = |text: &'static str, colour: gpui::Hsla| {
            div().absolute().top(px(8.)).right(px(8.)).px(px(8.)).py(px(3.)).rounded(px(6.)).bg(t.overlay_strong).text_size(px(11.)).text_color(colour).child(text)
        };
        if !self.keep_picking {
            let (clicks, status) = keep_state();
            let (text, colour) = match status {
                _ if clicks == 0 || !self.keep_offered() => return None,
                KeepStatus::Loading => ("Finding what you clicked…", t.text),
                KeepStatus::Lost => ("What you clicked isn't in view", t.text),
                KeepStatus::Failed => ("What you clicked can't be kept", t.danger),
                KeepStatus::Off | KeepStatus::Following => return None,
            };
            return Some(pill(text, colour).into_any_element());
        }
        let (fw, fh) = frame?;
        // Where the layer is in the window, known once it is laid out.
        let zone: std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>> = Default::default();
        let record = zone.clone();
        Some(
            div()
                .id("keep-layer")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .cursor(gpui::CursorStyle::Crosshair)
                .child(gpui::canvas(move |bounds, _, _| record.set(Some(bounds)), |_, _, _, _| {}).absolute().size_full())
                .child(pill("Click what should stay with you", t.text))
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, event: &gpui::MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        let Some(bounds) = zone.get() else { return };
                        let at = (f32::from(event.position.x - bounds.origin.x), f32::from(event.position.y - bounds.origin.y));
                        if let Some((x, y)) = in_picture(at, (f32::from(bounds.size.width), f32::from(bounds.size.height)), (fw as f32, fh as f32)) {
                            keep_click(x, y);
                            this.keep_picking = false;
                            cx.notify();
                        }
                    }),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::in_picture;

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
}
