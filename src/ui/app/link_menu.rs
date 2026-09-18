//! A right-click on a link, where the text has no menu of its own (the
//! event dialog): Open link and Copy link, as the message menu offers.

use super::*;

impl AppRoot {
    /// The link under a right-click at `pos`, if the click was on one.
    pub(super) fn link_at(pos: gpui::Point<Pixels>) -> Option<String> {
        gpui_component::text::link_under_pointer()
            .filter(|(bounds, url)| bounds.contains(&pos) && !url.starts_with("mention:"))
            .map(|(_, url)| url.to_string())
    }

    pub(super) fn open_link_menu(&mut self, url: String, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        self.link_menu = Some((url, pos));
        cx.notify();
    }

    pub(super) fn render_link_menu(&self, url: String, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let row = |id: &'static str, icon_name: &'static str, label: &'static str| {
            h_flex()
                .id(id)
                .px(px(10.))
                .py(px(6.))
                .gap(px(8.))
                .items_center()
                .rounded(px(6.))
                .text_size(px(13.))
                .text_color(t.text)
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .child(icon(icon_name, 14., t.text_secondary))
                .child(label)
        };
        let open_url = url.clone();
        let panel = v_flex()
            .p(px(4.))
            .map(|d| t.glass(d))
            .rounded(px(10.))
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(row("link-menu-open", "globe", "Open link").on_click(cx.listener(move |this, _, _, cx| {
                this.close_layer(overlay::Layer::LinkMenu, cx);
                cx.open_url(&open_url);
            })))
            .child(row("link-menu-copy", "copy", "Copy link").on_click(cx.listener(move |this, _, _, cx| {
                this.close_layer(overlay::Layer::LinkMenu, cx);
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(url.clone()));
            })));
        // Over the event flyout, whose panel is deferred and would paint
        // above a backdrop: the flyout takes the presses instead (inside
        // closes the menu, outside closes both), and the menu sits above it.
        let mut popover = overlay::Overlay::popover("link-menu", pos, 61);
        if self.event_flyout.is_some() {
            popover = popover.no_backdrop();
        }
        popover.render(panel.into_any_element(), overlay::Layer::LinkMenu, cx)
    }
}
