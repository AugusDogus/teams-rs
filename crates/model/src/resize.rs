//! Dragging a side panel's edge: the sidebar (its right edge), the thread
//! panel and the panel beside a call (their left edge), each between its
//! limits.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SidePanel {
    Sidebar,
    Thread,
    CallSide,
}

impl SidePanel {
    /// The narrowest and widest the panel goes.
    pub fn bounds(self) -> (f32, f32) {
        match self {
            SidePanel::Sidebar => (220., 480.),
            SidePanel::Thread => (280., 720.),
            SidePanel::CallSide => (300., 640.),
        }
    }

    /// Whether the handle is on the panel's left edge, so that dragging
    /// left widens it.
    pub fn grows_leftward(self) -> bool {
        !matches!(self, SidePanel::Sidebar)
    }

    /// The width a drag of `dx` gives a panel that was `w0` wide when it
    /// began: within the limits, the widest lowered to `cap` (never under
    /// the narrowest) when the room beside the panel is short.
    pub fn dragged(self, w0: f32, dx: f32, cap: Option<f32>) -> f32 {
        let (lo, hi) = self.bounds();
        let hi = cap.map_or(hi, |cap| hi.min(cap).max(lo));
        (if self.grows_leftward() { w0 - dx } else { w0 + dx }).clamp(lo, hi)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drag_stays_within_the_panels_limits() {
        assert_eq!(SidePanel::Sidebar.dragged(280., 40., None), 320.);
        assert_eq!(SidePanel::Sidebar.dragged(280., -200., None), 220.);
        assert_eq!(SidePanel::Sidebar.dragged(280., 900., None), 480.);
        // The thread panel's handle is on its left: dragging left widens it.
        assert_eq!(SidePanel::Thread.dragged(400., -50., None), 450.);
        assert_eq!(SidePanel::Thread.dragged(400., -500., Some(500.)), 500.);
        assert_eq!(SidePanel::Thread.dragged(400., -500., Some(100.)), 280.);
        assert_eq!(SidePanel::CallSide.dragged(300., 50., None), 300.);
    }
}
