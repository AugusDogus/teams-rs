//! Dragging a side panel's edge: the sidebar (its right edge), the thread
//! panel and the panel beside a call (their left edge). One gesture at a
//! time, its width in prefs the moment it ends.

use super::*;

pub(in crate::ui) use teams_model::resize::SidePanel;

/// The id of the strip that drags `panel`'s edge.
fn handle_id(panel: SidePanel) -> &'static str {
    match panel {
        SidePanel::Sidebar => "sidebar-resize",
        SidePanel::Thread => "thread-resize",
        SidePanel::CallSide => "call-side-resize",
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
        }
    }

    fn set_panel_width(&mut self, panel: SidePanel, w: f32) {
        match panel {
            SidePanel::Sidebar => self.prefs.sidebar_w = w,
            SidePanel::Thread => self.prefs.thread_panel_w = w,
            SidePanel::CallSide => self.prefs.call_panel_w = w,
        }
    }

    /// The strip along the panel's edge that starts a drag; the panel it
    /// goes in is positioned.
    pub(in crate::ui) fn resize_handle(&self, panel: SidePanel, cx: &mut Context<Self>) -> AnyElement {
        div()
            .id(handle_id(panel))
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
        // The thread panel stops short of taking the area from the
        // transcript beside it (which only a narrowing window does).
        let cap = (r.panel == SidePanel::Thread && self.chat_area_w > 0.).then(|| self.chat_area_w - Self::MAIN_BESIDE_THREAD_MIN_W);
        let w = r.panel.dragged(r.w0, x - r.x0, cap);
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
