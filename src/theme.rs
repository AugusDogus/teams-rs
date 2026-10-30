//! Visual palette, vendored and adapted from Waku (egoist/waku, GPL-3.0), with
//! its `waku_client` couplings removed. Neutral graphite surfaces; color is
//! reserved for meaning (Teams-purple accent, semantic states).
//!
//! The palettes themselves (every token, light and dark, T3 Code's and the
//! imported ones, and the contrast and glass settings) are data in
//! `teams_model::theme`, in sRGB; this is GPUI's edge, which draws them as
//! `Hsla`, and reads VS Code themes in.

use gpui::{App, Global, Hsla, WindowAppearance};
use teams_model::theme as model;

pub use teams_model::theme::{built_in_palettes, set_imported_themes, ImportedTheme, Look, PaletteColors, ThemePreference};

/// Whether `pref` means dark right now (system appearance for `System`).
pub fn prefers_dark(pref: ThemePreference, cx: &App) -> bool {
    resolves_to_dark(pref, cx.window_appearance())
}

/// One of the model's colours as GPUI draws it.
pub fn hsla(c: model::Rgba) -> Hsla {
    gpui::Rgba { r: c.r, g: c.g, b: c.b, a: c.a }.into()
}

/// The theme an appearance resolves to under the saved choices.
pub fn theme_for(choice: Option<&str>, dark: bool) -> Theme {
    Theme::of(model::theme_for(choice, dark))
}

// VS Code themes are read in teams-model (`teams_model::theme::vscode`).
pub use teams_model::theme::vscode::{themes_from_file, themes_from_vsix};

/// CSS `filter: saturate(s)` as a colour matrix (the luminance weights of
/// the Filter Effects spec).
pub fn saturate(s: f32) -> gpui::ColorMatrix {
    let (r, g, b) = (0.213, 0.715, 0.072);
    gpui::ColorMatrix([
        r + (1. - r) * s, g - g * s, b - b * s, 0., 0., //
        r - r * s, g + (1. - g) * s, b - b * s, 0., 0., //
        r - r * s, g - g * s, b + (1. - b) * s, 0., 0., //
        0., 0., 0., 1., 0.,
    ])
}

/// `top` laid over `base` at `alpha`, flattened.
pub fn mix(base: Hsla, top: Hsla, alpha: f32) -> Hsla {
    let (b, t) = (base.to_rgb(), top.to_rgb());
    gpui::Rgba { r: b.r + (t.r - b.r) * alpha, g: b.g + (t.g - b.g) * alpha, b: b.b + (t.b - b.b) * alpha, a: 1.0 }.into()
}

/// A palette's tokens as GPUI draws them: [`model::Theme`]'s, each as
/// `Hsla` (see the fields' documentation there).
#[derive(Clone, Copy)]
pub struct Theme {
    pub is_dark: bool,
    pub canvas: Hsla,
    pub sidebar: Hsla,
    pub sidebar_item_background: Hsla,
    pub sidebar_row_hover: Hsla,
    pub sidebar_row_active: Hsla,
    pub sidebar_text: Hsla,
    pub sidebar_text_muted: Hsla,
    pub raised: Hsla,
    pub message: Hsla,
    pub message_text: Hsla,
    pub action: Hsla,
    pub on_action: Hsla,
    pub composer: Hsla,
    pub inset: Hsla,
    pub overlay: Hsla,
    pub overlay_strong: Hsla,

    pub border: Hsla,
    pub border_strong: Hsla,
    pub sidebar_border: Hsla,

    pub text: Hsla,
    pub text_secondary: Hsla,
    pub text_tertiary: Hsla,
    pub text_ghost: Hsla,

    pub accent: Hsla,

    pub selection: Hsla,
    pub code_bg: Hsla,
    pub code_text: Hsla,

    pub inverse: Hsla,
    pub on_inverse: Hsla,

    pub warning: Hsla,
    pub success: Hsla,
    pub favorite: Hsla,
    pub danger: Hsla,
    pub danger_soft: Hsla,
    /// What these were drawn from, for the glass.
    tokens: model::Theme,
}

/// A frosted-glass surface: see [`Theme::glass_surface`].
#[derive(Clone, Debug)]
pub struct Glass {
    pub surface: Hsla,
    pub outline: Hsla,
    /// A hair of light along the top edge inside (the dark).
    pub highlight: Option<Hsla>,
    pub shadow: Option<gpui::BoxShadow>,
    /// The blur's standard deviation (CSS `blur()`'s length).
    pub blur: f32,
    /// `saturate()` on what is behind.
    pub saturation: f32,
    tokens: model::Glass,
}

fn box_shadow(s: &model::Shadow) -> gpui::BoxShadow {
    gpui::BoxShadow {
        color: hsla(s.color),
        offset: gpui::point(gpui::px(s.x), gpui::px(s.y)),
        blur_radius: gpui::px(s.blur),
        spread_radius: gpui::px(s.spread),
        inset: s.inset,
    }
}

impl Glass {
    fn of(g: model::Glass) -> Glass {
        Glass {
            surface: hsla(g.surface),
            outline: hsla(g.outline),
            highlight: g.highlight.map(hsla),
            shadow: g.shadow.as_ref().map(box_shadow),
            blur: g.blur,
            saturation: g.saturation,
            tokens: g,
        }
    }

    /// See [`model::Glass::shadows`].
    pub fn shadows(&self) -> Vec<gpui::BoxShadow> {
        self.tokens.shadows().iter().map(box_shadow).collect()
    }
}

impl Theme {
    /// The model's theme in GPUI's colours.
    pub fn of(t: model::Theme) -> Theme {
        Theme {
            is_dark: t.is_dark,
            canvas: hsla(t.canvas),
            sidebar: hsla(t.sidebar),
            sidebar_item_background: hsla(t.sidebar_item_background),
            sidebar_row_hover: hsla(t.sidebar_row_hover),
            sidebar_row_active: hsla(t.sidebar_row_active),
            sidebar_text: hsla(t.sidebar_text),
            sidebar_text_muted: hsla(t.sidebar_text_muted),
            raised: hsla(t.raised),
            message: hsla(t.message),
            message_text: hsla(t.message_text),
            action: hsla(t.action),
            on_action: hsla(t.on_action),
            composer: hsla(t.composer),
            inset: hsla(t.inset),
            overlay: hsla(t.overlay),
            overlay_strong: hsla(t.overlay_strong),
            border: hsla(t.border),
            border_strong: hsla(t.border_strong),
            sidebar_border: hsla(t.sidebar_border),
            text: hsla(t.text),
            text_secondary: hsla(t.text_secondary),
            text_tertiary: hsla(t.text_tertiary),
            text_ghost: hsla(t.text_ghost),
            accent: hsla(t.accent),
            selection: hsla(t.selection),
            code_bg: hsla(t.code_bg),
            code_text: hsla(t.code_text),
            inverse: hsla(t.inverse),
            on_inverse: hsla(t.on_inverse),
            warning: hsla(t.warning),
            success: hsla(t.success),
            favorite: hsla(t.favorite),
            danger: hsla(t.danger),
            danger_soft: hsla(t.danger_soft),
            tokens: t,
        }
    }

    pub fn dark() -> Self {
        Self::of(model::Theme::dark())
    }

    pub fn light() -> Self {
        Self::of(model::Theme::light())
    }

    /// See [`model::Theme::from_palette`].
    pub fn from_palette(c: &PaletteColors, dark: bool) -> Self {
        Self::of(model::Theme::from_palette(c, dark))
    }

    /// See [`model::Theme::with_look`].
    pub fn with_look(self, look: Look) -> Self {
        Self::of(self.tokens.with_look(look))
    }

    pub fn current(cx: &App) -> Self {
        if cx.has_global::<ActiveTheme>() {
            cx.global::<ActiveTheme>().0
        } else {
            Self::dark()
        }
    }

    /// The frosted glass the composer is made of (see
    /// [`model::Theme::glass_surface`]), drawn with gpui's effect layers
    /// (vendored as zed-effect-layers.patch). Menus, pickers and cards
    /// float on the same glass (`glass`).
    pub fn glass_surface(&self) -> Glass {
        Glass::of(self.tokens.glass_surface())
    }

    /// The glass a menu, picker, card or toast floats on: the composer's
    /// (`glass_surface`), with the outline on the element, the dark's top
    /// highlight as an inset shadow, and a soft drop shadow to float by
    /// (the composer's in the light; in the dark, where the composer has
    /// none, a gentle one).
    pub fn glass<E: gpui::Styled>(&self, el: E) -> E {
        let glass = self.glass_surface();
        el.bg(glass.surface)
            .border_1()
            .border_color(glass.outline)
            .backdrop_blur(gpui::px(glass.blur))
            .backdrop_matrix(saturate(glass.saturation))
            .shadow(glass.shadows())
    }

    /// The glass a dialog (and the command palette) sits on (see
    /// [`model::Theme::dialog_glass`]).
    pub fn glass_dialog<E: gpui::Styled>(&self, el: E) -> E {
        let glass = Glass::of(self.tokens.dialog_glass());
        el.bg(glass.surface)
            .border_1()
            .border_color(glass.outline)
            .shadow(glass.shadows())
            .backdrop_blur(gpui::px(glass.blur))
            .backdrop_matrix(saturate(glass.saturation))
    }

    /// What a dialog dims the window with (see [`model::Theme::backdrop`]).
    pub fn glass_backdrop<E: gpui::Styled>(&self, el: E) -> E {
        el.bg(hsla(self.tokens.backdrop())).backdrop_blur(gpui::px(model::BACKDROP_BLUR))
    }
}

#[derive(Clone, Copy)]
struct ActiveTheme(Theme);
impl Global for ActiveTheme {}

fn resolves_to_dark(pref: ThemePreference, appearance: WindowAppearance) -> bool {
    pref.is_dark(matches!(appearance, WindowAppearance::Dark | WindowAppearance::VibrantDark))
}

/// Publish the startup palette before any window exists.
pub fn init(cx: &mut App) {
    let dark = resolves_to_dark(ThemePreference::System, cx.window_appearance());
    cx.set_global(ActiveTheme(if dark { Theme::dark() } else { Theme::light() }));
    cx.set_global(UiFont(resolve_ui_font(cx)));
    sync_component_theme(cx);
}

/// gpui-component's theme, for what the library draws on its own (the
/// composer's right-click menu, its pickers and dropdowns): its popover is
/// our glass, its text and hover ours, so nothing it floats stands out.
fn sync_component_theme(cx: &mut App) {
    if !cx.has_global::<gpui_component::Theme>() {
        return;
    }
    let theme = Theme::current(cx);
    let glass = theme.glass_surface();
    let component = gpui_component::Theme::global_mut(cx);
    component.colors.popover = glass.surface;
    component.colors.popover_foreground = theme.text;
    component.colors.foreground = theme.text;
    component.colors.muted_foreground = theme.text_secondary;
    component.colors.accent = theme.overlay;
    component.colors.accent_foreground = theme.text;
    component.colors.border = theme.border;
    component.tokens.accent = theme.overlay.into();
    component.popover_glass = Some(gpui_component::PopoverGlass {
        surface: glass.surface,
        outline: glass.outline,
        blur: gpui::px(glass.blur),
        matrix: saturate(glass.saturation),
        shadow: glass.shadows(),
    });
}

/// The UI font family every window renders with.
///
/// gpui's Linux default maps ".SystemUIFont" to "IBM Plex Sans", which is
/// rarely installed; with no such family, every text run falls back on its
/// own, so identical characters land in different fonts depending on their
/// neighbours (asterisks around a word came out at two different heights).
/// Resolve a family that actually exists once at startup: fontconfig's
/// sans-serif choice if gpui can see it, else the first of a few common
/// desktop fonts.
pub struct UiFont(pub gpui::SharedString);

impl gpui::Global for UiFont {}

pub fn ui_font(cx: &App) -> gpui::SharedString {
    cx.try_global::<UiFont>()
        .map(|f| f.0.clone())
        .unwrap_or_else(|| ".SystemUIFont".into())
}

#[cfg(target_os = "macos")]
fn resolve_ui_font(_cx: &App) -> gpui::SharedString {
    ".SystemUIFont".into()
}

#[cfg(not(target_os = "macos"))]
fn resolve_ui_font(cx: &App) -> gpui::SharedString {
    let installed = cx.text_system().all_font_names();
    let fontconfig = std::process::Command::new("fc-match")
        .args(["-f", "%{family}", "sans-serif"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let candidates = fontconfig
        .iter()
        .map(|s| s.as_str())
        .chain(["Adwaita Sans", "Inter", "Cantarell", "Noto Sans", "DejaVu Sans", "Liberation Sans"]);
    for cand in candidates {
        if let Some(hit) = installed.iter().find(|f| f.as_str() == cand) {
            log::info!("ui font: {hit}");
            return hit.clone().into();
        }
    }
    log::warn!("ui font: none of the preferred families are installed; leaving gpui's default");
    ".SystemUIFont".into()
}

/// Switch the active palette: the appearance `pref` resolves to, drawn
/// with the palette chosen for it (`light` and `dark` name saved choices).
pub fn set_preference(pref: ThemePreference, light: Option<&str>, dark: Option<&str>, look: Look, cx: &mut App) {
    let is_dark = resolves_to_dark(pref, cx.window_appearance());
    cx.set_global(ActiveTheme(theme_for(if is_dark { dark } else { light }, is_dark).with_look(look)));
    sync_component_theme(cx);
}

/// The font families gpui can see, sorted, for the typography pickers.
pub fn installed_fonts(cx: &App) -> Vec<String> {
    let mut names = cx.text_system().all_font_names();
    // gpui's own aliases (".SystemUIFont", ".ZedSans") are not fonts to pick.
    names.retain(|n| !n.starts_with('.'));
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup();
    names
}

/// Settings > Appearance > Interface font: `family` when it is installed,
/// else the resolved system font.
pub fn set_ui_font(family: Option<&str>, cx: &mut App) {
    let chosen = family.filter(|f| !f.is_empty()).filter(|f| cx.text_system().all_font_names().iter().any(|n| n == f));
    cx.set_global(UiFont(match chosen {
        Some(f) => f.to_string().into(),
        None => resolve_ui_font(cx),
    }));
}

/// Settings > Appearance > Monospace font: `family` for code blocks and
/// file previews, else the platform's default.
pub fn set_mono_font(family: Option<&str>, cx: &mut App) {
    let default: gpui::SharedString = if cfg!(target_os = "macos") {
        "Menlo".into()
    } else if cfg!(target_os = "windows") {
        "Consolas".into()
    } else {
        "DejaVu Sans Mono".into()
    };
    gpui_component::Theme::global_mut(cx).mono_font_family = match family.filter(|f| !f.is_empty()) {
        Some(f) => f.to_string().into(),
        None => default,
    };
}

#[cfg(test)]
mod palette_tests {
    use super::*;

    /// The VS Code themes the golden draws: one dark that names most of
    /// what the mapping reads, one light that names nearly nothing.
    const VSCODE_DARK: &str = r##"{"name": "Fixture Night", "type": "dark", "colors": {"editor.background": "#1e1e2e", "editor.foreground": "#cdd6f4", "button.background": "#89b4fa", "sideBar.background": "#181825", "list.hoverBackground": "#313244", "focusBorder": "#b4befe", "editorError.foreground": "#f38ba8", "textCodeBlock.background": "#11111b"}}"##;
    const VSCODE_LIGHT: &str = r##"{"name": "Fixture Day", "colors": {"editor.background": "#fafafa", "editor.foreground": "#383a42"}}"##;
    /// A palette that names only three colours, so every other token falls back.
    const SPARSE: &[(&str, &str)] = &[("background", "#20242c"), ("foreground", "#d8dee9"), ("primary", "#88c0d0")];
    const SPARSE_LIGHT: &[(&str, &str)] = &[("background", "#fbf7f0"), ("foreground", "#3b3228"), ("primary", "#b0573a")];
    /// The contrast and glass opacity each case is drawn at.
    const LOOKS: [(u16, u16); 5] = [(100, 80), (50, 80), (75, 60), (150, 100), (200, 40)];

    fn bases() -> Vec<(String, Theme)> {
        let mut out = vec![("waku:dark".to_string(), Theme::dark()), ("waku:light".to_string(), Theme::light())];
        for p in built_in_palettes() {
            out.push((format!("builtin:{}:dark", p.id), Theme::from_palette(&p.dark, true)));
            out.push((format!("builtin:{}:light", p.id), Theme::from_palette(&p.light, false)));
        }
        let map = |pairs: &[(&str, &str)]| pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<PaletteColors>();
        out.push(("sparse:dark".to_string(), Theme::from_palette(&map(SPARSE), true)));
        out.push(("sparse:light".to_string(), Theme::from_palette(&map(SPARSE_LIGHT), false)));
        for (name, json) in [("vscode:dark", VSCODE_DARK), ("vscode:light", VSCODE_LIGHT)] {
            let t = themes_from_file(json, "fixture.json").expect("the fixture theme reads");
            out.push((name.to_string(), Theme::from_palette(&t.colors, t.dark)));
        }
        out
    }

    fn c(h: Hsla) -> String {
        let r = h.to_rgb();
        format!("{:?} {:?} {:?} {:?}", r.r, r.g, r.b, r.a)
    }

    fn shadow(s: &gpui::BoxShadow) -> String {
        format!("{} {:?} {:?} {:?} {:?} {}", c(s.color), f32::from(s.offset.x), f32::from(s.offset.y), f32::from(s.blur_radius), f32::from(s.spread_radius), s.inset)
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

    /// Every token `t` draws with, as `glass_dialog` and `glass_backdrop`
    /// draw theirs too.
    fn lines(case: &str, t: &Theme) -> Vec<(String, String)> {
        let mut out = vec![(format!("{case}\tis_dark"), t.is_dark.to_string()), (format!("{case}\tglass_opacity"), format!("{:?}", t.tokens.glass_opacity))];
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
        out.extend(fields.iter().map(|(n, h)| (format!("{case}\t{n}"), c(*h))));
        let g = t.glass_surface();
        out.push((format!("{case}\tglass.highlight"), g.highlight.map(c).unwrap_or_else(|| "none".into())));
        out.push((format!("{case}\tglass.shadow"), g.shadow.as_ref().map(shadow).unwrap_or_else(|| "none".into())));
        glass_lines(case, "glass", &g, &mut out);
        glass_lines(case, "dialog", &Glass::of(t.tokens.dialog_glass()), &mut out);
        out.push((format!("{case}\tbackdrop.surface"), c(hsla(t.tokens.backdrop()))));
        out.push((format!("{case}\tbackdrop.blur"), format!("{:?}", model::BACKDROP_BLUR)));
        out
    }

    /// How far apart two values are: `None` unless their words match and
    /// they have the same numbers of numbers, else the widest gap.
    fn gap(a: &str, b: &str) -> Option<f32> {
        let (a, b): (Vec<&str>, Vec<&str>) = (a.split(' ').collect(), b.split(' ').collect());
        (a.len() == b.len()).then_some(())?;
        a.iter().zip(&b).try_fold(0f32, |widest, (x, y)| match (x.parse::<f32>(), y.parse::<f32>()) {
            (Ok(x), Ok(y)) => Some(widest.max((x - y).abs())),
            _ => (x == y).then_some(widest),
        })
    }

    /// The palettes moved to `teams_model::theme`, and GPUI draws every
    /// token of every one of them, at every contrast and glass setting,
    /// in the colour it drew before (`assets/test/theme-tokens.tsv`, written
    /// by this file's `Theme` at 10aab8e): within a millionth of a channel
    /// (a byte is a 255th), the rounding of the HSL GPUI keeps colours in.
    #[test]
    fn every_token_of_every_palette_is_the_colour_it_was() {
        let golden: std::collections::HashMap<&str, &str> = include_str!("../assets/test/theme-tokens.tsv")
            .lines()
            .filter_map(|l| l.rsplit_once('\t'))
            .collect();
        let (mut checked, mut widest) = (0, 0f32);
        for (name, base) in bases() {
            for (contrast, glass_opacity) in LOOKS {
                let case = format!("{name}@{contrast}/{glass_opacity}");
                for (key, value) in lines(&case, &base.with_look(Look { contrast, glass_opacity })) {
                    let Some(want) = golden.get(key.as_str()) else { panic!("the golden has no {key}") };
                    let gap = gap(&value, want).filter(|g| *g <= 1e-6);
                    assert!(gap.is_some(), "{key}: {value}, was {want}");
                    widest = widest.max(gap.unwrap_or_default());
                    checked += 1;
                }
            }
        }
        assert_eq!(checked, golden.len(), "every line of the golden is checked");
        eprintln!("{checked} tokens, the widest gap {widest:e}");
    }
}
