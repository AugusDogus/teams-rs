//! What this window reads of the GPUI app's `prefs.json`: the theme (the
//! appearance, the palette chosen for each, the imported themes, contrast
//! and glass) and the sidebar's width. Read once, as the cache is, and
//! never written: a width dragged here lasts as long as the window.

use teams_model::theme::{ImportedTheme, Look, ThemePreference};

/// The GPUI app's sidebar width, when prefs.json names none.
pub const SIDEBAR_W: f32 = 280.0;

/// The fields of the GPUI app's `Prefs` this window uses, under the same
/// names and with the same defaults; the rest of the file is left alone.
#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub theme: ThemePreference,
    /// The palette chosen for each appearance (`builtin:<id>:light`, an
    /// imported theme's id), or Waku's own.
    pub light_theme: Option<String>,
    pub dark_theme: Option<String>,
    pub imported_themes: Vec<ImportedTheme>,
    pub contrast: u16,
    pub glass_opacity: u16,
    pub sidebar_w: f32,
}

impl Default for Prefs {
    fn default() -> Prefs {
        let look = Look::default();
        Prefs {
            theme: ThemePreference::System,
            light_theme: None,
            dark_theme: None,
            imported_themes: Vec::new(),
            contrast: look.contrast,
            glass_opacity: look.glass_opacity,
            sidebar_w: SIDEBAR_W,
        }
    }
}

impl Prefs {
    /// The contrast and glass the palette is drawn with.
    pub fn look(&self) -> Look {
        Look { contrast: self.contrast, glass_opacity: self.glass_opacity }
    }
}
