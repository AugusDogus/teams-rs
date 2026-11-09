//! The settings page, laid out like Waku's: it replaces the window's content
//! with a sidebar (back, search, pages) and a content column of raised cards.

use gpui::prelude::FluentBuilder as _;
use gpui::{
    div, px, AnyElement, App, Context, Entity, FontWeight, InteractiveElement, IntoElement,
    ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled, Window,
};
use gpui_component::input::Input;
use gpui_component::select::{Select, SelectState};
use gpui_component::slider::{Slider, SliderState};
use gpui_component::InteractiveElementExt as _;

use super::app::{AppRoot, CloseAction, PreferredDevice, DEVICE_DEFAULT};
use crate::call::media::AudioDevice;
use super::icons::icon;
use super::app::overlay::{Layer, Overlay};
use crate::theme::{ImportedTheme, Theme, ThemePreference};

/// Where the Add theme dialog's Open VSX search stands.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::ui) enum ThemeSearch {
    Idle,
    Loading,
    Ready(Vec<crate::openvsx::Extension>),
    Error(String),
}

const SETTINGS_CONTENT_MAX_WIDTH: f32 = 760.0;

/// A page of the settings sidebar.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SettingsPage {
    General,
    Appearance,
    Calls,
    Agents,
}

impl SettingsPage {
    /// The page a `TEAMS_VIEW` of `settings-<page>` opens on (dev hook:
    /// `settings-general`, `settings-appearance`, `settings-calls`,
    /// `settings-agents`).
    pub fn from_view(view: &str) -> Option<SettingsPage> {
        let name = view.strip_prefix("settings-")?;
        Self::ALL.iter().find(|(_, label, _, _)| label.eq_ignore_ascii_case(name)).map(|(page, ..)| *page)
    }

    /// Pages in sidebar order, with the icon and the keywords the search
    /// field filters against.
    const ALL: [(SettingsPage, &'static str, &'static str, &'static str); 4] = [
        (SettingsPage::General, "General", "settings", "general meetings window notifications receipts streamer"),
        (SettingsPage::Appearance, "Appearance", "appearance", "appearance theme dark light system"),
        (SettingsPage::Calls, "Calls", "phone", "calls meetings microphone speaker devices"),
        (SettingsPage::Agents, "Agents", "users", "agents mcp server claude codex opencode"),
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

/// A card row whose words are made at render time (an agent's name).
fn agent_row(theme: Theme, title: String, description: String, control: AnyElement) -> gpui::Div {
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

/// A card row that only says something.
fn note_row(theme: Theme, text: &'static str) -> gpui::Div {
    div().w_full().px(px(20.)).py(px(16.)).text_size(px(12.5)).line_height(px(18.)).text_color(theme.text_secondary).child(text)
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

/// A slider's way back to its default: the arrow shows while the value is
/// off it, and puts the slider and the setting back when clicked.
struct SliderReset {
    default: f32,
    at_default: bool,
    set: Box<Setter>,
}

/// What a reset arrow calls to put a setting back.
type Setter = dyn Fn(&mut AppRoot, &mut Window, &mut Context<AppRoot>);

impl AppRoot {
    // ---- Settings > Appearance > Interface, Motion, Typography ----

    pub(super) fn set_contrast(&mut self, contrast: u16, window: &mut Window, cx: &mut Context<Self>) {
        if self.prefs.contrast == contrast {
            return;
        }
        self.prefs.contrast = contrast;
        self.prefs.save();
        self.apply_theme(window, cx);
    }

    pub(super) fn set_glass_opacity(&mut self, opacity: u16, window: &mut Window, cx: &mut Context<Self>) {
        if self.prefs.glass_opacity == opacity {
            return;
        }
        self.prefs.glass_opacity = opacity;
        self.prefs.save();
        self.apply_theme(window, cx);
    }

    pub(super) fn set_panel_animation_ms(&mut self, ms: u16, cx: &mut Context<Self>) {
        if self.prefs.panel_animation_ms == ms {
            return;
        }
        self.prefs.panel_animation_ms = ms;
        self.prefs.save();
        super::motion::set_panel_ms(ms);
        cx.notify();
    }

    pub(super) fn set_ui_font(&mut self, family: Option<String>, cx: &mut Context<Self>) {
        if self.prefs.ui_font == family {
            return;
        }
        self.prefs.ui_font = family;
        self.prefs.save();
        crate::theme::set_ui_font(self.prefs.ui_font.as_deref(), cx);
        self.refresh_child_views(cx);
        cx.notify();
    }

    pub(super) fn set_mono_font(&mut self, family: Option<String>, cx: &mut Context<Self>) {
        if self.prefs.mono_font == family {
            return;
        }
        self.prefs.mono_font = family;
        self.prefs.save();
        crate::theme::set_mono_font(self.prefs.mono_font.as_deref(), cx);
        self.refresh_child_views(cx);
        cx.notify();
    }

    /// A slider with its value beside it and, once it has left its
    /// default, a reset arrow before it, as T3 Code lays them out.
    fn slider_control(
        &self,
        id: &'static str,
        state: &Entity<SliderState>,
        value_label: String,
        reset: SliderReset,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let SliderReset { default: reset_to, at_default, set: on_reset } = reset;
        let state_for_reset = state.clone();
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .when(!at_default, |d| {
                d.child(
                    div()
                        .id(SharedString::from(format!("{id}-reset")))
                        .size(px(24.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|d| d.bg(theme.overlay))
                        .child(icon("rotate-ccw", 13., theme.text_tertiary))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            state_for_reset.update(cx, |s, cx| s.set_value(reset_to, window, cx));
                            on_reset(this, window, cx);
                        })),
                )
            })
            .child(
                div()
                    .h(px(24.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .bg(theme.inset)
                    .flex()
                    .items_center()
                    .font_family(gpui_component::ActiveTheme::theme(&**cx).mono_font_family.clone())
                    .text_size(px(11.5))
                    .text_color(theme.text)
                    .child(value_label),
            )
            .child(div().w(px(150.)).child(Slider::new(state)))
            .into_any_element()
    }

    /// The rows under the palettes: contrast and glass, panel motion, and
    /// the fonts.
    fn render_interface_settings(&mut self, theme: Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let label = |text: &'static str| div().mt(px(26.)).text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme.text_secondary).child(text);
        let contrast = self.slider_control(
            "contrast",
            &self.contrast_slider,
            format!("{}%", self.prefs.contrast),
            SliderReset { default: 100., at_default: self.prefs.contrast == 100, set: Box::new(|this, window, cx| this.set_contrast(100, window, cx)) },
            theme,
            cx,
        );
        let glass = self.slider_control(
            "glass-opacity",
            &self.glass_slider,
            format!("{}%", self.prefs.glass_opacity),
            SliderReset { default: 80., at_default: self.prefs.glass_opacity == 80, set: Box::new(|this, window, cx| this.set_glass_opacity(80, window, cx)) },
            theme,
            cx,
        );
        let motion = self.slider_control(
            "panel-animations",
            &self.motion_slider,
            format!("{} ms", self.prefs.panel_animation_ms),
            SliderReset { default: 200., at_default: self.prefs.panel_animation_ms == 200, set: Box::new(|this, _, cx| this.set_panel_animation_ms(200, cx)) },
            theme,
            cx,
        );
        let font_select = |state: &Entity<SelectState<Vec<SharedString>>>| {
            div().w(px(220.)).child(Select::new(state).menu_max_h(px(320.)).search_placeholder("Search fonts")).into_any_element()
        };
        let ui_font = font_select(&self.ui_font_select);
        let mono_font = font_select(&self.mono_font_select);
        vec![
            label("Interface").into_any_element(),
            card(
                theme,
                vec![
                    setting_row(theme, "Contrast", "Adjust the contrast of colors and borders across the interface.", contrast),
                    setting_row(theme, "Glass opacity", "Higher values make menus, dialogs, and the composer more solid.", glass),
                ],
            )
            .into_any_element(),
            label("Motion").into_any_element(),
            card(theme, vec![setting_row(theme, "Panel animations", "Set how fast panels open and close.", motion)]).into_any_element(),
            label("Typography").into_any_element(),
            card(
                theme,
                vec![
                    setting_row(theme, "Interface font", "Everything outside code blocks and the terminal.", ui_font),
                    setting_row(theme, "Monospace font", "Code blocks, diffs, file previews, and the terminal.", mono_font),
                ],
            )
            .into_any_element(),
        ]
    }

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
        self.settings_devices_fresh = false;
        cx.notify();
    }

    /// Fill the microphone and speaker pickers with what is plugged in
    /// now, the preferred device selected; a preferred device that is
    /// away is listed as such, so the choice stays visible and kept.
    fn refresh_device_selects(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (inputs, outputs) = crate::call::media::list_devices();
        let fill = |devices: Vec<AudioDevice>, preferred: Option<&PreferredDevice>| -> (Vec<AudioDevice>, usize) {
            let mut choices = devices;
            let ix = match preferred {
                None => 0,
                Some(p) => match choices.iter().position(|d| d.id == p.id) {
                    Some(i) => i + 1,
                    None => {
                        choices.push(AudioDevice { id: p.id.clone(), name: format!("{} (not connected)", p.name) });
                        choices.len()
                    }
                },
            };
            (choices, ix)
        };
        let (mic_choices, mic_ix) = fill(inputs, self.prefs.mic_device.as_ref());
        let (speaker_choices, speaker_ix) = fill(outputs, self.prefs.speaker_device.as_ref());
        let names = |choices: &[AudioDevice]| -> Vec<SharedString> {
            std::iter::once(SharedString::from(DEVICE_DEFAULT)).chain(choices.iter().map(|d| SharedString::from(d.name.clone()))).collect()
        };
        let (mic_names, speaker_names) = (names(&mic_choices), names(&speaker_choices));
        self.mic_choices = mic_choices;
        self.speaker_choices = speaker_choices;
        self.mic_select.update(cx, |s, cx| {
            s.set_items(mic_names, window, cx);
            s.set_selected_index(Some(gpui_component::IndexPath::new(mic_ix)), window, cx);
        });
        self.speaker_select.update(cx, |s, cx| {
            s.set_items(speaker_names, window, cx);
            s.set_selected_index(Some(gpui_component::IndexPath::new(speaker_ix)), window, cx);
        });
        self.settings_devices_fresh = true;
    }

    /// The preferred microphone (`mic`) or speaker: the picker's row, 0
    /// being the system default.
    pub(super) fn set_preferred_device(&mut self, mic: bool, row: Option<usize>, cx: &mut Context<Self>) {
        let choices = if mic { &self.mic_choices } else { &self.speaker_choices };
        let chosen = row.filter(|r| *r > 0).and_then(|r| choices.get(r - 1)).map(|d| PreferredDevice {
            id: d.id.clone(),
            name: d.name.trim_end_matches(" (not connected)").to_string(),
        });
        let slot = if mic { &mut self.prefs.mic_device } else { &mut self.prefs.speaker_device };
        if *slot == chosen {
            return;
        }
        *slot = chosen;
        self.prefs.save();
        cx.notify();
    }

    pub(super) fn close_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_page = None;
        self.transcript_returned(cx);
        cx.notify();
    }

    fn settings_search_query(&self, cx: &App) -> String {
        self.settings_search.read(cx).value().trim().to_lowercase()
    }

    pub(super) fn render_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::current(cx);
        if !self.settings_devices_fresh {
            self.refresh_device_selects(window, cx);
        }
        div()
            .size_full()
            .flex()
            .relative()
            .bg(theme.canvas)
            .child(super::grain::grain())
            .text_color(theme.text)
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
        // The one sidebar width, dragged at its edge like the chat sidebar's.
        div()
            .w(px(self.prefs.sidebar_w))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .relative()
            .bg(theme.sidebar)
            .child(self.resize_handle(super::app::resize::SidePanel::Sidebar, cx))
            .child(super::grain::grain())
            .child(self.settings_drag_region("settings-sidebar-titlebar", cx).h(px(12.)))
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
            // The Back row sits in the footer, as T3 Code's settings sidebar
            // has it, its arrow where the sidebar's gear sits so a stray
            // click on Settings is undone without moving the mouse.
            .child(
                // No rule over it: T3 Code's sidebar footer has none.
                div()
                    .h(px(44.))
                    .px(px(9.))
                    .flex()
                    .items_center()
                    .child(
                        div()
                            .id("settings-back")
                            .flex_1()
                            .h(px(32.))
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
            SettingsPage::Calls => self.render_calls_settings(cx),
            SettingsPage::Agents => self.render_agents_settings(cx),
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
            .bg(theme.canvas)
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
        let meeting_reminders = self.prefs.meeting_reminders;
        let reminders_toggle = toggle_switch("meeting-reminders-toggle", meeting_reminders, self.toggle_just_flipped("meeting-reminders-toggle"), theme, cx, |this, _, cx| {
            this.note_toggle("meeting-reminders-toggle");
            this.toggle_meeting_reminders_pref(cx)
        });
        let always_active = self.prefs.always_active;
        let always_active_toggle = toggle_switch("always-active-toggle", always_active, self.toggle_just_flipped("always-active-toggle"), theme, cx, |this, _, cx| {
            this.note_toggle("always-active-toggle");
            this.toggle_always_active_pref(cx)
        });
        let anonymise = self.prefs.anonymise_file_names;
        let anonymise_toggle = toggle_switch("anonymise-files-toggle", anonymise, self.toggle_just_flipped("anonymise-files-toggle"), theme, cx, |this, _, cx| {
            this.note_toggle("anonymise-files-toggle");
            this.toggle_anonymise_file_names_pref(cx)
        });
        let rich_text = self.prefs.composer_rich_text;
        let rich_text_toggle = toggle_switch("composer-rich-text-toggle", rich_text, self.toggle_just_flipped("composer-rich-text-toggle"), theme, cx, |this, _, cx| {
            this.note_toggle("composer-rich-text-toggle");
            this.toggle_composer_rich_text_pref(cx)
        });
        let general = card(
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
                    "Meeting reminders",
                    "A desktop notification when a meeting's reminder comes due, with Join (to the pre-join screen) and Dismiss. Do not disturb stays quiet.",
                    reminders_toggle.into_any_element(),
                ),
                setting_row(
                    theme,
                    "Notification sound",
                    "Play Teams' notification sound along with the notification.",
                    sound_toggle.into_any_element(),
                ),
                setting_row(
                    theme,
                    "Keep this computer active",
                    "Tell Teams you're at this computer even when it has sat idle, so notifications keep coming here instead of to your phone. Off, the phone takes over after five minutes without input, as with the official client.",
                    always_active_toggle.into_any_element(),
                ),
                setting_row(
                    theme,
                    "Rich text composer",
                    "Show formatting as you type, as Discord's box does: **bold**, *italic*, __underline__, ~~strikethrough~~, `code` and links take their look in the box, the markers staying as typed. Ctrl+B, Ctrl+I, Ctrl+U and Ctrl+Shift+S wrap the selection. Off, the box is plain text.",
                    rich_text_toggle.into_any_element(),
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
        );
        div().flex().flex_col().child(general).into_any_element()
    }

    /// Calls: the devices a meeting or call starts on, the camera's
    /// background with a preview of it, and recording.
    fn render_calls_settings(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::current(cx);
        let device_select = |state: &Entity<SelectState<Vec<SharedString>>>| div().w(px(260.)).child(Select::new(state).menu_max_h(px(320.))).into_any_element();
        let devices = card(
            theme,
            vec![
                setting_row(theme, "Microphone", "What a meeting or call starts on. The pre-join screen can still change it for that one call.", device_select(&self.mic_select)),
                setting_row(theme, "Speaker", "Where a meeting or call plays. Likewise changeable on the pre-join screen.", device_select(&self.speaker_select)),
            ],
        );
        let camera = self.render_camera_settings(theme, cx);
        let record = self.prefs.record_calls;
        let record_toggle = toggle_switch("record-calls-toggle", record, self.toggle_just_flipped("record-calls-toggle"), theme, cx, |this, _, cx| {
            this.note_toggle("record-calls-toggle");
            this.toggle_record_calls_pref(cx)
        });
        let label = |text: &'static str| div().mt(px(26.)).text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme.text_secondary).child(text);
        let recording = card(
            theme,
            vec![setting_row(
                theme,
                "Record calls on this computer",
                "Every meeting and call is saved under ~/.local/share/teams-client/recordings: what everyone else said and what you said as two audio files, the shared screen as a video, and who was speaking when. Nobody in the call is told, as with recording the screen yourself. Each call is transcribed on this computer when it ends; the speech model (487 MB) is fetched once, as soon as this is on.",
                record_toggle.into_any_element(),
            )],
        );
        div().flex().flex_col().child(devices).child(label("Camera")).child(camera).child(label("Recording")).child(recording).into_any_element()
    }

    /// The camera card: the background, chosen as pills, and a preview
    /// through the camera with it applied. The preview starts only when
    /// asked (it turns the camera's light on) and stops with the page.
    fn render_camera_settings(&mut self, theme: Theme, cx: &mut Context<Self>) -> gpui::Div {
        let allowed = self.settings_camera_allowed();
        let on = self.settings_camera.is_some();
        let picture = self.settings_camera_image();
        let background = self.prefs.camera_background.clone();
        let selected = Self::background_entry_id(&background);
        let mut entries: Vec<(Option<String>, String)> = vec![(None, "None".into())];
        entries.extend(self.background_entries().into_iter().map(|d| (Some(d.id), d.name)));
        let choices = entries.into_iter().fold(div().flex().flex_wrap().justify_end().gap(px(6.)).max_w(px(300.)), |row, (id, name)| {
            let is_sel = id == selected;
            row.child(
                div()
                    .id(SharedString::from(format!("settings-bg-{}", id.clone().unwrap_or_default())))
                    .h(px(30.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .rounded(px(15.))
                    .bg(if is_sel { theme.accent } else { theme.overlay })
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if is_sel { gpui::white() } else { theme.text })
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .when(!is_sel, |d| d.hover(move |d| d.bg(theme.overlay_strong)))
                    .child(name)
                    .on_click(cx.listener(move |this, _, window, cx| this.choose_background_entry(id.clone(), window, cx))),
            )
        });
        let switch = div()
            .id("settings-camera-preview")
            .flex()
            .h(px(30.))
            .px(px(12.))
            .items_center()
            .rounded(px(15.))
            .bg(theme.overlay)
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.text)
            .whitespace_nowrap()
            .child(if on { "Stop preview" } else { "Preview camera" })
            .when(!allowed, |d| d.opacity(0.4))
            .when(allowed, |d| {
                d.cursor_pointer().hover(move |d| d.bg(theme.overlay_strong)).on_click(cx.listener(|this, _, _, cx| this.toggle_settings_camera(cx)))
            });
        let mut rows = vec![
            setting_row(theme, "Background", "What is behind you on camera in a meeting or call: blurred, or a picture in its place. The pre-join screen and the call's camera menu change the same choice.", choices.into_any_element()),
            setting_row(
                theme,
                "Preview",
                if allowed { "A look through the camera with the background applied, seen only here." } else { "A call has the camera now: its camera menu has a preview." },
                switch.into_any_element(),
            ),
        ];
        if on {
            rows.push(
                div().w_full().px(px(20.)).pb(px(16.)).child(
                    div()
                        .relative()
                        .w(px(480.))
                        .max_w_full()
                        .h(px(270.))
                        .rounded(px(10.))
                        .overflow_hidden()
                        .bg(theme.canvas)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(match picture {
                            Some(img) => gpui::StyledImage::object_fit(gpui::img(img).size_full(), gpui::ObjectFit::Cover).into_any_element(),
                            None => div().text_size(px(12.)).text_color(theme.text_tertiary).child("Starting the camera…").into_any_element(),
                        })
                        .children(self.background_status_pill(&background, theme)),
                ),
            );
        }
        card(theme, rows)
    }

    /// Agents: the MCP server this app runs for them, and who has been
    /// let in.
    fn render_agents_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::current(cx);
        let label = |text: &'static str| div().mt(px(26.)).text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme.text_secondary).child(text);
        let serving = self.prefs.mcp_server;
        let server_toggle = toggle_switch("mcp-server-toggle", serving, self.toggle_just_flipped("mcp-server-toggle"), theme, cx, |this, _, cx| {
            this.note_toggle("mcp-server-toggle");
            this.toggle_mcp_server_pref(cx)
        });
        let agents = self.linked_agents();
        let agent_rows: Vec<gpui::Div> = if !serving {
            vec![note_row(theme, "The server is off. Turn it on above to let agents in again; the ones already let in keep their access.")]
        } else if !self.mcp_serving() {
            vec![note_row(theme, "The MCP server is not running in this copy of the app.")]
        } else if agents.is_empty() {
            vec![note_row(theme, "None yet. Add http://127.0.0.1:7325/mcp to an agent (Claude Code, Codex, opencode) and sign in from there: a card here asks whether to let it in.")]
        } else {
            agents
                .into_iter()
                .map(|a| {
                    let linked = chrono::DateTime::parse_from_rfc3339(&a.linked_at).map(|d| d.with_timezone(&chrono::Local).format("%b %-d, %Y at %-I:%M %p").to_string()).unwrap_or_default();
                    let hash = a.token_hash.clone();
                    let remove = div().flex()
                        .id(SharedString::from(format!("agent-remove-{}", a.token_hash)))
                        .h(px(30.))
                        .px(px(12.))
                        .items_center()
                        .rounded(px(15.))
                        .bg(theme.overlay)
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme.text)
                        .cursor_pointer()
                        .hover(move |d| d.bg(theme.overlay_strong))
                        .child("Remove")
                        .on_click(cx.listener(move |this, _, _, cx| this.revoke_agent(&hash, cx)));
                    agent_row(theme, a.client_name, format!("Linked {linked}. Reads your Teams, calendar and mail through this app."), remove.into_any_element())
                })
                .collect()
        };
        let server = card(
            theme,
            vec![setting_row(
                theme,
                "MCP server",
                "While this app runs it serves MCP at http://127.0.0.1:7325/mcp, read-only: chats, channels, the calendar and mail. An agent signs in once; a card in the app asks whether to let it in. Off, nothing listens.",
                server_toggle.into_any_element(),
            )],
        );
        div().flex().flex_col().child(server).child(label("Connected agents")).child(card(theme, agent_rows)).into_any_element()
    }

    /// Appearance, laid out as T3 Code's theme settings (adapted through
    /// Nimbus, MIT; see assets/licenses/t3-code): a colour scheme picked
    /// from three miniatures of the app, then the palettes, each with a
    /// light and a dark orb to take for that appearance.
    fn render_appearance_settings(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::current(cx);
        let selected = self.prefs.theme;
        let (light_choice, dark_choice) = (self.prefs.light_theme.clone(), self.prefs.dark_theme.clone());
        let resolved = |dark: bool| crate::theme::theme_for(if dark { dark_choice.as_deref() } else { light_choice.as_deref() }, dark);

        // Colour scheme: System, Light, Dark, each a miniature of the app in
        // the palette it would draw with (System split down the middle).
        let mut modes = div().flex().gap(px(10.));
        for pref in ThemePreference::ALL {
            let on = pref == selected;
            let panes: Vec<(Theme, Option<bool>)> = match pref {
                ThemePreference::System => vec![(resolved(false), Some(false)), (resolved(true), Some(true))],
                ThemePreference::Light => vec![(resolved(false), None)],
                ThemePreference::Dark => vec![(resolved(true), None)],
            };
            let mut frame = div().relative().w_full().h(px(112.)).rounded(px(8.)).overflow_hidden().border_1().border_color(theme.border);
            for (t, half) in panes {
                frame = frame.child(wireframe(&t, half));
            }
            modes = modes.child(
                div()
                    .id(SharedString::from(format!("scheme-{}", pref.label().to_lowercase())))
                    .flex_1()
                    .min_w_0()
                    .p(px(6.))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(if on { theme.accent } else { theme.border })
                    .bg(theme.raised)
                    .cursor_pointer()
                    .hover(|d| d.bg(theme.overlay))
                    .child(frame)
                    .child(
                        div()
                            .pt(px(6.))
                            .pb(px(2.))
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if on { theme.text } else { theme.text_secondary })
                            .flex()
                            .justify_center()
                            .child(pref.label()),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| this.set_theme_preference(pref, window, cx))),
            );
        }

        // The palettes: the app's own, then T3 Code's; each card offers a
        // light and a dark orb, taken for that appearance with a click.
        let mut cards: Vec<gpui::Div> = Vec::new();
        let card_for = |id: String, name: String, light: Theme, dark: Theme, light_id: Option<String>, dark_id: Option<String>, cx: &mut Context<Self>| {
            let light_on = light_choice == light_id;
            let dark_on = dark_choice == dark_id;
            let orb = |key: String, t: Theme, dark: bool, on: bool, pick: Option<String>, cx: &mut Context<Self>| {
                div()
                    .id(SharedString::from(key))
                    .relative()
                    .size(px(64.))
                    .p(px(4.))
                    .rounded_full()
                    .cursor_pointer()
                    .when(on, |d| d.border_2().border_color(theme.accent))
                    .child(theme_orb(&t, dark, &theme))
                    .when(on, |d| {
                        d.child(
                            div()
                                .absolute()
                                .right(px(-2.))
                                .bottom(px(-2.))
                                .size(px(20.))
                                .rounded_full()
                                .bg(theme.raised)
                                .border_1()
                                .border_color(theme.border_strong)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(if dark { "moon" } else { "sun" }, 11., theme.text)),
                        )
                    })
                    .on_click(cx.listener(move |this, _, window, cx| this.choose_palette(dark, pick.clone(), window, cx)))
            };
            div()
                .min_w_0()
                .rounded(px(12.))
                .border_1()
                .border_color(theme.border)
                .bg(theme.raised)
                .child(
                    div()
                        .h(px(96.))
                        .px(px(12.))
                        .pt(px(8.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(12.))
                        .child(orb(format!("orb-{id}-light"), light, false, light_on, light_id.clone(), cx))
                        .child(orb(format!("orb-{id}-dark"), dark, true, dark_on, dark_id.clone(), cx)),
                )
                .child(div().h(px(36.)).px(px(12.)).pb(px(6.)).flex().items_center().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme.text).child(name))
        };
        cards.push(card_for("default".into(), "Teams".into(), Theme::light(), Theme::dark(), None, None, cx));
        for p in crate::theme::built_in_palettes() {
            cards.push(card_for(
                p.id.clone(),
                p.name.clone(),
                Theme::from_palette(&p.light, false),
                Theme::from_palette(&p.dark, true),
                Some(p.theme_id(false)),
                Some(p.theme_id(true)),
                cx,
            ));
        }
        // Imported themes: one appearance each, with a way to remove them.
        for t in &self.prefs.imported_themes {
            let on = if t.dark { dark_choice.as_deref() == Some(t.id.as_str()) } else { light_choice.as_deref() == Some(t.id.as_str()) };
            let (id, dark, pick) = (t.id.clone(), t.dark, Some(t.id.clone()));
            let remove_id = t.id.clone();
            let orb = div()
                .id(SharedString::from(format!("orb-{}", t.id)))
                .relative()
                .size(px(64.))
                .p(px(4.))
                .rounded_full()
                .cursor_pointer()
                .when(on, |d| d.border_2().border_color(theme.accent))
                .child(theme_orb(&Theme::from_palette(&t.colors, dark), dark, &theme))
                .when(on, |d| {
                    d.child(
                        div()
                            .absolute()
                            .right(px(-2.))
                            .bottom(px(-2.))
                            .size(px(20.))
                            .rounded_full()
                            .bg(theme.raised)
                            .border_1()
                            .border_color(theme.border_strong)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(if dark { "moon" } else { "sun" }, 11., theme.text)),
                    )
                })
                .on_click(cx.listener(move |this, _, window, cx| this.choose_palette(dark, pick.clone(), window, cx)));
            cards.push(
                div()
                    .min_w_0()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.raised)
                    .child(div().h(px(96.)).px(px(12.)).pt(px(8.)).flex().items_center().justify_center().child(orb))
                    .child(
                        div()
                            .h(px(36.))
                            .px(px(12.))
                            .pb(px(6.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .child(div().min_w_0().truncate().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme.text).child(t.name.clone()))
                            .child(
                                div()
                                    .id(SharedString::from(format!("rm-{id}")))
                                    .p(px(4.))
                                    .rounded(px(6.))
                                    .cursor_pointer()
                                    .hover(|d| d.bg(theme.overlay))
                                    .child(icon("trash-2", 13., theme.text_tertiary))
                                    .on_click(cx.listener(move |this, _, window, cx| this.remove_imported_theme(&remove_id, window, cx))),
                            ),
                    ),
            );
        }
        let mut library = div().flex().flex_col().gap(px(10.));
        let mut row = div().flex().gap(px(10.));
        let mut in_row = 0;
        for card_el in cards {
            row = row.child(div().flex_1().min_w_0().child(card_el));
            in_row += 1;
            if in_row == 3 {
                library = library.child(row);
                row = div().flex().gap(px(10.));
                in_row = 0;
            }
        }
        if in_row > 0 {
            for _ in in_row..3 {
                row = row.child(div().flex_1());
            }
            library = library.child(row);
        }

        let label = |text: &'static str| div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme.text_secondary).child(text);
        div()
            .mt(px(15.))
            .flex()
            .flex_col()
            .gap(px(22.))
            .child(div().flex().flex_col().gap(px(10.)).child(label("Color scheme")).child(modes))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(10.))
                    .child(
                        div().flex().items_center().justify_between().child(label("Themes")).child(
                            div()
                                .id("add-theme")
                                .h(px(30.))
                                .px(px(10.))
                                .gap(px(6.))
                                .rounded(px(7.))
                                .border_1()
                                .border_color(theme.border_strong)
                                .flex()
                                .items_center()
                                .text_size(px(12.5))
                                .text_color(theme.text)
                                .cursor_pointer()
                                .hover(|d| d.bg(theme.overlay))
                                .child(icon("plus", 13., theme.text_secondary))
                                .child("Add theme")
                                .on_click(cx.listener(|this, _, _, cx| this.open_add_theme(cx))),
                        ),
                    )
                    .child(library)
                    .child(div().text_size(px(12.)).text_color(theme.text_tertiary).child("Choose a light and dark palette independently. System follows your device.")),
            )
            .children(self.render_interface_settings(theme, cx))
            .into_any_element()
    }
}

impl AppRoot {
    pub(in crate::ui) fn open_add_theme(&mut self, cx: &mut Context<Self>) {
        self.add_theme_open = true;
        self.theme_message = None;
        cx.notify();
    }

    /// Keep these themes, and take one variant per appearance so System
    /// can use both at once (as Nimbus does on install).
    pub(in crate::ui) fn install_themes(&mut self, themes: Vec<ImportedTheme>, window: &mut Window, cx: &mut Context<Self>) {
        if self.prefs.imported_themes.len() + themes.len() > 100 {
            self.theme_message = Some(Err("These themes could not be saved. Up to 100 saved themes are supported. Remove an unused theme and try again. Existing themes are unchanged.".into()));
            cx.notify();
            return;
        }
        let count = themes.len();
        for dark in [false, true] {
            if let Some(t) = themes.iter().find(|t| t.dark == dark) {
                if dark {
                    self.prefs.dark_theme = Some(t.id.clone());
                } else {
                    self.prefs.light_theme = Some(t.id.clone());
                }
            }
        }
        self.prefs.imported_themes.extend(themes);
        self.prefs.save();
        crate::theme::set_imported_themes(self.prefs.imported_themes.clone());
        self.theme_message = Some(Ok(format!("Added {count} {}. Choose a theme above to switch variants.", if count == 1 { "theme" } else { "themes" })));
        self.add_theme_open = false;
        self.apply_theme(window, cx);
    }

    pub(in crate::ui) fn remove_imported_theme(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.prefs.imported_themes.retain(|t| t.id != id);
        if self.prefs.light_theme.as_deref() == Some(id) {
            self.prefs.light_theme = None;
        }
        if self.prefs.dark_theme.as_deref() == Some(id) {
            self.prefs.dark_theme = None;
        }
        self.prefs.save();
        crate::theme::set_imported_themes(self.prefs.imported_themes.clone());
        self.apply_theme(window, cx);
    }

    /// Pick VS Code theme files (JSON or JSONC, up to 40) and bring them in.
    fn import_theme_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(gpui::PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Import".into()) });
        self.theme_importing = true;
        self.theme_message = None;
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let paths = match picked.await {
                Ok(Ok(Some(paths))) => paths,
                _ => Vec::new(),
            };
            let outcome: Result<Vec<ImportedTheme>, String> = (|| {
                if paths.len() > 40 {
                    return Err("Import up to 40 theme files at a time.".into());
                }
                let mut themes = Vec::new();
                for path in &paths {
                    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("theme.json").to_string();
                    let text = std::fs::read_to_string(path).map_err(|_| format!("{name} could not be read. Select the file again. Your saved themes are unchanged."))?;
                    themes.push(crate::theme::themes_from_file(&text, &name).map_err(|e| format!("{name}: {e}"))?);
                }
                Ok(themes)
            })();
            let _ = this.update_in(cx, |this, window, cx| {
                this.theme_importing = false;
                match outcome {
                    Ok(themes) if themes.is_empty() => cx.notify(),
                    Ok(themes) => this.install_themes(themes, window, cx),
                    Err(e) => {
                        this.theme_message = Some(Err(e));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub(in crate::ui) fn search_themes(&mut self, cx: &mut Context<Self>) {
        let query = self.theme_search_input.read(cx).value().trim().to_string();
        if query.is_empty() {
            return;
        }
        self.theme_search = ThemeSearch::Loading;
        self.theme_message = None;
        cx.notify();
        self.spawn_api(cx, async move { crate::openvsx::search(&query).await }, |this, result, cx| {
            this.theme_search = match result {
                Ok(list) => ThemeSearch::Ready(list),
                Err(e) => ThemeSearch::Error(format!("{e:#}")),
            };
            cx.notify();
        });
    }

    fn install_extension(&mut self, ext: crate::openvsx::Extension, cx: &mut Context<Self>) {
        let key = format!("{}/{}", ext.namespace, ext.name);
        log::info!("theme: installing {key} from {}", ext.download_url);
        self.theme_installing = Some(key);
        self.theme_message = None;
        cx.notify();
        self.spawn_api(
            cx,
            async move {
                let bytes = crate::openvsx::download(&ext).await?;
                crate::theme::themes_from_vsix(&bytes).map_err(|e| anyhow::anyhow!("{e} No themes were installed. Try importing a complete theme JSON file instead."))
            },
            |this, result, cx| {
                this.theme_installing = None;
                match result {
                    Ok(themes) => {
                        log::info!("theme: extension gave {} theme(s)", themes.len());
                        this.theme_install_pending = Some(themes);
                    }
                    Err(e) => {
                        log::warn!("theme: install failed: {e:#}");
                        this.theme_message = Some(Err(format!("{e:#}")));
                    }
                }
                cx.notify();
            },
        );
    }

    /// The Add theme dialog: theme files, and Open VSX's community themes.
    pub(in crate::ui) fn render_add_theme_dialog(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::current(cx);
        let hover_bg = theme.overlay;
        let button = |id: SharedString, glyph: &'static str, text: String| {
            div()
                .id(id)
                .h(px(30.))
                .px(px(10.))
                .gap(px(6.))
                .rounded(px(7.))
                .border_1()
                .border_color(theme.border_strong)
                .flex()
                .items_center()
                .text_size(px(12.5))
                .text_color(theme.text)
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .child(icon(glyph, 13., theme.text_secondary))
                .child(text)
        };
        let importing = self.theme_importing;
        let files = div()
            .mx(px(20.))
            .p(px(14.))
            .rounded(px(8.))
            .border_1()
            .border_dashed()
            .border_color(theme.border_strong)
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme.text).child("Theme files"))
                    .child(div().text_size(px(12.)).text_color(theme.text_tertiary).child("VS Code JSON or JSONC, up to 1 MB each.")),
            )
            .child(
                button("import-theme".into(), "upload", if importing { "Importing…".into() } else { "Import VS Code theme".into() })
                    .when(importing, |d| d.opacity(0.6))
                    .on_click(cx.listener(|this, _, window, cx| {
                        if !this.theme_importing {
                            this.import_theme_files(window, cx);
                        }
                    })),
            );
        let message = self.theme_message.clone().map(|m| {
            let (text, color) = match m {
                Ok(t) => (t, theme.text_secondary),
                Err(t) => (t, theme.danger),
            };
            div().mx(px(20.)).text_size(px(12.5)).text_color(color).child(text)
        });
        let mut results = div().flex().flex_col().gap(px(4.));
        match &self.theme_search {
            ThemeSearch::Idle => {}
            ThemeSearch::Loading => {
                results = results.child(div().py(px(6.)).text_size(px(12.5)).text_color(theme.text_tertiary).child("Searching Open VSX…"));
            }
            ThemeSearch::Error(e) => {
                results = results.child(div().py(px(6.)).text_size(px(12.5)).text_color(theme.danger).child(e.clone()));
            }
            ThemeSearch::Ready(list) if list.is_empty() => {
                results = results.child(div().py(px(6.)).text_size(px(12.5)).text_color(theme.text_tertiary).child("No theme extensions match that."));
            }
            ThemeSearch::Ready(list) => {
                for ext in list {
                    let key = format!("{}/{}", ext.namespace, ext.name);
                    let busy = self.theme_installing.as_deref() == Some(key.as_str());
                    let title = if ext.display_name.is_empty() { ext.name.clone() } else { ext.display_name.clone() };
                    let pick = ext.clone();
                    results = results.child(
                        div()
                            .px(px(10.))
                            .py(px(8.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(theme.border)
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(1.))
                                    .child(div().min_w_0().truncate().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme.text).child(title))
                                    .child(div().min_w_0().truncate().text_size(px(11.5)).text_color(theme.text_tertiary).child(format!("{key} · {} downloads", ext.downloads)))
                                    .when(!ext.description.is_empty(), |d| {
                                        d.child(div().min_w_0().truncate().text_size(px(12.)).text_color(theme.text_secondary).child(ext.description.clone()))
                                    }),
                            )
                            .child(
                                button(SharedString::from(format!("vsx-add-{key}")), "plus", if busy { "Adding…".into() } else { "Add".into() })
                                    .when(busy, |d| d.opacity(0.6))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.theme_installing.is_none() {
                                            this.install_extension(pick.clone(), cx);
                                        }
                                    })),
                            ),
                    );
                }
            }
        }
        let community = div()
            .mx(px(20.))
            .pt(px(14.))
            .border_t_1()
            .border_color(theme.border)
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(div().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme.text).child("Community themes"))
            .child(div().text_size(px(12.)).text_color(theme.text_tertiary).child("Find VS Code color themes on open-vsx.org and add every variant an extension ships."))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .h(px(32.))
                            .px(px(10.))
                            .rounded(px(7.))
                            .border_1()
                            .border_color(theme.border_strong)
                            .bg(theme.canvas)
                            .flex()
                            .items_center()
                            .child(div().flex_1().min_w_0().child(Input::new(&self.theme_search_input).appearance(false))),
                    )
                    .child(button("vsx-search".into(), "search", "Search".into()).on_click(cx.listener(|this, _, _, cx| this.search_themes(cx)))),
            )
            .child(div().id("vsx-results").max_h(px(260.)).overflow_y_scroll().child(results));
        let panel = div()
            .flex()
            .flex_col()
            .w(px(560.))
            .max_w_full()
            .map(|d| theme.glass_dialog(d))
            .rounded(px(12.))
            .border_1()
            .border_color(theme.border_strong)
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .px(px(20.))
                    .pt(px(18.))
                    .pb(px(4.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(theme.text).child("Add theme"))
                    .child(
                        div()
                            .id("add-theme-close")
                            .p(px(4.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover_bg))
                            .child(icon("x", 14., theme.text_secondary))
                            .on_click(cx.listener(|this, _, _, cx| this.close_layer(Layer::AddThemeDialog, cx))),
                    ),
            )
            .child(div().px(px(20.)).pb(px(12.)).text_size(px(12.5)).text_color(theme.text_secondary).child("Import a VS Code theme or find one on Open VSX. Themes are saved with your preferences."))
            .child(files)
            .children(message)
            .child(community)
            .child(div().h(px(18.)));
        Overlay::modal("add-theme").render(panel.into_any_element(), Layer::AddThemeDialog, cx)
    }
}

/// A miniature of the app in a theme: sidebar with rows, a conversation,
/// the composer, and a panel floating over it (T3 Code's wireframe, with
/// our surfaces). `half` clips it to the left or right half of the frame.
fn wireframe(t: &Theme, half: Option<bool>) -> AnyElement {
    let line = gpui::hsla(0., 0., 0.5, 0.25);
    let block = |l: f32, top: f32, w: f32, h: f32, color: gpui::Hsla, radius: f32| {
        div().absolute().left(gpui::relative(l)).top(gpui::relative(top)).w(gpui::relative(w)).h(gpui::relative(h)).rounded(px(radius)).bg(color)
    };
    let pane = div()
        .absolute()
        .inset_0()
        .bg(t.canvas)
        .child(div().absolute().left_0().top_0().bottom_0().w(gpui::relative(0.22)).bg(t.sidebar).border_r_1().border_color(line))
        .child(block(0.03, 0.08, 0.16, 0.08, t.raised, 3.).border_1().border_color(line))
        .child(block(0.03, 0.22, 0.16, 0.07, t.sidebar_item_background, 3.))
        .child(block(0.03, 0.32, 0.16, 0.07, t.raised, 3.).opacity(0.7))
        .child(block(0.03, 0.42, 0.16, 0.07, t.raised, 3.).opacity(0.5))
        .child(block(0.48, 0.11, 0.24, 0.09, t.raised, 5.))
        .child(block(0.27, 0.28, 0.34, 0.05, line, 2.))
        .child(block(0.27, 0.38, 0.26, 0.05, line, 2.))
        .child(
            block(0.26, 0.77, 0.68, 0.15, t.composer, 4.)
                .border_1()
                .border_color(line)
                .flex()
                .items_center()
                .justify_between()
                .px(gpui::relative(0.025))
                .child(div().w(gpui::relative(0.34)).h(gpui::relative(0.26)).rounded_full().bg(line).opacity(0.7))
                .child(div().w(gpui::relative(0.08)).h(gpui::relative(0.58)).rounded_full().bg(t.accent)),
        )
        .child(
            block(0.75, 0.08, 0.20, 0.46, t.raised, 5.).border_1().border_color(line).children((0..3).map(|row| {
                let dot = match row {
                    0 => t.success,
                    1 => t.accent,
                    _ => t.warning,
                };
                div()
                    .absolute()
                    .left(gpui::relative(0.11))
                    .right(gpui::relative(0.11))
                    .top(gpui::relative(0.10 + row as f32 * 0.30))
                    .h(gpui::relative(0.20))
                    .flex()
                    .items_center()
                    .gap(gpui::relative(0.05))
                    .child(div().w(gpui::relative(0.16)).h(gpui::relative(0.26)).rounded_full().bg(dot).opacity(0.55))
                    .child(div().w(gpui::relative(0.52)).h(gpui::relative(0.30)).rounded(px(1.)).bg(line))
            })),
        );
    match half {
        None => pane.into_any_element(),
        Some(right) => div()
            .absolute()
            .top_0()
            .bottom_0()
            .when(!right, |d| d.left_0())
            .when(right, |d| d.right_0())
            .w(gpui::relative(0.5))
            .overflow_hidden()
            .child(div().absolute().top_0().bottom_0().w(gpui::relative(2.0)).when(!right, |d| d.left_0()).when(right, |d| d.right_0()).child(pane))
            .into_any_element(),
    }
}

/// A theme as an orb, T3 Code's preview circle: its canvas leaning toward
/// white or black, an accent glow from one corner and a softer tint from
/// the opposite one, as a radial gradient. gpui draws no gradients of that
/// kind, so the orb is an image made once per palette and painted round.
fn theme_orb(t: &Theme, dark: bool, ui: &Theme) -> AnyElement {
    let image = orb_image(t, dark);
    let ring = if dark { gpui::hsla(0., 0., 1., 0.14) } else { gpui::hsla(0., 0., 0., 0.10) };
    let _ = ui;
    div()
        .size_full()
        .relative()
        .child(
            gpui::canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let radius = bounds.size.width / 2.;
                    let _ = window.paint_image(bounds, bounds, gpui::Corners::all(radius), image.clone(), 0, false);
                },
            )
            .absolute()
            .inset_0(),
        )
        .child(div().absolute().inset_0().rounded_full().border_1().border_color(ring))
        .into_any_element()
}

/// The orb's pixels, from T3 Code's preview spec: the base is the canvas
/// mixed a fifth of the way toward white (light) or black (dark); the
/// accent glows from its corner, full at the centre, most of the way at
/// 0.28 of the size and gone by 0.58; the action tint fades from the far
/// corner over 0.55. Cached by the colours that make it.
fn orb_image(t: &Theme, dark: bool) -> std::sync::Arc<gpui::RenderImage> {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock};
    // By `(base, accent, dark)`.
    type Orbs = HashMap<(u32, u32, bool), Arc<gpui::RenderImage>>;
    static ORBS: OnceLock<Mutex<Orbs>> = OnceLock::new();
    let key_of = |c: gpui::Hsla| {
        let rgb = c.to_rgb();
        ((rgb.r * 255.) as u32) << 16 | ((rgb.g * 255.) as u32) << 8 | (rgb.b * 255.) as u32
    };
    let key = (key_of(t.canvas), key_of(t.accent), dark);
    let cache = ORBS.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(img) = cache.lock().ok().and_then(|c| c.get(&key).cloned()) {
        return img;
    }
    const N: u32 = 112;
    let target = if dark { gpui::black() } else { gpui::white() };
    let base = crate::theme::mix(t.canvas, target, 0.2).to_rgb();
    let accent = t.accent.to_rgb();
    let (ax, ay, mid_opacity) = if dark { (0.28f32, 0.78f32, 0.62f32) } else { (0.72, 0.22, 0.72) };
    let (bx, by) = if dark { (0.82f32, 0.18f32) } else { (0.18, 0.82) };
    let mut pixels = Vec::with_capacity((N * N * 4) as usize);
    for y in 0..N {
        for x in 0..N {
            let (u, v) = ((x as f32 + 0.5) / N as f32, (y as f32 + 0.5) / N as f32);
            // The accent glow's strength at this point.
            let d = ((u - ax).powi(2) + (v - ay).powi(2)).sqrt() / 1.1;
            let glow = if d <= 0.28 {
                1.0 - (1.0 - mid_opacity) * (d / 0.28)
            } else if d < 0.58 {
                mid_opacity * (1.0 - (d - 0.28) / 0.30)
            } else {
                0.0
            };
            let d2 = ((u - bx).powi(2) + (v - by).powi(2)).sqrt() / 1.1;
            let tint = if d2 < 0.55 { 0.45 * (1.0 - d2 / 0.55) } else { 0.0 };
            let lerp = |a: f32, b: f32, k: f32| a + (b - a) * k;
            let mut r = lerp(base.r, accent.r, glow);
            let mut g = lerp(base.g, accent.g, glow);
            let mut b = lerp(base.b, accent.b, glow);
            r = lerp(r, accent.r, tint);
            g = lerp(g, accent.g, tint);
            b = lerp(b, accent.b, tint);
            // Round, with a soft edge.
            let edge = ((u - 0.5).powi(2) + (v - 0.5).powi(2)).sqrt();
            let alpha = ((0.5 - edge) * N as f32).clamp(0.0, 1.0);
            // BGRA, straight alpha, as gpui takes it.
            pixels.extend_from_slice(&[(b * 255.) as u8, (g * 255.) as u8, (r * 255.) as u8, (alpha * 255.) as u8]);
        }
    }
    let image = image::RgbaImage::from_raw(N, N, pixels).expect("the orb has its pixels");
    let img = Arc::new(gpui::RenderImage::new(vec![image::Frame::new(image)]));
    if let Ok(mut c) = cache.lock() {
        c.insert(key, img.clone());
    }
    img
}
