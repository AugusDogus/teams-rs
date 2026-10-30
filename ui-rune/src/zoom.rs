//! The wheel's travel as the zooms take it (the lightbox's and the shared
//! screen's `ZoomPan::wheel`, a hundredth per point), as the GPUI app's
//! `zoom::wheel_px` measures it: a notched wheel's line is 20 points
//! there and 40 in rune (`runtime/scroll_x.rs`), so one notch zooms 1.2
//! times, not 1.4; a trackpad's points are the same in both.

use rune::WheelEvent;

/// What rune counts a wheel's line as, in points.
const RUNE_LINE: f32 = 40.0;
/// What the GPUI app counts it as (Zed's line).
const GPUI_LINE: f32 = 20.0;

/// `e`'s vertical travel in the GPUI app's points.
pub fn wheel_dy(e: &WheelEvent) -> f32 {
    if e.precise { e.dy } else { e.dy * GPUI_LINE / RUNE_LINE }
}

#[cfg(test)]
mod tests {
    use super::*;
    use teams_model::zoom::ZoomPan;

    #[test]
    fn a_wheels_notch_zooms_a_fifth_and_a_trackpads_points_pass_as_they_are() {
        let notch = WheelEvent::new(0.0, RUNE_LINE).precise(false);
        let mut view = ZoomPan::new(8.0);
        view.wheel(wheel_dy(&notch), (50.0, 50.0), (0.0, 0.0), (100.0, 100.0));
        assert!((view.zoom - 1.2).abs() < 1e-4, "{}", view.zoom);
        let swipe = WheelEvent::new(0.0, 13.0).precise(true);
        assert_eq!(wheel_dy(&swipe), 13.0);
    }
}
