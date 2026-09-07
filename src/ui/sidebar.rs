//! The sidebar (header, actions, the virtualized chat/teams list, footer) as
//! its own view, rendered from a snapshot of the app's state rather than by
//! reading the app. That keeps it a *cached* view: gpui reuses its layout
//! and paint on every frame in which the snapshot didn't change, so a
//! scrolling transcript no longer re-lays out the sidebar sixty times a
//! second. Anything that should change what the sidebar shows goes through
//! [`SidebarData`]; `AppRoot` rebuilds it each frame and pushes it here only
//! when it differs.

use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

use gpui::prelude::*;
use gpui::{
    div, px, size, AnyElement, Context, FontWeight, InteractiveElement, IntoElement,
    ListSizingBehavior, ParentElement, Pixels, Render, SharedString, Size,
    StatefulInteractiveElement, Styled, WeakEntity, Window,
};
use gpui_component::{h_flex, v_flex, v_virtual_list, Icon, IconName, InteractiveElementExt as _, VirtualListScrollHandle};

use super::app::{rel_time, AppRoot, ChatVm, SideRow, RECENT_PAGE};
use super::icons::icon as svg_icon;
use super::look::Look;
use super::scrollbar::ScrollbarState;
use crate::theme::Theme;
use crate::util::PreviewIcon;

pub const SIDEBAR_W: f32 = 280.;

/// Everything the sidebar draws from.
#[derive(Clone, PartialEq)]
pub struct SidebarData {
    pub rows: Vec<SideRow>,
    pub selected: Option<String>,
    /// The chat view is showing (so the selected chat's row is highlighted).
    pub chat_view: bool,
    pub calendar_active: bool,
    pub activity_active: bool,
    /// Feed rows newer than the last look at the feed.
    pub activity_unread: usize,
    pub look: Look,
    pub my_id: String,
    pub my_name: String,
    /// Our availability ("Available", "Busy", …), for the footer's dot.
    pub my_availability: Option<String>,
    /// Others' availability by object id, for the dots on 1:1 rows.
    pub presence: HashMap<String, String>,
    /// The chat list is being (re)loaded, and has been for a moment.
    pub loading: bool,
}

pub struct SidebarView {
    app: WeakEntity<AppRoot>,
    data: SidebarData,
    scroll: VirtualListScrollHandle,
    bar: Rc<ScrollbarState>,
    /// When this view last rebuilt its element tree (for the debug outline).
    pub last_render: Instant,
}

impl SidebarView {
    pub fn new(app: WeakEntity<AppRoot>, data: SidebarData, scroll: VirtualListScrollHandle, bar: Rc<ScrollbarState>) -> Self {
        Self { app, data, scroll, bar, last_render: Instant::now() }
    }

    /// Take a fresh snapshot; re-render only if it differs.
    pub fn set_data(&mut self, data: SidebarData, cx: &mut Context<Self>) {
        if data != self.data {
            self.data = data;
            cx.notify();
        }
    }

    /// Something outside the snapshot moved (the scroll offset, the theme).
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        cx.notify();
    }

    fn with_app(&self, cx: &mut Context<Self>, f: impl FnOnce(&mut AppRoot, &mut Context<AppRoot>)) {
        let _ = self.app.update(cx, f);
    }

    fn render_side_row(&self, ix: usize, _window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        let look = self.data.look.clone();
        let Some(row) = self.data.rows.get(ix).cloned() else {
            return div().into_any_element();
        };
        // Rows carry the sidebar's horizontal padding themselves so the
        // virtual list (and its scrollbar) can span the full sidebar width.
        let inner: AnyElement = match row {
            SideRow::Section { key, label, expanded } => div()
                .id(SharedString::from(format!("h-{key}")))
                .h(px(28.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(4.))
                .cursor_pointer()
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.text_tertiary)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let key = key.clone();
                    this.with_app(cx, |app, cx| app.toggle(&key, true, cx));
                }))
                .child(
                    Icon::new(if expanded { IconName::ChevronDown } else { IconName::ChevronRight })
                        .size(px(12.))
                        .text_color(t.text_ghost),
                )
                .child(label)
                .into_any_element(),
            SideRow::Conv(chat) => self.render_conv_row(&chat, false, cx),
            SideRow::Channel(chat) => self.render_conv_row(&chat, true, cx),
            SideRow::ShowMore { remaining } => {
                let next = remaining.min(RECENT_PAGE);
                div()
                    .id("show-more-recent")
                    .w_full()
                    .h(px(32.))
                    .pl(px(40.))
                    .pr(px(8.))
                    .flex()
                    .items_center()
                    .rounded(px(7.))
                    .cursor_pointer()
                    .text_size(px(13.))
                    .text_color(t.accent)
                    .hover(|d| d.bg(t.sidebar_item_background))
                    .active(|e| e.opacity(0.7))
                    .on_click(cx.listener(|this, _, _, cx| this.with_app(cx, |app, cx| app.show_more_recent(cx))))
                    .child(format!("Show {next} more"))
                    .into_any_element()
            }
            SideRow::Team { id, name, expanded } => {
                let (bg, fg) = super::app::avatar_colors(&id);
                h_flex()
                    .id(SharedString::from(format!("t-{id}")))
                    .w_full()
                    .h(px(36.))
                    .px(px(6.))
                    .gap(px(6.))
                    .rounded(px(7.))
                    .items_center()
                    .cursor_pointer()
                    .hover(|d| d.bg(t.sidebar_item_background))
                    .active(|e| e.opacity(0.7))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let id = id.clone();
                        this.with_app(cx, |app, cx| app.toggle(&id, false, cx));
                    }))
                    .child(
                        Icon::new(if expanded { IconName::ChevronDown } else { IconName::ChevronRight })
                            .size(px(12.))
                            .text_color(t.text_ghost),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .size(px(20.))
                            .rounded(px(5.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(bg)
                            .text_color(fg)
                            .text_size(px(10.))
                            .font_weight(FontWeight::BOLD)
                            .child(super::app::initials(&look.shown_name(&name))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .map(|d| look.name_clip(d))
                            .text_size(px(13.))
                            .text_color(t.text)
                            .child(look.name_el(&name)),
                    )
                    .into_any_element()
            }
        };
        div().size_full().px(px(10.)).child(inner).into_any_element()
    }

    fn render_conv_row(&self, chat: &ChatVm, channel: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        let look = &self.data.look;
        let is_sel = self.data.chat_view && self.data.selected.as_deref() == Some(chat.id.as_str());
        let id = chat.id.clone();
        let title = chat.title.clone();

        if channel {
            return h_flex()
                .id(SharedString::from(format!("ch-{}", chat.id)))
                .w_full()
                .h(px(30.))
                .pl(px(30.))
                .pr(px(8.))
                .gap(px(6.))
                .rounded(px(7.))
                .items_center()
                .cursor_pointer()
                .when(is_sel, |d| d.bg(t.sidebar_item_background))
                .hover(|d| d.bg(t.sidebar_item_background))
                .active(|e| e.opacity(0.7))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let (id, title) = (id.clone(), title.clone());
                    this.with_app(cx, |app, cx| app.select_conversation(id, title, cx));
                }))
                .child(if chat.private_channel {
                    svg_icon("lock", 12., t.text_ghost).into_any_element()
                } else {
                    div().text_size(px(13.)).text_color(t.text_ghost).child("#").into_any_element()
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .map(|d| look.name_clip(d))
                        .text_size(px(13.))
                        .text_color(t.text_secondary)
                        .child(look.chat_title_el(chat)),
                )
                .into_any_element();
        }

        let avatar = look.chat_avatar_el(chat, 32.);
        let menu_id = chat.id.clone();
        let menu_unread = chat.unread;
        // A presence dot on people (1:1 chats), as the official client shows.
        let availability = chat.user_id.as_deref().and_then(|id| self.data.presence.get(id)).cloned();
        let avatar: AnyElement = match availability {
            Some(av) => div()
                .relative()
                .flex_none()
                .child(avatar)
                .child(
                    div()
                        .absolute()
                        .right(px(-1.))
                        .bottom(px(-1.))
                        .size(px(11.))
                        .rounded_full()
                        .bg(super::app::presence_color(Some(&av), &t))
                        .border_2()
                        .border_color(if is_sel { t.sidebar_item_background } else { t.sidebar }),
                )
                .into_any_element(),
            None => avatar.into_any_element(),
        };
        h_flex()
            .id(SharedString::from(format!("c-{}", chat.id)))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                    let (id, pos) = (menu_id.clone(), e.position);
                    this.with_app(cx, move |app, cx| app.open_sidebar_menu(id, menu_unread, pos, cx));
                }),
            )
            .w_full()
            .h(px(52.))
            .px(px(8.))
            .gap(px(10.))
            .rounded(px(7.))
            .items_center()
            .cursor_pointer()
            .when(is_sel, |d| d.bg(t.sidebar_item_background))
            .hover(|d| d.bg(t.sidebar_item_background))
            .on_click(cx.listener(move |this, _, _, cx| {
                let (id, title) = (id.clone(), title.clone());
                this.with_app(cx, |app, cx| app.select_conversation(id, title, cx));
            }))
            .child(avatar)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap(px(1.))
                    .child(
                        div()
                            .map(|d| look.name_clip(d))
                            .text_size(px(13.5))
                            .text_color(t.text)
                            .when(chat.unread, |d| d.font_weight(FontWeight::SEMIBOLD))
                            .child(look.chat_title_el(chat)),
                    )
                    .child(match chat.preview_icon {
                        None => div()
                            .truncate()
                            .text_size(px(12.5))
                            .text_color(t.text_tertiary)
                            .child(chat.preview.clone()),
                        Some(kind) => {
                            // "You: " stays in front of the icon.
                            let (prefix, rest) = chat
                                .preview
                                .strip_prefix("You: ")
                                .map(|r| ("You: ", r))
                                .unwrap_or(("", chat.preview.as_str()));
                            let name = match kind {
                                PreviewIcon::Image => "image",
                                PreviewIcon::File => "paperclip",
                                PreviewIcon::Video => "video",
                            };
                            h_flex()
                                .min_w_0()
                                .items_center()
                                .gap(px(3.))
                                .text_size(px(12.5))
                                .text_color(t.text_tertiary)
                                .when(!prefix.is_empty(), |d| d.child(div().flex_none().child(prefix)))
                                .child(svg_icon(name, 13., t.text_tertiary))
                                .child(div().min_w_0().truncate().child(rest.to_string()))
                        }
                    }),
            )
            .child(
                v_flex()
                    .flex_shrink_0()
                    .h(px(36.))
                    .items_end()
                    .justify_between()
                    .child(if chat.unread {
                        div().size(px(7.)).rounded_full().bg(t.accent).into_any_element()
                    } else {
                        div().into_any_element()
                    })
                    .children(
                        chat.last_time
                            .as_deref()
                            .and_then(rel_time)
                            .map(|age| div().text_size(px(11.)).text_color(t.text_ghost).child(age)),
                    ),
            )
            .into_any_element()
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let look = &self.data.look;
        let me = self.data.my_id.clone();
        let avatar = look.avatar_el(&look.shown_name(&self.data.my_name), &me, Some(&me), 24.);
        let dot = super::app::presence_color(self.data.my_availability.as_deref(), &t);
        let avatar = div()
            .id("me-avatar")
            .relative()
            .size(px(24.))
            .cursor_pointer()
            .child(avatar)
            .child(
                div()
                    .absolute()
                    .right(px(-2.))
                    .bottom(px(-2.))
                    .size(px(10.))
                    .rounded_full()
                    .bg(dot)
                    .border_2()
                    .border_color(t.canvas),
            )
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, e: &gpui::MouseDownEvent, _, cx| {
                    let pos = e.position;
                    this.with_app(cx, move |app, cx| app.open_presence_menu(pos, cx));
                }),
            );
        let unread = self.data.activity_unread;
        let activity = glyph_button("open-activity", Icon::new(IconName::Bell).size(px(16.)).text_color(t.text_tertiary), self.data.activity_active, &t)
            .when(unread > 0, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(-3.))
                        .right(px(-5.))
                        .h(px(15.))
                        .min_w(px(15.))
                        .px(px(4.))
                        .rounded(px(8.))
                        .bg(t.accent)
                        .border_2()
                        .border_color(t.canvas)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(9.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(gpui::white())
                        .child(if unread > 99 { "99+".to_string() } else { unread.to_string() }),
                )
            })
            .on_click(cx.listener(|this, _, _, cx| this.with_app(cx, |app, cx| app.show_activity(cx))));
        h_flex()
            .h(px(44.))
            .px(px(12.))
            .items_center()
            .gap(px(4.))
            .border_t_1()
            .border_color(t.border)
            .child(
                glyph_button("open-settings", Icon::new(IconName::Settings).size(px(16.)).text_color(t.text_tertiary), false, &t).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.with_app(cx, |app, cx| app.open_settings(super::settings::SettingsPage::General, cx))
                    }),
                ),
            )
            .child(
                glyph_button("open-calendar", Icon::new(IconName::Calendar).size(px(16.)).text_color(t.text_tertiary), self.data.calendar_active, &t)
                    .on_click(cx.listener(|this, _, _, cx| this.with_app(cx, |app, cx| app.show_calendar(cx)))),
            )
            .child(activity)
            .child(div().flex_1())
            .child(avatar)
    }
}

/// A 26 px square icon button (settings, calendar, activity, new chat):
/// one rhythm from the header row to the footer.
fn glyph_button(id: &'static str, glyph: impl IntoElement, selected: bool, t: &Theme) -> gpui::Stateful<gpui::Div> {
    let hover = t.overlay;
    div()
        .id(id)
        .relative()
        .size(px(26.))
        .flex_none()
        .rounded(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .when(selected, |e| e.bg(t.sidebar_item_background))
        .hover(move |e| e.bg(hover))
        .active(|e| e.opacity(0.7))
        .child(glyph)
}

impl Render for SidebarView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.last_render = Instant::now();
        let t = Theme::current(cx);
        let sizes: Rc<Vec<Size<Pixels>>> = Rc::new(
            self.data
                .rows
                .iter()
                .map(|r| match r {
                    SideRow::Section { .. } => size(px(SIDEBAR_W), px(30.)),
                    SideRow::Conv(_) => size(px(SIDEBAR_W), px(52.)),
                    SideRow::Team { .. } => size(px(SIDEBAR_W), px(38.)),
                    SideRow::Channel(_) => size(px(SIDEBAR_W), px(32.)),
                    SideRow::ShowMore { .. } => size(px(SIDEBAR_W), px(34.)),
                })
                .collect(),
        );


        let scroll_handle = self.scroll.base_handle().clone();
        v_flex()
            .w(px(SIDEBAR_W))
            .h_full()
            .flex_none()
            .bg(t.sidebar)
            .border_r_1()
            .border_color(t.sidebar_border)
            .child(
                h_flex()
                    .h(px(44.))
                    .px(px(12.))
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .id("collapse-sidebar")
                            .size(px(26.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|e| e.bg(t.overlay))
                            .active(|e| e.opacity(0.7))
                            .child(Icon::new(IconName::PanelLeft).size(px(16.)).text_color(t.text_tertiary))
                            .on_click(cx.listener(|this, _, _, cx| this.with_app(cx, |app, cx| app.collapse_sidebar(cx)))),
                    )
                    .child(
                        div()
                            .id("sidebar-drag")
                            .flex_1()
                            .h_full()
                            .flex()
                            .items_center()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(t.text)
                            .on_double_click(cx.listener(|_, _, window, cx| {
                                window.zoom_window();
                                cx.notify();
                            }))
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _, _, cx| this.with_app(cx, |app, _| app.titlebar_move_armed = true)),
                            )
                            .on_mouse_up(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _, _, cx| this.with_app(cx, |app, _| app.titlebar_move_armed = false)),
                            )
                            .on_mouse_move(cx.listener(|this, _, window, cx| {
                                let mut armed = false;
                                this.with_app(cx, |app, _| armed = std::mem::take(&mut app.titlebar_move_armed));
                                if armed {
                                    AppRoot::begin_window_move(window, cx);
                                }
                            }))
                            .child("Teams")
                            .when(self.data.loading, |d| {
                                d.child(div().ml(px(8.)).child(super::motion::spinner("sidebar-loading", 13., t.text_tertiary)))
                            }),
                    ),
            )
            // Search, with "New chat" as a glyph beside it: one row, like
            // T3 Code's sidebar header.
            .child(
                h_flex()
                    .px(px(10.))
                    .pb(px(6.))
                    .gap(px(4.))
                    .items_center()
                    .child(
                        div()
                            .id("act-search")
                            .flex_1()
                            .min_w_0()
                            .h(px(30.))
                            .px(px(8.))
                            .rounded(px(7.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .cursor_pointer()
                            .hover(|e| e.bg(t.sidebar_item_background))
                            .active(|e| e.opacity(0.7))
                            .child(Icon::new(IconName::Search).size(px(15.)).text_color(t.text_tertiary))
                            .child(div().text_size(px(13.)).text_color(t.text_tertiary).child("Search"))
                            .on_click(cx.listener(|this, _, _, cx| this.with_app(cx, |app, cx| app.open_search(cx)))),
                    )
                    .child(
                        glyph_button("act-new", svg_icon("pencil", 15., t.text_secondary), false, &t)
                            .on_click(cx.listener(|this, _, _, cx| this.with_app(cx, |app, cx| app.open_new_chat(cx)))),
                    ),
            )
            // Virtualized chat / teams list.
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        // The scrollbar overlays the list's viewport, so the
                        // list must span the full sidebar width for the thumb
                        // to hug the edge — rows carry the horizontal padding.
                        v_virtual_list(cx.entity(), "sidebar", sizes, move |this, range, w, cx| {
                            range.map(|i| this.render_side_row(i, w, cx)).collect::<Vec<_>>()
                        })
                        .size_full()
                        .with_sizing_behavior(ListSizingBehavior::Auto)
                        .track_scroll(&self.scroll),
                    )
                    .on_scroll_wheel(cx.listener(|this, e: &gpui::ScrollWheelEvent, window, cx| {
                        let e = e.clone();
                        let size = window.viewport_size();
                        this.with_app(cx, |app, cx| app.sidebar_wheel(&e, size, cx));
                    }))
                    .on_mouse_down(
                        gpui::MouseButton::Middle,
                        cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                            let handle = scroll_handle.clone();
                            let at = e.position;
                            this.with_app(cx, |app, cx| app.start_autoscroll(super::scroll_target::ScrollTarget::Handle(handle), at, cx));
                            cx.stop_propagation();
                        }),
                    )
                    .child(super::scrollbar::vertical(&super::scroll_target::ScrollTarget::from(self.scroll.base_handle()), &self.bar)),
            )
            .child(self.render_footer(cx))
    }
}

