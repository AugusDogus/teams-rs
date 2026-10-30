//! The fonts the GPUI app draws with (`src/theme.rs`, `set_ui_font`,
//! `resolve_ui_font`, `set_mono_font`): the UI font chosen in its settings
//! when it is installed, else fontconfig's `sans-serif`; code in the
//! monospace font chosen there, else DejaVu Sans Mono (its Linux default).
//! rune takes an app's fonts as bytes, so each family's files are read
//! once and kept for the life of the process; a font changed in the
//! settings or the system's shows on the next start. With no fontconfig,
//! or none of the UI font's files readable, rune's own Inter stays, and
//! code takes the system's monospace.

use std::sync::OnceLock;

/// The most files of one family read (a family with every width and
/// weight as files of its own has a few dozen).
const MOST_FILES: usize = 40;
/// A file larger than this isn't read (a CJK collection, not a UI font).
const LARGEST: u64 = 32 * 1024 * 1024;
/// Code's font when none is chosen: the GPUI app's on Linux.
pub const DEFAULT_MONO: &str = "DejaVu Sans Mono";

/// What the GPUI app's settings chose (prefs.json's `ui_font` and
/// `mono_font`); `None` or empty is its default.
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

    /// The family code is drawn in.
    pub fn mono_family(&self) -> &str {
        self.mono.as_deref().filter(|f| !f.trim().is_empty()).unwrap_or(DEFAULT_MONO)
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
    FONT.get_or_init(|| find(chosen))
}

fn find(chosen: &Chosen) -> UiFont {
    let picked = chosen.ui.as_deref().map(str::trim).filter(|f| !f.is_empty());
    let ui = picked
        .and_then(|family| {
            let files = family_files(family);
            if files.is_none() {
                log::info!("ui font: {family}, chosen in the settings, isn't installed; drawing with the system's");
            }
            Some((family.to_owned(), files?))
        })
        .or_else(system_sans);
    let Some((family, mut paths)) = ui else {
        log::info!("ui font: fontconfig named no readable sans-serif; drawing with Inter, code in the system's monospace");
        return UiFont { files: &[], families: crate::FAMILIES };
    };
    let mono = chosen.mono_family();
    let mono_list = match family_files(mono) {
        Some(more) => {
            paths.extend(more);
            format!("{mono}, Noto Color Emoji")
        }
        None => {
            log::info!("code font: {mono} isn't installed; drawing code in the system's monospace");
            crate::FAMILIES.1.to_owned()
        }
    };
    paths.sort();
    paths.dedup();
    let files: Vec<&'static [u8]> = paths
        .iter()
        .filter_map(|p| match std::fs::read(p) {
            Ok(bytes) => Some(&*Box::leak(bytes.into_boxed_slice())),
            Err(e) => {
                log::warn!("font: {p} unread: {e}");
                None
            }
        })
        .collect();
    log::info!("ui font: {family}, code: {mono_list} ({} files)", files.len());
    // Noto Color Emoji next, as the default families name it: rune's own
    // fallbacks put DejaVu Sans ahead of the colour font.
    let sans: &'static str = Box::leak(format!("{family}, Noto Color Emoji").into_boxed_str());
    let mono: &'static str = Box::leak(mono_list.into_boxed_str());
    UiFont { files: Box::leak(files.into_boxed_slice()), families: (sans, mono) }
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

/// fontconfig's `sans-serif` family and its files.
fn system_sans() -> Option<(String, Vec<String>)> {
    let out = std::process::Command::new("fc-match").args(["--format=%{family[0]}", "sans-serif"]).output().ok()?;
    let family = String::from_utf8(out.stdout).ok()?.trim().to_owned();
    if family.is_empty() {
        return None;
    }
    let files = family_files(&family)?;
    Some((family, files))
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
    fn code_takes_the_chosen_font_else_dejavu_sans_mono() {
        assert_eq!(Chosen::default().mono_family(), "DejaVu Sans Mono");
        assert_eq!(Chosen { mono: Some("  ".into()), ..Chosen::default() }.mono_family(), "DejaVu Sans Mono");
        assert_eq!(Chosen { mono: Some("Fixture Mono".into()), ..Chosen::default() }.mono_family(), "Fixture Mono");
        let prefs: crate::prefs::Prefs = serde_json::from_str(r#"{"ui_font":"Fixture Sans","mono_font":"Fixture Mono"}"#).unwrap_or_default();
        assert_eq!(Chosen::of(&prefs), Chosen { ui: Some("Fixture Sans".into()), mono: Some("Fixture Mono".into()) });
    }

    #[test]
    fn a_family_is_named_alone_with_its_pattern_characters_escaped() {
        assert_eq!(pattern("DejaVu Sans Mono"), ":family=DejaVu Sans Mono");
        assert_eq!(pattern("Fira Code:Retina, x-1"), ":family=Fira Code\\:Retina\\, x\\-1");
    }
}
