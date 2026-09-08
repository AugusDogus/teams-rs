//! Visual palette, vendored and adapted from Waku (egoist/waku, GPL-3.0), with
//! its `waku_client` couplings removed. Neutral graphite surfaces; color is
//! reserved for meaning (Teams-purple accent, semantic states).

use gpui::{hsla, rgb, transparent_black, App, Global, Hsla, WindowAppearance};

#[derive(Clone, Copy, PartialEq, Eq, Debug, serde::Serialize, serde::Deserialize)]
pub enum ThemePreference {
    System,
    Light,
    Dark,
}

impl ThemePreference {
    pub const ALL: [ThemePreference; 3] = [ThemePreference::System, ThemePreference::Light, ThemePreference::Dark];

    pub fn label(self) -> &'static str {
        match self {
            ThemePreference::System => "System",
            ThemePreference::Light => "Light",
            ThemePreference::Dark => "Dark",
        }
    }
}

/// Whether `pref` means dark right now (system appearance for `System`).
pub fn prefers_dark(pref: ThemePreference, cx: &App) -> bool {
    resolves_to_dark(pref, cx.window_appearance())
}

/// A palette as T3 Code defines one: a light and a dark set of the same
/// named colours (background, foreground, card, primary, sidebar, …), hex.
/// The built-in ones are T3 Code's (MIT; see assets/licenses/t3-code).
#[derive(Clone, Debug, serde::Deserialize)]
pub struct Palette {
    pub id: String,
    pub name: String,
    pub light: PaletteColors,
    pub dark: PaletteColors,
}

pub type PaletteColors = std::collections::HashMap<String, String>;

impl Palette {
    /// The id a choice is saved under: which palette, for which appearance.
    pub fn theme_id(&self, dark: bool) -> String {
        format!("builtin:{}:{}", self.id, if dark { "dark" } else { "light" })
    }

    pub fn colors(&self, dark: bool) -> &PaletteColors {
        if dark { &self.dark } else { &self.light }
    }
}

static BUILT_IN: std::sync::LazyLock<Vec<Palette>> = std::sync::LazyLock::new(|| {
    serde_json::from_str(include_str!("../assets/themes/built-in.json")).expect("the built-in palettes parse")
});

/// T3 Code's palettes, in its order.
pub fn built_in_palettes() -> &'static [Palette] {
    &BUILT_IN
}

/// The palette a saved choice names, for an appearance; `None` for the
/// app's own palette, or a choice that names nothing we have.
pub fn palette_for(id: Option<&str>, dark: bool) -> Option<&'static Palette> {
    let id = id?;
    built_in_palettes().iter().find(|p| p.theme_id(dark) == id)
}

/// The theme an appearance resolves to under the saved choices.
pub fn theme_for(choice: Option<&str>, dark: bool) -> Theme {
    match palette_for(choice, dark) {
        Some(p) => Theme::from_palette(p.colors(dark), dark),
        None if dark => Theme::dark(),
        None => Theme::light(),
    }
}

/// `#rrggbb` as a colour.
pub fn hex_color(hex: &str) -> Option<Hsla> {
    let v = u32::from_str_radix(hex.trim().trim_start_matches('#'), 16).ok()?;
    Some(rgb(v).into())
}

/// `top` laid over `base` at `alpha`, flattened.
pub fn mix(base: Hsla, top: Hsla, alpha: f32) -> Hsla {
    let (b, t) = (base.to_rgb(), top.to_rgb());
    gpui::Rgba { r: b.r + (t.r - b.r) * alpha, g: b.g + (t.g - b.g) * alpha, b: b.b + (t.b - b.b) * alpha, a: 1.0 }.into()
}

#[derive(Clone, Copy)]
pub struct Theme {
    pub is_dark: bool,
    pub canvas: Hsla,
    pub sidebar: Hsla,
    pub sidebar_item_background: Hsla,
    pub surface: Hsla,
    pub raised: Hsla,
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
    pub code_text: Hsla,
    pub code_wash: Hsla,

    pub inverse: Hsla,
    pub on_inverse: Hsla,

    pub warning: Hsla,
    pub success: Hsla,
    pub favorite: Hsla,
    pub danger: Hsla,
    pub danger_soft: Hsla,
}

impl Theme {
    pub fn current(cx: &App) -> Self {
        if cx.has_global::<ActiveTheme>() {
            cx.global::<ActiveTheme>().0
        } else {
            Self::dark()
        }
    }

    pub fn dark() -> Self {
        Self {
            is_dark: true,
            canvas: rgb(0x1A1A1A).into(),
            sidebar: if cfg!(target_os = "macos") {
                transparent_black()
            } else {
                rgb(0x181818).into()
            },
            sidebar_item_background: hsla(0.0, 0.0, 0.941, 0.06),
            surface: rgb(0x1A1A1A).into(),
            raised: rgb(0x232323).into(),
            composer: rgb(0x212121).into(),
            inset: rgb(0x151515).into(),
            overlay: hsla(220.0 / 360.0, 0.10, 0.90, 0.05),
            overlay_strong: hsla(220.0 / 360.0, 0.10, 0.90, 0.09),

            border: hsla(220.0 / 360.0, 0.10, 0.90, 0.07),
            border_strong: hsla(220.0 / 360.0, 0.10, 0.90, 0.14),
            sidebar_border: hsla(126.93 / 360.0, 0.000_000_1, 0.16077, 1.0),

            text: rgb(0xE2E2E2).into(),
            text_secondary: rgb(0xA3A3A3).into(),
            text_tertiary: rgb(0x7D7D7D).into(),
            text_ghost: rgb(0x575757).into(),

            accent: rgb(0x7F85F5).into(),

            selection: hsla(211.0 / 360.0, 1.0, 0.50, 0.55),
            code_text: rgb(0xE0A882).into(),
            code_wash: hsla(220.0 / 360.0, 0.10, 0.90, 0.08),

            inverse: rgb(0xE7E9EC).into(),
            on_inverse: rgb(0x17181C).into(),

            warning: rgb(0xE0B36A).into(),
            success: rgb(0x62C987).into(),
            favorite: rgb(0xEAB308).into(),
            danger: rgb(0xE2726A).into(),
            danger_soft: hsla(4.0 / 360.0, 0.55, 0.63, 0.10),
        }
    }

    pub fn light() -> Self {
        Self {
            is_dark: false,
            canvas: rgb(0xF6F5F6).into(),
            sidebar: if cfg!(target_os = "macos") {
                transparent_black()
            } else {
                rgb(0xF3F3F3).into()
            },
            sidebar_item_background: hsla(0.0, 0.0, 0.078, 0.06),
            surface: rgb(0xF6F5F6).into(),
            raised: rgb(0xECECEC).into(),
            composer: rgb(0xFFFFFF).into(),
            inset: rgb(0xE6E6E6).into(),
            overlay: hsla(220.0 / 360.0, 0.10, 0.12, 0.05),
            overlay_strong: hsla(220.0 / 360.0, 0.10, 0.12, 0.09),

            border: hsla(220.0 / 360.0, 0.10, 0.12, 0.08),
            border_strong: hsla(220.0 / 360.0, 0.10, 0.12, 0.15),
            sidebar_border: hsla(0.0, 0.0, 0.078, 0.12),

            text: rgb(0x242424).into(),
            text_secondary: rgb(0x666666).into(),
            text_tertiary: rgb(0x858585).into(),
            text_ghost: rgb(0xA4A4A4).into(),

            accent: rgb(0x5B5FC7).into(),

            selection: hsla(211.0 / 360.0, 1.0, 0.50, 0.35),
            code_text: rgb(0x9A5528).into(),
            code_wash: hsla(220.0 / 360.0, 0.10, 0.12, 0.07),

            inverse: rgb(0x202227).into(),
            on_inverse: rgb(0xF8F8F9).into(),

            warning: rgb(0xA66B20).into(),
            success: rgb(0x2F8F52).into(),
            favorite: rgb(0xCA8A04).into(),
            danger: rgb(0xC64A42).into(),
            danger_soft: hsla(4.0 / 360.0, 0.55, 0.52, 0.10),
        }
    }
}

impl Theme {
    /// Our surfaces from a T3 Code palette: its background is the canvas,
    /// its sidebar the sidebar, its card the raised surfaces, its primary
    /// the accent; the translucent tones come from its foreground over
    /// its background at the strengths our own palettes use.
    pub fn from_palette(c: &PaletteColors, dark: bool) -> Self {
        let base = if dark { Self::dark() } else { Self::light() };
        let color = |key: &str, fallback: Hsla| c.get(key).and_then(|h| hex_color(h)).unwrap_or(fallback);
        let background = color("background", base.canvas);
        let foreground = color("foreground", base.text);
        let card = color("card", base.raised);
        let primary = color("primary", base.accent);
        let sidebar = color("sidebar", base.sidebar);
        let destructive = color("destructive", base.danger);
        let wash = |alpha: f32| Hsla { a: alpha, ..foreground };
        Self {
            is_dark: dark,
            canvas: background,
            sidebar,
            sidebar_item_background: color("sidebar-accent", base.sidebar_item_background),
            surface: background,
            raised: card,
            composer: card,
            inset: color("secondary", base.inset),
            overlay: wash(0.06),
            overlay_strong: wash(0.11),
            border: color("border", base.border),
            border_strong: color("input", base.border_strong),
            sidebar_border: color("sidebar-border", base.sidebar_border),
            text: foreground,
            text_secondary: color("muted-foreground", base.text_secondary),
            text_tertiary: mix(background, foreground, 0.55),
            text_ghost: mix(background, foreground, 0.35),
            accent: primary,
            selection: Hsla { a: 0.45, ..color("ring", primary) },
            code_text: base.code_text,
            code_wash: wash(0.08),
            inverse: foreground,
            on_inverse: background,
            warning: base.warning,
            success: base.success,
            favorite: base.favorite,
            danger: destructive,
            danger_soft: Hsla { a: 0.10, ..destructive },
        }
    }
}

#[derive(Clone, Copy)]
struct ActiveTheme(Theme);
impl Global for ActiveTheme {}

fn resolves_to_dark(pref: ThemePreference, appearance: WindowAppearance) -> bool {
    match pref {
        ThemePreference::System => matches!(
            appearance,
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ),
        ThemePreference::Light => false,
        ThemePreference::Dark => true,
    }
}

/// Publish the startup palette before any window exists.
pub fn init(cx: &mut App) {
    let dark = resolves_to_dark(ThemePreference::System, cx.window_appearance());
    cx.set_global(ActiveTheme(if dark { Theme::dark() } else { Theme::light() }));
    cx.set_global(UiFont(resolve_ui_font(cx)));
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
pub fn set_preference(pref: ThemePreference, light: Option<&str>, dark: Option<&str>, cx: &mut App) {
    let is_dark = resolves_to_dark(pref, cx.window_appearance());
    cx.set_global(ActiveTheme(theme_for(if is_dark { dark } else { light }, is_dark)));
}

#[cfg(test)]
mod palette_tests {
    use super::*;

    #[test]
    fn the_built_in_palettes_load_and_map() {
        let palettes = built_in_palettes();
        assert_eq!(palettes.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["t3-chat", "grove", "ocean", "ember", "iris"]);
        let t3 = &palettes[0];
        let dark = Theme::from_palette(&t3.dark, true);
        assert!(dark.is_dark);
        assert_eq!(dark.canvas, hex_color("#1f1a24").unwrap());
        assert_eq!(dark.accent, hex_color("#a3004c").unwrap());
        assert!(palette_for(Some("builtin:grove:light"), false).is_some_and(|p| p.name == "Grove"));
        assert!(palette_for(Some("builtin:grove:light"), true).is_none());
        assert!(palette_for(None, true).is_none());
    }
}
