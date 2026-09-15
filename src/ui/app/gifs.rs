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
        if chat!(self).selected.is_none() {
            return;
        }
        self.gif_search.update(cx, |state, cx| state.set_value("", window, cx));
        self.gif_query.clear();
        self.gif_focus_pending = true;
        self.overlays_pane = self.pane;
        self.gif_picker = Some(pos);
        self.search_gifs_now(cx);
        cx.notify();
    }

    /// Search once typing has paused.
    pub(super) fn search_gifs_soon(&mut self, cx: &mut Context<Self>) {
        // The picker is the pane's that opened it, whichever window it is in.
        self.enter(self.overlays_pane);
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
        let pane = self.pane;
        self.spawn_api(cx, async move { client.search_gifs(&query).await }, move |this, result, cx| {
            this.enter(pane);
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
        let Some(conv) = chat!(self).selected.clone() else { return };
        self.gif_picker = None;
        let client = self.client.clone();
        let pane = self.pane;
        self.spawn_api(cx, async move { client.send_gif(&conv, &gif).await }, move |this, result, cx| {
            this.enter(pane);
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
        // Rows of three tiles, built only as they scroll into view, every
        // tile playing (the official picker's animated WebP renditions).
        let rows: std::rc::Rc<Vec<Vec<Gif>>> = std::rc::Rc::new(self.gifs.chunks(3).map(|c| c.to_vec()).collect());
        let app = cx.entity();
        let list = gpui::uniform_list("gif-grid", rows.len(), {
            let rows = rows.clone();
            move |range, _window, _cx| {
                range
                    .map(|ix| {
                        let mut r = h_flex().h(px(TILE + 4.)).gap(px(4.)).pb(px(4.));
                        for gif in &rows[ix] {
                            let (app, pick) = (app.clone(), gif.clone());
                            r = r.child(
                                // A plain cell like the emoji picker's: no id
                                // of its own, so it adds no hitbox to confuse
                                // scroll routing. The image carries the id
                                // gpui needs to animate it.
                                div()
                                    .size(px(TILE))
                                    .rounded(px(6.))
                                    .overflow_hidden()
                                    .bg(t.inset)
                                    .cursor_pointer()
                                    .child(
                                        gpui::img(gpui::SharedUri::from(gif.webp.clone()))
                                            .id(SharedString::from(format!("gif-img-{}", gif.url)))
                                            .size_full()
                                            .object_fit(gpui::ObjectFit::Cover),
                                    )
                                    .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
                                        let gif = pick.clone();
                                        app.update(cx, |this, cx| this.send_gif(gif, cx));
                                    }),
                            );
                        }
                        r.into_any_element()
                    })
                    .collect::<Vec<_>>()
            }
        })
        .track_scroll(&self.gif_scroll)
        .size_full();
        let grid_h = if rows.is_empty() { 0. } else { (rows.len() as f32 * (TILE + 4.)).min(340.) };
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
            let target = uniform_target(&self.gif_scroll);
            div()
                .id("gif-grid-scroll")
                .relative()
                .w_full()
                .h(px(grid_h))
                .on_scroll_wheel(cx.listener(|this, e: &gpui::ScrollWheelEvent, window, cx| {
                    this.gif_smooth.on_wheel(&uniform_target(&this.gif_scroll), e, window.viewport_size(), true);
                    cx.notify();
                }))
                .map(|d| self.autoscroll_on_middle_click(d, &target, cx))
                .child(list)
                .child(crate::ui::scrollbar::vertical(&target, &self.gif_bar))
                .into_any_element()
        };
        let panel = v_flex()
            .w(px(TILE * 3. + 4. * 2. + 12.))
            .map(|d| t.glass(d))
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
        // Placed like the emoji picker: at the click, snapped up into the
        // window. (Anchoring the panel by its bottom-right corner put its
        // hitboxes elsewhere than its pixels: wheel events never reached it.)
        overlay::Overlay::popover("gif-picker", pos, 60).render(panel.into_any_element(), overlay::Layer::GifPicker, cx)
    }
}
