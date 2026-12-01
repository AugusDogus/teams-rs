//! Visual palette, vendored and adapted from Waku (egoist/waku, GPL-3.0), with
//! its `waku_client` couplings removed. Neutral graphite surfaces; color is
//! reserved for meaning (Teams-purple accent, semantic states).

use gpui::{hsla, rgb, transparent_black, App, Global, Hsla, WindowAppearance};

mod chip;
pub use chip::Kind as ChipKind;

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

/// The theme an appearance resolves to under the saved choices.
/// T3 Code's edges: one faint tint for every border and a little more for
/// an input's, over any surface (its `--border` and `--input`: white at
/// 6 % and 8 % in the dark, black at 8 % and 10 % in the light). No
/// palette names its own.
pub fn t3_borders(dark: bool) -> (Hsla, Hsla) {
    if dark {
        (gpui::white().opacity(0.06), gpui::white().opacity(0.08))
    } else {
        (gpui::black().opacity(0.08), gpui::black().opacity(0.10))
    }
}

pub fn theme_for(choice: Option<&str>, dark: bool) -> Theme {
    if let Some(p) = palette_for(choice, dark) {
        return Theme::from_palette(p.colors(dark), dark);
    }
    if let Some(t) = choice.and_then(|id| imported_theme(id, dark)) {
        return Theme::from_palette(&t.colors, dark);
    }
    if dark { Theme::dark() } else { Theme::light() }
}

// ---- VS Code themes, as T3 Code and Nimbus read them ----

/// A colour as the mapping works on it: channels 0–255, alpha 0–1.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rgb {
    r: f32,
    g: f32,
    b: f32,
    a: f32,
}

impl Rgb {
    /// `#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa`.
    fn parse(value: &serde_json::Value) -> Option<Rgb> {
        let text = value.as_str()?.trim();
        if let Some(inner) = text.strip_prefix("color(").and_then(|t| t.strip_suffix(')')) {
            return Rgb::parse_color_function(inner);
        }
        let hex = text.trim_start_matches('#');
        if !hex.chars().all(|c| c.is_ascii_hexdigit()) || !matches!(hex.len(), 3 | 4 | 6 | 8) {
            return None;
        }
        let expanded: String = if hex.len() <= 4 { hex.chars().flat_map(|c| [c, c]).collect() } else { hex.to_string() };
        let channel = |i: usize| u8::from_str_radix(&expanded[i..i + 2], 16).ok().map(|v| v as f32);
        Some(Rgb {
            r: channel(0)?,
            g: channel(2)?,
            b: channel(4)?,
            a: if expanded.len() == 8 { channel(6)? / 255. } else { 1. },
        })
    }

    /// CSS `color(display-p3 r g b [/ a])` and `color(srgb r g b [/ a])`,
    /// which some newer themes use for their vivid colours, as T3 Code
    /// reads them: P3 is brought to sRGB through linear light and clipped.
    fn parse_color_function(inner: &str) -> Option<Rgb> {
        let (space, rest) = inner.trim().split_once(char::is_whitespace)?;
        let (channels, alpha) = match rest.split_once('/') {
            Some((c, a)) => (c, a.trim().trim_end_matches('%').parse::<f32>().ok().map(|a| if a > 1. { a / 100. } else { a })?),
            None => (rest, 1.),
        };
        let mut c = channels.split_whitespace().map(|v| v.trim_end_matches('%').parse::<f32>().ok().map(|n| if v.ends_with('%') { n / 100. } else { n }));
        let (r, g, b) = (c.next()??, c.next()??, c.next()??);
        let linear = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        let gamma = |v: f32| {
            let v = v.clamp(0., 1.);
            if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1. / 2.4) - 0.055 }
        };
        let (r, g, b) = match space.trim() {
            "srgb" => (r, g, b),
            "display-p3" => {
                let (lr, lg, lb) = (linear(r), linear(g), linear(b));
                // Linear Display P3 to linear sRGB (CSS Color 4).
                (
                    gamma(1.224_940_2 * lr - 0.224_940_4 * lg),
                    gamma(-0.042_056_9 * lr + 1.042_057_1 * lg),
                    gamma(-0.019_637_6 * lr - 0.078_636_1 * lg + 1.098_273_5 * lb),
                )
            }
            _ => return None,
        };
        Some(Rgb { r: r.clamp(0., 1.) * 255., g: g.clamp(0., 1.) * 255., b: b.clamp(0., 1.) * 255., a: alpha.clamp(0., 1.) })
    }

    fn hex(self) -> String {
        format!("#{:02x}{:02x}{:02x}", self.r.round() as u8, self.g.round() as u8, self.b.round() as u8)
    }

    fn contrast(self, other: Rgb) -> f32 {
        let (a, b) = (self.luminance(), other.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    fn luminance(self) -> f32 {
        let linear = |c: f32| {
            let c = c / 255.;
            if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * linear(self.r) + 0.7152 * linear(self.g) + 0.0722 * linear(self.b)
    }

    /// Laid over `base` by its alpha, opaque.
    fn flatten(self, base: Rgb) -> Rgb {
        Rgb { r: self.r * self.a + base.r * (1. - self.a), g: self.g * self.a + base.g * (1. - self.a), b: self.b * self.a + base.b * (1. - self.a), a: 1. }
    }

    /// `candidate` if it contrasts enough with `surface` (4.5:1); else the
    /// candidate pushed toward white (on a dark surface) or black until it
    /// does, keeping its hue, as T3 Code's readability solving keeps a tint
    /// rather than snapping to pure white or black; the near-white and
    /// near-black it uses as a last resort.
    fn readable(surface: Rgb, candidate: Rgb) -> Rgb {
        if surface.contrast(candidate) >= 4.5 {
            return candidate;
        }
        let toward = if surface.luminance() < 0.179 { Rgb { r: 255., g: 250., b: 255., a: 1. } } else { Rgb { r: 36., g: 21., b: 35., a: 1. } };
        for step in 1..=20 {
            let pushed = Rgb { a: step as f32 / 20., ..toward }.flatten(candidate);
            if surface.contrast(pushed) >= 4.5 {
                return pushed;
            }
        }
        toward
    }

    /// `foreground` faded toward `surface` as far as it goes while still
    /// reading at `target` contrast: T3 Code's muted and placeholder text,
    /// which it solves to a measured ratio rather than taking the text
    /// as it is.
    fn dimmed(surface: Rgb, foreground: Rgb, target: f32) -> Rgb {
        let mut best = foreground;
        for step in 1..=40 {
            let faded = Rgb { a: 1. - step as f32 / 50., ..foreground }.flatten(surface);
            if surface.contrast(faded) < target {
                break;
            }
            best = faded;
        }
        best
    }
}

/// A theme's name as T3 Code shows it: a slug (`pierre-dark-soft`) becomes
/// words in title case; a name with spaces stays as written.
fn humanize_theme_name(name: &str) -> String {
    let name = name.trim();
    if name.contains(' ') || !name.contains(['-', '_']) {
        return name.to_string();
    }
    name.split(['-', '_'])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A VS Code colour theme's `colors` in the palette's terms. `type` names
/// the appearance when the theme does; the editor background decides
/// otherwise. Mirrors T3 Code's mapping as Nimbus carries it.
pub fn theme_from_vscode(source: &serde_json::Value, filename: &str) -> Result<ImportedTheme, String> {
    let colors = source.get("colors").and_then(|c| c.as_object()).ok_or("Choose a VS Code color theme containing a colors object.")?;
    if source.get("include").and_then(|i| i.as_str()).is_some() {
        return Err("This theme depends on another file. Import its extension from community search, or export a complete theme from VS Code using ‘Generate Color Theme From Current Settings’. Your current theme is unchanged.".into());
    }
    let canvas = colors
        .get("editor.background")
        .or_else(|| colors.get("editorPane.background"))
        .and_then(Rgb::parse)
        .ok_or("The theme needs a valid editor.background hex color. Export a complete color theme from VS Code and try again.")?;
    let background = Rgb { a: 1., ..canvas };
    let dark = match source.get("type").and_then(|t| t.as_str()).map(|t| t.trim().to_ascii_lowercase()).as_deref() {
        Some("light" | "hc-light") => false,
        Some("dark" | "hc-black") => true,
        _ => background.luminance() < 0.179,
    };
    let text = if dark { Rgb { r: 238., g: 238., b: 238., a: 1. } } else { Rgb { r: 32., g: 32., b: 32., a: 1. } };
    let pick = |base: Rgb, fallback: Rgb, keys: &[&str]| keys.iter().find_map(|k| colors.get(*k).and_then(Rgb::parse)).map(|c| c.flatten(base)).unwrap_or(fallback);
    let mix = |base: Rgb, alpha: f32| Rgb { a: alpha, ..text }.flatten(base);
    let foreground = Rgb::readable(background, pick(background, text, &["editor.foreground", "foreground"]));
    let card = pick(background, mix(background, 0.035), &["editorWidget.background"]);
    let popover = pick(background, card, &["menu.background", "quickInput.background", "dropdown.background"]);
    let sidebar = pick(background, mix(background, 0.025), &["sideBar.background", "activityBar.background"]);
    // The accent as T3 Code picks it: the focus ring first, the button
    // after, then the link and the badges.
    let primary = pick(
        background,
        foreground,
        &["focusBorder", "button.background", "textLink.foreground", "activityBarBadge.background", "progressBar.background", "badge.background"],
    );
    let primary_text = Rgb::readable(primary, pick(primary, foreground, &["button.foreground"]));
    let action = pick(background, primary, &["button.background"]);
    let action_text = Rgb::readable(action, pick(action, foreground, &["button.foreground"]));
    let secondary = pick(background, mix(background, 0.08), &["button.secondaryBackground"]);
    let accent = pick(background, mix(background, 0.1), &["list.activeSelectionBackground", "list.hoverBackground"]);
    let sidebar_accent = pick(sidebar, mix(sidebar, 0.1), &["list.inactiveSelectionBackground", "list.hoverBackground"]);
    let ring = pick(background, primary, &["focusBorder"]);
    let readable = |base: Rgb, keys: &[&str]| Rgb::readable(base, pick(base, foreground, keys)).hex();
    // Muted text solved to T3 Code's measured ratios when the theme names
    // none, rather than the text at full strength.
    let muted_target = if dark { 5.08 } else { 4.7 };
    let muted = colors
        .get("descriptionForeground")
        .or_else(|| colors.get("disabledForeground"))
        .and_then(Rgb::parse)
        .map(|c| Rgb::readable(background, c.flatten(background)))
        .unwrap_or_else(|| Rgb::dimmed(background, foreground, muted_target));
    let placeholder = colors
        .get("input.placeholderForeground")
        .and_then(Rgb::parse)
        .map(|c| Rgb::readable(background, c.flatten(background)))
        .unwrap_or_else(|| Rgb::dimmed(background, foreground, 4.6));
    let sidebar_text = Rgb::readable(sidebar, pick(sidebar, foreground, &["sideBar.foreground"]));
    let sidebar_muted = Rgb::dimmed(sidebar, sidebar_text, muted_target);
    // Status colours: the theme's own, else T3 Code's standard red and
    // amber, each over a wash of itself for its surface.
    let standard_error = if dark { Rgb { r: 251., g: 65., b: 74., a: 1. } } else { Rgb { r: 251., g: 44., b: 54., a: 1. } };
    let standard_warning = if dark { Rgb { r: 255., g: 185., b: 0., a: 1. } } else { Rgb { r: 254., g: 154., b: 0., a: 1. } };
    let destructive = Rgb::readable(background, pick(background, standard_error, &["editorError.foreground", "errorForeground"]));
    let warning = Rgb::readable(background, pick(background, standard_warning, &["editorWarning.foreground"]));
    let status_wash = if dark { 0.16 } else { 0.08 };
    // The newer surfaces, from the theme where it has them and derived as
    // T3 Code derives them otherwise: lifts of the text over the surface.
    let surface_raised = pick(background, mix(background, 0.05), &["editorWidget.background", "dropdown.background"]);
    let row_hover = pick(sidebar, mix(sidebar, if dark { 0.08 } else { 0.06 }), &["list.hoverBackground"]);
    let row_active = pick(sidebar, mix(sidebar, if dark { 0.12 } else { 0.09 }), &["list.inactiveSelectionBackground"]);
    let row_selected = pick(sidebar, mix(sidebar, if dark { 0.14 } else { 0.10 }), &["list.activeSelectionBackground"]);
    let sidebar_control = mix(sidebar, if dark { 0.16 } else { 0.08 });
    let message_surface = mix(background, if dark { 0.16 } else { 0.10 });
    let message_text = Rgb::readable(message_surface, foreground);
    let code_background = pick(background, mix(background, 0.035), &["textCodeBlock.background"]);
    let name = source
        .get("displayName")
        .or_else(|| source.get("name"))
        .and_then(|n| n.as_str())
        .map(|n| n.trim().to_string())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| {
            let stem = filename.trim_end_matches(".jsonc").trim_end_matches(".json").trim_end_matches("-color-theme");
            if stem.is_empty() { "VS Code theme".into() } else { stem.into() }
        });
    let name: String = humanize_theme_name(&name).chars().take(80).collect();
    let entries: [(&str, String); 45] = [
        ("background", background.hex()),
        ("foreground", foreground.hex()),
        ("card", card.hex()),
        ("card-foreground", readable(card, &["editorWidget.foreground"])),
        ("popover", popover.hex()),
        ("popover-foreground", readable(popover, &["menu.foreground", "dropdown.foreground"])),
        ("primary", primary.hex()),
        ("primary-foreground", primary_text.hex()),
        ("create", primary.hex()),
        ("create-foreground", primary_text.hex()),
        ("secondary", secondary.hex()),
        ("secondary-foreground", readable(secondary, &["button.secondaryForeground"])),
        ("muted", card.hex()),
        ("muted-foreground", muted.hex()),
        ("placeholder", placeholder.hex()),
        ("secondary-label", muted.hex()),
        ("icon-muted", muted.hex()),
        ("accent", accent.hex()),
        ("accent-foreground", readable(accent, &["list.hoverForeground"])),
        ("destructive", destructive.hex()),
        ("error-surface", Rgb { a: status_wash, ..destructive }.flatten(background).hex()),
        ("warning", warning.hex()),
        ("warning-foreground", warning.hex()),
        ("warning-surface", Rgb { a: status_wash, ..warning }.flatten(background).hex()),
        ("ring", ring.hex()),
        ("surface-raised", surface_raised.hex()),
        ("message-surface", message_surface.hex()),
        ("message-foreground", message_text.hex()),
        ("message-action", action.hex()),
        ("message-action-foreground", action_text.hex()),
        ("message-action-hover", mix(action, 0.08).hex()),
        ("code-background", code_background.hex()),
        ("code-foreground", Rgb::readable(code_background, foreground).hex()),
        ("sidebar", sidebar.hex()),
        ("sidebar-foreground", sidebar_text.hex()),
        ("sidebar-muted-foreground", sidebar_muted.hex()),
        ("sidebar-control-surface", sidebar_control.hex()),
        ("sidebar-row-hover", row_hover.hex()),
        ("sidebar-row-active", row_active.hex()),
        ("sidebar-row-selected", row_selected.hex()),
        ("sidebar-primary", primary.hex()),
        ("sidebar-primary-foreground", primary_text.hex()),
        ("sidebar-accent", sidebar_accent.hex()),
        ("sidebar-accent-foreground", readable(sidebar_accent, &["list.inactiveSelectionForeground", "sideBar.foreground"])),
        ("sidebar-ring", ring.hex()),
    ];
    Ok(ImportedTheme {
        id: format!("imported:{}", uuid::Uuid::new_v4()),
        name,
        dark,
        colors: entries.into_iter().map(|(k, v)| (k.to_string(), v)).collect(),
    })
}

/// Files in VS Code's theme folders are JSON with comments and trailing
/// commas; take those out, minding strings.
pub fn strip_jsonc(text: &str) -> String {
    let text = text.trim_start_matches('\u{feff}');
    let bytes: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let mut in_string = false;
    while i < bytes.len() {
        let c = bytes[i];
        if in_string {
            out.push(c);
            if c == '\\' && i + 1 < bytes.len() {
                out.push(bytes[i + 1]);
                i += 2;
                continue;
            }
            if c == '"' {
                in_string = false;
            }
            i += 1;
            continue;
        }
        match c {
            '"' => {
                in_string = true;
                out.push(c);
                i += 1;
            }
            '/' if bytes.get(i + 1) == Some(&'/') => {
                while i < bytes.len() && bytes[i] != '\n' {
                    i += 1;
                }
            }
            '/' if bytes.get(i + 1) == Some(&'*') => {
                i += 2;
                while i + 1 < bytes.len() && !(bytes[i] == '*' && bytes[i + 1] == '/') {
                    i += 1;
                }
                i += 2;
            }
            ',' => {
                // A trailing comma: nothing but whitespace or comments before a closing bracket.
                let mut j = i + 1;
                loop {
                    while j < bytes.len() && bytes[j].is_whitespace() {
                        j += 1;
                    }
                    if bytes.get(j) == Some(&'/') && bytes.get(j + 1) == Some(&'/') {
                        while j < bytes.len() && bytes[j] != '\n' {
                            j += 1;
                        }
                        continue;
                    }
                    if bytes.get(j) == Some(&'/') && bytes.get(j + 1) == Some(&'*') {
                        j += 2;
                        while j + 1 < bytes.len() && !(bytes[j] == '*' && bytes[j + 1] == '/') {
                            j += 1;
                        }
                        j += 2;
                        continue;
                    }
                    break;
                }
                if !matches!(bytes.get(j), Some(']') | Some('}')) {
                    out.push(',');
                }
                i += 1;
            }
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    out
}

pub fn parse_jsonc(text: &str) -> Result<serde_json::Value, String> {
    serde_json::from_str(&strip_jsonc(text)).map_err(|_| "The theme file contains invalid JSON. Fix the file and try again. Your current theme is unchanged.".to_string())
}

/// A theme file's themes: the one it holds.
pub fn themes_from_file(text: &str, filename: &str) -> Result<ImportedTheme, String> {
    if text.len() > 1024 * 1024 {
        return Err("Theme files must be smaller than 1 MB. Export just the color theme and try again.".into());
    }
    theme_from_vscode(&parse_jsonc(text)?, filename)
}

/// The themes a VS Code extension (.vsix, a zip) contributes: its manifest
/// names them, each theme file may include another, and every one becomes
/// a theme of ours. Sizes are capped as Nimbus caps them.
pub fn themes_from_vsix(bytes: &[u8]) -> Result<Vec<ImportedTheme>, String> {
    const MAX_JSON: u64 = 1024 * 1024;
    if bytes.len() > 20 * 1024 * 1024 {
        return Err("This theme extension is larger than 20 MB. Import a theme JSON file instead.".into());
    }
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|_| "The extension archive could not be read.".to_string())?;
    if archive.len() > 2000 {
        return Err("The extension contains too many files.".into());
    }
    let mut files: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let mut expanded = 0u64;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|_| "The extension archive could not be read.".to_string())?;
        let name = entry.name().to_string();
        let lower = name.to_lowercase();
        if !name.starts_with("extension/") || !(lower.ends_with(".json") || lower.ends_with(".jsonc")) {
            continue;
        }
        expanded += entry.size();
        if entry.size() > MAX_JSON || expanded > 8 * MAX_JSON {
            return Err("The extension’s theme files exceed the import size limit.".into());
        }
        let mut text = String::new();
        std::io::Read::read_to_string(&mut entry, &mut text).map_err(|_| format!("The theme file {name} could not be read."))?;
        files.insert(name, text);
    }
    let manifest = files.get("extension/package.json").ok_or("The extension is missing its package.json manifest.")?;
    let manifest = parse_jsonc(manifest)?;
    let contributions = manifest
        .pointer("/contributes/themes")
        .and_then(|t| t.as_array())
        .filter(|t| !t.is_empty() && t.len() <= 40)
        .ok_or("This extension does not contain a supported collection of color themes.")?;
    fn resolve_path(path: &str, from: &str) -> Result<String, String> {
        if path.len() > 1024 || path.contains(['\0', ':', '\\']) || path.starts_with('/') {
            return Err("A theme contains an invalid include path.".into());
        }
        let mut segments: Vec<&str> = from.split('/').collect();
        segments.pop();
        for part in path.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    if segments.len() <= 1 {
                        return Err("A theme include points outside the extension.".into());
                    }
                    segments.pop();
                }
                p => segments.push(p),
            }
        }
        Ok(segments.join("/"))
    }
    fn colors_of(files: &std::collections::HashMap<String, String>, path: &str, chain: &mut Vec<String>) -> Result<serde_json::Map<String, serde_json::Value>, String> {
        if chain.iter().any(|c| c == path) || chain.len() >= 8 {
            return Err("A theme has circular or excessively nested includes.".into());
        }
        let source = files.get(path).ok_or_else(|| format!("The extension is missing the theme file {path}."))?;
        let theme = parse_jsonc(source)?;
        let mut merged = serde_json::Map::new();
        if let Some(include) = theme.get("include").and_then(|i| i.as_str()) {
            chain.push(path.to_string());
            merged = colors_of(files, &resolve_path(include, path)?, chain)?;
        }
        if let Some(own) = theme.get("colors").and_then(|c| c.as_object()) {
            for (k, v) in own {
                merged.insert(k.clone(), v.clone());
            }
        }
        Ok(merged)
    }
    let mut themes = Vec::new();
    for contribution in contributions {
        let rel = contribution.get("path").and_then(|p| p.as_str()).ok_or("This extension does not contain a supported collection of color themes.")?;
        let path = resolve_path(rel, "extension/package.json")?;
        let label = contribution.get("label").and_then(|l| l.as_str()).unwrap_or("");
        let kind = match contribution.get("uiTheme").and_then(|u| u.as_str()) {
            Some("vs") => "light",
            Some("vs-dark") => "dark",
            Some(other) => other,
            None => "",
        };
        let colors = colors_of(&files, &path, &mut Vec::new())?;
        let source = serde_json::json!({ "name": label, "type": kind, "colors": colors });
        let filename = path.rsplit('/').next().unwrap_or(&path);
        let theme = theme_from_vscode(&source, filename).map_err(|e| format!("{}: {e}", if label.is_empty() { rel } else { label }))?;
        themes.push(theme);
    }
    Ok(themes)
}

/// `#rrggbb` as a colour.
pub fn hex_color(hex: &str) -> Option<Hsla> {
    let v = u32::from_str_radix(hex.trim().trim_start_matches('#'), 16).ok()?;
    Some(rgb(v).into())
}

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

/// Corner sizes by what is rounded, one set for the app: a thing's corner
/// follows its height (about three tenths of it), so a row is rounder than
/// the button in it and a box never sharper than what stands in it.
pub mod corner {
    /// A keycap or a mark.
    pub const MARK: f32 = 4.;
    /// A small control, 24 to 28 high.
    pub const SMALL: f32 = 8.;
    /// A control or a one-line row, 30 to 36 high.
    pub const CONTROL: f32 = 10.;
    /// A two-line row, 40 to 52 high.
    pub const ROW: f32 = 12.;
}

/// `top` laid over `base` at `alpha`, flattened.
pub fn mix(base: Hsla, top: Hsla, alpha: f32) -> Hsla {
    let (b, t) = (base.to_rgb(), top.to_rgb());
    gpui::Rgba { r: b.r + (t.r - b.r) * alpha, g: b.g + (t.g - b.g) * alpha, b: b.b + (t.b - b.b) * alpha, a: 1.0 }.into()
}

#[derive(Clone, Copy)]
pub struct Theme {
    pub is_dark: bool,
    /// How solid the frosted glass (menus, dialogs, the composer) is, 0.4
    /// to 1 (Settings > Appearance > Glass opacity).
    pub glass_opacity: f32,
    pub canvas: Hsla,
    pub sidebar: Hsla,
    /// A chosen item in a list (T3 Code's `sidebar-accent`).
    pub sidebar_item_background: Hsla,
    /// The sidebar's rows, as T3 Code tells them apart: under the pointer
    /// and the open one.
    pub sidebar_row_hover: Hsla,
    pub sidebar_row_active: Hsla,
    /// The sidebar's own text tones, which a palette can set apart from the
    /// canvas's.
    pub sidebar_text: Hsla,
    pub sidebar_text_muted: Hsla,
    /// Cards and incoming bubbles (T3 Code's `card`).
    pub raised: Hsla,
    /// Our own bubbles and their text (T3 Code's message surface).
    pub message: Hsla,
    pub message_text: Hsla,
    /// The send button (T3 Code's message action, an off-accent hue).
    pub action: Hsla,
    pub on_action: Hsla,
    /// The composer box (T3 Code's raised surface).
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
    /// Code blocks: their own surface and text.
    pub code_bg: Hsla,
    pub code_text: Hsla,


    pub warning: Hsla,
    pub success: Hsla,
    pub favorite: Hsla,
    pub danger: Hsla,
    pub danger_soft: Hsla,
}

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

/// The most a small floating thing's glass blurs what is behind it (see
/// [`Theme::glass_chip`]).
const CHIP_BLUR: f32 = 3.;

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
}

impl Glass {
    /// The shadow under the glass (a default deep one when the theme names
    /// none), and the highlight along its top edge inside when it has one.
    pub fn shadows(&self) -> Vec<gpui::BoxShadow> {
        let mut shadows = vec![self.shadow.clone().unwrap_or(gpui::BoxShadow {
            color: gpui::black().opacity(0.5),
            offset: gpui::point(gpui::px(0.), gpui::px(12.)),
            blur_radius: gpui::px(32.),
            spread_radius: gpui::px(-14.),
            inset: false,
        })];
        if let Some(highlight) = self.highlight {
            shadows.push(gpui::BoxShadow {
                color: highlight,
                offset: gpui::point(gpui::px(0.), gpui::px(1.)),
                blur_radius: gpui::px(0.),
                spread_radius: gpui::px(0.),
                inset: true,
            });
        }
        shadows
    }
}

impl Theme {
    /// The blur and saturation behind every glass: T3 Code's `--glass-blur`
    /// and `--glass-saturation`, stronger blur and gentler saturation in
    /// the dark.
    fn frost<E: gpui::Styled>(&self, el: E) -> E {
        el.backdrop_blur(gpui::px(if self.is_dark { 16. } else { 12. }))
            .backdrop_matrix(saturate(if self.is_dark { 1.08 } else { 1.14 }))
    }

    /// Links in text: the accent lifted toward the text's side, so a long
    /// linked passage reads as comfortably as the text around it (the
    /// bare accent is too dark to read at length on the dark canvas).
    pub fn link(&self) -> Hsla {
        if self.is_dark { mix(self.accent, gpui::white(), 0.42) } else { mix(self.accent, gpui::black(), 0.15) }
    }

    /// The words of a chip of `kind`, T3 Code's way (its
    /// `contextChipVariables`): a chip has no box, and its words are its
    /// kind's accent with the lightness moved until it reads at 5:1 on
    /// every surface a chip stands on.
    pub fn chip(&self, kind: ChipKind) -> Hsla {
        chip::solve(kind.accent(), &self.chip_surfaces())
    }

    /// A person tagged, in the box a message is written in and in the
    /// message sent.
    pub fn mention(&self) -> Hsla {
        self.chip(ChipKind::Mention)
    }

    /// Whether our own bubble is the opposite shade of the canvas (a dark
    /// bubble on a light theme). No one colour could be shared with the
    /// canvas then, so the bubble is left out of a chip's surfaces and a
    /// chip in it is drawn in the bubble's own text colour
    /// (`AppRoot::body_html`), as T3 Code draws one there.
    pub fn message_is_other_shade(&self) -> bool {
        let canvas = chip::srgb(self.canvas);
        chip::is_dark(chip::over(canvas, self.message)) != chip::is_dark(canvas)
    }

    /// The surfaces a chip stands on, each as it is painted over the
    /// canvas: the canvas, the composer, a card, and our own bubble where
    /// it is the canvas's shade.
    fn chip_surfaces(&self) -> Vec<[f64; 3]> {
        let canvas = chip::srgb(self.canvas);
        let mut surfaces = vec![canvas, chip::over(canvas, self.composer), chip::over(canvas, self.raised)];
        if !self.message_is_other_shade() {
            surfaces.push(chip::over(canvas, self.message));
        }
        surfaces
    }

    /// The colour of the user's own calendar on its events: the accent
    /// taken half of the way to the quietest text's grey, so that the
    /// accent itself is left to today, the time now and what is pressed.
    pub fn calendar_own(&self) -> Hsla {
        mix(self.accent, self.text_tertiary, 0.5)
    }

    /// The frosted glass the composer is made of (T3 Code's composer's):
    /// its surface at the glass opacity, in the dark a little lighter than
    /// the canvas with a hair of light along its top edge, in the light the
    /// card colour under a soft shadow; a faint outline either way; and
    /// what is under it blurred and saturated (gpui's effect layers,
    /// vendored as zed-effect-layers.patch). Menus, pickers and cards float
    /// on the same glass (`glass`).
    pub fn glass_surface(&self) -> Glass {
        if self.is_dark {
            let mut surface = mix(self.canvas, gpui::white(), 0.04);
            surface.a = self.glass_opacity;
            Glass {
                surface,
                outline: gpui::white().opacity(0.05),
                highlight: Some(gpui::white().opacity(0.03)),
                shadow: None,
                blur: 16.,
                saturation: 1.08,
            }
        } else {
            let mut surface = self.composer;
            surface.a = self.glass_opacity;
            Glass {
                surface,
                outline: gpui::black().opacity(0.08),
                highlight: None,
                blur: 12.,
                saturation: 1.14,
                shadow: Some(gpui::BoxShadow {
                    color: gpui::black().opacity(0.4),
                    offset: gpui::point(gpui::px(0.), gpui::px(12.)),
                    blur_radius: gpui::px(28.),
                    spread_radius: gpui::px(-18.),
                    inset: false,
                }),
            }
        }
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

    /// The glass of a small thing floating over what is read (a message's
    /// hover bar, the jump to the latest, the pinned day, a link's
    /// address): `glass` with a light frost. The full blur is wider than
    /// such a thing is tall, and smeared the words behind it into an even
    /// grey: at any opacity it looked solid (2026-11-30). With this the
    /// words show through as blurred shapes, as much as the opacity set
    /// in Settings lets them.
    pub fn glass_chip<E: gpui::Styled>(&self, el: E) -> E {
        let glass = self.glass_surface();
        el.bg(glass.surface)
            .border_1()
            .border_color(glass.outline)
            .backdrop_blur(gpui::px(glass.blur.min(CHIP_BLUR)))
            .backdrop_matrix(saturate(glass.saturation))
            .shadow(glass.shadows())
    }

    /// The glass a dialog (and the command palette) sits on (T3 Code's
    /// dialog glass): the canvas at the glass opacity, frosted, with its
    /// own outline and a deep shadow (in the dark, a hair of light along
    /// the top edge inside as well).
    pub fn glass_dialog<E: gpui::Styled>(&self, el: E) -> E {
        let mut shadows = vec![gpui::BoxShadow {
            color: gpui::black().opacity(if self.is_dark { 0.9 } else { 0.65 }),
            offset: gpui::point(gpui::px(0.), gpui::px(24.)),
            blur_radius: gpui::px(if self.is_dark { 72. } else { 64. }),
            spread_radius: gpui::px(if self.is_dark { -20. } else { -24. }),
            inset: false,
        }];
        if self.is_dark {
            shadows.push(gpui::BoxShadow {
                color: gpui::white().opacity(0.04),
                offset: gpui::point(gpui::px(0.), gpui::px(1.)),
                blur_radius: gpui::px(0.),
                spread_radius: gpui::px(0.),
                inset: true,
            });
        }
        let outline = if self.is_dark { gpui::white().opacity(0.08) } else { Hsla { a: 0.10, ..self.text } };
        self.frost(el.bg(Hsla { a: self.glass_opacity, ..self.canvas }).border_1().border_color(outline).shadow(shadows))
    }

    /// What a dialog dims the window with (T3 Code's dialog backdrop): the
    /// canvas at 60 % (64 % in the dark) with a light blur behind it.
    pub fn glass_backdrop<E: gpui::Styled>(&self, el: E) -> E {
        el.bg(Hsla { a: if self.is_dark { 0.64 } else { 0.60 }, ..self.canvas }).backdrop_blur(gpui::px(4.))
    }

    /// T3 Code's contrast setting: below 100 % each text tone is mixed
    /// toward the surface it sits on (the canvas, the sidebar, our bubble,
    /// the code block) and the borders fade; above it the text is pushed
    /// toward white (dark) or black (light) and the borders take a quarter
    /// of that, toward the text as it was.
    pub fn with_look(mut self, look: Look) -> Self {
        self.glass_opacity = glass_opacity(look, solid_glass());
        let contrast = look.contrast.clamp(50, 200);
        if contrast == 100 {
            return self;
        }
        let base = f32::from(contrast.min(100)) / 100.;
        let boost = f32::from(contrast.saturating_sub(100)) / 100.;
        let target = if self.is_dark { gpui::white() } else { gpui::black() };
        let text = |c: Hsla, surface: Hsla| {
            let eased = if base < 1. { mix(surface, c, base) } else { c };
            if boost > 0. { mix(eased, target, boost) } else { eased }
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
        let border = |b: Hsla, toward: Hsla| {
            let mut out = b;
            out.a *= base;
            if boost > 0. {
                let mixed = mix(b, toward, boost / 4.);
                out = Hsla { a: out.a, ..mixed };
            }
            out
        };
        self.border = border(self.border, foreground);
        self.border_strong = border(self.border_strong, foreground);
        self.sidebar_border = border(self.sidebar_border, sidebar_foreground);
        self
    }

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
            glass_opacity: 0.8,
            // Nearer black than charcoal, as T3 Code's dark is, so text and
            // the raised surfaces stand off it.
            canvas: rgb(0x151515).into(),
            sidebar: if cfg!(target_os = "macos") {
                transparent_black()
            } else {
                rgb(0x121212).into()
            },
            sidebar_item_background: hsla(0.0, 0.0, 0.941, 0.06),
            sidebar_row_hover: hsla(0.0, 0.0, 0.941, 0.06),
            sidebar_row_active: hsla(0.0, 0.0, 0.941, 0.10),
            sidebar_text: rgb(0xEDEDED).into(),
            sidebar_text_muted: rgb(0x969696).into(),
            raised: rgb(0x222222).into(),
            // Our own bubbles, faintly in the accent, apart from everyone
            // else's grey.
            message: rgb(0x2C2D3C).into(),
            message_text: rgb(0xEDEDED).into(),
            action: rgb(0x7F85F5).into(),
            on_action: rgb(0xFFFFFF).into(),
            composer: rgb(0x1E1E1E).into(),
            inset: rgb(0x101010).into(),
            overlay: hsla(220.0 / 360.0, 0.10, 0.90, 0.05),
            overlay_strong: hsla(220.0 / 360.0, 0.10, 0.90, 0.09),

            border: t3_borders(true).0,
            border_strong: t3_borders(true).1,
            sidebar_border: t3_borders(true).0,

            text: rgb(0xEDEDED).into(),
            text_secondary: rgb(0xB0B0B0).into(),
            text_tertiary: rgb(0x969696).into(),
            text_ghost: rgb(0x6E6E6E).into(),

            accent: rgb(0x7F85F5).into(),

            selection: hsla(211.0 / 360.0, 1.0, 0.50, 0.55),
            code_bg: rgb(0x1F1F1F).into(),
            code_text: rgb(0xEDEDED).into(),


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
            glass_opacity: 0.8,
            canvas: rgb(0xF6F5F6).into(),
            sidebar: if cfg!(target_os = "macos") {
                transparent_black()
            } else {
                rgb(0xF3F3F3).into()
            },
            sidebar_item_background: hsla(0.0, 0.0, 0.078, 0.06),
            sidebar_row_hover: hsla(0.0, 0.0, 0.078, 0.06),
            sidebar_row_active: hsla(0.0, 0.0, 0.078, 0.09),
            sidebar_text: rgb(0x242424).into(),
            sidebar_text_muted: rgb(0x858585).into(),
            raised: rgb(0xECECEC).into(),
            message: rgb(0xECECEC).into(),
            message_text: rgb(0x242424).into(),
            action: rgb(0x5B5FC7).into(),
            on_action: rgb(0xFFFFFF).into(),
            composer: rgb(0xFFFFFF).into(),
            inset: rgb(0xE6E6E6).into(),
            overlay: hsla(220.0 / 360.0, 0.10, 0.12, 0.05),
            overlay_strong: hsla(220.0 / 360.0, 0.10, 0.12, 0.09),

            border: t3_borders(false).0,
            border_strong: t3_borders(false).1,
            sidebar_border: t3_borders(false).0,

            text: rgb(0x242424).into(),
            text_secondary: rgb(0x666666).into(),
            text_tertiary: rgb(0x858585).into(),
            text_ghost: rgb(0xA4A4A4).into(),

            accent: rgb(0x5B5FC7).into(),

            selection: hsla(211.0 / 360.0, 1.0, 0.50, 0.35),
            code_bg: rgb(0xEDEDED).into(),
            code_text: rgb(0x242424).into(),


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
    /// its sidebar the sidebar, its card the raised surfaces, its popover
    /// the floating ones, its primary the accent, and its newer roles
    /// (message surface, code surface, the sidebar's three row states and
    /// its own text) where the palette carries them, each falling back to
    /// the older token it grew out of; the translucent tones come from its
    /// foreground over its background at the strengths our own palettes use.
    pub fn from_palette(c: &PaletteColors, dark: bool) -> Self {
        let base = if dark { Self::dark() } else { Self::light() };
        let color = |key: &str, fallback: Hsla| c.get(key).and_then(|h| hex_color(h)).unwrap_or(fallback);
        let background = color("background", base.canvas);
        let foreground = color("foreground", base.text);
        // A card a clear step off the canvas: a palette whose card all but
        // matches its background (a tinted dark one) lets bubbles, posts
        // and the canvas run together.
        let card = {
            let card = color("card", base.raised);
            let lift = if dark { card.l - background.l } else { background.l - card.l };
            if dark && lift < 0.04 { mix(background, foreground, 0.045) } else { card }
        };
        let primary = color("primary", base.accent);
        let sidebar = color("sidebar", base.sidebar);
        let sidebar_accent = color("sidebar-accent", base.sidebar_item_background);
        let destructive = color("destructive", base.danger);
        // Metadata (times, previews, counts) one step under the text, and
        // the faintest tone still legible (T3 Code's contrast tokens).
        let text_tertiary = mix(background, foreground, 0.68);
        let wash = |alpha: f32| Hsla { a: alpha, ..foreground };
        Self {
            is_dark: dark,
            glass_opacity: 0.8,
            canvas: background,
            sidebar,
            sidebar_item_background: sidebar_accent,
            sidebar_row_hover: color("sidebar-row-hover", sidebar_accent),
            // The selected row a clear step above a hover's wash, unless the
            // palette names its own.
            sidebar_row_active: color("sidebar-row-active", wash(0.10)),
            sidebar_text: color("sidebar-foreground", foreground),
            sidebar_text_muted: color("sidebar-muted-foreground", text_tertiary),
            raised: card,
            // Your own bubble, the only one in a transcript (others' words
            // sit on the canvas): the palette's message surface where that
            // is a clear step off its background, else a neutral lift of
            // the canvas, so a long message isn't a block of the accent.
            message: {
                let surface = color("message-surface", card);
                let lift = if dark { surface.l - background.l } else { background.l - surface.l };
                if lift < 0.06 { mix(background, foreground, if dark { 0.08 } else { 0.055 }) } else { surface }
            },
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
            text_ghost: mix(background, foreground, 0.45),
            accent: primary,
            selection: Hsla { a: 0.45, ..color("ring", primary) },
            code_bg: color("code-background", mix(background, card, 0.9)),
            code_text: color("code-foreground", foreground),
            warning: color("warning", base.warning),
            success: base.success,
            favorite: base.favorite,
            danger: destructive,
            danger_soft: color("error-surface", Hsla { a: 0.10, ..destructive }),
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

/// Glass is drawn solid, whatever the setting: see [`set_solid_glass`].
static SOLID_GLASS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Draw glass solid from the next [`set_preference`] on (or as set
/// again). For a window that draws on the processor: the effect layers
/// need a frame they can copy from, which the GL it draws through
/// doesn't give, so nothing behind glass is blurred, and through glass at
/// its set opacity the messages under the composer and a menu showed
/// sharp, over its own text.
pub fn set_solid_glass(on: bool) {
    SOLID_GLASS.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Whether glass is drawn solid whatever the setting ([`set_solid_glass`]).
pub fn solid_glass() -> bool {
    SOLID_GLASS.load(std::sync::atomic::Ordering::Relaxed)
}

/// How opaque glass is: the look's setting, or solid where nothing
/// behind it can be blurred.
fn glass_opacity(look: Look, solid: bool) -> f32 {
    if solid {
        1.
    } else {
        f32::from(look.glass_opacity.clamp(40, 100)) / 100.
    }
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

    #[test]
    fn glass_is_solid_where_nothing_behind_it_can_be_blurred() {
        let look = Look { contrast: 100, glass_opacity: 60 };
        assert_eq!(glass_opacity(look, false), 0.6);
        assert_eq!(glass_opacity(Look { glass_opacity: 10, ..look }, false), 0.4);
        assert_eq!(glass_opacity(look, true), 1.);
    }

    #[test]
    fn vscode_themes_read_as_t3_code_maps_them() {
        let text = r##"{
            // A comment, and a trailing comma below.
            "name": "Night", "type": "dark",
            "colors": { "editor.background": "#1e1e2e", "editor.foreground": "#cdd6f4", "button.background": "#89b4fa", "sideBar.background": "#181825", },
        }"##;
        let theme = themes_from_file(text, "night-color-theme.json").expect("reads");
        assert_eq!(theme.name, "Night");
        assert!(theme.dark);
        assert_eq!(theme.colors["background"], "#1e1e2e");
        assert_eq!(theme.colors["primary"], "#89b4fa");
        assert_eq!(theme.colors["sidebar"], "#181825");
        // The primary's text darkens until it reads on the light accent,
        // keeping a tint rather than snapping to black.
        let contrast = |a: &str, b: &str| Rgb::parse(&serde_json::Value::from(a)).unwrap().contrast(Rgb::parse(&serde_json::Value::from(b)).unwrap());
        assert!(contrast(&theme.colors["primary-foreground"], "#89b4fa") >= 4.5);
        assert_ne!(theme.colors["primary-foreground"], "#000000");
        // Muted text is solved dimmer than the text when the theme names none.
        assert_ne!(theme.colors["muted-foreground"], theme.colors["foreground"]);
        assert!(contrast(&theme.colors["muted-foreground"], "#1e1e2e") >= 4.5);
        // The newer surfaces are derived for the sidebar's rows and the messages.
        assert!(theme.colors.contains_key("sidebar-row-hover") && theme.colors.contains_key("message-surface") && theme.colors.contains_key("code-background"));
        // Without a type, the background decides.
        let light = themes_from_file(r##"{"colors":{"editor.background":"#fafafa"}}"##, "day.json").expect("reads");
        assert!(!light.dark);
        assert_eq!(light.name, "day");
        assert!(themes_from_file(r#"{"colors":{}}"#, "x.json").is_err());
        assert!(themes_from_file(r##"{"include":"./base.json","colors":{"editor.background":"#000"}}"##, "x.json").is_err());
    }

    /// As T3 Code reads them: the focus ring is the accent ahead of the
    /// button, `type` reads regardless of case, a slug of a name becomes
    /// words, and a P3 colour is brought to sRGB.
    #[test]
    fn vscode_import_follows_t3_codes_choices() {
        let text = r##"{
            "name": "pierre-dark-soft", "type": "Dark",
            "colors": { "editor.background": "color(display-p3 0.1 0.1 0.12)", "focusBorder": "#ff0000", "button.background": "#00ff00" }
        }"##;
        let theme = themes_from_file(text, "x.json").expect("reads");
        assert!(theme.dark);
        assert_eq!(theme.name, "Pierre Dark Soft");
        assert_eq!(theme.colors["primary"], "#ff0000");
        assert_eq!(theme.colors["message-action"], "#00ff00");
        let bg = &theme.colors["background"];
        assert!(bg.starts_with('#') && bg != "#000000", "{bg}");
        assert_eq!(Rgb::parse(&serde_json::Value::from("color(srgb 1 0.5 0 / 50%)")).map(|c| (c.hex(), c.a)), Some(("#ff8000".to_string(), 0.5)));
        assert_eq!(humanize_theme_name("Night Owl"), "Night Owl");
        assert_eq!(humanize_theme_name("catppuccin_mocha"), "Catppuccin Mocha");
    }

    #[test]
    fn imported_themes_resolve_by_id_and_appearance() {
        set_imported_themes(vec![ImportedTheme { id: "imported:1".into(), name: "N".into(), dark: true, colors: [("background".to_string(), "#101010".to_string()), ("primary".to_string(), "#ff0000".to_string())].into_iter().collect() }]);
        assert_eq!(theme_for(Some("imported:1"), true).canvas, hex_color("#101010").unwrap());
        assert!(!theme_for(Some("imported:1"), false).is_dark);
        set_imported_themes(Vec::new());
    }

    // T3 Code's own checks of its chip colours ("context chip colors" in
    // its `themePalette.test.ts`), on our themes, which are its palettes.

    /// Our own two themes and every built-in palette, light and dark.
    fn every_theme() -> Vec<(String, Theme)> {
        let mut themes: Vec<(String, Theme)> = vec![("own dark".into(), Theme::dark()), ("own light".into(), Theme::light())];
        for palette in built_in_palettes() {
            for dark in [true, false] {
                themes.push((palette.theme_id(dark), Theme::from_palette(palette.colors(dark), dark)));
            }
        }
        themes
    }

    fn solved(theme: &Theme, accent: chip::Oklch) -> [f64; 3] {
        chip::srgb(chip::solve(accent, &theme.chip_surfaces()))
    }

    #[test]
    fn chips_choose_readable_lightness_when_the_text_is_medium_gray() {
        for (surface, minimum) in [(0xffffff, 5.), (0x777777, 4.5)] {
            let surface: Hsla = rgb(surface).into();
            let gray: Hsla = rgb(0x767676).into();
            let theme = Theme { canvas: surface, composer: surface, raised: surface, message: surface, text: gray, message_text: gray, ..Theme::light() };
            for (kind, accent) in chip::ACCENTS {
                let reads = chip::contrast(solved(&theme, accent), chip::srgb(surface));
                assert!(reads >= minimum, "{kind} reads at {reads:.2}:1 on {surface:?}");
            }
        }
    }

    #[test]
    fn chips_read_on_every_surface_of_every_built_in_theme_and_keep_each_hue() {
        let themes = every_theme();
        assert!(themes.len() > 8, "the built-in palettes are tried: {}", themes.len());
        for (name, theme) in themes {
            assert!(!theme.message_is_other_shade(), "{name}: its own bubble is the canvas's shade");
            let canvas = chip::srgb(theme.canvas);
            for (kind, accent) in chip::ACCENTS {
                let words = solved(&theme, accent);
                for (surface, on) in [(theme.canvas, "canvas"), (theme.composer, "composer"), (theme.raised, "card"), (theme.message, "own bubble")] {
                    let reads = chip::contrast(words, chip::over(canvas, surface));
                    assert!(reads >= 5., "{name}: a {kind} chip reads at {reads:.3}:1 on the {on}");
                }
                let now = chip::oklch_of(words);
                if now.c > 0.04 {
                    let drift = ((now.h - accent.h + 540.) % 360. - 180.).abs();
                    assert!(drift < 4., "{name}: a {kind} chip's hue moved {drift:.1} degrees");
                }
            }
        }
    }

    #[test]
    fn a_bubble_with_opposite_shade_text_is_left_out_of_the_shared_solve() {
        let theme = Theme { message: rgb(0x1b4ed8).into(), message_text: gpui::white(), ..Theme::light() };
        assert!(theme.message_is_other_shade());
        let canvas = chip::srgb(theme.canvas);
        for (kind, accent) in chip::ACCENTS {
            let reads = chip::contrast(solved(&theme, accent), canvas);
            assert!(reads >= 5., "a {kind} chip reads at {reads:.2}:1 on the canvas");
        }
        let (_, file) = chip::ACCENTS[2];
        assert!(chip::oklch_of(solved(&theme, file)).c > 0.08, "a file chip keeps its colour");
        // The bubble no longer holds the colour back: with it counted, no
        // colour reaches 5:1 on both it and the canvas.
        let with_bubble = chip::srgb(chip::solve(ChipKind::Mention.accent(), &[canvas, chip::srgb(theme.message)]));
        assert!(chip::contrast(with_bubble, canvas).min(chip::contrast(with_bubble, chip::srgb(theme.message))) < 5.);
    }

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
