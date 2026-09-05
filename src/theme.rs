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

/// Switch the active palette.
pub fn set_preference(pref: ThemePreference, cx: &mut App) {
    let dark = resolves_to_dark(pref, cx.window_appearance());
    cx.set_global(ActiveTheme(if dark { Theme::dark() } else { Theme::light() }));
}
