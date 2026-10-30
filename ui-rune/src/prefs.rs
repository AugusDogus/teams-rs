//! What this window reads of the GPUI app's `prefs.json`: the theme (the
//! appearance, the palette chosen for each, the imported themes, contrast
//! and glass), the sidebar's and the thread panel's widths, the mutes and
//! notification levels set on this computer, the fonts chosen, whether
//! the user is always to count as here, and the composer's formatting and
//! attachment names.
//! Read once, as the cache is, and never written: a width dragged here
//! lasts as long as the window.

use std::collections::HashMap;

use teams_model::theme::{ImportedTheme, Look, ThemePreference};

/// The GPUI app's sidebar width, when prefs.json names none.
pub const SIDEBAR_W: f32 = 280.0;
/// The GPUI app's thread panel width, when prefs.json names none.
pub const THREAD_PANEL_W: f32 = 400.0;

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
    /// The thread panel's width, dragged at its edge in the GPUI app.
    pub thread_panel_w: f32,
    /// Channels and teams muted here (a channel's id, or `team:<id>`),
    /// each until a unix time or, `None`, for good: the GPUI app's own,
    /// which the service doesn't know.
    pub mutes: HashMap<String, Option<i64>>,
    /// The UI font and the code font chosen in the GPUI app's settings
    /// (`None`: the system's sans-serif, and DejaVu Sans Mono).
    pub ui_font: Option<String>,
    pub mono_font: Option<String>,
    /// Tell the service this computer is in use even when it has sat idle
    /// (the live copy's activity).
    pub always_active: bool,
    /// The notification level set here for a channel (its id) or a team
    /// (`team:<id>`), over the service's channel settings.
    pub notify_levels: HashMap<String, crate::menus::NotifyLevel>,
    /// Whether the others see how far the user has read (a read mark sent
    /// with "Mark as read").
    pub read_receipts: bool,
    /// The composer styles its markdown and draws chips; off, plain text.
    pub composer_rich_text: bool,
    /// Attachments staged go out under made-up names (each one's mask can
    /// say otherwise).
    pub anonymise_file_names: bool,
    /// The shared calendars ticked to show (the default one always shows).
    pub shown_calendars: Vec<String>,
    /// Meetings' reminders join the sidebar's stack.
    pub meeting_reminders: bool,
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
            thread_panel_w: THREAD_PANEL_W,
            mutes: HashMap::new(),
            ui_font: None,
            mono_font: None,
            always_active: false,
            notify_levels: HashMap::new(),
            read_receipts: true,
            composer_rich_text: true,
            anonymise_file_names: true,
            shown_calendars: Vec::new(),
            meeting_reminders: true,
        }
    }
}

impl Prefs {
    /// Whether the mute set here on `key` is on at `now` (unix seconds):
    /// the GPUI app's `mute_on`.
    pub fn muted_at(&self, key: &str, now: i64) -> bool {
        self.mutes.get(key).is_some_and(|until| until.is_none_or(|until| until > now))
    }

    /// A team's key among the mutes (its General channel has the team's
    /// own id, so the team's is kept apart): the GPUI app's `team_key`.
    pub fn team_key(team_id: &str) -> String {
        format!("team:{team_id}")
    }

    /// The contrast and glass the palette is drawn with.
    pub fn look(&self) -> Look {
        Look { contrast: self.contrast, glass_opacity: self.glass_opacity }
    }
}
