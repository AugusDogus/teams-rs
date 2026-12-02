//! The settings page, laid out like Waku's: it replaces the window's content
//! with a sidebar (back, search, pages) and a content column of raised cards.

use gpui::prelude::FluentBuilder as _;
use gpui::Focusable as _;
use gpui::{
    div, px, AnyElement, App, Context, Entity, FontWeight, InteractiveElement, IntoElement,
    ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled, Window,
};
use gpui_component::input::{Input, InputState};
use gpui_component::select::{Select, SelectState};
use gpui_component::slider::{Slider, SliderState};

use super::app::{megabytes, AppRoot, PreferredDevice, DEVICE_DEFAULT};
use crate::call::media::AudioDevice;
use super::a11y::Named as _;
use super::icons::icon;
use super::app::overlay::{Layer, Overlay};
use crate::theme::{ImportedTheme, Theme, ThemePreference};

mod keybindings;
pub(in crate::ui) use keybindings::KeyEdit;

/// Where the Add theme dialog's Open VSX search stands.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::ui) enum ThemeSearch {
    Idle,
    Loading,
    Ready(Vec<crate::openvsx::Extension>),
    Error(String),
}

const SETTINGS_CONTENT_MAX_WIDTH: f32 = 896.0;
/// The width of the pages' column down the panel's left.
const SETTINGS_NAV_WIDTH: f32 = 240.0;

/// A page of the settings sidebar.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SettingsPage {
    General,
    Appearance,
    Keybindings,
    Calls,
    Agents,
}

impl SettingsPage {
    /// The page a `TEAMS_VIEW` of `settings-<page>` opens on (dev hook:
    /// `settings-general`, `settings-appearance`, `settings-keybindings`,
    /// `settings-calls`, `settings-agents`).
    pub fn from_view(view: &str) -> Option<SettingsPage> {
        let name = view.strip_prefix("settings-")?;
        Self::ALL.iter().find(|(_, label, _, _)| label.eq_ignore_ascii_case(name)).map(|(page, ..)| *page)
    }

    /// Pages in sidebar order, with the icon and the keywords the search
    /// field filters against.
    const ALL: [(SettingsPage, &'static str, &'static str, &'static str); 5] = [
        (SettingsPage::General, "General", "settings", "general meetings window notifications receipts streamer"),
        (SettingsPage::Appearance, "Appearance", "appearance", "appearance theme dark light system"),
        (SettingsPage::Keybindings, "Keybindings", "keyboard", "keybindings keyboard shortcuts hotkeys keys"),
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
    // On, a white knob on a track of the accent, as T3 Code draws a
    // switch: what is on is read at a glance down a page of them.
    let knob = div().size(px(14.)).rounded_full().bg(if on { gpui::white() } else { theme.text_tertiary });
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
        .bg(if on { theme.accent } else { crate::theme::mix(theme.canvas, theme.text, 0.14) })
        .border_1()
        .border_color(if on { theme.accent } else { theme.border_strong })
        .flex()
        .items_center()
        .active(|e| e.opacity(0.8))
        .child(knob)
        .on_click(cx.listener(move |this, _, window, cx| {
            cx.stop_propagation();
            activate(this, window, cx);
        }))
}

/// A card row as T3 Code's `SettingsRow` is: 16 by 12 in, a 14 px medium
/// title over a 12 px muted description, 32 from the control on the right.
fn setting_row(theme: Theme, title: &'static str, description: &'static str, control: AnyElement) -> gpui::Div {
    agent_row(theme, title.to_string(), description.to_string(), control)
}

/// A card row whose words are made at render time (an agent's name).
fn agent_row(theme: Theme, title: String, description: String, control: AnyElement) -> gpui::Div {
    div()
        .w_full()
        .px(px(16.))
        .py(px(12.))
        .flex()
        .items_center()
        .gap(px(32.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().text_size(px(14.)).line_height(px(20.)).font_weight(FontWeight::MEDIUM).text_color(theme.text).child(title))
                .child(div().mt(px(4.)).max_w(px(672.)).text_size(px(12.)).line_height(px(18.)).text_color(theme.text_secondary).child(description)),
        )
        .child(control)
}

/// A card row that only says something.
fn note_row(theme: Theme, text: &'static str) -> gpui::Div {
    div().w_full().px(px(16.)).py(px(12.)).text_size(px(13.)).line_height(px(18.)).text_color(theme.text_secondary).child(text)
}

/// A section's title over its card, as T3 Code's `SettingsSection` has
/// it: 16 px semibold on a 28 px line, in line with the rows' words, 32
/// under the section before and 10 over its card.
fn section_title(theme: Theme, text: &'static str) -> gpui::Div {
    div().mt(px(32.)).mb(px(10.)).px(px(16.)).h(px(28.)).flex().items_center().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).text_color(theme.text).child(text)
}

/// A bordered card of rows separated by hairlines.
fn card(theme: Theme, rows: Vec<gpui::Div>) -> gpui::Div {
    // The card a half step off the canvas: its rows and hairlines carry
    // the structure, the fill only groups them.
    let mut c = div().w_full().flex().flex_col().rounded(px(12.)).border_1().border_color(theme.border).overflow_hidden().bg(crate::theme::mix(theme.canvas, theme.raised, 0.4));
    let n = rows.len();
    for (i, row) in rows.into_iter().enumerate() {
        c = c.child(row);
        if i + 1 < n {
            c = c.child(div().h(px(1.)).bg(theme.border));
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
    /// default, a reset arrow before it, as T3 Code lays them out. One
    /// whose setting has no effect for now is `held`: dimmed, not to be
    /// moved, with no reset.
    fn slider_control(
        &self,
        id: &'static str,
        state: &Entity<SliderState>,
        value_label: String,
        reset: SliderReset,
        held: bool,
        theme: Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let SliderReset { default: reset_to, at_default, set: on_reset } = reset;
        let state_for_reset = state.clone();
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .when(held, |d| d.opacity(0.45))
            .when(!at_default && !held, |d| {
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
            // The filled stretch in the accent, as a switch that is on, under a white thumb:
            // where it stands shows without reading the number after it.
            .child(div().w(px(150.)).child(Slider::new(state).disabled(held).bg(theme.accent).text_color(gpui::white())))
            .child(
                div()
                    // Plain text after its slider: it isn't a field to type in.
                    .h(px(24.))
                    .w(px(40.))
                    .flex()
                    .items_center()
                    .justify_end()
                    .font_family(gpui_component::ActiveTheme::theme(&**cx).mono_font_family.clone())
                    .text_size(px(11.5))
                    .text_color(theme.text)
                    .child(value_label),
            )
            .into_any_element()
    }

    /// The rows under the palettes: contrast and glass, panel motion, and
    /// the fonts.
    fn render_interface_settings(&mut self, theme: Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let label = |text: &'static str| section_title(theme, text);
        let solid_glass = crate::theme::solid_glass();
        let glass_note = if solid_glass {
            "Off while Teams runs without the graphics card: menus, dialogs, and the composer are solid. Your setting is kept."
        } else {
            "Higher values make menus, dialogs, and the composer more solid."
        };
        let contrast = self.slider_control(
            "contrast",
            &self.contrast_slider,
            format!("{}%", self.prefs.contrast),
            SliderReset { default: 100., at_default: self.prefs.contrast == 100, set: Box::new(|this, window, cx| this.set_contrast(100, window, cx)) },
            false,
            theme,
            cx,
        );
        let glass = self.slider_control(
            "glass-opacity",
            &self.glass_slider,
            format!("{}%", self.prefs.glass_opacity),
            SliderReset { default: 80., at_default: self.prefs.glass_opacity == 80, set: Box::new(|this, window, cx| this.set_glass_opacity(80, window, cx)) },
            // Glass is solid while the window draws on the processor: the
            // setting is kept, and does nothing until the graphics card is
            // back.
            solid_glass,
            theme,
            cx,
        );
        let motion = self.slider_control(
            "panel-animations",
            &self.motion_slider,
            format!("{} ms", self.prefs.panel_animation_ms),
            SliderReset { default: 200., at_default: self.prefs.panel_animation_ms == 200, set: Box::new(|this, _, cx| this.set_panel_animation_ms(200, cx)) },
            false,
            theme,
            cx,
        );
        let font_select = |state: &Entity<SelectState<Vec<SharedString>>>| {
            div().w(px(220.)).child(Select::new(state).menu_max_h(px(320.)).search_placeholder("Search fonts")).into_any_element()
        };
        let ui_font = font_select(&self.ui_font_select);
        let mono_font = font_select(&self.mono_font_select);
        let own_bubbles = self.prefs.own_bubbles;
        let bubbles_toggle = toggle_switch("own-bubbles-toggle", own_bubbles, self.toggle_just_flipped("own-bubbles-toggle"), theme, cx, |this, _, cx| {
            this.note_toggle("own-bubbles-toggle");
            this.toggle_own_bubbles_pref(cx)
        });
        let teams_listed = self.prefs.teams_in_sidebar;
        let teams_toggle = toggle_switch("teams-in-sidebar-toggle", teams_listed, self.toggle_just_flipped("teams-in-sidebar-toggle"), theme, cx, |this, _, cx| {
            this.note_toggle("teams-in-sidebar-toggle");
            this.toggle_teams_in_sidebar_pref(cx)
        });
        vec![
            label("Interface").into_any_element(),
            card(
                theme,
                vec![
                    setting_row(theme, "Message bubbles", "Show messages in bubbles, yours on the right, as Teams does. Off: every message reads down one column.", bubbles_toggle.into_any_element()),
                    setting_row(theme, "Teams in the sidebar", "List your teams and their channels under your chats, as Teams does. Off: each team is a tile down the window's edge.", teams_toggle.into_any_element()),
                    setting_row(theme, "Contrast", "Adjust the contrast of colors and borders across the interface.", contrast),
                    setting_row(theme, "Glass opacity", glass_note, glass),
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
        self.key_edit = None;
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
        // The cameras, by name; the preferred one listed though it is away.
        let mut cameras: Vec<String> = crate::call::media::list_cameras().into_iter().map(|camera| camera.name).collect();
        let camera_ix = match self.prefs.camera_device.as_ref() {
            None => 0,
            Some(name) => match cameras.iter().position(|camera| camera == name) {
                Some(at) => at + 1,
                None => {
                    cameras.push(format!("{name} (not connected)"));
                    cameras.len()
                }
            },
        };
        let camera_names: Vec<SharedString> = std::iter::once(SharedString::from(DEVICE_DEFAULT)).chain(cameras.iter().map(|name| SharedString::from(name.clone()))).collect();
        self.camera_choices = cameras;
        self.camera_select.update(cx, |s, cx| {
            s.set_items(camera_names, window, cx);
            s.set_selected_index(Some(gpui_component::IndexPath::new(camera_ix)), window, cx);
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

    /// The preferred camera: the picker's row, 0 being the first camera.
    pub(super) fn set_preferred_camera(&mut self, row: Option<usize>, cx: &mut Context<Self>) {
        let chosen = row.filter(|r| *r > 0).and_then(|r| self.camera_choices.get(r - 1)).map(|name| name.trim_end_matches(" (not connected)").to_string());
        if self.prefs.camera_device == chosen {
            return;
        }
        self.prefs.camera_device = chosen;
        // (A preview that is on would still show the camera it began on.)
        self.settings_camera = None;
        self.prefs.save();
        cx.notify();
    }

    fn settings_search_query(&self, cx: &App) -> String {
        self.settings_search.read(cx).value().trim().to_lowercase()
    }

    /// Settings as T3 Code shows them: a panel floating over the dimmed
    /// app, its pages listed down the left under a search field, the open
    /// page's breadcrumb and a close button along the top. A click outside
    /// or Escape closes it, as any dialog.
    pub(super) fn render_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::current(cx);
        if !self.settings_devices_fresh {
            self.refresh_device_selects(window, cx);
        }
        let search_focused = self.settings_search.read(cx).focus_handle(cx).is_focused(window);
        // T3 Code's settings modal (`AppRouteModal`), measure for measure:
        // 40 px in from the window on every side (24 from a window under
        // 1024 wide), at most 1280 by 960 and centred, 16 px corners, a
        // hairline and a deep soft shadow.
        let (window_w, window_h) = (f32::from(window.viewport_size().width), f32::from(window.viewport_size().height));
        let inset = if window_w >= 1024. { 40. } else { 24. };
        let (panel_w, panel_h) = ((window_w - 2. * inset).min(1280.), (window_h - 2. * inset).min(960.));
        let panel = div()
            .id("settings-panel")
            .a11y_group("Settings")
            .absolute()
            .left(px((window_w - panel_w) / 2.))
            .top(px((window_h - panel_h) / 2.))
            .w(px(panel_w))
            .h(px(panel_h))
            .flex()
            .rounded(px(16.))
            .border_1()
            .border_color(theme.border_strong)
            .shadow(vec![gpui::BoxShadow { color: gpui::black().opacity(0.4), offset: gpui::point(px(0.), px(25.)), blur_radius: px(50.), spread_radius: px(-12.), inset: false }])
            .overflow_hidden()
            .bg(theme.canvas)
            .text_color(theme.text)
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            // `/` goes to the search field, as T3 Code's settings take it.
            .on_key_down(cx.listener(move |this, e: &gpui::KeyDownEvent, window, cx| {
                if e.keystroke.key == "/" && !search_focused && !e.keystroke.modifiers.modified() {
                    this.settings_search.update(cx, |s, cx| s.focus(window, cx));
                    cx.stop_propagation();
                }
            }))
            .child(self.render_settings_sidebar(search_focused, cx))
            .child(self.render_settings_content(window, cx));
        // A dialog's own backdrop (T3 Code's): the whole window, its rail
        // and its controls with it, dimmed and blurred evenly.
        Overlay::modal("settings").render(panel.into_any_element(), Layer::Settings, cx)
    }

    fn render_settings_sidebar(&self, search_focused: bool, cx: &mut Context<Self>) -> gpui::Div {
        let theme = Theme::current(cx);
        let current = self.settings_page.unwrap_or(SettingsPage::General);
        let query = self.settings_search_query(cx);
        let mut navigation = div().flex().flex_col().gap(px(4.));
        for (page, label, icon_name) in visible_pages(&query) {
            let selected = current == page;
            navigation = navigation.child(
                div()
                    .id(SharedString::from(format!("settings-tab-{}", label.to_lowercase())))
                    .a11y_row(label, selected)
                    .h(px(32.))
                    .px(px(10.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .cursor_pointer()
                    .text_size(px(14.))
                    .when(selected, |e| e.font_weight(FontWeight::MEDIUM))
                    .text_color(if selected { theme.text } else { theme.text_secondary })
                    // A neutral wash, whatever the palette's sidebar tint:
                    // over the panel, that tint can all but vanish.
                    .when(selected, |e| e.bg(theme.overlay_strong))
                    .hover(|e| e.bg(theme.overlay))
                    .active(|e| e.opacity(0.7))
                    .child(icon(icon_name, 16., if selected { theme.text } else { theme.text_tertiary }))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| this.open_settings(page, cx))),
            );
        }
        div()
            .w(px(SETTINGS_NAV_WIDTH))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(theme.border)
            .bg(theme.sidebar)
            .child(
                div().px(px(8.)).pt(px(8.)).child(
                    div()
                        .h(px(32.))
                        .px(px(8.))
                        .rounded(px(6.))
                        .when(search_focused, |d| d.bg(theme.inset))
                        .hover(|d| d.bg(theme.overlay))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(icon("search", 16., theme.text_tertiary))
                        // (The input sets its text in from its own edge: taken
                        // back, so the words start in the pages' names' column.)
                        .child(div().flex_1().min_w_0().mx(px(-9.)).child(Input::new(&self.settings_search).appearance(false)))
                        .when(!search_focused, |d| {
                            d.child(
                                div()
                                    .px(px(6.))
                                    .h(px(18.))
                                    .rounded(px(4.))
                                    .border_1()
                                    .border_color(theme.border_strong)
                                    .flex()
                                    .items_center()
                                    .text_size(px(11.))
                                    .text_color(theme.text_tertiary)
                                    .child("/"),
                            )
                        }),
                ),
            )
            .child(div().h(px(8.)))
            .child(div().px(px(8.)).child(navigation))
    }

    fn render_settings_content(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        let theme = Theme::current(cx);
        let page = self.settings_page.unwrap_or(SettingsPage::General);
        let body = match page {
            SettingsPage::General => self.render_general_settings(cx),
            SettingsPage::Appearance => self.render_appearance_settings(cx),
            SettingsPage::Keybindings => self.render_keybindings_settings(window, cx),
            SettingsPage::Calls => self.render_calls_settings(cx),
            SettingsPage::Agents => self.render_agents_settings(cx),
        };
        // T3 Code's page container: 896 wide at most, 24 in and 24 under
        // the header, 48 under the last section (a section's heading has
        // the 32 between sections above it, the first one's taken back).
        let inner = div().w_full().max_w(px(SETTINGS_CONTENT_MAX_WIDTH)).mx_auto().mt(px(-8.)).child(body);
        let close_hover = theme.overlay;
        let header = div()
            .h(px(48.))
            .flex_none()
            // (Where the page's headings and its rows' words start.)
            .pl(px(40.))
            .pr(px(8.))
            .flex()
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(theme.border)
            .child(
                // T3 Code's breadcrumb: one size and weight, where you are
                // in the text's colour after where that is.
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(div().text_color(theme.text_secondary).child("Settings"))
                    .child(div().text_color(theme.text_ghost).child("/"))
                    .child(div().text_color(theme.text).child(page.label())),
            )
            .child(
                div()
                    .id("settings-close")
                    .a11y_button("Close settings")
                    .size(px(28.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |d| d.bg(close_hover))
                    .active(|d| d.opacity(0.7))
                    .child(icon("x", 15., theme.text_secondary))
                    .on_click(cx.listener(|this, _, _, cx| this.close_layer(Layer::Settings, cx))),
            );
        div()
            .flex_1()
            .h_full()
            .min_w_0()
            .flex()
            .flex_col()
            .child(header)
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
                        .px(px(24.))
                        .child(inner),
                )
                .child(super::scrollbar::vertical(&super::scroll_target::ScrollTarget::from(&self.settings_scroll), &self.settings_bar))
                // (No fade over the bottom edge: it made the last control in
                // view look switched off. The scrollbar says there is more.)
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
        let spellcheck_toggle = toggle_switch("spellcheck-toggle", self.prefs.spellcheck, self.toggle_just_flipped("spellcheck-toggle"), theme, cx, |this, _, cx| {
            this.note_toggle("spellcheck-toggle");
            this.toggle_spellcheck_pref(cx)
        });
        let confirm_delete_toggle = toggle_switch("confirm-delete-toggle", self.prefs.confirm_delete, self.toggle_just_flipped("confirm-delete-toggle"), theme, cx, |this, _, cx| {
            this.note_toggle("confirm-delete-toggle");
            this.toggle_confirm_delete_pref(cx)
        });
        let rich_text = self.prefs.composer_rich_text;
        let rich_text_toggle = toggle_switch("composer-rich-text-toggle", rich_text, self.toggle_just_flipped("composer-rich-text-toggle"), theme, cx, |this, _, cx| {
            this.note_toggle("composer-rich-text-toggle");
            this.toggle_composer_rich_text_pref(cx)
        });
        // Grouped as T3 Code groups its General page, each row's copy on
        // one line where it fits.
        let notifications = card(
            theme,
            vec![
                setting_row(theme, "Desktop notifications", "For new messages outside the open chat. Muted chats stay quiet.", notifications_toggle.into_any_element()),
                setting_row(theme, "Notification sound", "Play a sound with each notification.", sound_toggle.into_any_element()),
                setting_row(theme, "Keep Teams active on this computer", "You stay active while the computer is idle, so notifications keep coming here.", always_active_toggle.into_any_element()),
            ],
        );
        let messages = card(
            theme,
            vec![
                setting_row(theme, "Read receipts", "Tell people when you've read their messages, and keep your other Teams apps in step.", receipts_toggle.into_any_element()),
                setting_row(theme, "Rich text composer", "Formatting shows as you type (Ctrl+B, Ctrl+I, Ctrl+U).", rich_text_toggle.into_any_element()),
                setting_row(theme, "Check spelling", "Underline misspelled words as you type. Right-click one for suggestions.", spellcheck_toggle.into_any_element()),
                setting_row(theme, "Confirm before deleting a message", "Ask before a message is deleted. Hold Shift while clicking Delete message to skip the question.", confirm_delete_toggle.into_any_element()),
            ],
        );
        let meetings = card(
            theme,
            vec![
                setting_row(theme, "Meeting reminders", "A notification with Join and Dismiss when a reminder is due.", reminders_toggle.into_any_element()),
                setting_row(theme, "Open meetings in a separate window", "Meetings and calls get their own window.", meeting_toggle.into_any_element()),
            ],
        );
        let privacy = card(
            theme,
            vec![
                setting_row(theme, "Anonymize file names", "Send attachments under a made-up name. Your own file keeps its name.", anonymise_toggle.into_any_element()),
                setting_row(theme, "Streamer mode", "Blur names and pictures while you stream or record.", streamer_toggle.into_any_element()),
            ],
        );
        div()
            .flex()
            .flex_col()
            .child(section_title(theme, "Notifications"))
            .child(notifications)
            .child(section_title(theme, "Messages"))
            .child(messages)
            .child(section_title(theme, "Meetings"))
            .child(meetings)
            .child(section_title(theme, "Privacy"))
            .child(privacy)
            .into_any_element()
    }

    /// Calls: the devices a meeting or call starts on, the camera's
    /// background with a preview of it, and recording.
    fn render_calls_settings(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::current(cx);
        // Framed as a control, not a value: our own outline, the picker's
        // chevron inside it.
        let device_select = |state: &Entity<SelectState<Vec<SharedString>>>| {
            div()
                .w(px(210.))
                .h(px(32.))
                .px(px(4.))
                .flex()
                .items_center()
                .rounded(px(8.))
                .border_1()
                .border_color(theme.border_strong)
                .bg(theme.inset)
                .child(div().flex_1().min_w_0().child(Select::new(state).appearance(false).menu_max_h(px(320.))))
                .into_any_element()
        };
        let test = self.render_mic_test(theme, cx);
        let devices = card(
            theme,
            vec![
                setting_row(theme, "Microphone", "Default microphone for calls.", device_select(&self.mic_select)),
                setting_row(theme, "Speaker", "Default speaker for calls.", device_select(&self.speaker_select)),
                test,
                setting_row(theme, "Camera", "Default camera for calls.", device_select(&self.camera_select)),
            ],
        );
        let camera = self.render_camera_settings(theme, cx);
        let record = self.prefs.record_calls;
        let record_toggle = toggle_switch("record-calls-toggle", record, self.toggle_just_flipped("record-calls-toggle"), theme, cx, |this, _, cx| {
            this.note_toggle("record-calls-toggle");
            this.toggle_record_calls_pref(cx)
        });
        let label = |text: &'static str| section_title(theme, text);
        let mut recording_rows = vec![setting_row(
            theme,
            "Record calls on this computer",
            "Saves each call's audio, shared screen and speakers, and transcribes it when the call ends. Other participants are not notified.",
            record_toggle.into_any_element(),
        )];
        recording_rows.extend(self.render_speech_model_row(theme, cx));
        let recording = card(theme, recording_rows);
        // Where they go, as a note under the card: not a setting.
        let recording_note = div()
            .mt(px(8.))
            .px(px(16.))
            .text_size(px(12.))
            .line_height(px(18.))
            .text_color(theme.text_tertiary)
            .child(format!("Recordings stay in ~/.local/share/teams-client/recordings. Transcripts are made on this computer by a speech model ({} MB), downloaded once when recording is turned on.", megabytes(crate::transcribe::MODEL_BYTES)));
        // Said once, under the two it is true of.
        let devices_note = div().mt(px(8.)).px(px(16.)).text_size(px(12.)).line_height(px(18.)).text_color(theme.text_tertiary).child("You can choose different devices before joining each call.");
        div().flex().flex_col().child(label("Devices")).child(devices).child(devices_note).child(label("Video")).child(camera).child(label("Recording")).child(recording).child(recording_note).into_any_element()
    }

    /// The speech model's row under the recording switch, while recording
    /// is on and the model is not here: how far its download is, or why
    /// it failed, with a way to try again.
    fn render_speech_model_row(&self, theme: Theme, cx: &mut Context<Self>) -> Option<gpui::Div> {
        use crate::transcribe::ModelState;
        if !self.prefs.record_calls {
            return None;
        }
        let total = megabytes(crate::transcribe::MODEL_BYTES);
        let again = |label: &'static str, cx: &mut Context<Self>| {
            div()
                .id("settings-speech-model")
                .flex()
                .h(px(30.))
                .px(px(12.))
                .items_center()
                .rounded(px(crate::theme::corner::SMALL))
                .bg(theme.overlay)
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text)
                .whitespace_nowrap()
                .cursor_pointer()
                .hover(move |d| d.bg(theme.overlay_strong))
                .child(label)
                .on_click(cx.listener(|this, _, _, cx| this.fetch_speech_model(cx)))
                .into_any_element()
        };
        let bar = |share: f32| {
            div()
                .w(px(140.))
                .h(px(6.))
                .rounded(px(3.))
                .bg(theme.overlay)
                .child(div().h_full().rounded(px(3.)).bg(theme.accent).w(gpui::relative(share.clamp(0., 1.))))
                .into_any_element()
        };
        let (title, description, control) = match crate::transcribe::model_state() {
            ModelState::Here => return None,
            ModelState::Fetching(got, all) => (
                "Downloading the speech model".to_string(),
                format!("{} of {} MB. Calls are recorded meanwhile, and transcribed once it is here.", megabytes(got), megabytes(all)),
                bar(if all > 0 { got as f32 / all as f32 } else { 0. }),
            ),
            ModelState::Waiting => ("Downloading the speech model".to_string(), format!("Starting ({total} MB)."), bar(0.)),
            ModelState::Failed(why) => ("The speech model did not download".to_string(), format!("{why}. Calls are still recorded, and are transcribed once the model is here."), again("Try again", cx)),
            ModelState::Missing => (
                "The speech model is not downloaded".to_string(),
                format!("Transcripts need it ({total} MB). It is fetched when a recording is ready for it, or now."),
                again("Download", cx),
            ),
        };
        Some(agent_row(theme, title, description, control))
    }

    /// The test of the microphone and speaker chosen above it: a button
    /// that starts it, and while it runs a meter of what is heard, then of
    /// what is played back.
    fn render_mic_test(&self, theme: Theme, cx: &mut Context<Self>) -> gpui::Div {
        use crate::call::media::MicTestPhase;
        let allowed = self.settings_camera_allowed();
        let phase = self.mic_test.as_ref().map(|test| test.phase());
        let says = match (phase, self.mic_test_ended) {
            _ if !allowed => "A call has the microphone now.",
            (Some(MicTestPhase::Recording), _) => "Listening: say something.",
            (Some(MicTestPhase::Playing), _) => "Playing back what a call would have sent.",
            (None, Some(MicTestPhase::Silent)) => "No voice was heard. Check the microphone chosen above, and that it isn't muted.",
            (None, Some(MicTestPhase::Failed)) => "The test could not run: a device did not open. The log says which.",
            _ => "Listens for five seconds as a call would, then plays it back on your speaker.",
        };
        let meter = self.mic_test.as_ref().map(|test| {
            // As the pre-join screen's: 24 cells, lit by level, in the
            // accent while a voice is heard or played.
            let cells = 24usize;
            let lit = ((test.level() * cells as f32).round() as usize).min(cells);
            let voiced = test.is_speaking() || phase == Some(MicTestPhase::Playing);
            (0..cells).fold(div().flex().gap(px(3.)).h(px(10.)).items_end(), |meter, cell| {
                meter.child(div().w(px(4.)).h(px(10.)).rounded(px(2.)).bg(if cell >= lit { theme.overlay_strong } else if voiced { theme.accent } else { theme.text_tertiary }))
            })
        });
        let button = div()
            .id("settings-mic-test")
            .flex()
            .h(px(30.))
            .px(px(12.))
            .items_center()
            .rounded(px(crate::theme::corner::SMALL))
            .bg(theme.overlay)
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.text)
            .whitespace_nowrap()
            .child(if phase.is_some() { "Stop" } else { "Test" })
            .when(!allowed, |d| d.opacity(0.4))
            .when(allowed, |d| d.cursor_pointer().hover(move |d| d.bg(theme.overlay_strong)).on_click(cx.listener(|this, _, _, cx| this.toggle_mic_test(cx))));
        setting_row(theme, "Test microphone and speaker", says, div().flex().items_center().gap(px(12.)).children(meter).child(button).into_any_element())
    }

    /// The camera card: the background, chosen as pills, and a preview
    /// through the camera with it applied. The preview starts only when
    /// asked (it turns the camera's light on) and stops with the page.
    fn render_camera_settings(&mut self, theme: Theme, cx: &mut Context<Self>) -> gpui::Div {
        let allowed = self.settings_camera_allowed();
        let on = self.settings_camera.is_some();
        let picture = self.settings_camera_image();
        let background = self.prefs.camera_background.clone();
        // The choices as tiles under the row's words: none, blur, each
        // picture added (its own way off it), and one that adds another.
        let refused = self.background_refused.clone().map(|why| div().text_size(px(12.)).line_height(px(18.)).text_color(theme.danger).child(why));
        let choices = div()
            .w_full()
            .px(px(16.))
            .py(px(12.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                div()
                    .child(div().text_size(px(14.)).line_height(px(20.)).font_weight(FontWeight::MEDIUM).text_color(theme.text).child("Background"))
                    .child(
                        div()
                            .mt(px(4.))
                            .max_w(px(672.))
                            .text_size(px(12.))
                            .line_height(px(18.))
                            .text_color(theme.text_secondary)
                            .child("Blur what is behind you on camera, or put a picture there. Pictures you add stay here to pick again. The pre-join screen and the call's camera menu share this choice."),
                    ),
            )
            .child(self.background_gallery("settings-bg", 96., theme, cx))
            .children(refused);
        let switch = div()
            .id("settings-camera-preview")
            .flex()
            .h(px(30.))
            .px(px(12.))
            .items_center()
            .rounded(px(crate::theme::corner::SMALL))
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
            choices,
            setting_row(
                theme,
                "Preview",
                if allowed { "Preview your camera and background. Only you see it." } else { "A call has the camera now: its camera menu has a preview." },
                switch.into_any_element(),
            ),
        ];
        if self.keep_offered() {
            let button = |id: &'static str, text: &'static str, lit: bool| {
                div()
                    .id(id)
                    .flex()
                    .h(px(30.))
                    .px(px(12.))
                    .items_center()
                    .rounded(px(crate::theme::corner::SMALL))
                    .bg(if lit { theme.overlay_strong } else { theme.overlay })
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text)
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .hover(move |d| d.bg(theme.overlay_strong))
                    .child(text)
            };
            let clear = (self.keep_count() > 0).then(|| button("settings-keep-clear", "Keep only me", false).on_click(cx.listener(|this, _, _, cx| this.keep_forget(cx))));
            let pick = button("settings-keep", self.keep_label(), self.keep_picking).when(!allowed && !on, |d| d.opacity(0.4)).on_click(cx.listener(|this, _, _, cx| {
                // The click is made in the preview: it starts for it.
                if this.settings_camera.is_none() {
                    if !this.settings_camera_allowed() {
                        return;
                    }
                    this.toggle_settings_camera(cx);
                }
                this.keep_toggle(cx);
            }));
            rows.push(setting_row(
                theme,
                "Keep with you",
                "Things in front of you that the background takes for the room, a microphone say. The preview shows the room as it is, to you alone, with what can be kept outlined: click a thing and it stays in the picture with you.",
                div().flex().gap(px(6.)).children(clear).child(pick).into_any_element(),
            ));
        }
        if on {
            let keep = self.keep_layer(theme, cx);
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
                        .children(self.background_status_pill(&background, theme))
                        .children(keep),
                ),
            );
        }
        card(theme, rows)
    }

    /// Agents: the MCP server this app runs for them, and who has been
    /// let in.
    fn render_agents_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::current(cx);
        let label = |text: &'static str| section_title(theme, text);
        let serving = self.prefs.mcp_server;
        // A test copy never serves: it says so in place of the switch.
        let here = AppRoot::mcp_allowed_here();
        let server_toggle = if here {
            toggle_switch("mcp-server-toggle", serving, self.toggle_just_flipped("mcp-server-toggle"), theme, cx, |this, _, cx| {
                this.note_toggle("mcp-server-toggle");
                this.toggle_mcp_server_pref(cx)
            })
            .into_any_element()
        } else {
            // A state, not a control: no frame a button would have.
            div()
                .h(px(24.))
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.))
                .text_color(theme.text_tertiary)
                .whitespace_nowrap()
                .child(div().size(px(6.)).rounded_full().bg(theme.text_ghost))
                .child("Test copy")
                .into_any_element()
        };
        let agents = self.linked_agents();
        // No agents yet is an empty state, not a group of settings.
        let none_yet = here && serving && agents.is_empty();
        let agent_rows: Vec<gpui::Div> = if !here {
            vec![note_row(theme, "None in this copy.")]
        } else if !serving {
            vec![note_row(theme, "The server is off. Turn it on above to let agents in again; the ones already let in keep their access.")]
        } else if agents.is_empty() {
            vec![
                // One empty state, its steps a list in it.
                div()
                    .w_full()
                    .px(px(16.))
                    .py(px(18.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .text_size(px(13.))
                    .line_height(px(18.))
                    .text_color(theme.text_secondary)
                    .child(div().mb(px(2.)).font_weight(FontWeight::MEDIUM).text_color(theme.text).child("No agents connected yet"))
                    .child("1. Add the address above to an agent (Claude Code, Codex, opencode) as an MCP server.")
                    .child("2. Connect from the agent, then approve the connection request in this app."),
            ]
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
                        .rounded(px(crate::theme::corner::SMALL))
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
        let status: &'static str = if !here {
            "Not serving: this is a test copy of the app. Agents connect to the copy you run."
        } else if self.mcp_serving() {
            "Agents can read your Teams, calendar, mail, files and recorded calls. They can save mail drafts, file mail and manage inbox rules. Never sends."
        } else {
            "Off: nothing listens. Turn it on to serve your chats, channels, calendar and mail to agents."
        };
        // The switch says it is on; beside it, only that it is not in fact
        // listening when it should be.
        let running = self.mcp_serving();
        let server_control = div()
            .flex()
            .gap(px(12.))
            .items_center()
            .when(here && serving && !running, |d| {
                d.child(div().flex().gap(px(6.)).items_center().text_size(px(12.)).text_color(theme.text_secondary).child(div().size(px(7.)).rounded_full().bg(theme.danger)).child("Not running"))
            })
            .child(server_toggle)
            .into_any_element();
        let mut server_rows = vec![setting_row(theme, "MCP server", status, server_control)];
        // The address an agent is given, with a button to copy it.
        if here && serving {
            let address = format!("http://127.0.0.1:{}/mcp", crate::mcp::port());
            let copied = address.clone();
            let copy = div()
                .flex()
                .id("mcp-address-copy")
                .h(px(30.))
                .px(px(12.))
                .gap(px(6.))
                .items_center()
                .rounded(px(crate::theme::corner::SMALL))
                .bg(theme.overlay)
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text)
                .cursor_pointer()
                .hover(move |d| d.bg(theme.overlay_strong))
                .active(|d| d.opacity(0.65))
                .child(icon("copy", 13., theme.text_secondary))
                .child("Copy")
                .on_click(move |_, _, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(copied.clone())));
            // The address in the face an address is typed in.
            let mono = gpui_component::ActiveTheme::theme(&**cx).mono_font_family.clone();
            server_rows.push(
                div()
                    .w_full()
                    .min_h(px(52.))
                    .px(px(16.))
                    // (A settings row's room over and under its words.)
                    .py(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(24.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_size(px(14.)).line_height(px(20.)).font_weight(FontWeight::MEDIUM).text_color(theme.text).child("Address"))
                            .child(div().mt(px(2.)).font_family(mono).text_size(px(12.5)).line_height(px(18.)).text_color(theme.text_secondary).child(address)),
                    )
                    // Whether it is in fact taking connections there.
                    .child(
                        div()
                            .flex()
                            .flex_none()
                            .gap(px(6.))
                            .items_center()
                            .text_size(px(12.))
                            .text_color(theme.text_secondary)
                            .child(div().size(px(7.)).rounded_full().bg(if running { theme.success } else { theme.danger }))
                            .child(if running { "Listening" } else { "Not listening" }),
                    )
                    .child(copy),
            );
        }
        let server = card(theme, server_rows);
        // The draft feed: where suggested messages are read from.
        let field = |input: &Entity<InputState>| div().w(px(320.)).h(px(30.)).px(px(8.)).flex().items_center().rounded(px(crate::theme::corner::SMALL)).border_1().border_color(theme.border_strong).child(Input::new(input).appearance(false)).into_any_element();
        let save = div()
            .id("draft-feed-save")
            .flex()
            .h(px(30.))
            .px(px(12.))
            .items_center()
            .rounded(px(crate::theme::corner::SMALL))
            .bg(theme.overlay)
            .text_size(px(12.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.text)
            .whitespace_nowrap()
            .cursor_pointer()
            .hover(move |d| d.bg(theme.overlay_strong))
            .a11y_button("Save the draft feed")
            .child("Save")
            .on_click(cx.listener(|this, _, _, cx| this.save_draft_feed_settings(cx)))
            .into_any_element();
        let feed = card(
            theme,
            vec![
                setting_row(theme, "Feed address", "A service that lists messages suggested for your chats. Each one shows over the chat it is for, to use or dismiss; nothing is sent for you. Leave empty for none.", field(&self.draft_feed_url_input)),
                setting_row(theme, "Token", "Sent to that address alone, and kept in your config folder, readable only by you.", field(&self.draft_feed_token_input)),
                agent_row(theme, "Status".to_string(), self.draft_feed_state(), save),
            ],
        );
        div().flex().flex_col().child(label("Server")).child(server).child(label("Connected agents"))
            .child(if none_yet { div().w_full().rounded(px(12.)).border_1().border_dashed().border_color(crate::theme::mix(theme.canvas, theme.text, 0.22)).children(agent_rows) } else { card(theme, agent_rows) })
            .child(label("Draft feed"))
            .child(feed)
            .into_any_element()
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
            // (Its corner the card's less the room between them; the miniature
            // inside takes the same corner, clipping being to a rectangle.)
            let mut frame = div().relative().w_full().h(px(72.)).rounded(px(4.)).overflow_hidden().border_1().border_color(theme.border);
            for (t, half) in panes {
                frame = frame.child(wireframe(&t, half));
            }
            modes = modes.child(
                div()
                    .id(SharedString::from(format!("scheme-{}", pref.label().to_lowercase())))
                    .flex_1()
                    .min_w_0()
                    // (16 inside the card, its outline counted, as a palette's card.)
                    .p(px(15.))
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
                            .items_center()
                            .justify_center()
                            .gap(px(5.))
                            // (Chosen: a tick before its name, as a palette's has.)
                            .when(on, |d| d.child(icon("check", 12., theme.text)))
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
                // The accent ring is the palette on screen now, and the only
                // ring that stands out; one chosen for the other appearance
                // says so with the tick in its caption alone.
                let active = on && dark == theme.is_dark;
                div()
                    .id(SharedString::from(key))
                    .relative()
                    .w(px(SWATCH_W + 8.))
                    .h(px(SWATCH_H + 8.))
                    .p(px(2.))
                    .rounded(px(10.))
                    .border_2()
                    .border_color(if active { theme.accent } else { theme.border_strong })
                    .cursor_pointer()
                    .hover(|d| d.border_color(theme.text_tertiary))
                    .child(theme_swatch(&t))
                    .on_click(cx.listener(move |this, _, window, cx| this.choose_palette(dark, pick.clone(), window, cx)))
            };
            // Each preview is named for the appearance it is for, small:
            // a chosen one in the text's colour, and "in use" on the one
            // chosen for the appearance on screen now.
            let half = |orb: gpui::Stateful<gpui::Div>, dark: bool, on: bool| {
                div().flex().flex_col().items_center().gap(px(5.)).child(orb).child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .when(on, |d| d.child(icon("check", 11., theme.text)))
                        .text_size(px(11.))
                        .line_height(px(13.))
                        .whitespace_nowrap()
                        .when(on, |d| d.font_weight(FontWeight::MEDIUM))
                        .text_color(if on { theme.text } else { theme.text_tertiary })
                        .child(match (dark, on, on && dark == theme.is_dark) {
                            (false, false, _) => "Light",
                            (true, false, _) => "Dark",
                            (false, true, true) => "Light · in use",
                            (true, true, true) => "Dark · in use",
                            (false, true, false) => "Light",
                            (true, true, false) => "Dark",
                        }),
                )
            };
            div()
                .min_w_0()
                .rounded(px(12.))
                // (What is in use is ringed on the preview itself: a light
                // palette and a dark one are chosen apart.)
                .border_1()
                .border_color(theme.border)
                .bg(theme.raised)
                // The theme's name heads its card, over its two previews.
                .child(div().h(px(28.)).px(px(15.)).pt(px(8.)).flex().items_center().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(theme.text).child(name))
                .child(
                    div()
                        .h(px(92.))
                        .px(px(15.))
                        .pb(px(8.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(12.))
                        .child(half(orb(format!("orb-{id}-light"), light, false, light_on, light_id.clone(), cx), false, light_on))
                        .child(half(orb(format!("orb-{id}-dark"), dark, true, dark_on, dark_id.clone(), cx), true, dark_on)),
                )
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
                .w(px(SWATCH_W + 8.))
                .h(px(SWATCH_H + 8.))
                .p(px(2.))
                .rounded(px(10.))
                .border_2()
                .border_color(if on { theme.accent } else { gpui::transparent_black() })
                .cursor_pointer()
                .child(theme_swatch(&Theme::from_palette(&t.colors, dark)))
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
                    .child(div().h(px(80.)).px(px(12.)).pt(px(8.)).flex().items_center().justify_center().child(orb))
                    .child(
                        div()
                            .h(px(30.))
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

        let label = |text: &'static str| section_title(theme, text).mt(px(0.)).mb(px(0.));
        div()
            .mt(px(32.))
            .flex()
            .flex_col()
            .gap(px(32.))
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
                                .px(px(12.))
                                .gap(px(6.))
                                .rounded(px(crate::theme::corner::SMALL))
                                .bg(theme.overlay)
                                .flex()
                                .items_center()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text)
                                .cursor_pointer()
                                .hover(|d| d.bg(theme.overlay_strong))
                                .child(icon("plus", 13., theme.text_secondary))
                                .child("Add theme")
                                .on_click(cx.listener(|this, _, _, cx| this.open_add_theme(cx))),
                        ),
                    )
                    // How the two are chosen, in a line.
                    .child(div().mt(px(-4.)).px(px(16.)).text_size(px(12.)).line_height(px(18.)).text_color(theme.text_secondary).child("Pick one palette for Light and one for Dark."))
                    .child(library),
            )
            // Its sections spaced as every other page's are (the gap above
            // is this page's own, between its grids).
            .child(div().flex().flex_col().mt(px(-32.)).children(self.render_interface_settings(theme, cx)))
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
        .rounded(px(3.))
        .bg(t.canvas)
        .child(div().absolute().left_0().top_0().bottom_0().w(gpui::relative(0.22)).rounded_l(px(3.)).bg(t.sidebar).border_r_1().border_color(line))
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

/// A palette's swatch: a piece of the interface in its colours (the
/// sidebar with its selected row, text, a message, the accent), so a
/// choice shows what the app will look like rather than a colour alone.
const SWATCH_W: f32 = 88.;
const SWATCH_H: f32 = 52.;

fn theme_swatch(t: &Theme) -> AnyElement {
    let line = |w: f32, color: gpui::Hsla| div().h(px(3.)).w(px(w)).rounded(px(2.)).bg(color);
    div()
        .w(px(SWATCH_W))
        .h(px(SWATCH_H))
        .flex()
        .rounded(px(7.))
        .overflow_hidden()
        .border_1()
        .border_color(gpui::Hsla { a: 0.18, ..t.text })
        .bg(t.canvas)
        .child(
            div()
                .w(px(30.))
                .h_full()
                .bg(t.sidebar)
                .px(px(4.))
                .pt(px(7.))
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(div().h(px(8.)).rounded(px(2.)).bg(t.sidebar_item_background).px(px(2.)).flex().items_center().child(line(14., t.text)))
                .child(line(16., t.text_tertiary))
                .child(line(12., t.text_tertiary)),
        )
        .child(
            div()
                .flex_1()
                .h_full()
                .px(px(6.))
                .pt(px(8.))
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(div().w(px(40.)).h(px(12.)).rounded(px(3.)).bg(t.raised).px(px(3.)).flex().items_center().child(line(28., t.text)))
                .child(div().flex().justify_end().child(div().w(px(30.)).h(px(12.)).rounded(px(3.)).bg(t.accent)))
                .child(line(34., t.text_secondary)),
        )
        .into_any_element()
}
