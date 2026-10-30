//! The palettes a theme can be drawn from: T3 Code's built-in ones, and
//! the themes brought in from VS Code, as the saved preferences name them.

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
    serde_json::from_str(include_str!("../../../../assets/themes/built-in.json")).expect("the built-in palettes parse")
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

/// A theme brought in from VS Code (a file, or an extension from Open
/// VSX): one appearance's colours in the palette's terms.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ImportedTheme {
    pub id: String,
    pub name: String,
    pub dark: bool,
    pub colors: PaletteColors,
}

static IMPORTED: std::sync::RwLock<Vec<ImportedTheme>> = std::sync::RwLock::new(Vec::new());

/// The imported themes the app knows (set from the saved preferences).
pub fn set_imported_themes(themes: Vec<ImportedTheme>) {
    if let Ok(mut list) = IMPORTED.write() {
        *list = themes;
    }
}

pub fn imported_theme(id: &str, dark: bool) -> Option<ImportedTheme> {
    IMPORTED.read().ok()?.iter().find(|t| t.id == id && t.dark == dark).cloned()
}
