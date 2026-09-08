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
        // Rows of three tiles, built only as they scroll into view. Each
        // tile shows its still; the one under the pointer plays.
        let rows: std::rc::Rc<Vec<Vec<Gif>>> = std::rc::Rc::new(self.gifs.chunks(3).map(|c| c.to_vec()).collect());
        let hovered = self.gif_hovered.clone();
        let app = cx.entity();
        let list = gpui::uniform_list("gif-grid", rows.len(), {
            let rows = rows.clone();
            move |range, _window, _cx| {
                range
                    .map(|ix| {
                        let mut r = h_flex().h(px(TILE + 4.)).gap(px(4.)).pb(px(4.));
                        for gif in &rows[ix] {
                            let playing = hovered.as_deref() == Some(gif.url.as_str());
                            let src = if playing { gif.preview.clone() } else { gif.still.clone() };
                            let (pick, hover_url) = (gif.clone(), gif.url.clone());
                            let (app_pick, app_hover) = (app.clone(), app.clone());
                            r = r.child(
                                div()
                                    .id(SharedString::from(format!("gif-{}", gif.url)))
                                    .size(px(TILE))
                                    .rounded(px(6.))
                                    .overflow_hidden()
                                    .bg(t.inset)
                                    .cursor_pointer()
                                    .active(|d| d.opacity(0.7))
                                    // The image needs an id of its own to be animated.
                                    .child(
                                        gpui::img(gpui::SharedUri::from(src))
                                            .id(SharedString::from(format!("gif-img-{}", gif.url)))
                                            .size_full()
                                            .object_fit(gpui::ObjectFit::Cover),
                                    )
                                    .on_hover(move |h: &bool, _, cx| {
                                        let url = hover_url.clone();
                                        app_hover
                                            .update(cx, |this, cx| {
                                                let now = if *h { Some(url.clone()) } else { None };
                                                if this.gif_hovered != now && (*h || this.gif_hovered.as_deref() == Some(url.as_str())) {
                                                    this.gif_hovered = now;
                                                    cx.notify();
                                                }
                                            });
                                    })
                                    .on_click(move |_, _, cx| {
                                        let gif = pick.clone();
                                        app_pick.update(cx, |this, cx| this.send_gif(gif, cx));
                                    }),
                            );
                        }
                        r.into_any_element()
                    })
                    .collect::<Vec<_>>()
            }
        })
        .track_scroll(&self.gif_scroll)
        .h(px(if rows.is_empty() { 0. } else { (rows.len() as f32 * (TILE + 4.)).min(340.) }))
        .w_full();
        let grid: AnyElement = if self.gifs.is_empty() {
            div()
                .h(px(80.))
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(12.))
                .text_color(t.text_tertiary)
                .child(if self.gif_query.trim().is_empty() { "Loading GIFs…" } else { "No GIFs for that" })
                .into_any_element()
        } else {
            div()
                .id("gif-grid-scroll")
                .relative()
                .w_full()
                .on_scroll_wheel(cx.listener(|this, e: &gpui::ScrollWheelEvent, window, cx| {
                    this.gif_smooth.on_wheel(&uniform_target(&this.gif_scroll), e, window.viewport_size(), true);
                    cx.notify();
                }))
                .child(list)
                .into_any_element()
        };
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
            .child(div().p(px(6.)).child(grid))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation());
        overlay::Overlay::popover("gif-picker", pos, 60)
            .anchor(gpui::Anchor::BottomRight)
            .pop(0., 4.)
            .render(panel.into_any_element(), overlay::Layer::GifPicker, cx)
    }
}
