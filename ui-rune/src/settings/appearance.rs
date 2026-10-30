//! Settings > Appearance in hokum's look (its Theme section: the themes
//! as tiles, then the appearance as a kit segmented control), with T3
//! Code's theme model the GPUI app's `render_appearance_settings` follows
//! (adapted through Nimbus, MIT; see assets/licenses/t3-code): OpenCode's
//! theme first, this window's default, then T3 Code's palettes, each with
//! a light and a dark orb to take for that appearance, then the imported
//! themes; then the interface (glass, its opacity, contrast) and typography.

use rune::{Color, Cursor, El, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, Combobox, ComboboxOption, ControlSize, IconButton, IconButtonVariant, SegmentedControl};
use teams_model::theme::{self as model, Rgba, Theme, ThemePreference};

use super::Dial;
use super::view::{card, heading, note_row, section, setting_row, slider, toggle_row};
use crate::icons;
use crate::look::{self, Look};
use crate::state::Teams;

/// A theme's tile: as wide as three fit the content column, its stage as
/// tall as its orbs need.
const TILE_W: f32 = 164.0;
const STAGE_H: f32 = 84.0;

/// The page.
pub fn view(s: &Teams, t: &Look, floating: &mut Vec<El>) -> El {
    col().w_full().gap(20.0).child(theme(s, t)).child(interface(s, t, floating))
}

/// The Theme section: the themes as tiles (OpenCode's, no choice or one
/// naming nothing here; then T3 Code's; then those imported), Add theme
/// beside its heading, and the appearance under them.
fn theme(s: &Teams, t: &Look) -> El {
    let k = &t.kit;
    let prefs = &s.m.read().prefs;
    let (light_choice, dark_choice) = (prefs.light_theme.clone(), prefs.dark_theme.clone());
    let opencode = |dark: bool| look::theme_of_kit(rune_theme_opencode::kit(dark));
    let is_opencode = |dark: bool| {
        let choice = if dark { &dark_choice } else { &light_choice };
        look::palette_of(choice.as_deref(), dark, &prefs.imported_themes).is_none()
    };
    let mut tiles = vec![palette_tile(t, "opencode", "OpenCode", (opencode(false), opencode(true)), (None, None), (is_opencode(false), is_opencode(true)))];
    for p in model::built_in_palettes() {
        let themes = (Theme::from_palette(&p.light, false), Theme::from_palette(&p.dark, true));
        let ids = (Some(p.theme_id(false)), Some(p.theme_id(true)));
        let on = (light_choice == ids.0, dark_choice == ids.1);
        tiles.push(palette_tile(t, &p.id, &p.name, themes, ids, on));
    }
    for imported in &prefs.imported_themes {
        let choice = if imported.dark { &dark_choice } else { &light_choice };
        tiles.push(imported_tile(t, imported, choice.as_deref() == Some(imported.id.as_str())));
    }
    let gallery = col()
        .w_full()
        .padding(12.0)
        .gap(12.0)
        .child(row().key("palettes").w_full().gaps(12.0, 10.0).flex_wrap().children(tiles))
        .child(text("Choose a light and dark palette independently. System follows your device.").font(k.ty.caption()).color(k.c.text_muted).wrap().w_full());
    let labels: Vec<&str> = ThemePreference::ALL.iter().map(|p| p.label()).collect();
    let current = ThemePreference::ALL.iter().position(|p| *p == prefs.theme);
    let scheme = SegmentedControl::new(&labels, current)
        .width(Some(240.0))
        .on_pick(|s: &mut Teams, i: usize, tx: &mut Tx| {
            // The whole window recolours in the same frame.
            tx.instant();
            if let Some(pref) = ThemePreference::ALL.get(i) {
                s.set_theme_preference(*pref);
            }
        })
        .build(k)
        .key("scheme");
    let mode = setting_row(t, "row-appearance", "Appearance", "Light, dark, or as the system has it.", scheme);
    let add = Button::new("Add theme")
        .icon(&icons::PLUS)
        .variant(ButtonVariant::GhostMuted)
        .control_size(ControlSize::Regular)
        .on_press(|s: &mut Teams| s.open_add_theme())
        .build(k)
        .key("add-theme");
    let head = row().w_full().items_center().justify_between().child(heading(t, "Theme")).child(add);
    col().w_full().gap(8.0).child(head).child(card(t, vec![gallery, mode]))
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
    let glass = toggle_row(
        t,
        "row-glass",
        "glass-toggle",
        "Glass",
        "Menus, dialogs, notices and the composer float on frosted glass. OpenCode starts without it, a palette with it.",
        t.glass,
        |s: &mut Teams, _: &mut Tx| s.flip_glass(),
    );
    col()
        .w_full()
        .gap(20.0)
        .child(section(
            t,
            "Interface",
            vec![
                glass,
                setting_row(t, "row-glass-opacity", "Glass opacity", "Higher values make menus, dialogs, and the composer more solid.", slider(s, Dial::GlassOpacity, t)),
                setting_row(t, "row-contrast", "Contrast", "Adjust the contrast of colors and borders across the interface.", slider(s, Dial::Contrast, t)),
            ],
        ))
        .child(section(
            t,
            "Typography",
            vec![
                setting_row(t, "row-ui-font", "Interface font", "Everything outside code blocks, in front of Inter.", ui_font),
                setting_row(t, "row-mono-font", "Monospace font", "Code blocks, diffs and file previews, in front of IBM Plex Mono.", mono_font),
                note_row(t, "fonts-note", "This copy reads its fonts when it starts, so a font chosen here draws from its next start."),
            ],
        ))
}

/// A theme's stage, hokum's tile's: the Kit's deep ground, edged as its
/// tiles are, `content` centred on it.
fn stage(t: &Look, content: Vec<El>) -> El {
    let c = &t.kit.c;
    row().w(TILE_W).h(STAGE_H).radius(10.0).fill(c.bg_deep).border(1.0, c.border_muted).gap(12.0).center().children(content)
}

/// A theme's name under its stage, in the kit's small type, brighter
/// while it is one in force.
fn name(t: &Look, name: &str, on: bool) -> El {
    let c = &t.kit.c;
    text(name.to_owned()).font(t.kit.ty.small_medium).color(if on { c.text_base } else { c.text_muted }).truncate().shrink()
}

/// A theme's tile: a light and a dark orb, each taken for its appearance
/// with a press (saved as `light_id` and `dark_id`), whether each is the
/// one in force, and the theme's name.
fn palette_tile(t: &Look, id: &str, label: &str, (light, dark): (Theme, Theme), (light_id, dark_id): (Option<String>, Option<String>), (light_on, dark_on): (bool, bool)) -> El {
    let light_orb = orb(t, &format!("orb-{id}-light"), label, &light, false, light_on).on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
        tx.instant();
        s.choose_palette(false, light_id.clone());
    });
    let dark_orb = orb(t, &format!("orb-{id}-dark"), label, &dark, true, dark_on).on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
        tx.instant();
        s.choose_palette(true, dark_id.clone());
    });
    col()
        .key(format!("palette-{id}"))
        .w(TILE_W)
        .gap(6.0)
        .child(stage(t, vec![light_orb, dark_orb]))
        .child(row().w_full().h(20.0).justify_center().items_center().child(name(t, label, light_on || dark_on)))
}

/// An imported theme's tile: its one appearance's orb, its name, and a
/// way to remove it.
fn imported_tile(t: &Look, theme: &model::ImportedTheme, on: bool) -> El {
    let (id, dark) = (theme.id.clone(), theme.dark);
    let pick = id.clone();
    let remove = id.clone();
    let orb = orb(t, &format!("orb-{id}"), &theme.name, &Theme::from_palette(&theme.colors, dark), dark, on).on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
        tx.instant();
        s.choose_palette(dark, Some(pick.clone()));
    });
    let trash = IconButton::new(&icons::TRASH_2)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label(format!("Remove {}", theme.name))
        .help(format!("Remove {}", theme.name))
        .on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
            tx.instant();
            s.remove_imported_theme(&remove);
        })
        .build(&t.kit)
        .key(format!("rm-{id}"));
    col()
        .key(format!("palette-{id}"))
        .w(TILE_W)
        .gap(6.0)
        .child(stage(t, vec![orb]))
        .child(row().w_full().h(20.0).gap(4.0).justify_center().items_center().child(name(t, &theme.name, on)).child(trash))
}

/// A theme as an orb, T3 Code's preview circle: its canvas leaning a fifth
/// of the way toward black (dark) or white, an accent glow from one corner
/// (full at its centre, most of the way at 0.28 of the orb, gone by 0.58)
/// and a softer tint of it from the opposite one (0.45, gone by 0.55),
/// each distance over 1.1, as the GPUI app paints it. Chosen, it is ringed
/// as hokum rings its chosen tile (2 points of the Kit's text), a little
/// smaller inside the ring, and marked with the appearance's sun or moon.
fn orb(t: &Look, key: &str, label: &str, theme: &Theme, dark: bool, on: bool) -> El {
    let k = &t.kit;
    // The 2 point ring takes room inside the 64 point orb.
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
    let which = if dark { "dark" } else { "light" };
    let mut e = col()
        .key(key)
        .role("radio")
        .label(format!("{label} {which}"))
        .size(64.0, 64.0)
        .padding(pad)
        .radius(32.0)
        .hover(k.c.hover)
        .cursor(Cursor::Pointer)
        .child(picture);
    if on {
        let mark = col()
            .size(20.0, 20.0)
            .radius(10.0)
            .fill(k.c.layer_01)
            .border(1.0, k.c.border_strong)
            .center()
            .pin(None, None, Some(-2.0), Some(-2.0))
            .child(icon(if dark { &icons::MOON } else { &icons::SUN }, 11.0).color(k.c.icon_base));
        e = e.border(2.0, k.c.text_base).child(mark);
    }
    e
}
