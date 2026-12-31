//! Settings > Appearance. The miniature interfaces follow the GPUI client
//! and T3 Code (adapted through Nimbus, MIT, see assets/licenses/t3-code).

use rune::{El, TextEdit, Tx, col, el, icon, row, text};
use anomaly_rune_ui::{Button as Action, ButtonSize, ButtonTone, Segmented, SettingsDisclosure, settings};
use rune_kit::{Button, ButtonVariant, ColorPicker, Combobox, ComboboxOption, Hsv};
use teams_model::theme::{self as model, Theme, ThemePreference};

use super::{Dial, Toggle};
use super::view::{highlight, section, setting_row, slider, slider_held, toggle, toggle_row};
use crate::icons;
use crate::look::{self, Look, color};
use crate::prefs::{INTERFACE_ZOOMS, MessageSpacing};
use crate::state::Teams;

pub fn view(s: &Teams, t: &Look, floating: &mut Vec<El>) -> El {
    settings::page(t.paint(), "appearance", [
        scheme(s, t),
        themes(s, t),
        section(t, "Accent", vec![accent(s, t), accent_disclosure(s, t)]),
        layout(s, t, floating),
        interface(s, t, floating),
        motion(s, t),
    ]).w_full()
}

fn scheme(s: &Teams, t: &Look) -> El {
    let prefs = &s.m.read().prefs;
    let light = look::theme_of(prefs.light_theme.as_deref(), false, &prefs.imported_themes);
    let dark = look::theme_of(prefs.dark_theme.as_deref(), true, &prefs.imported_themes);
    let cards = ThemePreference::ALL.map(|pref| {
        let (left, right) = match pref {
            ThemePreference::Light => (&light, &light),
            ThemePreference::Dark => (&dark, &dark),
            ThemePreference::System => (&light, &dark),
        };
        let on = pref == prefs.theme;
        let title = pref.label();
        let face = col().w_full().gap(6.0)
            .child(preview(left, right, 72.0))
            .child(caption(t, title, on));
        choice(t, title, face, on, on)
            .key(format!("scheme-{}", title.to_lowercase()))
            .w(0.0).min_w(0.0).grow(1.0).h(126.0).padding(14.0)
            .on_press(move |s: &mut Teams, tx: &mut Tx| {
                tx.instant();
                s.set_theme_preference(pref);
            })
    });
    let group = col().key("row-appearance").w_full().gap(10.0)
        .child(super::view::heading(t, "Color scheme"))
        .child(row().key("scheme").role("radiogroup").label("Color scheme").directional_focus().w_full().gap(10.0).children(cards));
    highlight(s, t, "row-appearance", group.radius(10.0))
}

/// Keep the two choices independent. Only the palette currently on screen
/// has the accent outline, even when System has two saved selections.
fn themes(s: &Teams, t: &Look) -> El {
    let prefs = &s.m.read().prefs;
    let selected = |dark| if dark { prefs.dark_theme.as_deref() } else { prefs.light_theme.as_deref() };
    let default = [false, true].map(|dark| {
        let theme = look::theme_of_kit(rune_theme_opencode::kit(dark));
        let on = look::palette_of(selected(dark), dark, &prefs.imported_themes).is_none();
        swatch(t, "opencode", "OpenCode", &theme, None, on)
    });
    let mut tiles = vec![tile(t, "opencode", "OpenCode", default, None)];
    for palette in model::built_in_palettes() {
        let choices = [false, true].map(|dark| {
            let id = palette.theme_id(dark);
            let theme = Theme::from_palette(palette.colors(dark), dark);
            let on = selected(dark) == Some(&id);
            swatch(t, &palette.id, &palette.name, &theme, Some(id), on)
        });
        tiles.push(tile(t, &palette.id, &palette.name, choices, None));
    }
    for imported in &prefs.imported_themes {
        let id = imported.id.clone();
        let theme = Theme::from_palette(&imported.colors, imported.dark);
        let choice = swatch(t, &id, &imported.name, &theme, Some(id.clone()), selected(imported.dark) == Some(&id));
        let state = s.ui.settings.remove_theme.get(&id).copied().unwrap_or_default();
        let target = id.clone();
        let remove = anomaly_rune_ui::ConfirmButton::new(format!("rm-{id}"), "Remove", state,
            move |s: &mut Teams| s.ui.settings.remove_theme.entry(id.clone()).or_default())
            .confirm_label("Confirm?")
            .on_confirm(move |s, tx| {
                tx.instant();
                s.remove_imported_theme(&target);
            })
            .build(t.paint())
            .label(format!("{} {}", if state.is_armed() { "Confirm removal of" } else { "Remove" }, imported.name));
        tiles.push(tile(t, &imported.id, &imported.name, [choice], Some(remove)));
    }
    let add = Action::new("Add theme")
        .icon(&icons::PLUS)
        .tone(ButtonTone::GhostMuted)
        .size(ButtonSize::Small)
        .on_press(|s: &mut Teams| s.open_add_theme())
        .build(t.paint())
        .key("add-theme");
    col().key("section-Theme").w_full().gap(8.0)
        .child(settings::section_header(t.paint(), "Themes", Some(highlight(s, t, "add-theme", add))))
        .child(settings::caption(t.paint(), "Pick one palette for Light and one for Dark.").px(16.0).wrap().w_full())
        .child(highlight(s, t, "palettes", row().key("palettes").directional_focus().w_full().gap(12.0).flex_wrap().children(tiles)))
}

fn tile(t: &Look, id: &str, name: &str, choices: impl IntoIterator<Item = El>, remove: Option<El>) -> El {
    let title = text(name.to_owned()).font(t.kit.ty.ui_medium).color(t.text).truncate().grow(1.0).min_w(0.0);
    // Match the scheme columns on desktop and fill a single column on phones.
    let width = rune::memo::layout_with("settings-page", |r| {
        let columns = ((r[2] + 12.0) / 244.0).floor().clamp(1.0, 3.0);
        ((r[2] + 12.0) / columns - 12.0).floor()
    }).unwrap_or(232.0);
    col().key(format!("palette-{id}")).w(width).px(12.0).py(8.0).gap(6.0)
        .radius(12.0).fill(t.kit.c.layer_01).border(1.0, t.border)
        .child(row().w_full().min_h(22.0).items_center().child(title).children(remove))
        .child(row().w_full().gap(10.0).justify_center().children(choices))
}

fn swatch(t: &Look, id: &str, name: &str, theme: &Theme, pick: Option<String>, on: bool) -> El {
    let dark = theme.is_dark;
    let active = on && dark == t.dark;
    let mode = if dark { "Dark" } else { "Light" };
    let title = if active { format!("{mode} · in use") } else { mode.to_owned() };
    let face = col().w_full().gap(5.0).child(preview(theme, theme, 52.0)).child(caption(t, &title, on));
    let key = format!("swatch-{id}-{}", mode.to_lowercase());
    choice(t, &format!("{name} {}", mode.to_lowercase()), face, on, active)
        .key(key).size(96.0, 86.0).padding(4.0)
        .on_press(move |s: &mut Teams, tx: &mut Tx| {
            tx.instant();
            s.choose_palette(dark, pick.clone());
        })
}

fn choice(t: &Look, label: &str, face: El, on: bool, active: bool) -> El {
    Button::new(label.to_owned())
        .variant(ButtonVariant::Ghost)
        .press_on_return(true)
        .label_with(move |_, _| face)
        .build(&t.kit)
        .role("radio").checked(on)
        .radius(10.0).fill(t.kit.c.layer_01)
        .border(if active { 2.0 } else { 1.0 }, if active { t.accent } else { t.border })
}

fn caption(t: &Look, title: &str, on: bool) -> El {
    row().w_full().h(18.0).gap(4.0).center()
        .children(on.then(|| icon(t.kit.glyph.check_small, 12.0).color(t.text)))
        .child(text(title.to_owned()).font(t.kit.ty.small_medium).color(if on { t.text } else { t.secondary }))
}

/// The two halves always meet at the middle, including in the split System card.
fn preview(left: &Theme, right: &Theme, height: f32) -> El {
    let bar = |ink| el().h(3.0).radius(2.0).fill(color(ink).alpha(0.55));
    let half = || col().w(0.0).grow(1.0).h_full().gap(5.0).py(7.0).px(4.0);
    let sidebar = half().key("rail").fill(color(left.sidebar))
        .child(el().w_full().h(8.0).radius(3.0).fill(color(left.sidebar_item_background)))
        .child(bar(left.sidebar_text).w_full())
        .child(bar(left.sidebar_text_muted).mr(4.0));
    let thread = half().key("conversation").fill(color(left.canvas))
        .child(bar(left.text).w_full())
        .child(bar(left.text_tertiary).mr(5.0))
        .child(el().grow(1.0))
        .child(el().h(9.0).w_full().radius(3.0).fill(color(left.composer)));
    let message = half().key("reply").fill(color(right.canvas))
        .child(bar(right.text_secondary).ml(10.0))
        .child(el().h(13.0).w_full().radius(4.0).fill(color(right.message)).padding(5.0).child(bar(right.message_text).w_full()))
        .child(el().grow(1.0))
        .child(row().w_full().h(9.0).radius(3.0).fill(color(right.composer)).pr(3.0).items_center().justify_end()
            .child(el().size(6.0, 6.0).radius(3.0).fill(color(right.accent))));
    row().key("preview").w_full().h(height).radius(6.0).clip_rounded(6.0).border(1.0, color(left.border_strong))
        .child(row().w(0.0).grow(1.0).h_full().child(sidebar).child(thread))
        .child(message).a11y_hidden()
}

fn accent(s: &Teams, t: &Look) -> El {
    let k = &t.kit;
    let custom = s.m.read().prefs.accent_color.as_deref().and_then(Hsv::from_hex);
    let reset = custom.map(|_| Action::new("Reset")
        .tone(ButtonTone::GhostMuted)
        .on_press(|s: &mut Teams, tx: &mut rune::Tx| {
            tx.instant();
            s.m.write().prefs.accent_color = None;
            s.ui.settings.accent_edit = None;
            s.prefs_changed();
        })
        .build(t.paint())
        .key("accent-reset"));
    let actions = row().gap(8.0).items_center()
        .child(el().size(18.0, 18.0).radius(9.0).fill(t.accent).border(1.0, k.c.border_strong).a11y_hidden())
        .children(reset);
    setting_row(s, t, "row-accent", "Accent color", "Choose a highlight color. Teams adjusts it for contrast.", actions)
}

fn accent_disclosure(s: &Teams, t: &Look) -> El {
    let custom = s.m.read().prefs.accent_color.as_deref().and_then(Hsv::from_hex);
    let swatch = custom.unwrap_or_else(|| Hsv::from_color(t.accent));
    SettingsDisclosure::new("accent-customize", "Customize accent", s.ui.settings.accent_edit.is_some())
        .summary(swatch.hex())
        .on_toggle(move |s: &mut Teams| {
            let ui = &mut s.ui.settings;
            ui.accent_edit = if ui.accent_edit.is_some() { None } else { Some(swatch) };
            ui.accent_hex = TextEdit::new(swatch.hex());
        })
        .rows(accent_picker(s, t))
        .build(t.paint())
}

fn accent_picker(s: &Teams, t: &Look) -> Option<El> {
    let hsv = s.ui.settings.accent_edit?;
    let k = &t.kit;
    let apply = Action::new("Apply accent")
        .tone(ButtonTone::Primary)
        .disabled(Hsv::from_hex(&s.ui.settings.accent_hex.text).is_none())
        .on_press(|s: &mut Teams, tx: &mut rune::Tx| {
            if let Some(hsv) = s.ui.settings.accent_edit.take() {
                tx.instant();
                s.m.write().prefs.accent_color = Some(hsv.hex());
                s.prefs_changed();
            }
        })
        .build(t.paint())
        .key("accent-apply");
    let cancel = Action::new("Cancel")
        .tone(ButtonTone::GhostMuted)
        .on_press(|s: &mut Teams| s.ui.settings.accent_edit = None)
        .build(t.paint())
        .key("accent-cancel");
    let picker = ColorPicker::new(hsv)
        .label("Custom accent")
        .swatches(["#6759d1", "#176baf", "#078174", "#a34b82", "#bb542a"].into_iter().filter_map(Hsv::from_hex))
        .hex_field(&s.ui.settings.accent_hex, |s: &mut Teams| &mut s.ui.settings.accent_hex)
        .on_change(|s: &mut Teams, hsv, _| s.ui.settings.accent_edit = Some(hsv))
        .build(k)
        .key("accent-picker");
    Some(col().w_full().padding(12.0).gap(10.0).child(picker).child(row().gap(8.0).child(cancel).child(apply)))
}

fn layout(s: &Teams, t: &Look, floating: &mut Vec<El>) -> El {
    let current = s.m.read().prefs.interface_zoom();
    let labels = INTERFACE_ZOOMS.map(|zoom| format!("{zoom}%"));
    let selected = INTERFACE_ZOOMS.iter().position(|&zoom| zoom == current).unwrap_or_default();
    let zoom = anomaly_rune_ui::SettingsSelect::new("interface-zoom", "Interface zoom", &labels, selected)
        .open(s.ui.settings.zoom_open, |s: &mut Teams, open| s.ui.settings.zoom_open = open)
        .min_width(110.0)
        .on_select_tx(|s, index, tx| {
            let Some(&zoom) = INTERFACE_ZOOMS.get(index) else { return };
            tx.instant();
            s.m.write().prefs.interface_zoom = zoom;
            s.prefs_changed();
        })
        .build(t.paint(), floating);
    let spacing = s.m.read().prefs.message_spacing;
    let spacing_index = MessageSpacing::ALL.iter().position(|style| *style == spacing);
    let spacing = Segmented::new("message-spacing", &MessageSpacing::ALL.map(MessageSpacing::label), spacing_index)
        .label("Message spacing")
        .fit()
        .on_pick(|s: &mut Teams, index, tx| {
            if let Some(spacing) = MessageSpacing::ALL.get(index) {
                tx.instant();
                s.m.write().prefs.message_spacing = *spacing;
                s.prefs_changed();
            }
        })
        .build(t.paint());
    section(t, "Layout", vec![
        setting_row(s, t, "row-interface-zoom", "Interface zoom", "Resize text, icons, and controls together.", zoom),
        setting_row(s, t, "row-message-spacing", "Message spacing", "Adjust the space between messages in chats and threads.", spacing),
        toggle(s, Toggle::Clock24, t, "Show times as 14:30 instead of 2:30 PM."),
        toggle(s, Toggle::MessageBubbles, t, "Draw messages in bubbles, with your messages on the right."),
        toggle(s, Toggle::TeamsInSidebar, t, "List teams and channels below your chats instead of in the team rail."),
    ])
}

fn motion(s: &Teams, t: &Look) -> El {
    section(t, "Motion", vec![
        toggle(s, Toggle::ReduceMotion, t, "Replace sliding and scaling with quieter transitions. Also follows your system preference."),
        setting_row(s, t, "row-panel-animation", "Panel animation", "Set how quickly side panels move. Off skips the slide.", slider(s, Dial::PanelAnimation, t)),
        toggle(s, Toggle::AnimateMedia, t, "Play animated images while Teams is active."),
    ])
}

/// The sections under the themes: glass, its opacity and contrast, and
/// the fonts.
fn interface(s: &Teams, t: &Look, floating: &mut Vec<El>) -> El {
    let ui = &s.ui.settings;
    let fonts = ui.fonts.as_deref().unwrap_or_default();
    let options = |default: &str| -> Vec<ComboboxOption> {
        std::iter::once(ComboboxOption::new("", format!("{default} (default)"))).chain(fonts.iter().map(|f| ComboboxOption::new(f.clone(), f.clone()))).collect()
    };
    let (ui_options, mono_options) = (options(crate::fonts::DEFAULT_UI), options(crate::fonts::DEFAULT_MONO));
    // A family chosen that isn't installed draws the system's, as the
    // picker says.
    let current = |chosen: &Option<String>| chosen.as_deref().filter(|c| fonts.iter().any(|f| f == c)).unwrap_or("").to_owned();
    let ui_current = current(&s.m.read().prefs.ui_font);
    let mono_current = current(&s.m.read().prefs.mono_font);
    let ui_font = Combobox::new("ui-font", &ui.ui_font, &ui_options, |s: &mut Teams| &mut s.ui.settings.ui_font)
        .label("Interface font")
        .current(Some(ui_current.as_str()))
        .width(220.0)
        .max_height(320.0)
        .search_placeholder("Search fonts")
        .on_choose(|s: &mut Teams, id: &str, _| s.set_ui_font((!id.is_empty()).then(|| id.to_owned())))
        .build(&t.kit, floating);
    let mono_font = Combobox::new("mono-font", &ui.mono_font, &mono_options, |s: &mut Teams| &mut s.ui.settings.mono_font)
        .label("Monospace font")
        .current(Some(mono_current.as_str()))
        .width(220.0)
        .max_height(320.0)
        .search_placeholder("Search fonts")
        .on_choose(|s: &mut Teams, id: &str, _| s.set_mono_font((!id.is_empty()).then(|| id.to_owned())))
        .build(&t.kit, floating);
    let font_row = |key: &str, title: &str, description: &str, chosen: &Option<String>, control: El| {
        use anomaly_rune_ui::Tone;
        if ui.fonts_loading {
            return setting_row(s, t, key, title, description, crate::sidebar::loader(s, &format!("{key}-loading"), 16.0, t).label("Loading installed fonts"));
        }
        if let Some(name) = chosen.as_ref().filter(|name| !fonts.contains(name)) {
            let why = format!("{} isn’t installed. Using the fallback font until you install it or choose another.", t.shown(name));
            return super::view::setting_row_marked(s, t, key, title, None, (why, Tone::Warning), control);
        }
        setting_row(s, t, key, title, description, control)
    };
    let glass = toggle_row(
        s, t,
        "glass-toggle",
        "Glass",
        "Menus, dialogs, notices and the composer float on frosted glass.",
        t.glass,
        |s: &mut Teams, _: &mut Tx| s.flip_glass(),
    );
    settings::page(t.paint(), "interface", [
        section(
            t,
            "Interface",
            vec![
                glass,
                // Held while glass is off, as the GPUI app holds it where
                // its glass is solid: the setting is kept and does nothing.
                setting_row(
                    s, t,
                    "row-glass-opacity",
                    "Glass opacity",
                    if t.glass {
                        "Higher values make menus, dialogs, and the composer more solid."
                    } else {
                        "Off while Glass is off: menus, dialogs, and the composer are solid. Your setting is kept."
                    },
                    slider_held(s, Dial::GlassOpacity, t, !t.glass),
                ),
                setting_row(s, t, "row-contrast", "Contrast", "Adjust the contrast of colors and borders across the interface.", slider(s, Dial::Contrast, t)),
            ],
        ),
        section(
            t,
            "Typography",
            vec![
                setting_row(s, t, "row-message-text-size", "Message text size", "Resize message text and the composer independently of interface zoom.", slider(s, Dial::MessageTextSize, t)),
                font_row("row-ui-font", "Interface font", "Everything outside code blocks, in front of Inter.", &s.m.read().prefs.ui_font, ui_font),
                font_row("row-mono-font", "Monospace font", "Code blocks, diffs and file previews, in front of IBM Plex Mono.", &s.m.read().prefs.mono_font, mono_font),
            ],
        ),
    ]).w_full()
}
