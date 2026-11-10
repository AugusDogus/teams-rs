//! Dragging a side panel's edge: the sidebar (its right edge), the thread
//! panel and the panel beside a call (their left edge). One gesture at a
//! time, its width in prefs the moment it ends.

use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(in crate::ui) enum SidePanel {
    Sidebar,
    Thread,
    CallSide,
    /// The Activity view's list (its right edge).
    ActivityList,
}

impl SidePanel {
    /// The narrowest and widest the panel goes.
    fn bounds(self) -> (f32, f32) {
        match self {
            SidePanel::Sidebar => (220., 480.),
            SidePanel::Thread => (280., 720.),
            SidePanel::CallSide => (300., 640.),
            SidePanel::ActivityList => (300., 520.),
        }
    }

    /// Whether the handle is on the panel's left edge, so that dragging
    /// left widens it.
    fn grows_leftward(self) -> bool {
        !matches!(self, SidePanel::Sidebar | SidePanel::ActivityList)
    }

    fn id(self) -> &'static str {
        match self {
            SidePanel::Sidebar => "sidebar-resize",
            SidePanel::Thread => "thread-resize",
            SidePanel::CallSide => "call-side-resize",
            SidePanel::ActivityList => "activity-list-resize",
        }
    }
}

/// A drag in progress: the panel, where it started, and its width then.
#[derive(Clone, Copy, Debug)]
pub(in crate::ui) struct PanelResize {
    panel: SidePanel,
    x0: f32,
    w0: f32,
}

impl AppRoot {
    pub(in crate::ui) fn panel_width(&self, panel: SidePanel) -> f32 {
        match panel {
            SidePanel::Sidebar => self.prefs.sidebar_w,
            SidePanel::Thread => self.prefs.thread_panel_w,
            SidePanel::CallSide => self.prefs.call_panel_w,
            SidePanel::ActivityList => self.prefs.activity_list_w,
        }
    }

    fn set_panel_width(&mut self, panel: SidePanel, w: f32) {
        match panel {
            SidePanel::Sidebar => self.prefs.sidebar_w = w,
            SidePanel::Thread => self.prefs.thread_panel_w = w,
            SidePanel::CallSide => self.prefs.call_panel_w = w,
            SidePanel::ActivityList => self.prefs.activity_list_w = w,
        }
    }

    /// The strip along the panel's edge that starts a drag; the panel it
    /// goes in is positioned.
    pub(in crate::ui) fn resize_handle(&self, panel: SidePanel, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id(panel.id())
            .absolute()
            .top_0()
            .bottom_0()
            .w(px(8.))
            .map(|d| if panel.grows_leftward() { d.left(px(-4.)) } else { d.right(px(-4.)) })
            .cursor(gpui::CursorStyle::ResizeLeftRight)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                    let (x0, w0) = (f32::from(e.position.x), this.panel_width(panel));
                    log::debug!("panel resize: {panel:?} grabbed at x={x0} (width {w0})");
                    this.panel_resize = Some(PanelResize { panel, x0, w0 });
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    /// The pointer moved with a drag on: the panel follows it.
    pub(in crate::ui) fn panel_resize_moved(&mut self, x: f32, cx: &mut Context<Self>) {
        let Some(r) = self.panel_resize else { return };
        let dx = x - r.x0;
        let (lo, mut hi) = r.panel.bounds();
        // The thread panel stops short of taking the area from the
        // transcript beside it (which only a narrowing window does).
        if r.panel == SidePanel::Thread && self.chat_area_w > 0. {
            hi = hi.min(self.chat_area_w - Self::MAIN_BESIDE_THREAD_MIN_W).max(lo);
        }
        let w = (if r.panel.grows_leftward() { r.w0 - dx } else { r.w0 + dx }).clamp(lo, hi);
        if (w - self.panel_width(r.panel)).abs() > 0.5 {
            log::debug!("panel resize: {:?} at x={x} -> {w}", r.panel);
            self.set_panel_width(r.panel, w);
            cx.notify();
        }
    }

    /// The drag ended: a release, or a move with no button held (the
    /// compositor took the release). The width is kept.
    pub(in crate::ui) fn panel_resize_ended(&mut self, cx: &mut Context<Self>) {
        if let Some(r) = self.panel_resize.take() {
            log::debug!("panel resize: {:?} ended at {}", r.panel, self.panel_width(r.panel));
            self.prefs.save();
            cx.notify();
        }
    }
}
