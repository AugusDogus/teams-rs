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
