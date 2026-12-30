//! The GPUI app's `prefs.json` as this window reads it: the theme (the
//! appearance, the palette chosen for each, the imported themes, contrast,
//! glass and its opacity), the sidebar's and the thread panel's widths,
//! the mutes and notification levels set on this computer, the fonts
//! chosen, whether the user is always to count as here, the composer's
//! formatting and attachment names, the shared calendars shown, and the
//! rest of what Settings shows. Every other field the file holds (the GPUI
//! app's own, or a newer one's) is kept as it was read, in `extra`, so a
//! write puts back everything it didn't change.
//!
//! Read once, at start. Only the live copy writes it, and only over a file
//! it could read (`write`); an observer's or an offline window's changes
//! last as long as the window.

use std::collections::HashMap;

use teams_model::theme::{ImportedTheme, Look, ThemePreference};

use crate::services::Cache;

/// The GPUI app's sidebar width, when prefs.json names none.
pub const SIDEBAR_W: f32 = 280.0;
/// The GPUI app's thread panel width, when prefs.json names none.
pub const THREAD_PANEL_W: f32 = 400.0;

/// The preferences file in the platform's configuration directory.
pub const FILE: &str = "prefs.json";

pub const INTERFACE_ZOOMS: [u16; 7] = [80, 90, 100, 110, 125, 140, 150];
const DEFAULT_INTERFACE_ZOOM: u16 = 100;

pub(crate) const DEFAULT_MESSAGE_TEXT_SIZE: u16 = 14;

fn default_message_text_size(size: &u16) -> bool { *size == DEFAULT_MESSAGE_TEXT_SIZE }
fn default_zoom(zoom: &u16) -> bool { *zoom == DEFAULT_INTERFACE_ZOOM }
fn enabled(on: &bool) -> bool { *on }
fn disabled(on: &bool) -> bool { !*on }

/// Existing record_calls=true profiles continue recording locally.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum RecordTo {
    #[default]
    Local,
    Teams,
    PreferTeams,
}

impl RecordTo {
    pub const ALL: [Self; 3] = [Self::Local, Self::Teams, Self::PreferTeams];

    pub fn label(self) -> &'static str {
        match self {
            Self::Local => "This computer",
            Self::Teams => "Microsoft Teams",
            Self::PreferTeams => "Teams, then local",
        }
    }

    pub fn for_direct_call(self) -> Option<Self> {
        match self {
            Self::Local | Self::PreferTeams => Some(Self::Local),
            Self::Teams => None,
        }
    }

    fn local(&self) -> bool { *self == Self::Local }
}

/// The fields of the GPUI app's `Prefs` this window uses, under the same
/// names, with the same defaults and written the same way, and the rest of
/// the file in `extra`.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub accent_color: Option<String>,
    #[serde(skip_serializing_if = "default_zoom")]
    pub interface_zoom: u16,
    #[serde(skip_serializing_if = "disabled")]
    pub reduce_motion: bool,
    #[serde(skip_serializing_if = "disabled")]
    pub use_24_hour: bool,
    #[serde(skip_serializing_if = "enabled")]
    pub animate_media: bool,
    #[serde(skip_serializing_if = "MessageSpacing::is_default")]
    pub message_spacing: MessageSpacing,
    #[serde(skip_serializing_if = "default_message_text_size")]
    pub message_text_size: u16,
    /// Floating surfaces as frosted glass: this window's own choice (the
    /// GPUI app's are always glass), written only once made; `None` is on.
    /// Until 2026-12-09 `None` was off under OpenCode's theme, the one the
    /// app starts with, and Augie took its opaque toasts and menus for the
    /// blur being broken.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub glass: Option<bool>,
    pub sidebar_w: f32,
    /// List teams under chats instead of putting them in the leading rail.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub teams_in_sidebar: Option<bool>,
    /// Draw messages in bubbles, with our own messages on the right.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub own_bubbles: Option<bool>,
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
    #[serde(skip_serializing_if = "teams_model::keymap::Keymap::is_empty")]
    pub keybindings: teams_model::keymap::Keymap,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirm_delete: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spellcheck: Option<bool>,
    /// Attachments staged go out under made-up names (each one's mask can
    /// say otherwise).
    pub anonymise_file_names: bool,
    /// The shared calendars ticked to show (the default one always shows).
    pub shown_calendars: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub calendar_agenda_open: Option<bool>,
    /// The height of an hour on the calendar's grid, in points (the GPUI
    /// app's field; `None` is the height it comes with), changed by
    /// Ctrl+Shift+, and Ctrl+Shift+. there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub calendar_hour_h: Option<f32>,
    /// Meetings and calls in a window of their own.
    pub meeting_window: bool,
    /// Names smudged and pictures as initials, for a stream or recording.
    pub streamer_mode: bool,
    /// A desktop notification for each new message elsewhere.
    pub notifications: bool,
    /// A desktop notification when a meeting's reminder comes due.
    pub meeting_reminders: bool,
    /// Teams' sound with each notification.
    pub notification_sound: bool,
    /// The GPUI app serves MCP to agents on this machine while it runs.
    pub mcp_server: bool,
    /// Automatic recording is off by default. Keep the legacy switch.
    pub record_calls: bool,
    #[serde(skip_serializing_if = "RecordTo::local")]
    pub record_to: RecordTo,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recordings_layout: Option<RecordingsLayout>,
    /// The video player's loudness, 0 to 1.
    pub video_volume: f32,
    /// How long a panel takes to slide open or closed, in ms (0: at once).
    pub panel_animation_ms: u16,
    /// The microphone and the speaker a call starts on, when present;
    /// `None` is the system's default.
    pub mic_device: Option<PreferredDevice>,
    pub speaker_device: Option<PreferredDevice>,
    /// The camera a call starts on, by its name, when it is present
    /// (else the first camera); `None` is the first camera. The GPUI
    /// app's field, written only once chosen.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub camera_device: Option<String>,
    /// Only disambiguates cameras with identical names. Never match an ID alone.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub camera_device_id: Option<String>,
    /// The width of the panel beside a call's stage (its chat, people or
    /// notes).
    pub call_panel_w: f32,
    /// What the camera does with the room behind the caller.
    pub camera_background: teams_model::call::Background,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub camera_pictures: Vec<std::path::PathBuf>,
    /// Release channel for automatic desktop updates (`None`: inferred from build version).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub update_channel: Option<UpdateChannel>,
    /// User-pinned quick reaction keys, in display order (empty uses classic six).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub quick_reactions_pinned: Vec<String>,
    /// Every other field of the file, as it was read.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

/// Which signed release track the desktop updater follows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateChannel {
    #[default]
    Beta,
    Nightly,
}

impl UpdateChannel {
    pub const ALL: [Self; 2] = [Self::Beta, Self::Nightly];

    pub fn from_version(version: &str) -> Self {
        if version.contains("-nightly.") { Self::Nightly } else { Self::Beta }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Beta => "Production",
            Self::Nightly => "Nightly",
        }
    }

    pub const fn feed_name(self) -> &'static str {
        match self {
            Self::Beta => "beta",
            Self::Nightly => "nightly",
        }
    }

    pub const fn manifest_url(self) -> &'static str {
        match self {
            Self::Beta => "https://teams.rs/updates/teams-beta.json",
            Self::Nightly => "https://teams.rs/updates/teams-nightly.json",
        }
    }

    pub const fn store_file(self) -> &'static str {
        match self {
            Self::Beta => "state.json",
            Self::Nightly => "state-nightly.json",
        }
    }
}

/// An audio device chosen in the settings: its backend id, and its name
/// for showing the choice while the device is away (the GPUI app's).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PreferredDevice {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RecordingsLayout {
    #[default]
    List,
    Grid,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageSpacing {
    Compact,
    #[default]
    Standard,
    Roomy,
}

impl MessageSpacing {
    pub const ALL: [Self; 3] = [Self::Compact, Self::Standard, Self::Roomy];

    fn is_default(&self) -> bool { *self == Self::Standard }

    pub fn label(self) -> &'static str {
        match self {
            Self::Compact => "Compact",
            Self::Standard => "Standard",
            Self::Roomy => "Roomy",
        }
    }

    pub fn pad(self, points: f32) -> f32 {
        points * match self {
            Self::Compact => 0.55,
            Self::Standard => 1.0,
            Self::Roomy => 1.5,
        }
    }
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
            accent_color: None,
            interface_zoom: DEFAULT_INTERFACE_ZOOM,
            reduce_motion: false,
            use_24_hour: false,
            animate_media: true,
            message_spacing: MessageSpacing::Standard,
            message_text_size: DEFAULT_MESSAGE_TEXT_SIZE,
            glass: None,
            sidebar_w: SIDEBAR_W,
            teams_in_sidebar: None,
            own_bubbles: None,
            thread_panel_w: THREAD_PANEL_W,
            mutes: HashMap::new(),
            ui_font: None,
            mono_font: None,
            always_active: false,
            notify_levels: HashMap::new(),
            read_receipts: true,
            composer_rich_text: true,
            keybindings: teams_model::keymap::Keymap::default(),
            confirm_delete: None,
            spellcheck: None,
            anonymise_file_names: true,
            shown_calendars: Vec::new(),
            calendar_agenda_open: None,
            calendar_hour_h: None,
            meeting_window: true,
            streamer_mode: false,
            notifications: true,
            meeting_reminders: true,
            notification_sound: true,
            mcp_server: true,
            record_calls: false,
            record_to: RecordTo::Local,
            recordings_layout: None,
            video_volume: 1.0,
            panel_animation_ms: teams_model::motion::PANEL_MS,
            mic_device: None,
            speaker_device: None,
            camera_device: None,
            camera_device_id: None,
            call_panel_w: crate::call::CALL_PANEL_W,
            camera_background: teams_model::call::Background::Off,
            camera_pictures: Vec::new(),
            update_channel: None,
            quick_reactions_pinned: Vec::new(),
            extra: serde_json::Map::new(),
        }
    }
}

impl Prefs {
    pub fn effective_update_channel(&self, version: &str) -> UpdateChannel {
        self.update_channel.unwrap_or_else(|| UpdateChannel::from_version(version))
    }

    pub fn recording(&self) -> Option<RecordTo> {
        self.record_calls.then_some(self.record_to)
    }

    pub fn local_recording(&self) -> bool {
        matches!(self.recording(), Some(RecordTo::Local | RecordTo::PreferTeams))
    }

    pub fn direct_recording(&self) -> Option<RecordTo> {
        self.recording().and_then(RecordTo::for_direct_call)
    }

    pub fn interface_zoom(&self) -> u16 {
        if INTERFACE_ZOOMS.contains(&self.interface_zoom) { self.interface_zoom } else { DEFAULT_INTERFACE_ZOOM }
    }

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

    /// The preferences in `cache`, and what its file was. One there but
    /// unreadable leaves the defaults in force, and is never written over.
    pub fn read(cache: &Cache) -> (Prefs, PrefsFile) {
        let read = match cache.read(FILE) {
            Ok(None) => (Prefs::default(), PrefsFile::Missing),
            Ok(Some(bytes)) => match serde_json::from_slice::<Prefs>(&bytes) {
                Ok(mut prefs) => {
                    if let Some(serde_json::Value::String(picture)) = prefs.extra.remove("camera_picture") {
                        let picture = std::path::PathBuf::from(picture);
                        if !prefs.camera_pictures.contains(&picture) {
                            prefs.camera_pictures.push(picture);
                        }
                    }
                    (prefs, PrefsFile::Read)
                }
                Err(e) => (Prefs::default(), PrefsFile::Unreadable(format!("it doesn't parse as preferences ({e})"))),
            },
            Err(e) => (Prefs::default(), PrefsFile::Unreadable(format!("it couldn't be read ({e})"))),
        };
        if let PrefsFile::Unreadable(why) = &read.1 {
            log::warn!("prefs: {FILE} is there but {why}: drawing with the defaults, and the file is never written over");
        }
        read
    }
}

/// What prefs.json was when the window started.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PrefsFile {
    /// Read: the window's preferences are the file's.
    #[default]
    Read,
    /// Not there: the defaults, which a write makes the file.
    Missing,
    /// There, but not read, and why: written over, it would lose whatever
    /// it holds, so it never is.
    Unreadable(String),
}

/// Why a write of prefs.json didn't happen.
#[derive(Debug)]
pub enum WriteError {
    /// This process writes none of the files it shares
    /// (`TEAMS_NO_PERSIST`, or a read-only copy).
    NotPersisting,
    /// The file was there but unreadable at start, so it is left alone.
    Unreadable(String),
    Io(std::io::Error),
}

impl std::fmt::Display for WriteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WriteError::NotPersisting => write!(f, "this process cannot write shared files (TEAMS_NO_PERSIST or a read-only copy)"),
            WriteError::Unreadable(why) => write!(f, "{FILE} was there but unreadable when this window started ({why}), so it is left as it is"),
            WriteError::Io(e) => write!(f, "{FILE} couldn't be written ({e}); the file is as it was"),
        }
    }
}

/// Write `prefs` to `cache`'s prefs.json, whole or not at all: the live
/// copy's save, never over a file `file` says was unreadable, and never
/// from a process that doesn't persist. Fixtures in memory take the new
/// text, as a file would.
pub fn write(cache: &mut Cache, file: &PrefsFile, prefs: &Prefs) -> Result<(), WriteError> {
    if let PrefsFile::Unreadable(why) = file {
        return Err(WriteError::Unreadable(why.clone()));
    }
    let bytes = serde_json::to_vec(prefs).map_err(|e| WriteError::Io(std::io::Error::other(e)))?;
    match cache {
        Cache::Disk(dir) => {
            if !teams_core::store::persists() {
                return Err(WriteError::NotPersisting);
            }
            teams_core::store::write_private_atomic(&dir.join(FILE), &bytes).map_err(WriteError::Io)
        }
        Cache::Fixtures(files) => {
            files.insert(FILE.to_owned(), String::from_utf8_lossy(&bytes).into_owned());
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    /// A prefs.json as the GPUI app writes it, every field of its `Prefs`
    /// (with invented values), and one a newer app might add.
    fn gpui_file() -> Value {
        json!({
            "theme": "Dark",
            "light_theme": "builtin:ocean:light",
            "dark_theme": null,
            "imported_themes": [{"id": "imported:fx-1", "name": "Fixture Night", "dark": true, "colors": {"background": "#1e1e2e"}}],
            "meeting_window": false,
            "read_receipts": false,
            "streamer_mode": true,
            "shown_calendars": ["fx-calendar-1", "fx-calendar-2"],
            "notifications": true,
            "meeting_reminders": false,
            "notification_sound": true,
            "always_active": true,
            "thread_panel_w": 412.5,
            "sidebar_w": 300.0,
            "call_panel_w": 360.0,
            "anonymise_file_names": false,
            "composer_rich_text": true,
            "mcp_server": true,
            "record_calls": false,
            "video_volume": 0.35,
            "contrast": 120,
            "glass_opacity": 70,
            "panel_animation_ms": 150,
            "ui_font": "Fixture Sans",
            "mono_font": null,
            "camera_background": {"kind": "image", "path": "/home/fixture/Pictures/fixture-room.png"},
            "mic_device": {"id": "fx-usb-mic", "name": "Fixture USB Microphone"},
            "mutes": {"19:fx-builds@thread.tacv2": null, "team:fx-team": 1893456000},
            "notify_levels": {"19:fx-eng@thread.tacv2": "Mentions"},
            "speaker_device": null,
            "a_newer_field": {"nested": [1, 2.5, "three"], "on": true}
        })
    }

    fn reread(prefs: &Prefs) -> Value {
        serde_json::to_vec(prefs).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or(Value::Null)
    }

    #[test]
    fn a_file_with_fields_this_copy_doesnt_know_reads_and_writes_back_the_same() {
        let file = gpui_file();
        let prefs: Prefs = serde_json::from_value(file.clone()).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(prefs.theme, ThemePreference::Dark);
        assert_eq!(prefs.mic_device.as_ref().map(|d| d.name.as_str()), Some("Fixture USB Microphone"));
        assert_eq!(prefs.panel_animation_ms, 150);
        assert_eq!((prefs.thread_panel_w, prefs.shown_calendars.len()), (412.5, 2));
        assert_eq!(prefs.call_panel_w, 360.0);
        assert_eq!(prefs.camera_background, teams_model::call::Background::Image("/home/fixture/Pictures/fixture-room.png".into()));
        assert_eq!(prefs.video_volume, 0.35);
        assert!(prefs.extra.contains_key("a_newer_field"));
        assert_eq!(reread(&prefs), file, "written back, the file says what it said");
    }

    #[test]
    fn a_setting_changed_changes_only_its_own_field() {
        let file = gpui_file();
        let mut prefs: Prefs = serde_json::from_value(file.clone()).unwrap_or_else(|e| panic!("{e}"));
        prefs.contrast = 150;
        prefs.theme = ThemePreference::Light;
        let mut want = file;
        want["contrast"] = json!(150);
        want["theme"] = json!("Light");
        assert_eq!(reread(&prefs), want);
    }

    #[test]
    fn an_older_file_reads_with_the_gpui_apps_defaults() {
        let prefs: Prefs = serde_json::from_str(r#"{"theme":"Light"}"#).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(Prefs { theme: ThemePreference::Light, ..Prefs::default() }, prefs);
        assert!(prefs.meeting_window && prefs.notifications && prefs.mcp_server && !prefs.record_calls && !prefs.streamer_mode);
        assert_eq!((prefs.contrast, prefs.glass_opacity, prefs.panel_animation_ms), (100, 80, 200));
    }

    /// A directory of its own under the system's temporary one, removed
    /// when dropped.
    struct TempDir(std::path::PathBuf);

    impl TempDir {
        fn new(name: &str) -> TempDir {
            let dir = std::env::temp_dir().join(format!("teams-rune-prefs-{}-{name}", std::process::id()));
            let _cleanup = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
            TempDir(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _cleanup = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn read_modify_write_on_disk_keeps_every_unknown_field() {
        crate::isolated::storage_test(write_on_disk);
    }

    fn write_on_disk() {
        let dir = TempDir::new("rmw");
        let text = serde_json::to_string_pretty(&gpui_file()).unwrap_or_default();
        std::fs::write(dir.0.join(FILE), &text).unwrap_or_else(|e| panic!("{e}"));
        let mut cache = Cache::disk(dir.0.clone());
        let (mut prefs, file) = Prefs::read(&cache);
        assert_eq!(file, PrefsFile::Read);
        prefs.streamer_mode = false;
        write(&mut cache, &file, &prefs).unwrap_or_else(|e| panic!("{e}"));
        let written: Value = serde_json::from_slice(&std::fs::read(dir.0.join(FILE)).unwrap_or_default()).unwrap_or(Value::Null);
        let mut want = gpui_file();
        want["streamer_mode"] = json!(false);
        assert_eq!(written, want);
        let names: Vec<String> = std::fs::read_dir(&dir.0).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names, [FILE], "written whole, nothing left beside it");
    }

    #[test]
    fn a_file_that_doesnt_parse_is_never_written_over() {
        let dir = TempDir::new("unreadable");
        let broken = br#"{"theme": "Dark", "contrast": "#;
        std::fs::write(dir.0.join(FILE), broken).unwrap_or_else(|e| panic!("{e}"));
        let mut cache = Cache::disk(dir.0.clone());
        let (prefs, file) = Prefs::read(&cache);
        assert_eq!(prefs, Prefs::default(), "the defaults stand in");
        assert!(matches!(file, PrefsFile::Unreadable(_)), "{file:?}");
        assert!(matches!(write(&mut cache, &file, &prefs), Err(WriteError::Unreadable(_))));
        assert_eq!(std::fs::read(dir.0.join(FILE)).ok().as_deref(), Some(&broken[..]), "the file is as it was");
    }

    #[test]
    fn no_file_is_missing_and_fixtures_take_a_write() {
        let mut cache = Cache::Fixtures(HashMap::new());
        let (prefs, file) = Prefs::read(&cache);
        assert_eq!(file, PrefsFile::Missing);
        write(&mut cache, &file, &Prefs { contrast: 130, ..prefs }).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(cache.load::<Prefs>(FILE).map(|p| p.contrast), Some(130));
    }
}
