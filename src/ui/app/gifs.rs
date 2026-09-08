//! The GIF picker over the composer: a search over Giphy through the
//! official client's message extension, a grid of previews, and a click
//! that sends the picture.

use std::time::Duration;

use super::*;
use crate::api::models::Gif;

/// How long typing pauses before a search goes out.
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(350);
const TILE: f32 = 104.;

impl AppRoot {
    pub(in crate::ui) fn open_gif_picker(&mut self, pos: gpui::Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected.is_none() {
            return;
        }
        self.gif_search.update(cx, |state, cx| state.set_value("", window, cx));
        self.gif_query.clear();
        self.gif_focus_pending = true;
        self.gif_picker = Some(pos);
        self.search_gifs_now(cx);
        cx.notify();
    }

    /// Search once typing has paused.
    pub(super) fn search_gifs_soon(&mut self, cx: &mut Context<Self>) {
        self.gif_search_seq += 1;
        let seq = self.gif_search_seq;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEARCH_DEBOUNCE).await;
            this.update(cx, |this, cx| {
                if this.gif_search_seq == seq && this.gif_picker.is_some() {
                    this.search_gifs_now(cx);
                }
            })
            .ok();
        })
        .detach();
    }

    fn search_gifs_now(&mut self, cx: &mut Context<Self>) {
        self.gif_search_seq += 1;
        let seq = self.gif_search_seq;
        let client = self.client.clone();
        let query = self.gif_query.trim().to_string();
        self.spawn_api(cx, async move { client.search_gifs(&query).await }, move |this, result, cx| {
            if this.gif_search_seq != seq {
                return;
            }
            match result {
                Ok(gifs) => {
                    this.gifs = gifs;
                    cx.notify();
                }
                Err(e) => log::warn!("gif search: {e:#}"),
            }
        });
    }

    fn send_gif(&mut self, gif: Gif, cx: &mut Context<Self>) {
        let Some(conv) = self.selected.clone() else { return };
        self.gif_picker = None;
        let client = self.client.clone();
        self.spawn_api(cx, async move { client.send_gif(&conv, &gif).await }, |this, result, cx| {
            if let Err(e) = result {
                this.status = Some(format!("GIF not sent: {e:#}"));
            }
            this.load_messages(true, cx);
            cx.notify();
        });
        cx.notify();
    }

    pub(super) fn render_gif_picker(&self, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let mut grid = v_flex().gap(px(4.));
        for row in self.gifs.chunks(3) {
            let mut r = h_flex().gap(px(4.));
            for gif in row {
                let pick = gif.clone();
                r = r.child(
                    div()
                        .id(SharedString::from(format!("gif-{}", gif.url)))
                        .size(px(TILE))
                        .rounded(px(6.))
                        .overflow_hidden()
                        .bg(t.inset)
                        .cursor_pointer()
                        .hover(|d| d.opacity(0.85))
                        .active(|d| d.opacity(0.7))
                        .child(
                            gpui::img(gpui::SharedUri::from(gif.preview.clone()))
                                .size_full()
                                .object_fit(gpui::ObjectFit::Cover),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.send_gif(pick.clone(), cx))),
                );
            }
            grid = grid.child(r);
        }
        if self.gifs.is_empty() {
            grid = grid.child(
                div()
                    .h(px(80.))
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.))
                    .text_color(t.text_tertiary)
                    .child(if self.gif_query.trim().is_empty() { "Loading GIFs…" } else { "No GIFs for that" }),
            );
        }
        let panel = v_flex()
            .w(px(TILE * 3. + 4. * 2. + 12.))
            .bg(t.raised)
            .rounded(px(10.))
            .border_1()
            .border_color(t.border_strong)
            .occlude()
            .child(
                h_flex()
                    .px(px(10.))
                    .h(px(36.))
                    .gap(px(8.))
                    .items_center()
                    .border_b_1()
                    .border_color(t.border)
                    .child(icon("search", 14., t.text_tertiary))
                    .child(div().flex_1().child(Input::new(&self.gif_search).appearance(false)))
                    .child(div().text_size(px(10.)).text_color(t.text_ghost).child("GIPHY")),
            )
            .child(div().id("gif-grid").p(px(6.)).max_h(px(340.)).overflow_y_scroll().child(grid))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation());
        overlay::Overlay::popover("gif-picker", pos, 60)
            .anchor(gpui::Anchor::BottomRight)
            .pop(0., 4.)
            .render(panel.into_any_element(), overlay::Layer::GifPicker, cx)
    }
}
