//! The wheel's travel as the zooms take it (the lightbox's and the shared
//! screen's `ZoomPan::wheel`, a hundredth per point), as the GPUI app's
//! `zoom::wheel_px` measures it. One notch zooms 1.2 times, independent
//! of OS scroll settings. Trackpad deltas already come in points.

use rune::WheelEvent;

/// What the GPUI app counts it as (Zed's line).
const GPUI_LINE: f32 = 20.0;

/// `e`'s vertical travel in the GPUI app's points.
pub fn wheel_dy(e: &WheelEvent) -> f32 {
    if e.precise || e.dy == 0.0 { e.dy } else { crate::smooth::wheel_lines(e) * GPUI_LINE }
}

#[cfg(test)]
mod tests {
    use super::*;
    use teams_model::zoom::ZoomPan;

    #[test]
    fn a_wheels_notch_zooms_a_fifth_and_a_trackpads_points_pass_as_they_are() {
        // Linux, macOS, and Windows with three lines per tick.
        for points in [120.0, 40.0, 100.0] {
            let notch = WheelEvent::new(0.0, points).notch(true).ticks(Some(1.0));
            let mut view = ZoomPan::new(8.0);
            view.wheel(wheel_dy(&notch), (50.0, 50.0), (0.0, 0.0), (100.0, 100.0));
            assert!((view.zoom - 1.2).abs() < 1e-4, "{}", view.zoom);
        }
        let swipe = WheelEvent::new(0.0, 13.0).precise(true);
        assert_eq!(wheel_dy(&swipe), 13.0);
    }
}
