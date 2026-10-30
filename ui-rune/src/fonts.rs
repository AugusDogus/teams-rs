//! The UI font the GPUI app draws with (`src/theme.rs`, `resolve_ui_font`):
//! fontconfig's `sans-serif`. rune takes an app's fonts as bytes, so the
//! family's files are read once and kept for the life of the process; a
//! font changed in the system's settings shows on the next start. With no
//! fontconfig, or none of its files readable, rune's own Inter stays.

use std::sync::OnceLock;

/// The most files of one family read (a family with every width and
/// weight as files of its own has a few dozen).
const MOST_FILES: usize = 40;
/// A file larger than this isn't read (a CJK collection, not a UI font).
const LARGEST: u64 = 32 * 1024 * 1024;

/// The font files and the sans and mono family lists for `AppSpec`.
pub struct UiFont {
    pub files: &'static [&'static [u8]],
    pub families: (&'static str, &'static str),
}

/// The font, found once.
pub fn ui_font() -> &'static UiFont {
    static FONT: OnceLock<UiFont> = OnceLock::new();
    FONT.get_or_init(|| match system_sans() {
        Some((family, files)) => {
            log::info!("ui font: {family} ({} files)", files.len());
            // Noto Color Emoji next, as the default families name it: rune's
            // own fallbacks put DejaVu Sans ahead of the colour font. Code
            // keeps the system's monospace.
            let list: &'static str = Box::leak(format!("{family}, Noto Color Emoji").into_boxed_str());
            UiFont { files: Box::leak(files.into_boxed_slice()), families: (list, crate::FAMILIES.1) }
        }
        None => {
            log::info!("ui font: fontconfig named no readable sans-serif; drawing with Inter");
            UiFont { files: &[], families: crate::FAMILIES }
        }
    })
}

/// fontconfig's `sans-serif` family and every file of it.
fn system_sans() -> Option<(String, Vec<&'static [u8]>)> {
    let out = std::process::Command::new("fc-match").args(["--format=%{family[0]}", "sans-serif"]).output().ok()?;
    let family = String::from_utf8(out.stdout).ok()?.trim().to_owned();
    if family.is_empty() {
        return None;
    }
    let out = std::process::Command::new("fc-list").args([family.as_str(), "file"]).output().ok()?;
    let mut paths: Vec<String> = String::from_utf8(out.stdout)
        .ok()?
        .lines()
        .filter_map(|line| line.trim().strip_suffix(':').map(str::to_owned))
        .collect();
    paths.sort();
    paths.dedup();
    let files: Vec<&'static [u8]> = paths
        .iter()
        .take(MOST_FILES)
        .filter(|p| std::fs::metadata(p).is_ok_and(|m| m.len() <= LARGEST))
        .filter_map(|p| match std::fs::read(p) {
            Ok(bytes) => Some(&*Box::leak(bytes.into_boxed_slice())),
            Err(e) => {
                log::warn!("ui font: {p} unread: {e}");
                None
            }
        })
        .collect();
    (!files.is_empty()).then_some((family, files))
}
