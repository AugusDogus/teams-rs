//! Settings > Appearance, laid out as T3 Code's theme settings (adapted
//! through Nimbus, MIT; see assets/licenses/t3-code), as the GPUI app's
//! `render_appearance_settings`: a colour scheme picked from three
//! miniatures of the app, the themes (OpenCode's first, this window's
//! default, then T3 Code's palettes), each with a light and a dark orb to
//! take for that appearance, the imported themes, then the interface
//! (glass, its opacity, contrast), motion and typography.

use rune::{Color, Cursor, Cx, El, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{Combobox, ComboboxOption};
use teams_model::theme::{self as model, Rgba, Theme, ThemePreference};

use super::view::{card, note_row, section, setting_row, slider, switch_pill};
use super::Dial;
use crate::icons;
use crate::look::{self, Look};
use crate::state::Teams;

const LABEL: TextStyle = TextStyle::new(13.0, 500.0).lh(21.0);
const SMALL_LABEL: TextStyle = TextStyle::new(12.0, 500.0).lh(19.4);
const NAME: TextStyle = TextStyle::new(13.0, 500.0).lh(21.0);
const HINT: TextStyle = TextStyle::new(12.0, 400.0).lh(19.4);
/// A miniature's height.
const FRAME_H: f32 = 112.0;

/// The page. `content_w` is the content column's width, which the
/// miniatures are drawn to until the first layout says otherwise.
pub fn view(s: &Teams, t: &Look, cx: &mut Cx<Teams>, content_w: f32, floating: &mut Vec<El>) -> El {
    let prefs = &s.m.read().prefs;
    let (light_choice, dark_choice) = (prefs.light_theme.clone(), prefs.dark_theme.clone());
    let resolved = |dark: bool| look::theme_of(if dark { dark_choice.as_deref() } else { light_choice.as_deref() }, dark, &prefs.imported_themes);
    // Three cards in a row, 10 apart, each its frame inside 6 points of
    // padding.
    let estimate = ((content_w - 20.0) / 3.0 - 12.0).max(40.0);
    let frame_w = cx.layout_size("scheme-system-frame").map_or(estimate, |[w, _]| w);

    let modes = ThemePreference::ALL.into_iter().map(|pref| {
        let on = pref == prefs.theme;
        let name = pref.label().to_lowercase();
        let frame = match pref {
            ThemePreference::System => el().child(wireframe(&resolved(false), frame_w, Some(false))).child(wireframe(&resolved(true), frame_w, Some(true))),
            ThemePreference::Light => el().child(wireframe(&resolved(false), frame_w, None)),
            ThemePreference::Dark => el().child(wireframe(&resolved(true), frame_w, None)),
        }
        .key(format!("scheme-{name}-frame"))
        .w_full()
        .h(FRAME_H)
        .radius(8.0)
        .clip_rounded(8.0)
        .child(el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).radius(8.0).border(1.0, t.border));
        let label = row().w_full().pt(6.0).pb(2.0).justify_center().child(text(pref.label()).font(SMALL_LABEL).color(if on { t.text } else { t.secondary }));
        col()
            .key(format!("scheme-{name}"))
            .grow(1.0)
            .min_w(0.0)
            .padding(6.0)
            .radius(12.0)
            .fill(t.raised)
            .border(1.0, if on { t.accent } else { t.border })
            .hover(t.overlay)
            .cursor(Cursor::Pointer)
            .child(frame)
            .child(label)
            .on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
                // A theme changes at once, nothing fading, as in the GPUI app.
                tx.instant();
                s.set_theme_preference(pref);
            })
    });
    let modes = row().key("schemes").w_full().gap(10.0).children(modes.collect::<Vec<_>>());

    // The themes: OpenCode's (no choice, or one naming nothing here), then
    // T3 Code's, then those imported.
    let opencode = |dark: bool| look::theme_of_kit(rune_theme_opencode::kit(dark));
    let is_opencode = |dark: bool| {
        let choice = if dark { &dark_choice } else { &light_choice };
        look::palette_of(choice.as_deref(), dark, &prefs.imported_themes).is_none()
    };
    let mut cards = vec![palette_card(t, "opencode", "OpenCode", (opencode(false), opencode(true)), (None, None), (is_opencode(false), is_opencode(true)))];
    for p in model::built_in_palettes() {
        let themes = (Theme::from_palette(&p.light, false), Theme::from_palette(&p.dark, true));
        let ids = (Some(p.theme_id(false)), Some(p.theme_id(true)));
        let on = (light_choice == ids.0, dark_choice == ids.1);
        cards.push(palette_card(t, &p.id, &p.name, themes, ids, on));
    }
    for imported in &prefs.imported_themes {
        let choice = if imported.dark { &dark_choice } else { &light_choice };
        cards.push(imported_card(t, imported, choice.as_deref() == Some(imported.id.as_str())));
    }
    let mut library = col().key("palettes").w_full().gap(10.0);
    let mut cards = cards.into_iter().peekable();
    while cards.peek().is_some() {
        let mut line: Vec<El> = cards.by_ref().take(3).map(|c| col().grow(1.0).min_w(0.0).child(c)).collect();
        while line.len() < 3 {
            line.push(el().grow(1.0));
        }
        library = library.child(row().w_full().gap(10.0).children(line));
    }
    let add = row()
        .key("add-theme")
        .h(30.0)
        .px(10.0)
        .gap(6.0)
        .items_center()
        .radius(7.0)
        .border(1.0, t.border_strong)
        .hover(t.overlay)
        .cursor(Cursor::Pointer)
        .child(icon(&icons::PLUS, 13.0).color(t.secondary))
        .child(text("Add theme").font(TextStyle::new(12.5, 400.0).lh(18.0)).color(t.text))
        .on_press(|s: &mut Teams| s.open_add_theme());
    let themes = col()
        .w_full()
        .gap(10.0)
        .child(row().w_full().items_center().justify_between().child(text("Themes").font(LABEL).color(t.secondary)).child(add))
        .child(library)
        .child(text("Choose a light and dark palette independently. System follows your device.").font(HINT).color(t.tertiary).wrap().w_full());
    col()
        .w_full()
        .mt(15.0)
        .gap(22.0)
        .child(col().w_full().gap(10.0).child(text("Color scheme").font(LABEL).color(t.secondary)).child(modes))
        .child(themes)
        .child(interface(s, t, floating))
}

/// The rows under the palettes: glass, its opacity and contrast, panel
/// motion, and the fonts.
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
        .current(Some(ui_current.as_str()))
        .width(220.0)
        .max_height(320.0)
        .search_placeholder("Search fonts")
        .on_choose(|s: &mut Teams, id: &str, _| s.set_ui_font((!id.is_empty()).then(|| id.to_owned())))
        .build(&t.kit, floating);
    let mono_font = Combobox::new("mono-font", &ui.mono_font, &mono_options, |s: &mut Teams| &mut s.ui.settings.mono_font)
        .current(Some(mono_current.as_str()))
        .width(220.0)
        .max_height(320.0)
        .search_placeholder("Search fonts")
        .on_choose(|s: &mut Teams, id: &str, _| s.set_mono_font((!id.is_empty()).then(|| id.to_owned())))
        .build(&t.kit, floating);
    col()
        .w_full()
        .child(section(t, "Interface").mt(4.0))
        .child(card(
            t,
            vec![
                setting_row(
                    t,
                    "row-glass",
                    "Glass",
                    "Menus, dialogs, notices and the composer float on frosted glass. OpenCode starts without it, a palette with it.",
                    switch_pill("glass-toggle", t.glass, t).on_press_tx(|s: &mut Teams, tx: &mut Tx| s.flip_glass(tx)),
                ),
                setting_row(t, "row-glass-opacity", "Glass opacity", "Higher values make menus, dialogs, and the composer more solid.", slider(s, Dial::GlassOpacity, t)),
                setting_row(t, "row-contrast", "Contrast", "Adjust the contrast of colors and borders across the interface.", slider(s, Dial::Contrast, t)),
            ],
        ))
        .child(section(t, "Motion"))
        .child(card(t, vec![setting_row(t, "row-panel-animations", "Panel animations", "Set how fast panels open and close.", slider(s, Dial::PanelAnimation, t))]))
        .child(section(t, "Typography"))
        .child(card(
            t,
            vec![
                setting_row(t, "row-ui-font", "Interface font", "Everything outside code blocks, in front of Inter.", ui_font),
                setting_row(t, "row-mono-font", "Monospace font", "Code blocks, diffs and file previews, in front of IBM Plex Mono.", mono_font),
                note_row(t, "fonts-note", "This copy reads its fonts when it starts, so a font chosen here draws from its next start."),
            ],
        ))
}

/// A theme's card: a light and a dark orb, each taken for its appearance
/// with a press (saved as `light_id` and `dark_id`), whether each is the
/// one in force, and the theme's name.
fn palette_card(t: &Look, id: &str, name: &str, (light, dark): (Theme, Theme), (light_id, dark_id): (Option<String>, Option<String>), (light_on, dark_on): (bool, bool)) -> El {
    let orbs = row()
        .w_full()
        .h(96.0)
        .px(12.0)
        .pt(8.0)
        .gap(12.0)
        .center()
        .child(orb(t, &format!("orb-{id}-light"), &light, false, light_on).on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
            tx.instant();
            s.choose_palette(false, light_id.clone());
        }))
        .child(orb(t, &format!("orb-{id}-dark"), &dark, true, dark_on).on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
            tx.instant();
            s.choose_palette(true, dark_id.clone());
        }));
    col()
        .key(format!("palette-{id}"))
        .w_full()
        .radius(12.0)
        .fill(t.raised)
        .border(1.0, t.border)
        .child(orbs)
        .child(row().w_full().h(36.0).px(12.0).pb(6.0).items_center().child(text(name).font(NAME).color(t.text).truncate().shrink()))
}

/// An imported theme's card: its one appearance's orb, its name, and a way
/// to remove it.
fn imported_card(t: &Look, theme: &model::ImportedTheme, on: bool) -> El {
    let (id, dark) = (theme.id.clone(), theme.dark);
    let pick = id.clone();
    let remove = id.clone();
    let orb = orb(t, &format!("orb-{id}"), &Theme::from_palette(&theme.colors, dark), dark, on).on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
        tx.instant();
        s.choose_palette(dark, Some(pick.clone()));
    });
    let trash = col()
        .key(format!("rm-{id}"))
        .padding(4.0)
        .radius(6.0)
        .hover(t.overlay)
        .cursor(Cursor::Pointer)
        .child(icon(&icons::TRASH_2, 13.0).color(t.tertiary))
        .on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
            tx.instant();
            s.remove_imported_theme(&remove);
        });
    col()
        .key(format!("palette-{id}"))
        .w_full()
        .radius(12.0)
        .fill(t.raised)
        .border(1.0, t.border)
        .child(row().w_full().h(96.0).px(12.0).pt(8.0).center().child(orb))
        .child(
            row()
                .w_full()
                .h(36.0)
                .px(12.0)
                .pb(6.0)
                .gap(8.0)
                .items_center()
                .justify_between()
                .child(text(theme.name.clone()).font(NAME).color(t.text).truncate().shrink())
                .child(trash),
        )
}

/// A theme as an orb, T3 Code's preview circle: its canvas leaning a fifth
/// of the way toward black (dark) or white, an accent glow from one corner
/// (full at its centre, most of the way at 0.28 of the orb, gone by 0.58)
/// and a softer tint of it from the opposite one (0.45, gone by 0.55),
/// each distance over 1.1, as the GPUI app paints it. Chosen, it is ringed
/// in the accent, a little smaller inside the ring, and marked with the
/// appearance's sun or moon.
fn orb(t: &Look, key: &str, theme: &Theme, dark: bool, on: bool) -> El {
    // The GPUI app's 2 point ring takes room inside the 64 point orb.
    let pad = if on { 6.0 } else { 4.0 };
    let size = 64.0 - 2.0 * pad;
    let base = Rgba::mix(theme.canvas, if dark { Rgba::BLACK } else { Rgba::WHITE }, 0.2);
    let accent = look::color(theme.accent);
    let (glow_at, mid) = if dark { ([0.28, 0.78], 0.62) } else { ([0.72, 0.22], 0.72) };
    let tint_at = if dark { [0.82, 0.18] } else { [0.18, 0.82] };
    let layer = || el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).radius(size / 2.0);
    let glow = layer().radial_gradient(glow_at, 0.58 * 1.1 * size, [(0.0, accent), (0.28 / 0.58, accent.alpha(mid)), (1.0, accent.alpha(0.0))]);
    let tint = layer().radial_gradient(tint_at, 0.55 * 1.1 * size, [(0.0, accent.alpha(0.45)), (1.0, accent.alpha(0.0))]);
    let ring = layer().border(1.0, if dark { Color::WHITE.alpha(0.14) } else { Color::BLACK.alpha(0.10) });
    let picture = el().size(size, size).radius(size / 2.0).clip_rounded(size / 2.0).fill(look::color(base)).child(glow).child(tint).child(ring);
    let mut e = col().key(key).size(64.0, 64.0).padding(pad).radius(32.0).cursor(Cursor::Pointer).child(picture);
    if on {
        let mark = col()
            .size(20.0, 20.0)
            .radius(10.0)
            .fill(t.raised)
            .border(1.0, t.border_strong)
            .center()
            .pin(None, None, Some(-2.0), Some(-2.0))
            .child(icon(if dark { &icons::MOON } else { &icons::SUN }, 11.0).color(t.text));
        e = e.border(2.0, t.accent).child(mark);
    }
    e
}

/// A miniature of the app in `theme`, `w` by [`FRAME_H`] points: the
/// sidebar with its rows, a conversation, the composer and a panel
/// floating over it (T3 Code's wireframe, with our surfaces). `half`
/// shows only the left (`Some(false)`) or right half of it, in its place.
fn wireframe(theme: &Theme, w: f32, half: Option<bool>) -> El {
    let h = FRAME_H;
    let c = look::color;
    let line = c(Rgba { r: 0.5, g: 0.5, b: 0.5, a: 0.25 });
    let block = |l: f32, top: f32, bw: f32, bh: f32, color: Color, radius: f32| el().pin(Some(l * w), Some(top * h), None, None).size(bw * w, bh * h).radius(radius).fill(color);
    let outline = |e: El, radius: f32| e.child(el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).radius(radius).border(1.0, line));
    let composer = {
        let (cw, ch) = (0.68 * w, 0.15 * h);
        let pill = el().size(0.34 * cw, 0.26 * ch).radius(ch).fill(line).opacity(0.7);
        let send = el().size(0.08 * cw, 0.58 * ch).radius(ch).fill(c(theme.accent));
        outline(block(0.26, 0.77, 0.68, 0.15, c(theme.composer), 4.0).child(row().w_full().h_full().px(0.025 * cw).items_center().justify_between().child(pill).child(send)), 4.0)
    };
    let panel = {
        let (pw, ph) = (0.20 * w, 0.46 * h);
        let rows = [theme.success, theme.accent, theme.warning].into_iter().enumerate().map(|(i, dot)| {
            let rw = pw * 0.78;
            row()
                .pin(Some(0.11 * pw), Some((0.10 + i as f32 * 0.30) * ph), None, None)
                .size(rw, 0.20 * ph)
                .gap(0.05 * rw)
                .items_center()
                .child(el().size(0.16 * rw, 0.26 * 0.20 * ph).radius(ph).fill(c(dot)).opacity(0.55))
                .child(el().size(0.52 * rw, 0.30 * 0.20 * ph).radius(1.0).fill(line))
        });
        outline(block(0.75, 0.08, 0.20, 0.46, c(theme.raised), 5.0).children(rows.collect::<Vec<_>>()), 5.0)
    };
    let sidebar = el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(0.22 * w).fill(c(theme.sidebar)).child(el().pin(None, Some(0.0), Some(0.0), Some(0.0)).w(1.0).fill(line));
    let pane = el()
        .size(w, h)
        .fill(c(theme.canvas))
        .child(sidebar)
        .child(outline(block(0.03, 0.08, 0.16, 0.08, c(theme.raised), 3.0), 3.0))
        .child(block(0.03, 0.22, 0.16, 0.07, c(theme.sidebar_item_background), 3.0))
        .child(block(0.03, 0.32, 0.16, 0.07, c(theme.raised), 3.0).opacity(0.7))
        .child(block(0.03, 0.42, 0.16, 0.07, c(theme.raised), 3.0).opacity(0.5))
        .child(block(0.48, 0.11, 0.24, 0.09, c(theme.raised), 5.0))
        .child(block(0.27, 0.28, 0.34, 0.05, line, 2.0))
        .child(block(0.27, 0.38, 0.26, 0.05, line, 2.0))
        .child(composer)
        .child(panel);
    match half {
        None => pane.pin(Some(0.0), Some(0.0), None, None),
        Some(right) => {
            let (left, inner_left) = if right { (w / 2.0, -w / 2.0) } else { (0.0, 0.0) };
            el().pin(Some(left), Some(0.0), None, None).size(w / 2.0, h).clip_rounded(0.0).child(pane.pin(Some(inner_left), Some(0.0), None, None))
        }
    }
}
