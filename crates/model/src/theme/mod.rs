//! The visual palette, vendored and adapted from Waku (egoist/waku, GPL-3.0)
//! with its `waku_client` couplings removed, as data: every token of the
//! app's own light and dark palettes, those drawn from T3 Code's palettes
//! and imported themes, and the contrast and glass settings that reshape
//! them, as sRGB [`Rgba`]. Neutral graphite surfaces; colour is reserved for
//! meaning (Teams-purple accent, semantic states). Each UI turns these into
//! its own colour type at its edge (GPUI's `src/theme.rs`, rune's
//! `ui-rune/src/look.rs`).

pub mod chip;
mod glass;
mod palettes;
mod rgba;
#[cfg(test)]
mod tests;
pub mod vscode;

pub use glass::{BACKDROP_BLUR, Glass, Shadow};
pub use palettes::{ImportedTheme, Palette, PaletteColors, built_in_palettes, imported_theme, palette_for, set_imported_themes};
pub use rgba::Rgba;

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

    /// Whether this means dark, given whether the system's appearance is
    /// dark (which only `System` follows).
    pub fn is_dark(self, system_dark: bool) -> bool {
        match self {
            ThemePreference::System => system_dark,
            ThemePreference::Light => false,
            ThemePreference::Dark => true,
        }
    }
}

/// T3 Code's edges: one faint tint for every border and a little more for
/// an input's, over any surface (its `--border` and `--input`: white at
/// 6 % and 8 % in the dark, black at 8 % and 10 % in the light). No
/// palette names its own.
pub fn t3_borders(dark: bool) -> (Rgba, Rgba) {
    if dark {
        (Rgba::WHITE.opacity(0.06), Rgba::WHITE.opacity(0.08))
    } else {
        (Rgba::BLACK.opacity(0.08), Rgba::BLACK.opacity(0.10))
    }
}

/// The theme an appearance resolves to under the saved choices, among the
/// imported themes set with [`set_imported_themes`].
pub fn theme_for(choice: Option<&str>, dark: bool) -> Theme {
    let imported: Vec<ImportedTheme> = choice.and_then(|id| imported_theme(id, dark)).into_iter().collect();
    theme_among(choice, dark, &imported)
}

/// The rune window's own theme (OpenCode's, from rune), its default as
/// Waku's own palette is the GPUI app's. Both apps save their own default
/// as no choice at all (`None`), so neither writes this id; read from a
/// prefs.json all the same, it names no palette here, and the GPUI app
/// draws its own palette for it as it does for any id it doesn't know.
pub const OPENCODE: &str = "opencode";

/// [`theme_for`] among `imported`, for a reader that keeps its own list.
pub fn theme_among(choice: Option<&str>, dark: bool, imported: &[ImportedTheme]) -> Theme {
    if let Some(p) = palette_for(choice, dark) {
        return Theme::from_palette(p.colors(dark), dark);
    }
    if let Some(t) = choice.and_then(|id| imported.iter().find(|t| t.id == id && t.dark == dark)) {
        return Theme::from_palette(&t.colors, dark);
    }
    if dark { Theme::dark() } else { Theme::light() }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub is_dark: bool,
    /// How solid the frosted glass (menus, dialogs, the composer) is, 0.4
    /// to 1 (Settings > Appearance > Glass opacity).
    pub glass_opacity: f32,
    pub canvas: Rgba,
    pub sidebar: Rgba,
    /// A chosen item in a list (T3 Code's `sidebar-accent`).
    pub sidebar_item_background: Rgba,
    /// The sidebar's rows, as T3 Code tells them apart: under the pointer
    /// and the open one.
    pub sidebar_row_hover: Rgba,
    pub sidebar_row_active: Rgba,
    /// The sidebar's own text tones, which a palette can set apart from the
    /// canvas's.
    pub sidebar_text: Rgba,
    pub sidebar_text_muted: Rgba,
    /// Cards and incoming bubbles (T3 Code's `card`).
    pub raised: Rgba,
    /// Our own bubbles and their text (T3 Code's message surface).
    pub message: Rgba,
    pub message_text: Rgba,
    /// The send button (T3 Code's message action, an off-accent hue).
    pub action: Rgba,
    pub on_action: Rgba,
    /// The composer box (T3 Code's raised surface).
    pub composer: Rgba,
    pub inset: Rgba,
    pub overlay: Rgba,
    pub overlay_strong: Rgba,

    pub border: Rgba,
    pub border_strong: Rgba,
    pub sidebar_border: Rgba,

    pub text: Rgba,
    pub text_secondary: Rgba,
    pub text_tertiary: Rgba,
    pub text_ghost: Rgba,

    pub accent: Rgba,
    /// The keyboard's focus ring (T3 Code's `--ring`, its theme's focus
    /// colour): a palette's `ring` where it names one, else its accent.
    pub focus: Rgba,

    pub selection: Rgba,
    /// Code blocks: their own surface and text.
    pub code_bg: Rgba,
    pub code_text: Rgba,

    pub inverse: Rgba,
    pub on_inverse: Rgba,

    pub warning: Rgba,
    pub success: Rgba,
    /// What a success control is filled with (a call's Accept, an agent's
    /// Allow): the palette's [`Self::success`] for the app's own; for a
    /// T3 Code palette or an imported theme, T3 Code's [`T3_SUCCESS`].
    pub success_fill: Rgba,
    pub favorite: Rgba,
    pub danger: Rgba,
    pub danger_soft: Rgba,
}

/// T3 Code's success green, its `--success` (Tailwind's emerald-500, as
/// its HTML renderer writes it out), alike in light and dark: T3 Code
/// keeps success apart from its themes, a palette's or an imported one's
/// ("Success, info, provider, and channel identity colors remain
/// independent", `apps/web/src/index.css`), where its red is the theme's.
pub const T3_SUCCESS: Rgba = Rgba::hex(0x10b981);

/// The interface settings that shape every palette (Settings >
/// Appearance > Interface): T3 Code's contrast and glass opacity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// 50 to 200 %; 100 leaves the palette as it is.
    pub contrast: u16,
    /// 40 to 100 %.
    pub glass_opacity: u16,
}

impl Default for Look {
    fn default() -> Self {
        Self { contrast: 100, glass_opacity: 80 }
    }
}

impl Theme {
    /// T3 Code's contrast setting: below 100 % each text tone is mixed
    /// toward the surface it sits on (the canvas, the sidebar, our bubble,
    /// the code block) and the borders fade; above it the text is pushed
    /// toward white (dark) or black (light) and the borders take a quarter
    /// of that, toward the text as it was.
    pub fn with_look(mut self, look: Look) -> Self {
        self.glass_opacity = f32::from(look.glass_opacity.clamp(40, 100)) / 100.;
        let contrast = look.contrast.clamp(50, 200);
        if contrast == 100 {
            return self;
        }
        let base = f32::from(contrast.min(100)) / 100.;
        let boost = f32::from(contrast.saturating_sub(100)) / 100.;
        let target = if self.is_dark { Rgba::WHITE } else { Rgba::BLACK };
        let text = |c: Rgba, surface: Rgba| {
            let eased = if base < 1. { Rgba::mix(surface, c, base) } else { c };
            if boost > 0. { Rgba::mix(eased, target, boost) } else { eased }
        };
        let (canvas, sidebar, message, code_bg) = (self.canvas, self.sidebar, self.message, self.code_bg);
        let (foreground, sidebar_foreground) = (self.text, self.sidebar_text);
        self.text = text(self.text, canvas);
        self.text_secondary = text(self.text_secondary, canvas);
        self.text_tertiary = text(self.text_tertiary, canvas);
        self.text_ghost = text(self.text_ghost, canvas);
        self.sidebar_text = text(self.sidebar_text, sidebar);
        self.sidebar_text_muted = text(self.sidebar_text_muted, sidebar);
        self.message_text = text(self.message_text, message);
        self.code_text = text(self.code_text, code_bg);
        let border = |b: Rgba, toward: Rgba| {
            let mut out = b;
            out.a *= base;
            if boost > 0. {
                out = Rgba::mix(b, toward, boost / 4.).with_alpha(out.a);
            }
            out
        };
        self.border = border(self.border, foreground);
        self.border_strong = border(self.border_strong, foreground);
        self.sidebar_border = border(self.sidebar_border, sidebar_foreground);
        self
    }

    pub fn dark() -> Self {
        Self {
            is_dark: true,
            glass_opacity: 0.8,
            canvas: Rgba::hex(0x1A1A1A),
            sidebar: if cfg!(target_os = "macos") { Rgba::TRANSPARENT } else { Rgba::hex(0x181818) },
            sidebar_item_background: Rgba::hsla(0.0, 0.0, 0.941, 0.06),
            sidebar_row_hover: Rgba::hsla(0.0, 0.0, 0.941, 0.06),
            sidebar_row_active: Rgba::hsla(0.0, 0.0, 0.941, 0.06),
            sidebar_text: Rgba::hex(0xE2E2E2),
            sidebar_text_muted: Rgba::hex(0x7D7D7D),
            raised: Rgba::hex(0x232323),
            message: Rgba::hex(0x232323),
            message_text: Rgba::hex(0xE2E2E2),
            action: Rgba::hex(0x7F85F5),
            on_action: Rgba::hex(0xFFFFFF),
            composer: Rgba::hex(0x212121),
            inset: Rgba::hex(0x151515),
            overlay: Rgba::hsla(220.0 / 360.0, 0.10, 0.90, 0.05),
            overlay_strong: Rgba::hsla(220.0 / 360.0, 0.10, 0.90, 0.09),

            border: t3_borders(true).0,
            border_strong: t3_borders(true).1,
            sidebar_border: t3_borders(true).0,

            text: Rgba::hex(0xE2E2E2),
            text_secondary: Rgba::hex(0xA3A3A3),
            text_tertiary: Rgba::hex(0x7D7D7D),
            text_ghost: Rgba::hex(0x575757),

            accent: Rgba::hex(0x7F85F5),
            focus: Rgba::hex(0x7F85F5),

            selection: Rgba::hsla(211.0 / 360.0, 1.0, 0.50, 0.55),
            code_bg: Rgba::hex(0x222222),
            code_text: Rgba::hex(0xE2E2E2),

            inverse: Rgba::hex(0xE7E9EC),
            on_inverse: Rgba::hex(0x17181C),

            warning: Rgba::hex(0xE0B36A),
            success: Rgba::hex(0x62C987),
            success_fill: Rgba::hex(0x62C987),
            favorite: Rgba::hex(0xEAB308),
            danger: Rgba::hex(0xE2726A),
            danger_soft: Rgba::hsla(4.0 / 360.0, 0.55, 0.63, 0.10),
        }
    }

    pub fn light() -> Self {
        Self {
            is_dark: false,
            glass_opacity: 0.8,
            canvas: Rgba::hex(0xF6F5F6),
            sidebar: if cfg!(target_os = "macos") { Rgba::TRANSPARENT } else { Rgba::hex(0xF3F3F3) },
            sidebar_item_background: Rgba::hsla(0.0, 0.0, 0.078, 0.06),
            sidebar_row_hover: Rgba::hsla(0.0, 0.0, 0.078, 0.06),
            sidebar_row_active: Rgba::hsla(0.0, 0.0, 0.078, 0.06),
            sidebar_text: Rgba::hex(0x242424),
            sidebar_text_muted: Rgba::hex(0x858585),
            raised: Rgba::hex(0xECECEC),
            message: Rgba::hex(0xECECEC),
            message_text: Rgba::hex(0x242424),
            action: Rgba::hex(0x5B5FC7),
            on_action: Rgba::hex(0xFFFFFF),
            composer: Rgba::hex(0xFFFFFF),
            inset: Rgba::hex(0xE6E6E6),
            overlay: Rgba::hsla(220.0 / 360.0, 0.10, 0.12, 0.05),
            overlay_strong: Rgba::hsla(220.0 / 360.0, 0.10, 0.12, 0.09),

            border: t3_borders(false).0,
            border_strong: t3_borders(false).1,
            sidebar_border: t3_borders(false).0,

            text: Rgba::hex(0x242424),
            text_secondary: Rgba::hex(0x666666),
            text_tertiary: Rgba::hex(0x858585),
            text_ghost: Rgba::hex(0xA4A4A4),

            accent: Rgba::hex(0x5B5FC7),
            focus: Rgba::hex(0x5B5FC7),

            selection: Rgba::hsla(211.0 / 360.0, 1.0, 0.50, 0.35),
            code_bg: Rgba::hex(0xEDEDED),
            code_text: Rgba::hex(0x242424),

            inverse: Rgba::hex(0x202227),
            on_inverse: Rgba::hex(0xF8F8F9),

            warning: Rgba::hex(0xA66B20),
            success: Rgba::hex(0x2F8F52),
            success_fill: Rgba::hex(0x2F8F52),
            favorite: Rgba::hex(0xCA8A04),
            danger: Rgba::hex(0xC64A42),
            danger_soft: Rgba::hsla(4.0 / 360.0, 0.55, 0.52, 0.10),
        }
    }

    /// Our surfaces from a T3 Code palette: its background is the canvas,
    /// its sidebar the sidebar, its card the raised surfaces, its popover
    /// the floating ones, its primary the accent, and its newer roles
    /// (message surface, code surface, the sidebar's three row states and
    /// its own text) where the palette carries them, each falling back to
    /// the older token it grew out of; the translucent tones come from its
    /// foreground over its background at the strengths our own palettes use.
    pub fn from_palette(c: &PaletteColors, dark: bool) -> Self {
        let base = if dark { Self::dark() } else { Self::light() };
        let color = |key: &str, fallback: Rgba| c.get(key).and_then(|h| Rgba::parse_hex(h)).unwrap_or(fallback);
        let background = color("background", base.canvas);
        let foreground = color("foreground", base.text);
        let card = color("card", base.raised);
        let primary = color("primary", base.accent);
        let sidebar = color("sidebar", base.sidebar);
        let sidebar_accent = color("sidebar-accent", base.sidebar_item_background);
        let destructive = color("destructive", base.danger);
        let text_tertiary = Rgba::mix(background, foreground, 0.55);
        let wash = |alpha: f32| foreground.with_alpha(alpha);
        Self {
            is_dark: dark,
            glass_opacity: 0.8,
            canvas: background,
            sidebar,
            sidebar_item_background: sidebar_accent,
            sidebar_row_hover: color("sidebar-row-hover", sidebar_accent),
            sidebar_row_active: color("sidebar-row-active", sidebar_accent),
            sidebar_text: color("sidebar-foreground", foreground),
            sidebar_text_muted: color("sidebar-muted-foreground", text_tertiary),
            raised: card,
            message: color("message-surface", card),
            message_text: color("message-foreground", foreground),
            action: color("message-action", primary),
            on_action: color("message-action-foreground", color("primary-foreground", base.on_action)),
            composer: color("surface-raised", card),
            inset: color("secondary", base.inset),
            overlay: wash(0.06),
            overlay_strong: wash(0.11),
            // Every edge is T3 Code's one faint tint, whatever the palette
            // (an imported theme's own panel border can be loud).
            border: t3_borders(dark).0,
            border_strong: t3_borders(dark).1,
            sidebar_border: t3_borders(dark).0,
            text: foreground,
            text_secondary: color("muted-foreground", base.text_secondary),
            text_tertiary,
            text_ghost: Rgba::mix(background, foreground, 0.35),
            accent: primary,
            focus: color("ring", primary),
            selection: color("ring", primary).with_alpha(0.45),
            code_bg: color("code-background", Rgba::mix(background, card, 0.9)),
            code_text: color("code-foreground", foreground),
            inverse: foreground,
            on_inverse: background,
            warning: color("warning", base.warning),
            success: base.success,
            success_fill: T3_SUCCESS,
            favorite: base.favorite,
            danger: destructive,
            danger_soft: color("error-surface", destructive.with_alpha(0.10)),
        }
    }
}
