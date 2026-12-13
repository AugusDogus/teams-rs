use std::collections::HashMap;

use super::*;

/// Every token of every palette as the GPUI app drew them before the
/// palettes moved here (`assets/test/theme-tokens.tsv`, written by the GPUI
/// app's `Theme` at 10aab8e): `case`, `token`, then sRGB and alpha (and a
/// shadow's offset, blur, spread and inset).
const GOLDEN: &str = include_str!("../../../../assets/test/theme-tokens.tsv");

/// The contrast and glass opacity each case is drawn at.
const LOOKS: [(u16, u16); 5] = [(100, 80), (50, 80), (75, 60), (150, 100), (200, 40)];

/// A palette that names only three colours, so every other token falls back.
const SPARSE: &[(&str, &str)] = &[("background", "#20242c"), ("foreground", "#d8dee9"), ("primary", "#88c0d0")];
const SPARSE_LIGHT: &[(&str, &str)] = &[("background", "#fbf7f0"), ("foreground", "#3b3228"), ("primary", "#b0573a")];

/// The golden's base palettes, apart from the VS Code imports.
fn bases() -> Vec<(String, Theme)> {
    let mut out = vec![("waku:dark".to_string(), Theme::dark()), ("waku:light".to_string(), Theme::light())];
    for p in built_in_palettes() {
        out.push((format!("builtin:{}:dark", p.id), Theme::from_palette(&p.dark, true)));
        out.push((format!("builtin:{}:light", p.id), Theme::from_palette(&p.light, false)));
    }
    let map = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<PaletteColors>();
    out.push(("sparse:dark".to_string(), Theme::from_palette(&map(SPARSE), true)));
    out.push(("sparse:light".to_string(), Theme::from_palette(&map(SPARSE_LIGHT), false)));
    out
}

fn c(v: Rgba) -> String {
    format!("{:?} {:?} {:?} {:?}", v.r, v.g, v.b, v.a)
}

fn shadow(s: &Shadow) -> String {
    format!("{} {:?} {:?} {:?} {:?} {}", c(s.color), s.x, s.y, s.blur, s.spread, s.inset)
}

fn glass_lines(case: &str, name: &str, g: &Glass, out: &mut Vec<(String, String)>) {
    let mut push = |token: &str, v: String| out.push((format!("{case}\t{name}.{token}"), v));
    push("surface", c(g.surface));
    push("outline", c(g.outline));
    push("blur", format!("{:?}", g.blur));
    push("saturation", format!("{:?}", g.saturation));
    for (i, s) in g.shadows().iter().enumerate() {
        push(&format!("shadows{i}"), shadow(s));
    }
}

fn lines(case: &str, t: &Theme) -> Vec<(String, String)> {
    let mut out = vec![(format!("{case}\tis_dark"), t.is_dark.to_string()), (format!("{case}\tglass_opacity"), format!("{:?}", t.glass_opacity))];
    let fields = [
        ("canvas", t.canvas), ("sidebar", t.sidebar), ("sidebar_item_background", t.sidebar_item_background),
        ("sidebar_row_hover", t.sidebar_row_hover), ("sidebar_row_active", t.sidebar_row_active),
        ("sidebar_text", t.sidebar_text), ("sidebar_text_muted", t.sidebar_text_muted), ("raised", t.raised),
        ("message", t.message), ("message_text", t.message_text), ("action", t.action), ("on_action", t.on_action),
        ("composer", t.composer), ("inset", t.inset), ("overlay", t.overlay), ("overlay_strong", t.overlay_strong),
        ("border", t.border), ("border_strong", t.border_strong), ("sidebar_border", t.sidebar_border),
        ("text", t.text), ("text_secondary", t.text_secondary), ("text_tertiary", t.text_tertiary), ("text_ghost", t.text_ghost),
        ("accent", t.accent), ("selection", t.selection), ("code_bg", t.code_bg), ("code_text", t.code_text),
        ("inverse", t.inverse), ("on_inverse", t.on_inverse), ("warning", t.warning), ("success", t.success),
        ("favorite", t.favorite), ("danger", t.danger), ("danger_soft", t.danger_soft),
    ];
    out.extend(fields.iter().map(|(n, v)| (format!("{case}\t{n}"), c(*v))));
    let g = t.glass_surface();
    out.push((format!("{case}\tglass.highlight"), g.highlight.map(c).unwrap_or_else(|| "none".into())));
    out.push((format!("{case}\tglass.shadow"), g.shadow.as_ref().map(shadow).unwrap_or_else(|| "none".into())));
    glass_lines(case, "glass", &g, &mut out);
    glass_lines(case, "dialog", &t.dialog_glass(), &mut out);
    out.push((format!("{case}\tbackdrop.surface"), c(t.backdrop())));
    out.push((format!("{case}\tbackdrop.blur"), format!("{:?}", BACKDROP_BLUR)));
    out
}

/// The golden by `case\ttoken`.
fn golden() -> HashMap<String, String> {
    GOLDEN
        .lines()
        .filter_map(|l| {
            let (case, rest) = l.split_once('\t')?;
            let (token, value) = rest.split_once('\t')?;
            Some((format!("{case}\t{token}"), value.to_string()))
        })
        .collect()
}

/// How far apart two values are: `None` unless their words match and they
/// have the same numbers of numbers, else the widest gap.
fn gap(a: &str, b: &str) -> Option<f32> {
    let (a, b): (Vec<&str>, Vec<&str>) = (a.split(' ').collect(), b.split(' ').collect());
    (a.len() == b.len()).then_some(())?;
    a.iter().zip(&b).try_fold(0f32, |widest, (x, y)| match (x.parse::<f32>(), y.parse::<f32>()) {
        (Ok(x), Ok(y)) => Some(widest.max((x - y).abs())),
        _ => (x == y).then_some(widest),
    })
}

/// Every token here is the colour the GPUI app drew before the move: to a
/// millionth of a channel (its byte is a 255th), the error of the HSL the
/// GPUI app went through on the way.
#[test]
fn every_token_of_every_palette_is_the_colour_it_was() {
    let golden = golden();
    let mut checked = 0;
    for (name, base) in bases() {
        for (contrast, glass_opacity) in LOOKS {
            let case = format!("{name}@{contrast}/{glass_opacity}");
            for (key, value) in lines(&case, &base.with_look(Look { contrast, glass_opacity })) {
                let Some(want) = golden.get(&key) else { panic!("the golden has no {key}") };
                assert!(gap(&value, want).is_some_and(|g| g <= 1e-6), "{key}: {value}, was {want}");
                checked += 1;
            }
        }
    }
    let cases = golden.keys().filter(|k| !k.starts_with("vscode:")).count();
    assert_eq!(checked, cases, "every golden line outside the VS Code cases is checked");
}

#[test]
fn hex_and_hsl_read_as_gpui_reads_them() {
    assert_eq!(Rgba::parse_hex("#1f1a24"), Some(Rgba::hex(0x1f1a24)));
    assert_eq!(Rgba::parse_hex(" 7F85F5 ").map(Rgba::to_hex).as_deref(), Some("#7f85f5ff"));
    assert_eq!(Rgba::parse_hex("#nope"), None);
    assert_eq!(Rgba::hsla(0., 0., 0.941, 0.06), Rgba { r: 0.941, g: 0.941, b: 0.941, a: 0.06 });
    assert_eq!(Rgba::hsla(0., 1., 0.5, 1.).to_hex(), "#ff0000ff");
}

#[test]
fn imported_themes_resolve_by_id_and_appearance() {
    set_imported_themes(vec![ImportedTheme {
        id: "imported:1".into(),
        name: "N".into(),
        dark: true,
        colors: [("background".to_string(), "#101010".to_string()), ("primary".to_string(), "#ff0000".to_string())].into_iter().collect(),
    }]);
    assert_eq!(Some(theme_for(Some("imported:1"), true).canvas), Rgba::parse_hex("#101010"));
    assert!(!theme_for(Some("imported:1"), false).is_dark);
    set_imported_themes(Vec::new());
}

#[test]
fn the_built_in_palettes_load_and_map() {
    let palettes = built_in_palettes();
    assert_eq!(palettes.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["t3-chat", "grove", "ocean", "ember", "iris"]);
    let t3 = &palettes[0];
    let dark = Theme::from_palette(&t3.dark, true);
    assert!(dark.is_dark);
    assert_eq!(Some(dark.canvas), Rgba::parse_hex("#1f1a24"));
    assert_eq!(Some(dark.accent), Rgba::parse_hex("#a3004c"));
    assert!(palette_for(Some("builtin:grove:light"), false).is_some_and(|p| p.name == "Grove"));
    assert!(palette_for(Some("builtin:grove:light"), true).is_none());
    assert!(palette_for(None, true).is_none());
}

#[test]
fn chips_read_on_every_builtin_surface_and_keep_their_hue() {
    let rgb = |c: Rgba| [c.r, c.g, c.b].map(f64::from);
    for (name, theme) in bases() {
        let canvas = rgb(theme.canvas);
        let surfaces = [theme.canvas, theme.composer, theme.raised, theme.message].map(|fill| {
            let alpha = f64::from(fill.a);
            std::array::from_fn(|i| rgb(fill)[i] * alpha + canvas[i] * (1. - alpha))
        });
        for (kind, accent) in chip::ACCENTS {
            let ink = rgb(chip::solve(accent, &surfaces));
            for surface in surfaces {
                let reads = chip::contrast(ink, surface);
                assert!(reads >= chip::CONTRAST, "{name}: {kind} reads at {reads:.3}:1 on {surface:?}");
            }
            let now = chip::oklch_of(ink);
            if now.c > 0.04 {
                let drift = ((now.h - accent.h + 540.) % 360. - 180.).abs();
                assert!(drift < 4., "{name}: {kind} hue moved {drift:.1} degrees");
            }
        }
    }
}

/// Rune provides OpenCode itself. The model treats its id as the default.
#[test]
fn opencode_names_no_palette_here_and_draws_the_apps_own() {
    let imported = [ImportedTheme { id: "imported:fx".into(), name: "Fixture".into(), dark: true, colors: PaletteColors::new() }];
    for dark in [true, false] {
        assert!(palette_for(Some(OPENCODE), dark).is_none());
        let own = if dark { Theme::dark() } else { Theme::light() };
        assert_eq!(theme_among(Some(OPENCODE), dark, &imported), own);
        assert_eq!(theme_among(Some(OPENCODE), dark, &imported), theme_among(None, dark, &imported));
        assert_eq!(theme_for(Some(OPENCODE), dark), own);
    }
}

/// A success control is filled as T3 Code fills one: with its emerald under
/// every one of its palettes and every imported theme, light or dark (T3
/// Code keeps success apart from its themes); the app's own palettes fill
/// with their own green. The green the GPUI app writes in (`success`)
/// stays as it was.
#[test]
fn success_fills_with_t3_codes_emerald_under_its_palettes_and_imported_themes() {
    assert_eq!(T3_SUCCESS.to_hex(), "#10b981ff");
    for dark in [true, false] {
        let own = if dark { Theme::dark() } else { Theme::light() };
        assert_eq!(own.success_fill, own.success, "the app's own palette, dark {dark}");
        for p in built_in_palettes() {
            let t = Theme::from_palette(p.colors(dark), dark);
            assert_eq!(t.success_fill, T3_SUCCESS, "{} dark {dark}", p.id);
            assert_eq!(t.success, own.success, "{}'s written green, dark {dark}", p.id);
        }
        let imported = Theme::from_palette(&[("background".to_string(), "#20242c".to_string())].into_iter().collect(), dark);
        assert_eq!(imported.success_fill, T3_SUCCESS, "an imported theme, dark {dark}");
    }
}

/// The focus ring is the palette's `ring` (T3 Code's `--ring`) where it
/// names one, which T3 Chat's dark sets apart from its accent, else the
/// accent; the app's own palettes ring in their accent.
#[test]
fn the_focus_ring_is_the_palettes_ring() {
    let t3 = &built_in_palettes()[0];
    let dark = Theme::from_palette(&t3.dark, true);
    assert_eq!((dark.focus, dark.accent), (Rgba::hex(0xdb2777), Rgba::hex(0xa3004c)), "T3 Chat's dark rings in pink, not its crimson");
    for p in built_in_palettes() {
        for d in [true, false] {
            let ring = p.colors(d).get("ring").and_then(|h| Rgba::parse_hex(h));
            assert_eq!(Some(Theme::from_palette(p.colors(d), d).focus), ring, "{} dark {d}", p.id);
        }
    }
    let primary_only: PaletteColors = [("background", "#20242c"), ("primary", "#88c0d0")].iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    assert_eq!(Theme::from_palette(&primary_only, true).focus, Rgba::hex(0x88c0d0), "no ring: the accent");
    assert_eq!((Theme::dark().focus, Theme::light().focus), (Theme::dark().accent, Theme::light().accent));
}
