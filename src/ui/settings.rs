//! The settings page, laid out like Waku's: it replaces the window's content
//! with a sidebar (back, search, pages) and a content column of raised cards.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, px, AnyElement, App, Context, FontWeight, InteractiveElement, IntoElement,
    ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled, Window,
};
use gpui_component::input::Input;
use gpui_component::InteractiveElementExt as _;

use super::app::{AppRoot, CloseAction};
use super::icons::icon;
use crate::theme::{Theme, ThemePreference};

const SETTINGS_CONTENT_MAX_WIDTH: f32 = 760.0;
const SETTINGS_SIDEBAR_WIDTH: f32 = 280.0;

/// A page of the settings sidebar.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SettingsPage {
    General,
    Appearance,
}

impl SettingsPage {
    /// Pages in sidebar order, with the icon and the keywords the search
    /// field filters against.
    const ALL: [(SettingsPage, &'static str, &'static str, &'static str); 2] = [
        (SettingsPage::General, "General", "settings", "general meetings calls window"),
        (SettingsPage::Appearance, "Appearance", "appearance", "appearance theme dark light system"),
    ];

    fn label(self) -> &'static str {
        Self::ALL.iter().find(|(p, ..)| *p == self).map(|(_, l, ..)| *l).unwrap_or("")
    }
}

/// The sidebar rows the query leaves visible, in display order.
fn visible_pages(query: &str) -> impl Iterator<Item = (SettingsPage, &'static str, &'static str)> + '_ {
    SettingsPage::ALL
        .into_iter()
        .filter_map(move |(page, label, icon, keywords)| (query.is_empty() || keywords.contains(query)).then_some((page, label, icon)))
}

/// Waku's switch: a 36×20 pill, filled with the inverse color when on.
/// A toggle. The knob slides to its new rest for the flip the user just
/// made (`just_flipped`), and is simply drawn in place otherwise.
fn toggle_switch<E: 'static>(
    id: &'static str,
    on: bool,
    just_flipped: bool,
    theme: Theme,
    cx: &mut Context<E>,
    activate: impl Fn(&mut E, &mut Window, &mut Context<E>) + 'static,
) -> Stateful<gpui::Div> {
    const TRAVEL: f32 = 16.;
    let rest = if on { TRAVEL } else { 0. };
    let knob = div().size(px(14.)).rounded_full().bg(if on { theme.on_inverse } else { theme.text_tertiary });
    let knob: AnyElement = if just_flipped {
        super::motion::knob_slide(SharedString::from(format!("{id}-knob-{on}")), knob, TRAVEL - rest, rest)
    } else {
        knob.ml(px(rest)).into_any_element()
    };
    div()
        .id(id)
        .w(px(36.))
        .h(px(20.))
        .p(px(2.))
        .flex_none()
        .rounded_full()
        .cursor_pointer()
        .bg(if on { theme.inverse } else { theme.inset })
        .border_1()
        .border_color(if on { theme.inverse } else { theme.border_strong })
        .flex()
        .items_center()
        .active(|e| e.opacity(0.8))
        .child(knob)
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            activate(this, window, cx);
        }))
}

/// A card row: title + description on the left, a control on the right.
fn setting_row(theme: Theme, title: &'static str, description: &'static str, control: AnyElement) -> gpui::Div {
    div()
        .w_full()
        .min_h(px(60.))
        .px(px(20.))
        .py(px(12.))
        .flex()
        .items_center()
        .gap(px(24.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().text_size(px(13.5)).font_weight(FontWeight::MEDIUM).text_color(theme.text).child(title))
                .child(div().mt(px(5.)).text_size(px(12.5)).line_height(px(18.)).text_color(theme.text_secondary).child(description)),
        )
        .child(control)
}

/// A raised card of rows separated by hairlines.
fn card(theme: Theme, rows: Vec<gpui::Div>) -> gpui::Div {
    let mut c = div().mt(px(15.)).w_full().flex().flex_col().rounded(px(13.)).overflow_hidden().bg(theme.raised);
    let n = rows.len();
    for (i, row) in rows.into_iter().enumerate() {
        c = c.child(row);
        if i + 1 < n {
            c = c.child(div().mx(px(20.)).h(px(1.)).bg(theme.border));
        }
    }
    c
}

impl AppRoot {
    /// Show the settings page (the window's content becomes settings).
    /// Remember the toggle the user just flipped: its knob slides, while a
    /// knob merely being drawn stays put.
    pub(super) fn note_toggle(&mut self, id: &'static str) {
        self.toggle_flipped = Some((id, std::time::Instant::now()));
    }

    fn toggle_just_flipped(&self, id: &'static str) -> bool {
        self.toggle_flipped
            .is_some_and(|(flipped, at)| flipped == id && at.elapsed() < std::time::Duration::from_millis(600))
    }

    pub(super) fn open_settings(&mut self, page: SettingsPage, cx: &mut Context<Self>) {
        self.transcript_leaving();
        self.settings_page = Some(page);
        self.settings_theme_menu_open = false;
        cx.notify();
    }

    pub(super) fn close_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_page = None;
        self.settings_theme_menu_open = false;
        self.transcript_returned(cx);
        cx.notify();
    }

    fn settings_search_query(&self, cx: &App) -> String {
        self.settings_search.read(cx).value().trim().to_lowercase()
    }

    pub(super) fn render_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::current(cx);
        div()
            .size_full()
            .flex()
            .bg(theme.canvas)
            .text_color(theme.text)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.settings_theme_menu_open {
                        this.settings_theme_menu_open = false;
                        cx.notify();
                    }
                }),
            )
            .child(self.render_settings_sidebar(cx))
            .child(self.render_settings_content(window, cx))
            .into_any_element()
    }

    fn render_settings_sidebar(&self, cx: &mut Context<Self>) -> gpui::Div {
        let theme = Theme::current(cx);
        let current = self.settings_page.unwrap_or(SettingsPage::General);
        let query = self.settings_search_query(cx);
        let mut navigation = div().flex().flex_col().gap(px(3.));
        for (page, label, icon_name) in visible_pages(&query) {
            let selected = current == page;
            navigation = navigation.child(
                div()
                    .id(SharedString::from(format!("settings-tab-{}", label.to_lowercase())))
                    .h(px(36.))
                    .px(px(11.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .cursor_pointer()
                    .text_size(px(13.))
                    .text_color(if selected { theme.text } else { theme.text_secondary })
                    .when(selected, |e| e.bg(theme.sidebar_item_background))
                    .hover(|e| e.bg(theme.sidebar_item_background))
                    .active(|e| e.opacity(0.7))
                    .child(icon(icon_name, 15., if selected { theme.text_secondary } else { theme.text_tertiary }))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| this.open_settings(page, cx))),
            );
        }
        div()
            .w(px(SETTINGS_SIDEBAR_WIDTH))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(theme.sidebar)
            .child(self.settings_drag_region("settings-sidebar-titlebar", cx).h(px(12.)))
            .child(
                div().px(px(12.)).child(
                    div()
                        .id("settings-back")
                        .h(px(34.))
                        .px(px(9.))
                        .rounded(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(9.))
                        .cursor_pointer()
                        .text_size(px(13.))
                        .text_color(theme.text_secondary)
                        .hover(|e| e.bg(theme.overlay))
                        .active(|e| e.opacity(0.7))
                        .child(icon("arrow-left", 15., theme.text_tertiary))
                        .child("Back")
                        .on_click(cx.listener(|this, _, _, cx| this.close_settings(cx))),
                ),
            )
            .child(
                div().px(px(12.)).pt(px(8.)).child(
                    div()
                        .h(px(32.))
                        .px(px(9.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(theme.border_strong)
                        .bg(theme.inset)
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .child(icon("search", 13., theme.text_tertiary))
                        .child(div().flex_1().min_w_0().child(Input::new(&self.settings_search).appearance(false))),
                ),
            )
            .child(div().h(px(18.)))
            .child(div().px(px(12.)).child(navigation))
            .child(div().flex_1())
            // A back button exactly where the sidebar's gear sits, so a
            // stray click on Settings is undone without moving the mouse.
            .child(
                div()
                    .h(px(44.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .border_t_1()
                    .border_color(theme.border)
                    .child(
                        div()
                            .id("settings-back-footer")
                            .size(px(26.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|e| e.bg(theme.overlay))
                            .active(|e| e.opacity(0.7))
                            .child(icon("arrow-left", 15., theme.text_tertiary))
                            .on_click(cx.listener(|this, _, _, cx| this.close_settings(cx))),
                    ),
            )
    }

    /// A titlebar strip the window can be dragged by (double-click zooms).
    fn settings_drag_region(&self, id: &'static str, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        div()
            .id(id)
            .flex_none()
            .on_double_click(cx.listener(|_, _, window, cx| {
                window.zoom_window();
                cx.notify();
            }))
            .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, _| this.titlebar_move_armed = true))
            .on_mouse_up(gpui::MouseButton::Left, cx.listener(|this, _, _, _| this.titlebar_move_armed = false))
            .on_mouse_move(cx.listener(|this, _, window, cx| {
                if this.titlebar_move_armed {
                    this.titlebar_move_armed = false;
                    AppRoot::begin_window_move(window, cx);
                }
            }))
    }

    fn render_settings_content(&mut self, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        let theme = Theme::current(cx);
        let page = self.settings_page.unwrap_or(SettingsPage::General);
        let content_scrolled = self.settings_scroll.offset().y < px(-1.);
        let body = match page {
            SettingsPage::General => self.render_general_settings(cx),
            SettingsPage::Appearance => self.render_appearance_settings(cx),
        };
        let inner = div()
            .w_full()
            .max_w(px(SETTINGS_CONTENT_MAX_WIDTH))
            .mx_auto()
            .child(div().pt(px(2.)).flex_none().text_size(px(18.)).font_weight(FontWeight::MEDIUM).text_color(theme.text).child(page.label()))
            .child(body);
        div()
            .flex_1()
            .h_full()
            .min_w_0()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(theme.sidebar_border)
            .bg(theme.surface)
            .child(
                self.settings_drag_region("settings-content-titlebar", cx)
                    .h(px(48.))
                    .pr(px(12.))
                    .flex()
                    .items_center()
                    .justify_end()
                    .child(super::app::window_controls_with(window, CloseAction::Window, cx))
                    .when(content_scrolled, |e| e.border_b_1().border_color(theme.border)),
            )
            .child(
                div().flex_1().min_h_0().relative().child(
                    div()
                        .id("settings-content-scroll")
                        .size_full()
                        .overflow_y_scroll()
                        .track_scroll(&self.settings_scroll)
                        .on_scroll_wheel(cx.listener(|this, e: &gpui::ScrollWheelEvent, window, cx| {
                            this.settings_smooth.on_wheel(&super::scroll_target::ScrollTarget::from(&this.settings_scroll), e, window.viewport_size(), true);
                            cx.notify();
                        }))
                        .map(|d| self.autoscroll_on_middle_click(d, &super::scroll_target::ScrollTarget::from(&self.settings_scroll), cx))
                        .pb(px(48.))
                        .px(px(32.))
                        .child(inner),
                )
                .child(super::scrollbar::vertical(&super::scroll_target::ScrollTarget::from(&self.settings_scroll), &self.settings_bar)),
            )
    }

    fn render_general_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::current(cx);
        let meeting_window = self.prefs.meeting_window;
        let read_receipts = self.prefs.read_receipts;
        let meeting_toggle = toggle_switch("meeting-window-toggle", meeting_window, self.toggle_just_flipped("meeting-window-toggle"), theme, cx, |this, _, cx| {
            this.note_toggle("meeting-window-toggle");
            this.toggle_meeting_window_pref(cx)
        });
        let receipts_toggle = toggle_switch("read-receipts-toggle", read_receipts, self.toggle_just_flipped("read-receipts-toggle"), theme, cx, |this, _, cx| {
            this.note_toggle("read-receipts-toggle");
            this.toggle_read_receipts_pref(cx)
        });
        let streamer_mode = self.prefs.streamer_mode;
        let streamer_toggle = toggle_switch("streamer-mode-toggle", streamer_mode, self.toggle_just_flipped("streamer-mode-toggle"), theme, cx, |this, _, cx| {
            this.note_toggle("streamer-mode-toggle");
            this.toggle_streamer_mode_pref(cx)
        });
        let notifications = self.prefs.notifications;
        let notifications_toggle = toggle_switch("notifications-toggle", notifications, self.toggle_just_flipped("notifications-toggle"), theme, cx, |this, _, cx| {
            this.note_toggle("notifications-toggle");
            this.toggle_notifications_pref(cx)
        });
        let notification_sound = self.prefs.notification_sound;
        let sound_toggle = toggle_switch("notification-sound-toggle", notification_sound, self.toggle_just_flipped("notification-sound-toggle"), theme, cx, |this, _, cx| {
            this.note_toggle("notification-sound-toggle");
            this.toggle_notification_sound_pref(cx)
        });
        let anonymise = self.prefs.anonymise_file_names;
        let anonymise_toggle = toggle_switch("anonymise-files-toggle", anonymise, self.toggle_just_flipped("anonymise-files-toggle"), theme, cx, |this, _, cx| {
            this.note_toggle("anonymise-files-toggle");
            this.toggle_anonymise_file_names_pref(cx)
        });
        card(
            theme,
            vec![
                setting_row(
                    theme,
                    "Open meetings in a separate window",
                    "Meetings and calls get their own window, so the chat stays where it is. Off, they show over the main window.",
                    meeting_toggle.into_any_element(),
                ),
                setting_row(
                    theme,
                    "Read receipts",
                    "Let people know when you've seen their messages, and mark chats you read here as read in your other Teams clients.",
                    receipts_toggle.into_any_element(),
                ),
                setting_row(
                    theme,
                    "Notifications",
                    "A desktop notification for each new message that isn't in the chat you're looking at; click it to jump there. Muted chats and Do not disturb stay quiet.",
                    notifications_toggle.into_any_element(),
                ),
                setting_row(
                    theme,
                    "Notification sound",
                    "Play Teams' notification sound along with the notification.",
                    sound_toggle.into_any_element(),
                ),
                setting_row(
                    theme,
                    "Anonymise file names",
                    "Attachments go out under a made-up name (their extension kept), so what a file is called on this machine stays here. The mask on a staged attachment makes an exception.",
                    anonymise_toggle.into_any_element(),
                ),
                setting_row(
                    theme,
                    "Streamer mode",
                    "Blur people's names and show initials instead of profile pictures, so a stream or recording doesn't reveal who you talk to.",
                    streamer_toggle.into_any_element(),
                ),
            ],
        )
        .into_any_element()
    }

    fn render_appearance_settings(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::current(cx);
        let selected = self.prefs.theme;
        let open = self.settings_theme_menu_open;
        // Waku's outlined menu chip, with the menu as an anchored popover.
        let mut chip_wrap = div().relative().child(
            div()
                .id("theme-selector")
                .h(px(30.))
                .w(px(116.))
                .px(px(10.))
                .rounded(px(7.))
                .border_1()
                .border_color(theme.border_strong)
                .bg(theme.raised)
                .when(open, |e| e.bg(theme.overlay))
                .hover(|e| e.bg(theme.overlay))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .text_size(px(13.))
                .cursor_pointer()
                .child(div().min_w_0().text_color(theme.text_secondary).child(selected.label()))
                .child(icon("chevron-down", 10.5, theme.text_ghost))
                .on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.settings_theme_menu_open = !this.settings_theme_menu_open;
                    cx.notify();
                })),
        );
        if open {
            let mut menu = div()
                .id("theme-selector-menu")
                .min_w(px(176.))
                .py(px(4.))
                .rounded(px(9.))
                .border_1()
                .border_color(theme.border_strong)
                .bg(theme.raised)
                .shadow_lg()
                .flex()
                .flex_col()
                .occlude()
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation());
            for pref in ThemePreference::ALL {
                let is_sel = pref == selected;
                menu = menu.child(
                    div()
                        .id(SharedString::from(format!("theme-{}", pref.label().to_lowercase())))
                        .mx(px(4.))
                        .px(px(8.))
                        .min_h(px(26.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_size(px(12.5))
                        .cursor_pointer()
                        .text_color(if is_sel { theme.text } else { theme.text_secondary })
                        .when(is_sel, |e| e.font_weight(FontWeight::MEDIUM))
                        .hover(|e| e.bg(theme.overlay))
                        .child(div().flex_1().min_w_0().child(pref.label()))
                        .when(is_sel, |e| e.child(icon("check", 11., theme.text_tertiary)))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.settings_theme_menu_open = false;
                            this.set_theme_preference(pref, window, cx);
                        })),
                );
            }
            chip_wrap = chip_wrap.child(
                gpui::deferred(
                    gpui::anchored()
                        .anchor(gpui::Anchor::TopRight)
                        .offset(gpui::point(px(116.), px(4.)))
                        .snap_to_window_with_margin(gpui::Edges::all(px(8.)))
                        .child(super::motion::pop_in("theme-menu-in", menu, 0., -4.)),
                )
                .with_priority(10),
            );
        }
        card(
            theme,
            vec![setting_row(theme, "Theme", "Follow the system, or pick light or dark.", chip_wrap.into_any_element())],
        )
        .into_any_element()
    }
}
