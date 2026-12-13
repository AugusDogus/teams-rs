//! The fonts: OpenCode's Inter and IBM Plex Mono (`rune_theme_opencode::
//! FONTS`, as hokum and deadbolt register them), with the UI font and the
//! code font chosen in the settings (the GPUI app's `ui_font` and
//! `mono_font` in the prefs.json both apps share) in front of them, and
//! Noto Color Emoji after each. rune finds an installed family by its name
//! (through fontconfig on Linux, rune 99c123d); a chosen family that isn't
//! installed is passed over for the next in the list. A font chosen in the
//! settings draws at once, in every window (`Tx::set_font_families`, from
//! the poll: [`Teams::follow_fonts`]).

use std::sync::OnceLock;

use rune::Tx;

use crate::state::Teams;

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

    /// The sans and mono family lists (CSS lists, as `AppSpec::families`
    /// and `Tx::set_font_families` take them): the chosen family, then
    /// the default, then the colour emoji, which rune's own fallbacks put
    /// after DejaVu Sans (bare emoji such as 😂 or ☕ would draw in
    /// monochrome).
    pub fn families(&self) -> (String, String) {
        (list(self.ui_family(), DEFAULT_UI), list(self.mono_family(), DEFAULT_MONO))
    }
}

/// `chosen` in front of `default` and the colour emoji.
fn list(chosen: Option<&str>, default: &str) -> String {
    match chosen.and_then(quoted) {
        Some(family) => format!("{family}, {default}, Noto Color Emoji"),
        None => format!("{default}, Noto Color Emoji"),
    }
}

/// `family` as one name of a CSS family list: quoted, so a comma in it, or
/// a name such as `monospace`, is the family's own (the list has no
/// escapes); `None` for a name holding both kinds of quote, which no list
/// can name, and which is left out.
fn quoted(family: &str) -> Option<String> {
    if !family.contains('"') {
        Some(format!("\"{family}\""))
    } else if !family.contains('\'') {
        Some(format!("'{family}'"))
    } else {
        log::info!("font: {family:?}, chosen in the settings, has both kinds of quote in its name, so it can't be named; drawing with the default");
        None
    }
}

/// The family lists the windows start in (`AppSpec::families`, which
/// lives as long as the process): the first call's choice holds, and a
/// later one is applied by [`Teams::follow_fonts`].
pub fn launch_families(chosen: &Chosen) -> (&'static str, &'static str) {
    static LAUNCH: OnceLock<(String, String)> = OnceLock::new();
    let (sans, mono) = LAUNCH.get_or_init(|| chosen.families());
    (sans, mono)
}

impl Teams {
    /// From the poll: the fonts the settings choose, drawn at once in
    /// every window (rune switches them all from the next frame, and
    /// windows opened later start in them) whenever they differ from what
    /// this window last asked for. The prefs aren't touched (an observer's
    /// choice lives in its window alone, as every setting's does). Whether
    /// it asked.
    pub fn follow_fonts(&mut self, tx: &mut Tx) -> bool {
        let want = Chosen::of(&self.m.read().prefs).families();
        if self.ui.settings.fonts_drawn.as_ref() == Some(&want) {
            return false;
        }
        tx.set_font_families(want.0.clone(), want.1.clone());
        self.ui.settings.fonts_drawn = Some(want);
        true
    }
}

/// Installed families for the typography pickers, sorted without regard
/// to case. The web demo offers only the bundled defaults.
pub fn installed_families() -> Vec<String> {
    #[cfg(any(windows, target_os = "macos"))]
    let mut names: Vec<_> = fontique::Collection::new(Default::default()).family_names().map(str::to_owned).collect();
    #[cfg(target_os = "linux")]
    let Ok(out) = std::process::Command::new("fc-list").args([":", "family"]).output() else {
        log::info!("fonts: fc-list didn't run, so the typography pickers list no fonts");
        return Vec::new();
    };
    // A line names a family and, after commas, its other names.
    #[cfg(target_os = "linux")]
    let mut names: Vec<String> = String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| l.split(',').next()).map(|f| f.trim().to_owned()).filter(|f| !f.is_empty()).collect();
    #[cfg(target_arch = "wasm32")]
    let mut names: Vec<String> = Vec::new();
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup();
    names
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
        // A chosen family goes in front of the default and the colour
        // emoji (rune passes over one that isn't installed); none chosen,
        // the default stands alone.
        let both = Chosen::of(&prefs).families();
        assert_eq!(both, ("\"Fixture Sans\", Inter, Noto Color Emoji".to_owned(), "\"Fixture Mono\", IBM Plex Mono, Noto Color Emoji".to_owned()));
        assert_eq!(Chosen::default().families(), ("Inter, Noto Color Emoji".to_owned(), "IBM Plex Mono, Noto Color Emoji".to_owned()));
    }

    #[test]
    fn a_family_is_named_alone_whatever_its_name_holds() {
        // A comma or a generic name in a family's name is the family's own.
        assert_eq!(list(Some("Fira Code, Retina"), DEFAULT_MONO), "\"Fira Code, Retina\", IBM Plex Mono, Noto Color Emoji");
        assert_eq!(list(Some("monospace"), DEFAULT_MONO), "\"monospace\", IBM Plex Mono, Noto Color Emoji");
        assert_eq!(list(Some("Say \"Hi\""), DEFAULT_UI), "'Say \"Hi\"', Inter, Noto Color Emoji");
        // Both kinds of quote: no list can name it, and the default stands.
        assert_eq!(list(Some("It's \"odd\""), DEFAULT_UI), "Inter, Noto Color Emoji");
    }
}
