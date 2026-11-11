//! A right-click on a link, where the text has no menu of its own (the
//! event dialog): Open link and Copy link, as the message menu offers.

use super::*;

impl AppRoot {
    /// The link under a right-click at `pos`, if the click was on one.
    pub(super) fn link_at(pos: gpui::Point<Pixels>) -> Option<String> {
        Self::link_in_text_at(pos).map(|(_, url)| url)
    }

    /// The same, with the bounds of the text the link is in.
    pub(super) fn link_in_text_at(pos: gpui::Point<Pixels>) -> Option<(gpui::Bounds<Pixels>, String)> {
        gpui_component::text::link_under_pointer()
            .filter(|(bounds, url)| bounds.contains(&pos) && !url.starts_with("mention:"))
            .map(|(bounds, url)| (bounds, url.to_string()))
    }

    pub(super) fn open_link_menu(&mut self, url: String, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        self.link_menu = Some((url, pos));
        cx.notify();
    }

    pub(super) fn render_link_menu(&self, url: String, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        let open_url = url.clone();
        let panel = menu::panel(&t)
            .child(menu::icon_row(&t, "link-menu-open", "globe", "Open link").on_click(cx.listener(move |this, _, _, cx| {
                this.close_layer(overlay::Layer::LinkMenu, cx);
                cx.open_url(&open_url);
            })))
            .child(menu::icon_row(&t, "link-menu-copy", "copy", "Copy link").on_click(cx.listener(move |this, _, _, cx| {
                this.close_layer(overlay::Layer::LinkMenu, cx);
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(url.clone()));
            })));
        overlay::Overlay::popover("link-menu", pos, 61).render(panel.into_any_element(), overlay::Layer::LinkMenu, cx)
    }
}
