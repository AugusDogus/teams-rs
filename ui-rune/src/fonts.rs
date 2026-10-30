//! The fonts: OpenCode's Inter and IBM Plex Mono (`rune_theme_opencode::
//! FONTS`, as hokum and deadbolt register them), with the UI font and the
//! code font chosen in the settings (the GPUI app's `ui_font` and
//! `mono_font` in the prefs.json both apps share) in front of them when
//! they are installed, and Noto Color Emoji after each. rune takes an
//! app's fonts as bytes, so a chosen family's files are read once and
//! kept for the life of the process; a font changed in the settings shows
//! on the next start. A family with no files fontconfig can find draws in
//! the default behind it.

use std::sync::OnceLock;

/// The most files of one family read (a family with every width and
/// weight as files of its own has a few dozen).
const MOST_FILES: usize = 40;
/// A file larger than this isn't read (a CJK collection, not a UI font).
const LARGEST: u64 = 32 * 1024 * 1024;
/// The UI's and code's fonts when none is chosen: OpenCode's.
pub const DEFAULT_UI: &str = rune_theme_opencode::FAMILIES.0;
pub const DEFAULT_MONO: &str = rune_theme_opencode::FAMILIES.1;

/// What the settings chose (prefs.json's `ui_font` and `mono_font`);
/// `None` or empty is the default.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Chosen {
    pub ui: Option<String>,
    pub mono: Option<String>,
}

impl Chosen {
    /// The choices `prefs` holds.
    pub fn of(prefs: &crate::prefs::Prefs) -> Chosen {
        Chosen { ui: prefs.ui_font.clone(), mono: prefs.mono_font.clone() }
    }

    /// The UI family chosen, if any.
    pub fn ui_family(&self) -> Option<&str> {
        self.ui.as_deref().map(str::trim).filter(|f| !f.is_empty())
    }

    /// The code family chosen, if any.
    pub fn mono_family(&self) -> Option<&str> {
        self.mono.as_deref().map(str::trim).filter(|f| !f.is_empty())
    }
}

/// The font files and the sans and mono family lists for `AppSpec`.
pub struct UiFont {
    pub files: &'static [&'static [u8]],
    pub families: (&'static str, &'static str),
}

/// The fonts, found once for the process: the first call's choice holds.
pub fn ui_font(chosen: &Chosen) -> &'static UiFont {
    static FONT: OnceLock<UiFont> = OnceLock::new();
    FONT.get_or_init(|| find(chosen, family_files))
}

/// The family list for a chosen family found in `files`: it, then the
/// default, then the colour emoji, which rune's own fallbacks put after
/// DejaVu Sans (bare emoji such as 😂 or ☕ would draw in monochrome).
/// The files read for it go to `paths`.
fn families(chosen: Option<&str>, default: &str, what: &str, files: fn(&str) -> Option<Vec<String>>, paths: &mut Vec<String>) -> String {
    let found = chosen.filter(|family| match files(family) {
        Some(more) => {
            paths.extend(more);
            true
        }
        None => {
            log::info!("{what} font: {family}, chosen in the settings, isn't installed; drawing with {default}");
            false
        }
    });
    match found {
        Some(family) => format!("{family}, {default}, Noto Color Emoji"),
        None => format!("{default}, Noto Color Emoji"),
    }
}

fn find(chosen: &Chosen, files: fn(&str) -> Option<Vec<String>>) -> UiFont {
    let mut paths = Vec::new();
    let sans = families(chosen.ui_family(), DEFAULT_UI, "ui", files, &mut paths);
    let mono = families(chosen.mono_family(), DEFAULT_MONO, "code", files, &mut paths);
    paths.sort();
    paths.dedup();
    let mut read: Vec<&'static [u8]> = rune_theme_opencode::FONTS.to_vec();
    read.extend(paths.iter().filter_map(|p| match std::fs::read(p) {
        Ok(bytes) => Some(&*Box::leak(bytes.into_boxed_slice())),
        Err(e) => {
            log::warn!("font: {p} unread: {e}");
            None
        }
    }));
    log::info!("fonts: {sans}; code: {mono} ({} files)", read.len());
    UiFont { files: Box::leak(read.into_boxed_slice()), families: (Box::leak(sans.into_boxed_str()), Box::leak(mono.into_boxed_str())) }
}

/// The font families fontconfig lists, sorted without regard to case, for
/// the settings' typography pickers (the GPUI app's `installed_fonts`);
/// none without fontconfig.
pub fn installed_families() -> Vec<String> {
    let Ok(out) = std::process::Command::new("fc-list").args([":", "family"]).output() else {
        log::info!("fonts: fc-list didn't run, so the typography pickers list no fonts");
        return Vec::new();
    };
    // A line names a family and, after commas, its other names.
    let mut names: Vec<String> = String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| l.split(',').next()).map(|f| f.trim().to_owned()).filter(|f| !f.is_empty()).collect();
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup();
    names
}

/// The readable files of the installed family `family` (at most
/// [`MOST_FILES`], none over [`LARGEST`]); `None` when it has none.
fn family_files(family: &str) -> Option<Vec<String>> {
    let out = std::process::Command::new("fc-list").args([pattern(family).as_str(), "file"]).output().ok()?;
    let mut paths: Vec<String> = String::from_utf8(out.stdout)
        .ok()?
        .lines()
        .filter_map(|line| line.trim().strip_suffix(':').map(str::to_owned))
        .collect();
    paths.sort();
    paths.dedup();
    let paths: Vec<String> = paths.into_iter().take(MOST_FILES).filter(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() <= LARGEST)).collect();
    (!paths.is_empty()).then_some(paths)
}

/// A fontconfig pattern naming the family `family` alone, its pattern
/// characters escaped.
fn pattern(family: &str) -> String {
    let mut out = String::from(":family=");
    for c in family.chars() {
        if matches!(c, '\\' | '-' | ':' | ',' | '=') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chosen_font_comes_first_else_opencodes() {
        assert_eq!((Chosen::default().ui_family(), Chosen::default().mono_family()), (None, None));
        assert_eq!(Chosen { mono: Some("  ".into()), ..Chosen::default() }.mono_family(), None);
        assert_eq!(Chosen { mono: Some("Fixture Mono".into()), ..Chosen::default() }.mono_family(), Some("Fixture Mono"));
        let prefs: crate::prefs::Prefs = serde_json::from_str(r#"{"ui_font":"Fixture Sans","mono_font":"Fixture Mono"}"#).unwrap_or_default();
        assert_eq!(Chosen::of(&prefs), Chosen { ui: Some("Fixture Sans".into()), mono: Some("Fixture Mono".into()) });
        // Installed, a chosen family goes in front of the default and the
        // colour emoji; not installed, the default stands alone.
        let only_fixture_sans = |family: &str| (family == "Fixture Sans").then(Vec::new);
        let found = find(&Chosen::of(&prefs), only_fixture_sans);
        assert_eq!(found.families, ("Fixture Sans, Inter, Noto Color Emoji", "IBM Plex Mono, Noto Color Emoji"));
        assert_eq!(found.files.len(), rune_theme_opencode::FONTS.len(), "OpenCode's three faces, and the fixture's none");
        let none = find(&Chosen::default(), |_| None);
        assert_eq!(none.families, ("Inter, Noto Color Emoji", "IBM Plex Mono, Noto Color Emoji"));
    }

    #[test]
    fn a_family_is_named_alone_with_its_pattern_characters_escaped() {
        assert_eq!(pattern("DejaVu Sans Mono"), ":family=DejaVu Sans Mono");
        assert_eq!(pattern("Fira Code:Retina, x-1"), ":family=Fira Code\\:Retina\\, x\\-1");
    }
}
