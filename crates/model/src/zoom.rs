//! A picture zoomed and panned inside a box: the lightbox's and the shared
//! screen's. The wheel (or a pinch) zooms about the pointer, a drag pans,
//! and at a zoom of one the picture sits centred, fitted to the box.

/// How far a press can stray, in pixels, and still be a click.
const CLICK_SLOP: f32 = 4.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ZoomPan {
    /// 1 = fitted to the box; up to `max`.
    pub zoom: f32,
    /// The picture's centre, offset from the box's centre, in pixels.
    pub pan: (f32, f32),
    /// Where the pointer was pressed, and last seen, while a drag is on.
    drag: Option<((f32, f32), (f32, f32))>,
    /// The drag moved the picture (a release then isn't a click).
    pub dragged: bool,
    max: f32,
}

impl ZoomPan {
    pub const fn new(max: f32) -> Self {
        Self { zoom: 1., pan: (0., 0.), drag: None, dragged: false, max }
    }

    /// Back to fitted and centred.
    pub fn reset(&mut self) {
        *self = Self::new(self.max);
    }

    pub fn zoomed(&self) -> bool {
        self.zoom > 1.
    }

    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// Zoom to `zoom`, keeping the point of the picture under `at` (window
    /// pixels) where it is; `at` is `None` to zoom about the box's centre.
    /// `origin` and `size` are the box's, in window pixels.
    pub fn set_zoom(&mut self, zoom: f32, at: Option<(f32, f32)>, origin: (f32, f32), size: (f32, f32)) {
        let old = self.zoom;
        self.zoom = zoom.clamp(1., self.max);
        if let Some((x, y)) = at {
            let rel = (x - origin.0 - size.0 / 2., y - origin.1 - size.1 / 2.);
            let off = (rel.0 - self.pan.0, rel.1 - self.pan.1);
            let ratio = self.zoom / old;
            self.pan.0 += off.0 * (1. - ratio);
            self.pan.1 += off.1 * (1. - ratio);
        }
        if self.zoom <= 1. + f32::EPSILON {
            self.pan = (0., 0.);
        }
    }

    /// The wheel's zoom: a hundredth per pixel of travel (`dy`, positive
    /// away from the user, zooming in), about the pointer.
    pub fn wheel(&mut self, dy: f32, at: (f32, f32), origin: (f32, f32), size: (f32, f32)) {
        let factor = if dy > 0. { 1. + dy.abs() * 0.01 } else { 1. / (1. + dy.abs() * 0.01) };
        self.set_zoom(self.zoom * factor, Some(at), origin, size);
    }

    /// Fitted, or twice the fit about `at`: what a click on the picture toggles.
    pub fn toggle(&mut self, at: (f32, f32), origin: (f32, f32), size: (f32, f32)) {
        if self.zoomed() {
            self.set_zoom(1., None, origin, size);
        } else {
            self.set_zoom(2., Some(at), origin, size);
        }
    }

    pub fn begin_drag(&mut self, at: (f32, f32)) {
        self.drag = Some((at, at));
        self.dragged = false;
    }

    /// The pointer moved to `at`; the picture follows while a drag is on.
    /// Returns whether it moved.
    pub fn drag_to(&mut self, at: (f32, f32)) -> bool {
        let Some((pressed, (lx, ly))) = self.drag else { return false };
        if (at.0 - pressed.0).abs() + (at.1 - pressed.1).abs() > CLICK_SLOP {
            self.dragged = true;
        }
        self.pan.0 += at.0 - lx;
        self.pan.1 += at.1 - ly;
        self.drag = Some((pressed, at));
        true
    }

    pub fn end_drag(&mut self) {
        self.drag = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zooming_about_a_point_keeps_it_under_the_pointer() {
        // A box 400x300 at (100, 50); the pointer at (300, 250), which is
        // (0, 50) from the box's centre. Zooming 2x about it: the picture's
        // point under the pointer was 50 below its centre; now it is 100
        // below, so the centre moves up 50.
        let mut z = ZoomPan::new(8.);
        z.set_zoom(2., Some((300., 250.)), (100., 50.), (400., 300.));
        assert_eq!(z.zoom, 2.);
        assert_eq!(z.pan, (0., -50.));
        // And back to one: centred again, whatever the pan was.
        z.pan = (30., 40.);
        z.set_zoom(1., None, (100., 50.), (400., 300.));
        assert_eq!(z.pan, (0., 0.));
        // Never past the limits.
        z.set_zoom(100., None, (0., 0.), (1., 1.));
        assert_eq!(z.zoom, 8.);
        z.set_zoom(0.1, None, (0., 0.), (1., 1.));
        assert_eq!(z.zoom, 1.);
    }

    #[test]
    fn a_drag_pans_and_a_still_press_is_a_click() {
        let mut z = ZoomPan::new(8.);
        z.zoom = 2.;
        z.begin_drag((10., 10.));
        assert!(z.dragging());
        assert!(z.drag_to((10.5, 10.)));
        assert!(!z.dragged, "half a pixel is a click's jitter");
        assert!(z.drag_to((30., 15.)));
        assert!(z.dragged);
        assert_eq!(z.pan, (20., 5.));
        z.end_drag();
        assert!(!z.drag_to((100., 100.)));
        z.reset();
        assert_eq!(z, ZoomPan::new(8.));
    }

    #[test]
    fn the_wheel_zooms_in_away_from_the_user_and_out_toward_them() {
        let mut z = ZoomPan::new(20.);
        z.wheel(100., (50., 50.), (0., 0.), (100., 100.));
        assert_eq!(z.zoom, 2.);
        z.wheel(-100., (50., 50.), (0., 0.), (100., 100.));
        assert_eq!(z.zoom, 1.);
    }

    #[test]
    fn a_slow_drag_is_still_a_drag() {
        let mut z = ZoomPan::new(8.);
        z.zoom = 2.;
        z.begin_drag((0., 0.));
        z.drag_to((1., 0.));
        assert!(!z.dragged, "a click's tremble");
        for x in 2..=50 {
            z.drag_to((x as f32, 0.));
        }
        assert!(z.dragged);
        assert_eq!(z.pan, (50., 0.));
    }
}
