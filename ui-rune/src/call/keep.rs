//! Object picking over a local camera preview. The call engine owns the
//! tracks and continues applying the background while the picker is open.

use std::time::Duration;

use rune::{Color, Cursor, El, Pixels, PointerEvent, SurfaceFit, Tx, col, el, row, text};
use anomaly_rune_ui::{Button, ButtonSize, ButtonTone};
use teams_call::call::background::{self, KeepStatus, Look as Frame};
use teams_model::call::Background;

use crate::look::{self, Look};
use crate::state::Teams;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Preview {
    Settings,
    Call,
}

#[derive(Default)]
pub(crate) struct CameraKeep {
    picker: Option<Picker>,
    status: Option<(usize, KeepStatus)>,
}

struct Picker {
    preview: Preview,
    view: Option<PickFrame>,
    hovered: Option<usize>,
}

struct PickFrame {
    number: u64,
    scene: u64,
    size: (usize, usize),
    still: Pixels,
    edges: Pixels,
    covers: Vec<Vec<bool>>,
    owner: Vec<Option<usize>>,
    kept: Vec<bool>,
    done: bool,
    note: Option<&'static str>,
}

impl PickFrame {
    fn from_frame(frame: &Frame) -> Option<Self> {
        if frame.width == 0 || frame.height == 0 || frame.side == 0 {
            return None;
        }
        let w = frame.width.min(640);
        let h = (frame.height * w).div_ceil(frame.width).max(1);
        let side = frame.side;
        let mut rgba = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for x in 0..w {
                let pixel = (y * frame.height / h * frame.width + x * frame.width / w) * 3;
                let rgb = frame.rgb.get(pixel..pixel + 3)?;
                rgba.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
            }
        }
        let covers: Vec<Vec<bool>> = frame.things.iter().map(|thing| {
            (0..h).flat_map(|y| (0..w).map(move |x| thing.alpha.get(y * side / h * side + x * side / w).is_some_and(|alpha| *alpha >= 0.5))).collect()
        }).collect();
        let mut order: Vec<_> = covers.iter().enumerate().map(|(i, mask)| (mask.iter().filter(|hit| **hit).count(), i)).collect();
        order.sort_unstable_by(|a, b| b.cmp(a));
        let mut owner = vec![None; w * h];
        let mut edges = vec![0; w * h * 4];
        let kept: Vec<_> = frame.things.iter().map(|thing| thing.kept).collect();
        for (_, i) in order {
            for (p, inside) in covers[i].iter().copied().enumerate() {
                if inside {
                    owner[p] = Some(i);
                    if kept[i] {
                        edges[p * 4..p * 4 + 4].copy_from_slice(&[90, 170, 255, 88]);
                    }
                }
            }
        }
        for (i, mask) in covers.iter().enumerate() {
            let ink = if kept[i] { [90, 170, 255, 255] } else { [255, 255, 255, 255] };
            for (p, inside) in mask.iter().copied().enumerate() {
                // Place two pixels at each transition, including edges of the image.
                if p % w + 1 < w && inside != mask[p + 1] {
                    for q in [p, p + 1] {
                        edges[q * 4..q * 4 + 4].copy_from_slice(&ink);
                    }
                }
                if p + w < mask.len() && inside != mask[p + w] {
                    for q in [p, p + w] {
                        edges[q * 4..q * 4 + 4].copy_from_slice(&ink);
                    }
                }
            }
        }
        Some(Self {
            number: frame.number, scene: frame.scene, size: (w, h),
            still: pixels(w, h, rgba), edges: pixels(w, h, edges), covers, owner, kept,
            done: frame.done, note: frame.note,
        })
    }

    fn thing_at(&self, (x, y): (f32, f32)) -> Option<usize> {
        let (w, h) = self.size;
        let i = ((y * h as f32) as usize).min(h - 1) * w + ((x * w as f32) as usize).min(w - 1);
        self.owner.get(i).copied().flatten()
    }

    fn fill(&self, i: usize) -> Option<Pixels> {
        let (w, h) = self.size;
        let mask = self.covers.get(i)?;
        let rgba = mask.iter().flat_map(|inside| [90, 170, 255, if *inside { 95 } else { 0 }]).collect();
        Some(pixels(w, h, rgba))
    }
}

fn pixels(w: usize, h: usize, rgba: Vec<u8>) -> Pixels {
    let pixels = Pixels::new();
    pixels.set(w as u32, h as u32, rgba);
    pixels
}

fn inside_cover(x: f32, y: f32, w: f32, h: f32, (image_w, image_h): (usize, usize)) -> Option<(f32, f32)> {
    if w <= 0.0 || h <= 0.0 || x < 0.0 || x > w || y < 0.0 || y > h {
        return None;
    }
    let scale = (w / image_w as f32).max(h / image_h as f32);
    let (image_w, image_h) = (image_w as f32 * scale, image_h as f32 * scale);
    Some(((x + (image_w - w) / 2.0) / image_w, (y + (image_h - h) / 2.0) / image_h))
}

impl Teams {
    pub(crate) fn keep_available(&self) -> bool {
        self.svc.live() && self.camera_background() != Background::Off && background::keep_fetched()
    }

    pub(crate) fn keep_open(&self) -> bool {
        self.ui.call_here.keep.picker.is_some()
    }

    pub(crate) fn close_keep(&mut self) {
        if self.ui.call_here.keep.picker.take().is_some() {
            background::keep_close();
        }
    }

    fn toggle_keep(&mut self, preview: Preview) {
        if self.keep_open() {
            self.close_keep();
            return;
        }
        if !self.keep_available() {
            return;
        }
        match preview {
            Preview::Settings if !self.settings_camera_on() => self.toggle_settings_camera(),
            Preview::Call if !self.camera_preview_shown() => self.toggle_camera_preview(),
            _ => {}
        }
        if self.keep_preview_visible(preview) {
            background::keep_look();
            self.ui.call_here.keep.picker = Some(Picker { preview, view: None, hovered: None });
        }
    }

    fn keep_preview_visible(&self, preview: Preview) -> bool {
        match preview {
            Preview::Settings => self.settings_camera_on(),
            Preview::Call => self.call_drawn_here() && self.camera_preview_shown(),
        }
    }

    pub(crate) fn camera_keep_poll(&mut self, tx: &mut Tx) -> bool {
        if !self.svc.live() {
            return false;
        }
        let preview = self.ui.call_here.keep.picker.as_ref().map(|picker| picker.preview);
        if preview.is_some_and(|preview| !self.keep_preview_visible(preview) || self.camera_background() == Background::Off) {
            self.close_keep();
            return true;
        }
        let visible = self.settings_camera_on() || (self.call_drawn_here() && self.camera_preview_shown());
        if !visible {
            return false;
        }
        let keep = &mut self.ui.call_here.keep;
        let status = background::keep_state();
        let changed = keep.status.replace(status) != Some(status);
        if keep.picker.is_some() || status.0 > 0 {
            tx.wake_after(Duration::from_millis(120));
        }
        let Some(picker) = keep.picker.as_mut() else { return changed };
        if let Some(frame) = background::keep_looked()
            && picker.view.as_ref().is_none_or(|old| old.number != frame.number)
        {
            picker.view = PickFrame::from_frame(&frame);
            picker.hovered = None;
            return true;
        }
        changed
    }

    fn keep_pointer(&mut self, event: PointerEvent, pick: bool) {
        let Some(picker) = self.ui.call_here.keep.picker.as_mut() else { return };
        let Some(frame) = &picker.view else { return };
        let at = inside_cover(event.x, event.y, event.w, event.h, frame.size);
        let thing = at.and_then(|point| frame.thing_at(point));
        picker.hovered = thing;
        if pick && let Some((x, y)) = at {
            match thing {
                Some(index) => background::keep_pick(frame.scene, index),
                None => background::keep_pick_at(frame.scene, x, y),
            }
        }
    }
}

pub(crate) fn controls(s: &Teams, preview: Preview, t: &Look) -> Option<El> {
    if !s.keep_available() {
        return None;
    }
    let count = background::keep_state().0;
    let label = if s.keep_open() { "Done" } else if count == 0 { "Keep an object" } else { "Keep more" };
    let pick = Button::new(label).size(ButtonSize::Small)
        .on_press(move |s: &mut Teams| s.toggle_keep(preview)).build(t.paint()).key("camera-keep");
    let clear = (count > 0).then(|| Button::new("Keep only me").tone(ButtonTone::Ghost)
        .size(ButtonSize::Small).on_press(|_: &mut Teams| background::keep_clear()).build(t.paint()).key("camera-keep-clear"));
    Some(row().gap(6.0).px(6.0).py(4.0).child(pick).children(clear))
}

pub(crate) fn settings_controls(s: &Teams, t: &Look) -> Option<(String, El)> {
    if !s.keep_available() {
        return None;
    }
    let count = background::keep_state().0;
    let label = if s.keep_open() { "Done" } else if count == 0 { "Keep an object" } else { "Keep more" };
    let description = match count {
        0 => "Pick something in front of you, like a microphone or mug, so background blur or pictures leave it sharp.".to_owned(),
        1 => "1 object kept sharp in front of your background. Pick more in the camera preview or clear it.".to_owned(),
        n => format!("{n} objects kept sharp in front of your background. Pick more in the camera preview or clear them."),
    };
    let pick = Button::new(label)
        .on_press(|s: &mut Teams| s.toggle_keep(Preview::Settings))
        .build(t.paint())
        .key("camera-keep");
    let clear = (count > 0).then(|| {
        Button::new("Keep only me")
            .tone(ButtonTone::Ghost)
            .on_press(|_: &mut Teams| background::keep_clear())
            .build(t.paint())
            .key("camera-keep-clear")
    });
    Some((description, row().items_center().gap(6.0).children(clear).child(pick)))
}

pub(crate) fn overlay(s: &Teams, preview: Preview, t: &Look) -> Option<El> {
    let keep = &s.ui.call_here.keep;
    let pill = |p| row().pin(None, Some(8.0), Some(8.0), None).px(8.0).py(3.0).radius(6.0)
        .fill(Color::BLACK.alpha(0.74)).child(text(p).font(look::META).color(t.kit.c.white)).inert();
    let (count, status) = keep.status.unwrap_or((0, KeepStatus::Off));
    let Some(picker) = keep.picker.as_ref().filter(|picker| picker.preview == preview) else {
        return match status {
            KeepStatus::Lost if count > 0 => Some(pill("What you kept isn't in view")),
            KeepStatus::Loading | KeepStatus::Looking if count > 0 => Some(pill("Finding what you kept…")),
            KeepStatus::Failed if count > 0 => Some(pill("Nothing can be kept (see the log)")),
            _ => None,
        };
    };
    let view = picker.view.as_ref();
    let hovered = picker.hovered.and_then(|i| view?.kept.get(i).copied());
    let words = match (view, hovered, status) {
        (_, _, KeepStatus::Failed) => "Nothing can be kept (see the log)",
        (None, _, _) => "Taking a look…",
        (Some(view), _, _) if view.note.is_some() => view.note.unwrap_or_default(),
        (_, Some(true), _) => "Click to let it go",
        (_, Some(false), _) if count >= background::KEPT_MOST => "Six things at most can be kept",
        (_, Some(false), _) => "Click to keep it with you",
        (Some(view), _, _) if !view.done => "Finding things…",
        _ => "Click a thing to keep it with you",
    };
    let fill = |pixels: &Pixels| el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).pixels_fit(pixels, SurfaceFit::Fill).inert();
    let done = Button::new("Done").tone(ButtonTone::Primary).size(ButtonSize::Small)
        .on_press(|s: &mut Teams| s.close_keep()).build(t.paint()).key("camera-keep-done").pin(Some(8.0), Some(8.0), None, None);
    Some(col().key("camera-keep-picker").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).cursor(Cursor::Crosshair)
        .children(view.map(|frame| fill(&frame.still)))
        .children(view.map(|frame| fill(&frame.edges)))
        .children(view.and_then(|frame| frame.fill(picker.hovered?)).as_ref().map(fill))
        .child(pill(words))
        .child(done)
        .on_pointer_move_local(|s: &mut Teams, event, tx| {
            let before = s.ui.call_here.keep.picker.as_ref().and_then(|picker| picker.hovered);
            s.keep_pointer(event, false);
            if before == s.ui.call_here.keep.picker.as_ref().and_then(|picker| picker.hovered) {
                tx.live_only();
            }
        })
        .on_press(|s: &mut Teams, tx: &mut rune::Tx| {
            if let Some(event) = tx.press_point() {
                s.keep_pointer(event, true);
            }
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picking_a_cropped_preview_uses_picture_coordinates() {
        assert_eq!(inside_cover(0.0, 50.0, 100.0, 100.0, (200, 100)), Some((0.25, 0.5)));
        assert_eq!(inside_cover(50.0, 0.0, 100.0, 100.0, (100, 200)), Some((0.5, 0.25)));
        assert_eq!(inside_cover(-1.0, 50.0, 100.0, 100.0, (200, 100)), None);
    }
}
