//! VS Code colour themes read in, as T3 Code and Nimbus read them: a
//! theme file (JSON with comments) or an extension's archive (.vsix) from
//! Open VSX becomes [`ImportedTheme`]s, each one appearance's colours in
//! the palette's terms. Pure: the file's text or the archive's bytes in,
//! the themes or a message saying what to do out.

use super::ImportedTheme;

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

#[cfg(test)]
mod tests {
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
}
