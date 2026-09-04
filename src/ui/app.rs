use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context as _, Result};
use futures::channel::oneshot;
use serde::{Deserialize, Serialize};
use gpui::prelude::FluentBuilder as _;

use gpui::{
    div, hsla, px, size, AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable,
    FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement, Pixels,
    Render, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, Window,
};
use gpui::{list, FollowMode, ListAlignment, ListState};
use gpui_component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use super::composer::ComposerView;
use super::look::Look;
use super::scrollbar::ScrollbarState;
use super::sidebar::{SidebarData, SidebarView};
use gpui_component::text::{TextView, TextViewState};
use gpui_component::{
    h_flex, v_flex, Icon, IconName, InteractiveElementExt as _,
    Theme as CpntTheme, ThemeMode, VirtualListScrollHandle,
};

use crate::api::models::{
    CalendarEvent, Chat, EmojiCatalog, EmojiCategory, Emoticon, ForwardContext, Message, MessageHit, Person, UpdatesResponse,
};
use crate::api::TeamsClient;
use crate::call::media::{list_devices, AudioDevice, MediaOptions, MicPreview, MicSource, VideoFrame, LOCAL_PREVIEW, LOCAL_SHARE, SHARE_SLOT};
use crate::call::{CallHandle, CallState, CallingSession};
use crate::ui::icons::icon;
use gpui::StyledImage as _;
use crate::realtime::{run_trouter, TrouterEvent};
use crate::store;
use crate::theme::{prefers_dark, set_preference, Theme, ThemePreference};
use super::autoscroll::AutoScroll;
use super::hover_intent::{zone_recorder, HoverIntent, Tick, Zone};
use super::scroll::SmoothScroll;
use super::scroll_target::ScrollTarget;
use super::settings::SettingsPage;
use crate::util::{html_to_text, short_time, split_reply, BodySegment, Preview, PreviewIcon, RecordingCard, ReplyContext};

/// How many Recent chats to reveal per "Show more" click.
pub(super) const RECENT_PAGE: usize = 20;

/// Sidebar width, and its Waku-style slide (200ms, ease-out-quint).
const SIDEBAR_W: f32 = 280.0;
const PANEL_SLIDE: Duration = super::motion::PANEL;
/// The thread panel's resting width.
const THREAD_PANEL_W: f32 = 400.;

/// Eased width slide for the sidebar, ported from Waku's motion kit. Starting
/// from the currently rendered width means a toggle mid-slide reverses from
/// where the edge actually is.
struct WidthTween {
    from: f32,
    started: std::time::Instant,
}

impl WidthTween {
    fn new(from: f32) -> Self {
        Self {
            from,
            started: std::time::Instant::now(),
        }
    }

    /// Eased width on the way to `target`, or `None` once the slide is over.
    fn width_toward(&self, target: f32) -> Option<f32> {
        let progress = self.started.elapsed().as_secs_f32() / PANEL_SLIDE.as_secs_f32();
        (progress < 1.0)
            .then(|| self.from + (target - self.from) * super::motion::ease_out()(progress.max(0.0)))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AppView {
    Chat,
    Calendar,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct ChatVm {
    pub(super) id: String,
    pub(super) title: String,
    pub(super) preview: String,
    /// Drawn before the preview's text when the last message was media.
    #[serde(default)]
    pub(super) preview_icon: Option<PreviewIcon>,
    pub(super) unread: bool,
    /// Where I'd read up to, per the service (message arrival time in
    /// ms): the "new messages" divider goes after it.
    #[serde(default)]
    pub(super) read_until: Option<i64>,
    /// The person's AAD object id for 1:1 chats (used for avatar + stable color).
    pub(super) user_id: Option<String>,
    /// Other members' object ids, for naming/avataring unnamed group chats.
    pub(super) member_ids: Vec<String>,
    /// The title came from the server (a named group, channel or 1:1)
    /// rather than being made up from the members: never re-titled.
    #[serde(default)]
    pub(super) titled: bool,
    /// The members' names joined ("A, B, C +2"), as resolved so far; a
    /// group's title when it has no name of its own, and where the
    /// overlapped avatars' initials come from either way.
    #[serde(default)]
    pub(super) members_label: String,
    /// ISO timestamp of the last message, for the relative-age label.
    #[serde(default)]
    pub(super) last_time: Option<String>,
    /// Id of the last message, for marking the chat read.
    #[serde(default)]
    pub(super) last_id: Option<String>,
    /// Notifications off for this chat.
    #[serde(default)]
    pub(super) muted: bool,
    /// A private (locked) or shared channel, drawn with a lock.
    #[serde(default)]
    pub(super) private_channel: bool,
    /// A meeting chat's join link.
    #[serde(default)]
    pub(super) meeting_join_url: Option<String>,
    /// The meeting organizer's object id.
    #[serde(default)]
    pub(super) meeting_organizer_id: Option<String>,
}

impl ChatVm {
    /// The chat of a meeting (its id says so).
    pub(super) fn is_meeting(&self) -> bool {
        self.id.starts_with("19:meeting_")
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct FolderVm {
    id: String,
    name: String,
    chats: Vec<ChatVm>,
}

#[derive(Clone, Serialize, Deserialize)]
struct TeamVm {
    id: String,
    name: String,
    channels: Vec<ChatVm>,
}

#[derive(Clone, PartialEq, Eq)]
enum SearchMode {
    /// Chats, people, and messages.
    All,
    /// People only, for starting a new chat.
    People,
    /// Chats only; picking one forwards this message id to it.
    Forward(String),
}

#[derive(Clone)]
struct EventVm {
    /// The service's object id (unique per occurrence).
    id: String,
    subject: String,
    location: String,
    organizer: String,
    online: bool,
    start: Option<chrono::DateTime<chrono::Local>>,
    end: Option<chrono::DateTime<chrono::Local>>,
    all_day: bool,
    /// Teams meeting join link, when the event is an online meeting.
    join_url: Option<String>,
    /// Part of a recurring series.
    series: bool,
    /// Our RSVP as the service words it ("Accepted", "Declined", …).
    response: Option<String>,
    /// The meeting chat's conversation id, for the Chat button.
    chat_id: Option<String>,
    /// The invite body as plain text (meeting id, passcode, dial-in…).
    body_preview: String,
    /// Which calendar it came from when not the user's own default one (a
    /// shared department calendar, a colleague's).
    calendar: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CalView {
    WorkWeek,
    Week,
    Month,
}

/// Height of one hour row in the calendar time grid.
const HOUR_H: f32 = 48.0;
/// Width of the left-hand hour-label gutter.
const GUTTER_W: f32 = 56.0;

/// An inline (AMS) image attached to a message. `w`/`h` are the display size
/// declared in the message HTML; they let us reserve layout space before the
/// bytes arrive so the transcript doesn't shift when images load.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct MsgImage {
    id: String,
    w: Option<f32>,
    h: Option<f32>,
    /// A picture hosted elsewhere (a Giphy GIF, say): drawn straight from
    /// its URL, with `id` being that URL; not an AMS object.
    #[serde(default)]
    url: Option<String>,
}

/// Where a message lives: in the transcript, or among a thread's replies
/// in the thread panel. The hover bar, its menu and their actions work on
/// either.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) enum MsgLoc {
    Feed(usize),
    /// A thread's root post as shown at the top of the thread panel (its
    /// own location, so hovering it there doesn't light up the transcript's
    /// copy too).
    ThreadRoot { root: String },
    Thread { root: String, ix: usize },
}

impl MsgLoc {
    /// A short stable string for element ids.
    fn key(&self) -> String {
        match self {
            MsgLoc::Feed(ix) => format!("f{ix}"),
            MsgLoc::ThreadRoot { root } => format!("r-{root}"),
            MsgLoc::Thread { root, ix } => format!("t{ix}-{root}"),
        }
    }
}

/// A recording's recap, open over the chat.
#[derive(Clone)]
struct RecapView {
    card: RecordingCard,
    /// When the recording was posted, as the message shows it.
    when: String,
    /// The transcript is still on its way (or failed: the error text).
    loading: bool,
    error: Option<String>,
}

/// Where downloads go: the Downloads folder under home, made if missing.
fn downloads_dir() -> std::path::PathBuf {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_else(|| std::path::PathBuf::from("."));
    let dir = home.join("Downloads");
    if std::fs::create_dir_all(&dir).is_err() {
        return home;
    }
    dir
}

/// `name` in `dir`, or `name (2)`, `name (3)`… if taken.
fn unique_path(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) => (stem.to_string(), format!(".{ext}")),
        None => (name.to_string(), String::new()),
    };
    (2..).map(|n| dir.join(format!("{stem} ({n}){ext}"))).find(|p| !p.exists()).unwrap_or(first)
}

/// The delivery state under our newest message.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Receipt {
    Sending,
    Failed,
    Sent,
    Seen,
}

/// A message to land on once its conversation is loaded.
#[derive(Clone)]
struct PendingJump {
    conv: String,
    id: String,
    /// How many older pages may still be fetched looking for it.
    pages_left: u8,
}

/// How long a jumped-to message stays highlighted.
const FLASH: Duration = Duration::from_millis(1600);

#[derive(Serialize, Deserialize, PartialEq)]
struct MessageVm {
    id: String,
    sender: String,
    sender_id: Option<String>,
    html: String,
    time: String,
    from_me: bool,
    /// `(emoji, count, mine)` reaction badges.
    reactions: Vec<(String, usize, bool)>,
    /// Who reacted, by reaction key (object ids).
    #[serde(default)]
    reaction_users: HashMap<String, Vec<String>>,
    /// AMS object ids of inline images in this message.
    images: Vec<MsgImage>,
    /// Present if this message was forwarded from elsewhere.
    forwarded: Option<ForwardContext>,
    /// A meeting/call recording, drawn as a playable tile.
    #[serde(default)]
    recording: Option<RecordingCard>,
    /// The compose time as sent (RFC 3339), for the day separators.
    #[serde(default)]
    iso: String,
    /// Channels: the id of the thread (root post) this message belongs to;
    /// the root's own id on the root itself.
    #[serde(default)]
    thread_root: Option<String>,
    /// The emoticon key when the message is a single emoji and nothing else;
    /// rendered large and animated, like Teams.
    #[serde(default)]
    standalone_emoji: Option<String>,
    /// The quoted message this one replies to, drawn as a card above the body.
    #[serde(default)]
    reply: Option<ReplyContext>,
    /// A meeting's call starting or ending (an `Event/Call` message), drawn
    /// as a line of its own rather than a bubble.
    #[serde(default)]
    call_event: Option<CallEvent>,
    /// A channel post's title.
    #[serde(default)]
    subject: Option<String>,
    /// Files shared with the message (OneDrive), drawn as cards.
    #[serde(default)]
    files: Vec<crate::util::FileCard>,
    /// Ours, shown the moment it was sent, until the service's copy lands
    /// (or the send fails). Its id is `pending-<ms>`.
    #[serde(default)]
    pending: bool,
}

/// The prefix of a not-yet-confirmed message's id, followed by the send
/// time in ms.
const PENDING_ID: &str = "pending-";

fn pending_created_ms(id: &str) -> Option<i64> {
    id.strip_prefix(PENDING_ID)?.parse().ok()
}

/// The open chat's call that has started and not ended.
struct LiveMeeting {
    call_id: String,
    /// The "call started" event's time.
    started_ms: i64,
    conversation_url: Option<String>,
}

/// A call in a meeting chat starting or ending.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct CallEvent {
    call_id: String,
    ended: bool,
    /// How long the call ran, once ended.
    duration_secs: Option<u64>,
    /// The call's signaling URL, where its roster can be read.
    #[serde(default)]
    conversation_url: Option<String>,
}

/// Read an `Event/Call` message's XML-ish body.
fn parse_call_event(content: &str) -> CallEvent {
    let between = |open: &str, close: &str| {
        let start = content.find(open)? + open.len();
        let end = content[start..].find(close)? + start;
        Some(content[start..end].to_string())
    };
    CallEvent {
        call_id: between("<callId>", "</callId>").unwrap_or_default(),
        ended: content.contains("<ended/>") || content.contains("callEnded"),
        duration_secs: between("<duration>", "</duration>").and_then(|d| d.trim().parse().ok()),
        conversation_url: between("<conversationUrl>", "</conversationUrl>").map(|u| u.replace("&amp;", "&")),
    }
}

/// "23m 56s", "1h 2m", "45s".
fn short_duration(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    if h > 0 {
        format!("{h}h {m}m")
    } else if m > 0 {
        format!("{m}m {s}s")
    } else {
        format!("{s}s")
    }
}

/// How long a status set from the avatar menu lasts.
/// Which of the avatar menu's submenus is out.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PresenceSub {
    Status,
    Location,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PresenceDuration {
    UntilReset,
    Minutes(u64),
    Today,
    ThisWeek,
}

impl PresenceDuration {
    /// The "Reset status after" choices of the duration dialog.
    const CHOICES: [PresenceDuration; 5] = [
        PresenceDuration::Minutes(30),
        PresenceDuration::Minutes(60),
        PresenceDuration::Minutes(120),
        PresenceDuration::Today,
        PresenceDuration::ThisWeek,
    ];

    fn label(self) -> &'static str {
        match self {
            PresenceDuration::UntilReset => "Until reset",
            PresenceDuration::Minutes(30) => "30 minutes",
            PresenceDuration::Minutes(60) => "1 hour",
            PresenceDuration::Minutes(120) => "2 hours",
            PresenceDuration::Minutes(_) => "Custom",
            PresenceDuration::Today => "Today",
            PresenceDuration::ThisWeek => "This week",
        }
    }

    /// When it lapses, RFC 3339 UTC, or `None` for "until reset".
    fn expires_at(self) -> Option<String> {
        let at = match self {
            PresenceDuration::UntilReset => return None,
            PresenceDuration::Minutes(m) => chrono::Utc::now() + chrono::Duration::minutes(m as i64),
            PresenceDuration::Today => end_of_local_day(),
            PresenceDuration::ThisWeek => end_of_local_week(),
        };
        Some(at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true))
    }
}

/// The status and duration being chosen in the "Set status duration"
/// dialog.
#[derive(Clone, Copy)]
struct DurationDraft {
    availability: &'static str,
    reset_after: PresenceDuration,
}

/// The statuses one can set, with their labels.
const AVAILABILITIES: [(&str, &str); 6] = [
    ("Available", "Available"),
    ("Busy", "Busy"),
    ("DoNotDisturb", "Do not disturb"),
    ("BeRightBack", "Be right back"),
    ("Away", "Appear away"),
    ("Offline", "Appear offline"),
];

/// 23:59:59.999 local time today, as UTC.
fn end_of_local_day() -> chrono::DateTime<chrono::Utc> {
    end_of_local_date(chrono::Local::now().date_naive())
}

/// 23:59:59.999 local time on the coming Sunday (today, if it is one), as
/// UTC.
fn end_of_local_week() -> chrono::DateTime<chrono::Utc> {
    use chrono::Datelike as _;
    let today = chrono::Local::now().date_naive();
    let to_sunday = 6 - today.weekday().num_days_from_monday();
    end_of_local_date(today + chrono::Duration::days(to_sunday as i64))
}

fn end_of_local_date(date: chrono::NaiveDate) -> chrono::DateTime<chrono::Utc> {
    date.and_hms_milli_opt(23, 59, 59, 999)
        .unwrap_or_default()
        .and_local_timezone(chrono::Local)
        .single()
        .map(|t| t.with_timezone(&chrono::Utc))
        .unwrap_or_else(chrono::Utc::now)
}

/// The presence dot's colour for an availability.
pub(super) fn presence_color(availability: Option<&str>, t: &Theme) -> Hsla {
    match availability {
        Some("Available") => hsla(0.36, 0.7, 0.42, 1.),
        Some("Busy") | Some("DoNotDisturb") => t.danger,
        Some("BeRightBack") | Some("Away") => hsla(0.12, 0.9, 0.5, 1.),
        _ => t.text_ghost,
    }
}

/// A uniform list's scrolling as a `ScrollTarget`: the plain handle it
/// keeps underneath.
fn uniform_target(handle: &gpui::UniformListScrollHandle) -> ScrollTarget {
    ScrollTarget::from(&handle.0.borrow().base_handle)
}

fn availability_label(availability: Option<&str>) -> &'static str {
    match availability {
        Some("Available") => "Available",
        Some("Busy") => "Busy",
        Some("DoNotDisturb") => "Do not disturb",
        Some("BeRightBack") => "Be right back",
        Some("Away") => "Away",
        Some("Offline") => "Appear offline",
        _ => "Unknown",
    }
}

/// A send that failed, kept whole so the toast's Retry can resend it.
#[derive(Clone)]
struct FailedSend {
    conv_id: String,
    html: String,
    /// `(bytes, file name, dimensions)`.
    images: Vec<(Vec<u8>, String, Option<(f32, f32)>)>,
    /// `(bytes, file name)` of files for OneDrive.
    files: Vec<(Vec<u8>, String)>,
    /// The message shown as pending for this send, whose file cards show
    /// the upload's progress.
    pending_id: String,
    /// The `mentions` property, when people were mentioned.
    mentions: Option<String>,
}

/// The @mention picker over the composer: where the `@` is in the text,
/// who matches what was typed after it, and which of them is up.
#[derive(Clone)]
pub(super) struct MentionPicker {
    pub(super) at: usize,
    /// `(object id, name)`.
    pub(super) items: Vec<(String, String)>,
    pub(super) selected: usize,
}

/// The reaction picker's target id when it is picking for the composer
/// (inserting into the message) rather than reacting to a message.
const COMPOSER_PICKER: &str = "__composer";

/// An image pasted into the composer, waiting to be sent.
struct PendingImage {
    bytes: Vec<u8>,
    preview: Arc<gpui::Image>,
    dims: Option<(f32, f32)>,
    /// The file's own name (a paste is `image.<ext>`).
    name: String,
    /// The made-up name it goes out under when anonymised, settled when
    /// staged so the strip's label holds still.
    anon_name: String,
    /// Sent under `anon_name` rather than `name` (the mask button on the
    /// staged thumbnail flips it; new stagings follow the preference).
    anonymise: bool,
}

/// What a shared file's card shows of the file itself, fetched through the
/// shares API and kept by the file's url.
#[derive(Clone)]
enum FilePreview {
    Loading,
    /// A text-like file: its text (and its lines, split once, for the card
    /// and the viewer), and whether it was cut at the size cap.
    Text { text: Arc<str>, lines: std::rc::Rc<Vec<SharedString>>, truncated: bool },
    /// A picture (also put in `msg_images` under `file:<url>` for the
    /// lightbox).
    Image(Arc<gpui::Image>),
    /// A video: its poster from OneDrive, when it has one. Playing is by
    /// the click.
    Video { poster: Option<Arc<gpui::Image>> },
    /// Nothing to show inline (too big, unreadable, not fetched).
    Unavailable(String),
}

impl FilePreview {
    /// File kinds the card shows inline: text-like ones and pictures.
    fn kind(ext: &str) -> Option<PreviewKind> {
        const TEXT: &[&str] = &[
            "txt", "md", "markdown", "log", "csv", "tsv", "json", "xml", "yaml", "yml", "toml", "ini", "cfg", "conf", "rs", "py", "js", "ts",
            "tsx", "jsx", "sh", "bash", "zsh", "fish", "c", "h", "cpp", "hpp", "cs", "java", "kt", "go", "rb", "php", "sql", "html", "htm",
            "css", "scss", "less", "diff", "patch", "ps1", "bat", "env", "gitignore", "dockerfile", "makefile", "vtt", "srt",
        ];
        const IMAGE: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp"];
        const VIDEO: &[&str] = &["mp4", "m4v", "mov", "webm", "mkv", "avi"];
        if TEXT.contains(&ext) {
            Some(PreviewKind::Text)
        } else if IMAGE.contains(&ext) {
            Some(PreviewKind::Image)
        } else if VIDEO.contains(&ext) {
            Some(PreviewKind::Video)
        } else {
            None
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PreviewKind {
    Text,
    Image,
    Video,
}

/// A video open over the chat: fetched to the cache, then played.
struct VideoPlayerView {
    title: String,
    url: String,
    poster: Option<Arc<gpui::Image>>,
    player: Option<crate::player::Player>,
    /// Still being fetched (or failed: the error).
    loading: bool,
    error: Option<String>,
    /// Where the scrub bar was last drawn, for clicks along it.
    scrub_bounds: std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<Pixels>>>>,
    /// Where the volume slider was last drawn, likewise.
    volume_bounds: std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<Pixels>>>>,
    /// Playing in its card in the chat rather than over it (the expand
    /// button moves it over, the same playback carrying on).
    inline: bool,
}

/// The video slot the player's frames are cached under (calls use the
/// low ones and `LOCAL_SHARE`).
const PLAYER_SLOT: usize = usize::MAX - 1;

/// The whole of a text file, open over the chat.
#[derive(Clone)]
struct TextViewer {
    title: String,
    ext: String,
    text: Arc<str>,
    lines: std::rc::Rc<Vec<SharedString>>,
    truncated: bool,
    url: String,
}

/// Any other file staged to send: it goes to OneDrive, then into the
/// message as a file card.
struct PendingFile {
    bytes: Vec<u8>,
    name: String,
    anon_name: String,
    anonymise: bool,
}

impl PendingFile {
    fn new(bytes: Vec<u8>, name: String, anonymise: bool) -> Self {
        let anon_name = crate::util::anonymised_file_name(&name);
        Self { bytes, name, anon_name, anonymise }
    }

    fn upload_name(&self) -> &str {
        if self.anonymise { &self.anon_name } else { &self.name }
    }
}

impl PendingImage {
    fn new(bytes: Vec<u8>, format: gpui::ImageFormat, dims: Option<(f32, f32)>, name: String, anonymise: bool) -> Self {
        let preview = Arc::new(gpui::Image::from_bytes(format, bytes.clone()));
        let anon_name = crate::util::anonymised_file_name(&name);
        Self { bytes, preview, dims, name, anon_name, anonymise }
    }

    /// The name the file is uploaded under.
    fn upload_name(&self) -> &str {
        if self.anonymise { &self.anon_name } else { &self.name }
    }
}

/// The sidebar chat menu's subject and the state its items reflect.
#[derive(Clone)]
struct SidebarMenu {
    id: String,
    unread: bool,
    /// The section (folder) the chat is filed under, if any.
    section: Option<String>,
    /// The "Move to section" submenu is out.
    sections_open: bool,
    muted: bool,
    pos: gpui::Point<Pixels>,
}

/// What a composed reply quotes, for the chip over the composer and the
/// blockquote the message is sent with.
#[derive(Clone)]
struct ReplyTo {
    id: String,
    author: String,
    mri: String,
    preview: String,
}

/// One rendered row of the (virtualized) sidebar list.
#[derive(Clone, PartialEq)]
pub(super) enum SideRow {
    /// Small-caps section divider (PINNED, Larkspur, RECENT, TEAMS AND CHANNELS…).
    Section { key: String, label: String, expanded: bool },
    /// A chat or direct message.
    Conv(ChatVm),
    /// An expandable team row.
    Team { id: String, name: String, expanded: bool },
    /// A channel nested under a team.
    Channel(ChatVm),
    /// A "Show more" affordance for the Recent list.
    ShowMore { remaining: usize },
}

/// On-disk snapshot of the sidebar and last session state, persisted to the
/// local cache so startup is instant instead of blank.
#[derive(Serialize, Deserialize, Default)]
struct SidebarSnapshot {
    #[serde(default)]
    folders: Vec<FolderVm>,
    #[serde(default)]
    recent: Vec<ChatVm>,
    #[serde(default)]
    teams: Vec<TeamVm>,
    #[serde(default)]
    names: HashMap<String, String>,
    #[serde(default)]
    expanded: HashMap<String, bool>,
    #[serde(default)]
    selected: Option<String>,
    #[serde(default)]
    selected_title: String,
}

pub struct AppRoot {
    client: Arc<TeamsClient>,
    rt: tokio::runtime::Handle,
    my_id: String,
    my_name: String,
    focus_handle: FocusHandle,
    /// The video player's focus, in its card or over the chat: Space
    /// toggles playback while it has it.
    video_focus: FocusHandle,
    video_focus_pending: bool,

    pub(super) dark: bool,
    view: AppView,

    folders: Vec<FolderVm>,
    recent: Vec<ChatVm>,
    teams: Vec<TeamVm>,
    events: Vec<EventVm>,
    cal_view: CalView,
    cal_anchor: chrono::NaiveDate,
    expanded: HashMap<String, bool>,
    /// Resolved display names, keyed by user object id (cached to avoid title
    /// flicker across sidebar rebuilds, and to name group chats by members).
    names: HashMap<String, String>,
    /// Fetched profile pictures, keyed by user object id.
    avatars: Arc<HashMap<String, Arc<gpui::Image>>>,
    avatars_requested: std::collections::HashSet<String>,
    /// Fetched inline message images, keyed by AMS object id.
    msg_images: HashMap<String, Arc<gpui::Image>>,
    msg_images_requested: std::collections::HashSet<String>,
    /// Full-resolution renditions, fetched when an image is expanded.
    msg_images_full: HashMap<String, Arc<gpui::Image>>,
    msg_image_full_dims: HashMap<String, (f32, f32)>,
    msg_images_full_requested: std::collections::HashSet<String>,
    /// Bundled Microsoft/Teams reaction emoji images, keyed by reaction key.
    reaction_images: HashMap<String, Arc<gpui::Image>>,
    /// Animated standalone-emoji images (CDN sprite strips transcoded to GIF),
    /// keyed by emoticon key.
    emoji_anim: HashMap<String, Arc<gpui::Image>>,
    emoji_anim_requested: std::collections::HashSet<String>,
    /// Flattened, cached rows for the virtualized sidebar (rebuilt each render).

    selected: Option<String>,
    selected_title: String,
    messages: Vec<MessageVm>,
    last_message_id: Option<String>,
    /// `_metadata.syncState` of the open conversation's last page: silent
    /// polls fetch only what changed since (the web client's pattern).
    messages_sync: Option<(String, String)>,
    /// URL of the page of older history before what's loaded, for the open
    /// conversation; `None` when the top of the history is loaded (or not
    /// known yet). From `_metadata.backwardLink`.
    messages_back: Option<(String, String)>,
    /// An older page is in flight; don't ask for another.
    messages_back_loading: bool,
    /// Sidebar sync token from the last `/updates`; polls send it back for a
    /// delta instead of cold-booting the whole list every time.
    updates_sync_token: Option<String>,
    /// When the last cold-boot `/updates` ran (a periodic full resync guards
    /// against a drifted delta chain).
    updates_cold_at: Option<std::time::Instant>,
    /// Object ids we've already asked the profile service about, resolved or
    /// not, so ids it never returns aren't re-requested on every poll.
    names_attempted: std::collections::HashSet<String>,
    /// Last read-receipt fetch for the open conversation.
    read_receipts_at: Option<std::time::Instant>,
    /// Transcript offset at the previous render, to log unexplained jumps.
    /// The transcript's virtualized list (gpui's `list`): items are the
    /// messages, measured lazily, scroll position kept per item so content
    /// changing size above the view never moves it, bottom-aligned with
    /// tail following for "stay at the newest message".
    transcript_list: ListState,
    /// The transcript messages' body text states, keyed by body segment
    /// element id, with the HTML each was last given. Held here so a message
    /// the list has scrolled out keeps its state: gpui drops element state
    /// that goes a frame unpainted, and a window selection that began in a
    /// message needs that message's text to outlive its unmounting.
    body_states: HashMap<String, (String, Entity<TextViewState>)>,
    /// Added to a message's index for its selection document order, so the
    /// loaded messages keep their order when older ones are put in front.
    transcript_order_base: u64,
    /// `(id, content key)` per item the list currently holds, to splice and
    /// remeasure when `messages` changes.
    transcript_items: Vec<(String, u64)>,
    /// Index of the newest own message (for the "Seen" receipt).
    transcript_last_own: Option<usize>,
    /// Jump to the end and follow the tail at the next render (a chat was
    /// just opened).
    transcript_reset: bool,
    /// `TEAMS_DEBUG_FRAMES`: when the last render started and the running
    /// average gap between renders, to spot frames that arrived late.
    frame_gap: Option<(std::time::Instant, (f32, u32))>,
    /// `TEAMS_DEBUG_FRAMES`: show the frame-gap flash until then, with its label.
    frame_flash: Option<(std::time::Instant, String)>,
    /// The last render asked for another frame (something was animating),
    /// so a long gap before the next one is a stall, not idleness.
    frame_expected: bool,
    /// `frame-profiler`: gpui's histograms as of the last log line, so each
    /// line reports the last second only.
    #[cfg(feature = "frame-profiler")]
    frame_profile_prev: Option<gpui::FrameDurationSnapshot>,
    #[cfg(not(feature = "frame-profiler"))]
    frame_profile_prev: (),
    /// The user scrolled the transcript since this conversation opened, so
    /// the fresh page must not re-pin them to the bottom.
    /// Whether the transcript was at its bottom when the chat view was last
    /// left (for the calendar): coming back re-mounts the transcript, whose
    /// text settles over a few frames, and an unpinned offset would be
    /// clamped by the shorter first layout and end up above the bottom.
    /// Whether the transcript was following its tail when it stopped being
    /// rendered (calendar, settings), so it can resume on return.
    transcript_following_on_leave: bool,
    /// `TEAMS_DEBUG_FRAMES`: (window start, renders in it, ms spent in
    /// `render()` building the element tree).
    frame_counter: Option<(std::time::Instant, u32, f32)>,
    /// Streamer mode: how to smudge mentions in message bodies (needs the
    /// window, so it's refreshed at the top of each render).
    body_smudge: Option<super::streamer::SmudgeStyle>,
    /// Streamer mode: every person's name we know of, longest first, for
    /// finding names in plain text (quoted replies flatten mentions to text).
    known_names: Vec<String>,
    /// Until when every frame lands at the bottom: right after a chat opens
    /// its rich-text views settle their heights over a few frames, and a
    /// one-shot scroll-to-bottom would leave the view short of the end (or
    /// snap it there later). Anchoring the bottom for a moment lets the
    /// content grow upward instead.
    /// (conversation, message id) of the last consumption horizon we sent.
    read_sent: Option<(String, String)>,
    /// Newest message timestamp any other member of the open chat has read.
    /// Own messages with a numeric id `<=` this are shown as "Seen".
    read_until: Option<i64>,
    /// Last known "read up to" per conversation, persisted, so "Seen" shows
    /// on the first frame of an opened chat instead of popping in after the
    /// fetch (the web client keeps these in its local store too).
    read_until_by_conv: HashMap<String, i64>,
    /// Each other member's read position in the open conversation (object
    /// id to message id), behind the "Seen by" list on a group's receipt.
    read_by_member: HashMap<String, i64>,
    /// The "Seen by" list over a group's receipt: anchor is the "Seen"
    /// label, panel the list.
    seen_hover: HoverIntent,
    /// The "who reacted" list over a reaction badge, and which badge
    /// (message id, reaction key) it belongs to.
    reaction_hover: HoverIntent,
    reaction_hover_key: Option<(String, String)>,
    /// A message to scroll to once its conversation has loaded (a forward
    /// header's link), paging back through history to find it.
    pending_jump: Option<PendingJump>,
    /// A message just jumped to, highlighted briefly so it stands out.
    flash_msg: Option<(String, std::time::Instant)>,
    /// Painted bounds of the header's members button: its menu opens from
    /// the button, wherever on it the click landed.
    members_btn_zone: Zone,

    sidebar_scroll: VirtualListScrollHandle,
    /// The text viewer's and the emoji picker's lists: eased wheel
    /// scrolling, a scrollbar and middle-click autoscroll like the rest.
    viewer_scroll: gpui::UniformListScrollHandle,
    viewer_smooth: SmoothScroll,
    viewer_bar: std::rc::Rc<ScrollbarState>,
    emoji_scroll: gpui::UniformListScrollHandle,
    emoji_smooth: SmoothScroll,
    emoji_bar: std::rc::Rc<ScrollbarState>,
    /// The sidebar, a cached child view fed by [`AppRoot::sidebar_data`].
    sidebar: Entity<SidebarView>,
    /// The message composer, a cached child view around `input`.
    composer: Entity<ComposerView>,
    /// The sidebar list offset as of the last render, to refresh the view
    /// when a wheel animation or autoscroll moves it.
    sidebar_offset_seen: Pixels,
    cal_scroll: ScrollHandle,
    /// Overlay scrollbar state per surface.
    transcript_bar: std::rc::Rc<ScrollbarState>,
    pub(super) settings_bar: std::rc::Rc<ScrollbarState>,
    /// Eased wheel scrolling per container.
    /// A middle-click autoscroll session, if one is running.
    autoscroll: Option<AutoScroll>,
    sidebar_smooth: SmoothScroll,
    transcript_smooth: SmoothScroll,
    cal_smooth: SmoothScroll,
    pub(super) settings_smooth: SmoothScroll,
    /// The thread panel's reply list: eased wheel and middle-click
    /// autoscroll, like every other scroller.
    thread_scroll: ScrollHandle,
    thread_smooth: SmoothScroll,
    input: Entity<TextareaState>,
    search: Entity<InputState>,
    /// The reaction picker's search box and what's typed in it.
    emoji_search: Entity<InputState>,
    emoji_query: String,
    emoji_focus_pending: bool,
    /// The Fluent emoji catalog (the official picker's categories, in
    /// order) and the tenant's custom emoji: cached, refreshed at startup.
    emoji_catalog: Vec<EmojiCategory>,
    custom_emoji: Vec<Emoticon>,
    /// A catalog key's Unicode, drawn until its artwork arrives.
    emoji_unicode: HashMap<String, String>,
    /// The same, keyed the other way and longest first, to find Fluent
    /// pictures for emoji in plain text (a reply card's quoted preview).
    emoji_by_unicode: Vec<(String, String)>,
    search_query: String,
    search_open: bool,
    /// What the search overlay is for: everything, or starting a chat
    /// (people only).
    search_mode: SearchMode,
    /// Focus the overlay's input on the next frame (opening code has no
    /// window in hand).
    search_focus_pending: bool,
    /// Message index under the pointer, for the hover action bar.
    hovered_msg: Option<MsgLoc>,
    /// Open reaction emoji picker: `(message id, anchor position)`.
    reaction_picker: Option<(String, gpui::Point<Pixels>)>,
    /// Open per-message overflow ("…") menu: `(message index, position)`.
    msg_menu: Option<(MsgLoc, gpui::Point<Pixels>)>,
    /// The link the message menu was opened on, if the right-click landed
    /// on one; else the menu offers the message's first link.
    menu_link: Option<String>,
    /// A recording's recap open over the chat: the video and its
    /// transcript side by side, as the official client's Recap tab.
    recap: Option<RecapView>,
    /// The recap's transcript search box.
    recap_search: Entity<InputState>,
    /// Downloads under way: their toast stays up until they end.
    downloads_active: usize,
    /// Transcripts already fetched, by the recording's Play link.
    transcripts: HashMap<String, Vec<crate::util::VttCue>>,
    /// The conversation a forward was started from (a thread's own id for a
    /// reply in a thread), until the target is picked.
    forward_source: Option<String>,
    /// A thread reply being edited in the thread panel's box, and the text
    /// to put there at the next render.
    thread_editing: Option<String>,
    thread_prefill_pending: Option<String>,
    /// A drag of the thread panel's edge: where it started (pointer x) and
    /// the width then.
    thread_resize: Option<(f32, f32)>,
    /// When a visible (non-silent) load of the chat list or of the open
    /// conversation began; the header and sidebar show a quiet glyph once
    /// it has run for a moment.
    loading_chats_since: Option<std::time::Instant>,
    loading_messages_since: Option<std::time::Instant>,
    /// The image menu (right-click on a picture, inline or in the lightbox):
    /// AMS object id and where to anchor it.
    image_menu: Option<(String, gpui::Point<Pixels>)>,
    /// Image whose full-resolution rendition is on its way to the clipboard.
    copy_image_pending: Option<String>,
    /// Images the service has no full-size rendition for (or the fetch
    /// failed): the inline one is the best we have.
    msg_images_no_full: std::collections::HashSet<String>,
    /// Open sidebar chat menu.
    sidebar_menu: Option<SidebarMenu>,
    /// The conversation folder tree (pinning, custom folders, the system
    /// "MutedChats" folder), with the version writes must echo.
    folders_state: Option<crate::api::models::FoldersResponse>,
    /// Our presence as the service last reported it.
    my_presence: Option<crate::api::models::Presence>,
    /// The avatar menu (status, status message, work location, sign out).
    presence_menu: Option<gpui::Point<Pixels>>,
    presence_submenu: Option<PresenceSub>,
    /// Where the avatar menu's status and work-location rows were painted,
    /// for their submenus to hang off.
    status_row_zone: std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<Pixels>>>>,
    location_row_zone: std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<Pixels>>>>,
    /// How long the next status set should last.
    /// The "Set status duration" dialog, while open.
    duration_dialog: Option<DurationDraft>,
    /// The status message is being typed in the avatar menu.
    status_editing: bool,
    status_input: Entity<InputState>,
    /// The "New section" dialog: the chat it will hold, and its name box.
    new_section_dialog: Option<String>,
    new_section_focus_pending: bool,
    section_name_input: Entity<InputState>,
    /// The official client's most-recently-used reaction keys, newest
    /// first, synced through the `recentReactions` user property.
    recent_reactions: Vec<String>,
    /// Message being replied to, shown as a chip over the composer.
    composing_reply: Option<ReplyTo>,
    /// Images pasted into the composer, staged until Enter sends them.
    pending_images: Vec<PendingImage>,
    /// Other files staged to send, shown beside the images.
    pending_files: Vec<PendingFile>,
    /// Files from outside are being dragged over the window: the transcript
    /// shows a drop zone.
    file_drag_over: bool,
    /// What shared files' cards show of them, by file url.
    file_previews: HashMap<String, FilePreview>,
    /// A text file open in full over the chat.
    text_viewer: Option<TextViewer>,
    /// A video playing, in its card or over the chat.
    video_player: Option<VideoPlayerView>,
    /// The player's picture as resolved for the frame being drawn.
    player_frame: Option<Arc<gpui::RenderImage>>,
    /// Uploads under way, by `<pending message id>/<file name>`: bytes
    /// landed so far, and the file's size.
    upload_progress: HashMap<String, (Arc<std::sync::atomic::AtomicU64>, u64)>,
    /// Text (an emoji) to insert into the composer on the next frame, which
    /// has the window the input needs.
    composer_insert_pending: Option<String>,
    /// A replacement queued for the composer (a picked mention going in
    /// over its `@query`), applied at the next render, where the window
    /// is at hand.
    composer_replace_pending: Option<(std::ops::Range<usize>, String)>,
    /// The @mention picker, while an `@query` is being typed.
    pub(super) mention_picker: Option<MentionPicker>,
    /// People picked into the composer so far: their `@name` becomes a
    /// mention when the message goes out.
    composer_mentions: Vec<crate::util::Mention>,
    /// The "new messages" line: drawn before the first message from someone
    /// else newer than this (the read position when the chat was opened
    /// unread), until the next chat is opened.
    unread_divider_after: Option<i64>,
    /// Others' availability by object id (the people in the sidebar and the
    /// open chat), refreshed with ours.
    presence_by_id: HashMap<String, String>,
    /// The open group's member list popover, while open.
    members_menu: Option<gpui::Point<Pixels>>,
    /// The status toast being shown and since when (it dismisses itself).
    status_shown: Option<(String, std::time::Instant)>,
    /// The last send that failed, kept so the toast can retry it.
    failed_send: Option<FailedSend>,
    /// Channels: replies per thread root, shown in the thread panel.
    channel_threads: HashMap<String, Vec<MessageVm>>,
    /// The thread panel's root message id, while open.
    open_thread: Option<String>,
    /// The panel sliding open (width eased from zero).
    thread_slide: Option<WidthTween>,
    /// The settings toggle flipped most recently and when, for its knob's
    /// slide.
    pub(super) toggle_flipped: Option<(&'static str, std::time::Instant)>,
    /// Our trouter endpoint id, which presence is registered under.
    endpoint_id: String,
    thread_input: Entity<TextareaState>,
    thread_focus_pending: bool,
    /// Focus the composer at the next render: a chat was just opened, so
    /// typing should go straight into it.
    composer_focus_pending: bool,
    /// The once-a-second repaint for a live meeting's timer is running.
    meeting_tick_running: bool,
    /// The roster peek attached to the open chat's live call, by call id.
    meeting_peek: Option<(String, crate::call::RosterPeek)>,
    /// Who that call's roster says is in it.
    meeting_roster: Vec<crate::call::CallParticipant>,
    thread_clear_pending: bool,
    thread_sending: bool,
    /// Id of our message being edited in the composer.
    editing_msg: Option<String>,
    /// Text to put in the composer on the next frame (needs the window).
    pending_prefill: Option<String>,
    /// Same for the status-message input in the avatar menu.
    pending_prefill_status: Option<String>,
    /// How often each reaction key has been used here; the hover bar shows
    /// the top three. Persisted.
    reaction_usage: HashMap<String, u32>,
    /// Reaction keys whose Fluent artwork has been asked of the CDN.
    reaction_art_requested: HashSet<String>,
    /// The reactor bar over the hovered message (`hovered_msg`): anchor is
    /// the bubble, panel the bar.
    msg_hover: HoverIntent,
    /// Painted bounds of the transcript column, so the hover zones stop at
    /// its edges (a bubble scrolled partly under the header still records
    /// its full bounds).
    transcript_zone: std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<Pixels>>>>,
    /// Where the sidebar menu's "Move to section" row was painted, for the
    /// submenu to hang off.
    section_row_zone: std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<Pixels>>>>,
    /// Calendar event whose full details dialog is open (double-click).
    event_modal: Option<EventVm>,
    /// Calendar event whose flyout is open (single click), and where.
    event_flyout: Option<(EventVm, gpui::Point<Pixels>)>,
    /// Every calendar Graph shows us (ours plus shared ones).
    graph_calendars: Vec<crate::api::models::GraphCalendar>,
    /// Graph event details (attendees, full body) by event id.
    event_details: HashMap<String, crate::api::models::GraphEvent>,
    /// Event ids whose details are being fetched.
    event_details_pending: HashSet<String>,
    /// The "Calendars" toggle menu in the calendar toolbar.
    calendars_menu: Option<gpui::Point<Pixels>>,
    /// Events from shared calendars, merged into `events` on load.
    shared_events: Vec<EventVm>,
    /// The default calendar's events (the Teams feed), kept apart so a
    /// shared calendar's reload doesn't drop them.
    own_events: Vec<EventVm>,
    /// Whether our window is the active one (no notification for the open
    /// chat while it is).
    window_active: bool,
    /// The decoded notification sound, once fetched.
    notify_sound: Option<Arc<crate::notify::Sound>>,
    /// Our main window, to bring it forward from a notification click.
    window_handle: gpui::AnyWindowHandle,
    /// AMS object id of the message image expanded in the lightbox overlay.
    lightbox: Option<String>,
    /// Lightbox zoom factor: 1.0 = fit-to-window, up to 8x.
    lightbox_zoom: f32,
    /// Lightbox pan offset in px, applied relative to the centered position.
    lightbox_pan: (f32, f32),
    /// Last mouse position while dragging to pan the lightbox image.
    lightbox_drag: Option<(f32, f32)>,
    /// True once a lightbox drag actually moved (suppresses the click toggle).
    lightbox_dragged: bool,
    /// Display-time of the last cached message per conversation, plus which
    /// conversations we've already checked on disk (for cache prefetching).
    cache_last_time: HashMap<String, String>,
    cache_checked: std::collections::HashSet<String>,
    /// Intrinsic pixel dimensions of fetched message images, keyed by object
    /// id (used to size the lightbox precisely for zooming).
    msg_image_dims: HashMap<String, (f32, f32)>,
    people_results: Vec<Person>,
    message_hits: Vec<MessageHit>,
    recent_shown: usize,
    sidebar_collapsed: bool,
    /// Live sidebar slide, if the panel is animating open or closed.
    sidebar_slide: Option<WidthTween>,
    sidebar_rendered_width: f32,
    /// Set on titlebar mouse-down; the window move starts on the next
    /// mouse-move, so an in-place double-click still delivers click events.
    pub(super) titlebar_move_armed: bool,

    sending: bool,
    pending_clear: bool,
    status: Option<String>,
    poll_tick: u64,

    /// The active native call, if any. Rendered as a full-screen surface.
    call: Option<CallHandle>,
    /// Whether the local mic is muted in the active call.
    call_muted: bool,
    /// Whether our camera is on in the active call.
    call_camera: bool,
    /// Camera to send from when toggled on in a call.
    call_camera_source: crate::call::media::CameraSource,
    /// Mic/speaker in use for the call (`None` = system default).
    call_mic_device: Option<String>,
    call_speaker_device: Option<String>,
    /// The in-call device popover, when open (device lists loaded on open).
    call_devices: Option<CallDevices>,
    /// User preferences (theme, meeting window).
    pub(super) prefs: Prefs,
    /// The settings page, when it's showing instead of the app.
    pub(super) settings_page: Option<SettingsPage>,
    pub(super) settings_search: Entity<InputState>,
    pub(super) settings_scroll: ScrollHandle,
    pub(super) settings_theme_menu_open: bool,
    /// The separate meeting window, while one is open.
    call_window: Option<gpui::WindowHandle<gpui_component::Root>>,
    /// Set between asking for the meeting window and it existing (opening is
    /// deferred: the window's first frame renders our surface, which can't
    /// happen while we're mid-update).
    call_window_opening: bool,
    /// Whether we're sharing our screen in the active call.
    call_sharing: bool,
    /// When Share was last pressed: the button stays "on" while the desktop's
    /// source picker is open, then follows the media plane.
    call_share_requested: Option<std::time::Instant>,
    /// GPU-ready images for the latest video frame per slot (keyed by slot,
    /// cached by frame seq so a repaint doesn't re-upload).
    video_images: HashMap<usize, (u64, Arc<gpui::RenderImage>)>,
    /// When media came up, for the call timer.
    call_connected_at: Option<std::time::Instant>,
    /// Meeting title shown in the call surface (from the link).
    call_title: String,
    /// Pre-join screen (devices, mute) shown before actually joining.
    prejoin: Option<PreJoin>,
    /// True while a repaint tick is running for the call/pre-join surfaces
    /// (level meter, timer).
    call_tick_running: bool,
    /// Warm calling session (Skype token, calling Trouter, registration) kept
    /// alive so joins are fast.
    calling: Arc<CallingSession>,
}

/// Which device picker is expanded on the pre-join screen.
#[derive(Clone, Copy, PartialEq, Eq)]
enum DevicePicker {
    Mic,
    Speaker,
    Camera,
}

/// User preferences, persisted as `prefs.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub theme: ThemePreference,
    /// Open meetings/calls in their own window instead of over the main one.
    pub meeting_window: bool,
    /// Tell the service what we've read (others then see "Seen"); off means
    /// chats we read here stay unread elsewhere.
    pub read_receipts: bool,
    /// Hide who you talk to: names are smudged and profile pictures give way
    /// to initials, for screen sharing or recording.
    pub streamer_mode: bool,
    /// Graph calendar ids ticked in the calendar's "Calendars" menu (every
    /// calendar but the default one starts unticked).
    #[serde(default)]
    pub shown_calendars: Vec<String>,
    /// Desktop notifications for new messages.
    #[serde(default = "default_true")]
    pub notifications: bool,
    /// Play Teams' notification sound with them.
    #[serde(default = "default_true")]
    pub notification_sound: bool,
    /// The thread panel's width, dragged at its edge.
    #[serde(default = "default_thread_w")]
    pub thread_panel_w: f32,
    /// Attachments go out under a made-up name (extension kept) unless a
    /// staged one is switched back by its mask button.
    #[serde(default = "default_true")]
    pub anonymise_file_names: bool,
    /// The video player's loudness, 0 to 1.
    #[serde(default = "default_volume")]
    pub video_volume: f32,
}

fn default_volume() -> f32 {
    1.0
}

fn default_true() -> bool {
    true
}

fn default_thread_w() -> f32 {
    THREAD_PANEL_W
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            theme: ThemePreference::System,
            meeting_window: true,
            read_receipts: true,
            streamer_mode: false,
            anonymise_file_names: true,
            video_volume: 1.0,
            shown_calendars: Vec::new(),
            notifications: true,
            notification_sound: true,
            thread_panel_w: THREAD_PANEL_W,
        }
    }
}

impl Prefs {
    fn load() -> Self {
        store::load::<Prefs>("prefs.json").unwrap_or_default()
    }

    fn save(&self) {
        store::save("prefs.json", self);
    }
}

/// The window a meeting lives in when [`Prefs::meeting_window`] is on: a thin
/// view that renders the app's pre-join/call surface and repaints with it.
pub struct CallWindow {
    app: Entity<AppRoot>,
}

impl CallWindow {
    fn new(app: Entity<AppRoot>, cx: &mut Context<Self>) -> Self {
        cx.observe(&app, |_, _, cx| cx.notify()).detach();
        Self { app }
    }
}

impl Render for CallWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let app = self.app.clone();
        let content = app.update(cx, |app, cx| {
            if app.prejoin.is_some() {
                app.render_prejoin(window, cx)
            } else if app.call.is_some() {
                app.render_call_overlay(window, cx)
            } else {
                div().into_any_element()
            }
        });
        super::chrome::window_frame(content, window, cx)
    }
}

/// The in-call "Devices" popover: current mic/speaker lists.
struct CallDevices {
    inputs: Vec<AudioDevice>,
    outputs: Vec<AudioDevice>,
}

/// State of the pre-join screen: what the user is about to join with.
struct PreJoin {
    url: String,
    title: String,
    mic_on: bool,
    camera_on: bool,
    mic_device: Option<String>,
    speaker_device: Option<String>,
    /// Chosen camera (V4L2 index); `None` = the first one.
    camera_device: Option<u32>,
    inputs: Vec<AudioDevice>,
    outputs: Vec<AudioDevice>,
    /// Cameras, as picker entries (id = V4L2 index).
    cameras: Vec<AudioDevice>,
    picker: Option<DevicePicker>,
    preview: Option<MicPreview>,
    /// Live camera frames while the camera is toggled on.
    camera_preview: Option<crate::call::media::CameraPreview>,
    /// Keyboard focus while the screen is up (Esc cancels, Enter joins).
    focus: FocusHandle,
}

impl PreJoin {
    fn new(url: &str, cx: &mut Context<AppRoot>) -> Self {
        let (inputs, outputs) = list_devices();
        let cameras = crate::call::media::list_cameras()
            .into_iter()
            .map(|c| AudioDevice { id: c.index.to_string(), name: c.name })
            .collect();
        Self {
            url: url.to_string(),
            title: meeting_title(url),
            mic_on: true,
            camera_on: false,
            mic_device: None,
            speaker_device: None,
            camera_device: None,
            inputs,
            outputs,
            cameras,
            picker: None,
            preview: Some(MicPreview::start(None)),
            camera_preview: None,
            focus: cx.focus_handle(),
        }
    }

    fn restart_preview(&mut self) {
        self.preview = None; // stop the old one first
        self.preview = self.mic_on.then(|| MicPreview::start(self.mic_device.clone()));
    }

    fn restart_camera_preview(&mut self) {
        self.camera_preview = None; // release the device before reopening it
        if self.camera_on {
            self.camera_preview = Some(crate::call::media::CameraPreview::start(self.camera_source()));
        }
    }

    fn device_name(list: &[AudioDevice], id: Option<&str>) -> String {
        Self::device_name_or(list, id, "System default")
    }

    fn device_name_or(list: &[AudioDevice], id: Option<&str>, default: &str) -> String {
        match id {
            Some(id) => list
                .iter()
                .find(|d| d.id == id)
                .map(|d| d.name.clone())
                .unwrap_or_else(|| "Unknown device".into()),
            None => default.into(),
        }
    }

    /// What "default camera" means: the first one, if any.
    fn camera_default_label(&self) -> String {
        match self.cameras.first() {
            Some(c) => format!("Default ({})", c.name),
            None => "No camera found".into(),
        }
    }

    /// The camera the call will send from.
    fn camera_source(&self) -> crate::call::media::CameraSource {
        if std::env::var("TEAMS_DEBUG_CAMERA").as_deref() == Ok("test") {
            return crate::call::media::CameraSource::TestPattern;
        }
        crate::call::media::CameraSource::Device(self.camera_device.unwrap_or(0))
    }
}

/// A short human title for a meeting link.
fn meeting_title(url: &str) -> String {
    if url.contains("/meet/") {
        "Teams meeting".to_string()
    } else if url.starts_with("8:") {
        "Call".to_string()
    } else {
        "Meeting".to_string()
    }
}

impl AppRoot {
    pub fn new(
        client: Arc<TeamsClient>,
        rt: tokio::runtime::Handle,
        my_id: String,
        my_name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let prefs = Prefs::load();
        let dark = prefers_dark(prefs.theme, cx);
        CpntTheme::change(if dark { ThemeMode::Dark } else { ThemeMode::Light }, Some(window), cx);
        Self::tint_links(cx);
        set_preference(prefs.theme, cx);
        // "System" follows the desktop live: re-resolve when its appearance changes.
        let this = cx.entity();
        window
            .observe_window_appearance(move |window, cx| {
                this.update(cx, |app, cx| {
                    let pref = app.prefs.theme;
                    if pref == ThemePreference::System {
                        app.set_theme_preference(pref, window, cx);
                    }
                })
            })
            .detach();
        let sidebar_scroll = VirtualListScrollHandle::new();
        let sidebar_bar = ScrollbarState::new();
        let sidebar = {
            let app = cx.entity().downgrade();
            let empty = SidebarData {
                rows: Vec::new(),
                selected: None,
                chat_view: true,
                calendar_active: false,
                look: Look { streamer: prefs.streamer_mode, avatars: Arc::new(HashMap::new()) },
                my_id: my_id.clone(),
                my_name: my_name.clone(),
                my_availability: None,
                presence: HashMap::new(),
                loading: false,
            };
            let scroll = sidebar_scroll.clone();
            cx.new(move |_| SidebarView::new(app, empty, scroll, sidebar_bar))
        };
        let settings_search = cx.new(|cx| InputState::new(window, cx).placeholder("Search settings"));
        cx.subscribe(&settings_search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        let recap_search = cx.new(|cx| InputState::new(window, cx).placeholder("Search transcript"));
        cx.subscribe(&recap_search, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();

        let input =
            cx.new(|cx| {
                // A textarea that wraps and grows with the message (up to eight
                // lines); Enter sends, Shift+Enter breaks a line.
                TextareaState::new(window, cx)
                    .placeholder("Type a message, press Enter")
                    .auto_grow(1, 8)
                    .submit_on_enter(true)
            });
        let composer = {
            let app = cx.entity().downgrade();
            cx.new(|_| ComposerView::new(app, input.clone()))
        };
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search people and chats"));
        let status_input = cx.new(|cx| InputState::new(window, cx).placeholder("What's your status?"));
        let section_name_input = cx.new(|cx| InputState::new(window, cx).placeholder("Section name"));
        let thread_input = cx.new(|cx| TextareaState::new(window, cx).placeholder("Reply in thread").auto_grow(1, 6).submit_on_enter(true));
        cx.subscribe(&thread_input, |this, _, event: &InputEvent, cx| {
            if let InputEvent::PressEnter { shift: false, .. } = event {
                this.send_thread_reply(cx);
            }
        })
        .detach();
        cx.subscribe(&section_name_input, |this, _, event: &InputEvent, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.create_section(cx);
            }
        })
        .detach();
        let emoji_search = cx.new(|cx| InputState::new(window, cx).placeholder("Search emoji"));
        cx.subscribe(&emoji_search, |this, input, event: &InputEvent, cx| match event {
            InputEvent::Change => {
                this.emoji_query = input.read(cx).value().to_string();
                cx.notify();
            }
            InputEvent::PressEnter { .. } => this.pick_first_emoji(cx),
            _ => {}
        })
        .detach();
        cx.subscribe(&status_input, |this, _, event: &InputEvent, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.save_status_message(cx);
            }
        })
        .detach();

        cx.subscribe(&input, |this, _input, event: &InputEvent, cx| match event {
            // Shift+Enter is a line break; plain Enter sends, or takes the
            // mention picker's choice while it's up.
            InputEvent::PressEnter { shift: false, .. } => {
                if this.mention_picker.is_some() {
                    this.pick_selected_mention(cx);
                } else {
                    this.send_current_message(cx);
                }
            }
            InputEvent::Change => this.update_mention_picker(cx),
            _ => {}
        })
        .detach();
        cx.subscribe(&search, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.search_query = input.read(cx).value().to_string();
                this.run_people_search(cx);
                cx.notify();
            }
        })
        .detach();

        // Real-time-ish updates: poll the open conversation every few seconds and
        // refresh the sidebar periodically.
        cx.spawn(async move |this, cx| {
            let mut n = 0u64;
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(3))
                    .await;
                let alive = this.update(cx, |this, cx| {
                    // Trouter push handles immediacy; poll as a periodic backstop.
                    if this.selected.is_some() && n % 5 == 0 {
                        this.load_messages(true, cx);
                    }
                    if n % 10 == 0 {
                        this.load_updates(true, cx);
                    }
                    if n % 20 == 0 {
                        this.refresh_presence(cx);
                    }
                    // Keep our presence endpoint fresh (every five minutes);
                    // Busy while a call is up.
                    if n % 100 == 0 && n > 0 {
                        let activity = if this.call.is_some() { "InACall" } else { "Available" };
                        this.register_presence_endpoint(activity, cx);
                    }
                    this.poll_tick = n;
                });
                if alive.is_err() {
                    break;
                }
                n += 1;
            }
        })
        .detach();

        let mut this = Self {
            client,
            rt,
            my_id,
            my_name,
            focus_handle: cx.focus_handle(),
            video_focus: cx.focus_handle(),
            video_focus_pending: false,
            dark,
            view: match std::env::var("TEAMS_VIEW").as_deref() {
                Ok("calendar") => AppView::Calendar,
                _ => AppView::Chat,
            },
            folders: Vec::new(),
            recent: Vec::new(),
            teams: Vec::new(),
            events: Vec::new(),
            cal_view: CalView::WorkWeek,
            cal_anchor: chrono::Local::now().date_naive(),
            expanded: HashMap::new(),
            names: HashMap::new(),
            avatars: Arc::new(HashMap::new()),
            avatars_requested: std::collections::HashSet::new(),
            messages_sync: None,
            messages_back: None,
            messages_back_loading: false,
            updates_sync_token: None,
            updates_cold_at: None,
            names_attempted: std::collections::HashSet::new(),
            read_receipts_at: None,
            read_sent: None,
            transcript_list: ListState::new(0, ListAlignment::Bottom, px(600.)),
            body_states: HashMap::new(),
            transcript_order_base: 0,
            transcript_items: Vec::new(),
            transcript_last_own: None,
            transcript_reset: false,
            frame_gap: None,
            frame_flash: None,
            frame_expected: false,
            frame_profile_prev: Default::default(),
            transcript_following_on_leave: false,
            frame_counter: None,
            body_smudge: None,
            known_names: Vec::new(),
            msg_images: HashMap::new(),
            msg_images_requested: std::collections::HashSet::new(),
            msg_images_full: HashMap::new(),
            msg_image_full_dims: HashMap::new(),
            msg_images_full_requested: std::collections::HashSet::new(),
            reaction_images: load_reaction_images(),
            emoji_anim: HashMap::new(),
            emoji_anim_requested: std::collections::HashSet::new(),
            selected: None,
            selected_title: "Select a chat".into(),
            messages: Vec::new(),
            last_message_id: None,
            read_until: None,
            read_until_by_conv: store::load::<HashMap<String, i64>>("read-horizons.json").unwrap_or_default(),
            read_by_member: HashMap::new(),
            // The lists touch their anchors, so they need hardly any grace;
            // like tooltips, they open only once the pointer has rested.
            seen_hover: HoverIntent::default()
                .with_grace(Duration::from_millis(80))
                .with_open_delay(Duration::from_millis(350)),
            reaction_hover: HoverIntent::default()
                .with_grace(Duration::from_millis(80))
                .with_open_delay(Duration::from_millis(350)),
            reaction_hover_key: None,
            pending_jump: None,
            flash_msg: None,
            members_btn_zone: Zone::default(),
            sidebar_scroll: sidebar_scroll.clone(),
            viewer_scroll: gpui::UniformListScrollHandle::new(),
            viewer_smooth: SmoothScroll::default(),
            viewer_bar: ScrollbarState::new(),
            emoji_scroll: gpui::UniformListScrollHandle::new(),
            emoji_smooth: SmoothScroll::default(),
            emoji_bar: ScrollbarState::new(),
            sidebar,
            composer,
            sidebar_offset_seen: px(0.),
            cal_scroll: ScrollHandle::new(),
            transcript_bar: ScrollbarState::new(),
            settings_bar: ScrollbarState::new(),
            autoscroll: None,
            sidebar_smooth: SmoothScroll::default(),
            transcript_smooth: SmoothScroll::default(),
            cal_smooth: SmoothScroll::default(),
            settings_smooth: SmoothScroll::default(),
            thread_scroll: ScrollHandle::new(),
            thread_smooth: SmoothScroll::default(),
            input,
            search,
            search_query: String::new(),
            emoji_search,
            emoji_query: String::new(),
            emoji_focus_pending: false,
            emoji_catalog: Vec::new(),
            custom_emoji: Vec::new(),
            emoji_unicode: HashMap::new(),
            emoji_by_unicode: Vec::new(),
            search_open: false,
            search_mode: SearchMode::All,
            search_focus_pending: false,
            hovered_msg: None,
            reaction_picker: None,
            msg_menu: None,
            menu_link: None,
            recap: None,
            recap_search,
            transcripts: HashMap::new(),
            downloads_active: 0,
            forward_source: None,
            thread_editing: None,
            thread_prefill_pending: None,
            thread_resize: None,
            image_menu: None,
            copy_image_pending: None,
            msg_images_no_full: std::collections::HashSet::new(),
            sidebar_menu: None,
            folders_state: None,
            my_presence: None,
            presence_menu: None,
            presence_submenu: None,
            status_row_zone: Default::default(),
            location_row_zone: Default::default(),
            duration_dialog: None,
            status_editing: false,
            status_input,
            new_section_dialog: None,
            new_section_focus_pending: false,
            section_name_input,
            recent_reactions: Vec::new(),
            composing_reply: None,
            pending_images: Vec::new(),
            pending_files: Vec::new(),
            file_drag_over: std::env::var_os("TEAMS_DEBUG_DROPZONE").is_some(),
            file_previews: HashMap::new(),
            text_viewer: None,
            video_player: None,
            player_frame: None,
            upload_progress: HashMap::new(),
            composer_insert_pending: None,
            composer_replace_pending: None,
            mention_picker: None,
            composer_mentions: Vec::new(),
            unread_divider_after: None,
            presence_by_id: HashMap::new(),
            members_menu: None,
            status_shown: None,
            failed_send: None,
            channel_threads: HashMap::new(),
            open_thread: None,
            thread_slide: None,
            toggle_flipped: None,
            endpoint_id: String::new(),
            thread_input,
            thread_focus_pending: false,
            composer_focus_pending: false,
            meeting_tick_running: false,
            meeting_peek: None,
            meeting_roster: Vec::new(),
            thread_clear_pending: false,
            thread_sending: false,
            editing_msg: None,
            pending_prefill: None,
            pending_prefill_status: None,
            reaction_usage: store::load("reaction-usage.json").unwrap_or_default(),
            reaction_art_requested: HashSet::new(),
            msg_hover: HoverIntent::default(),
            transcript_zone: Default::default(),
            section_row_zone: Default::default(),
            event_modal: None,
            event_flyout: None,
            graph_calendars: Vec::new(),
            event_details: HashMap::new(),
            event_details_pending: HashSet::new(),
            calendars_menu: None,
            shared_events: Vec::new(),
            own_events: Vec::new(),
            window_active: true,
            notify_sound: None,
            window_handle: window.window_handle(),
            lightbox: None,
            lightbox_zoom: 1.0,
            lightbox_pan: (0., 0.),
            lightbox_drag: None,
            lightbox_dragged: false,
            cache_last_time: HashMap::new(),
            cache_checked: std::collections::HashSet::new(),
            msg_image_dims: HashMap::new(),
            people_results: Vec::new(),
            message_hits: Vec::new(),
            recent_shown: RECENT_PAGE,
            sidebar_collapsed: false,
            sidebar_slide: None,
            sidebar_rendered_width: SIDEBAR_W,
            titlebar_move_armed: false,
            sending: false,
            pending_clear: false,
            status: None,
            loading_chats_since: None,
            loading_messages_since: None,
            poll_tick: 0,
            call: None,
            call_muted: false,
            call_camera: false,
            call_camera_source: crate::call::media::CameraSource::Device(0),
            call_mic_device: None,
            call_speaker_device: None,
            call_devices: None,
            prefs,
            settings_page: None,
            settings_search,
            settings_scroll: ScrollHandle::new(),
            settings_theme_menu_open: false,
            call_window: None,
            call_window_opening: false,
            call_sharing: false,
            call_share_requested: None,
            video_images: HashMap::new(),
            call_connected_at: None,
            call_title: String::new(),
            prejoin: None,
            call_tick_running: false,
            calling: CallingSession::new(),
        };
        // Marks a session boundary in the log and proves which binary is
        // running — a report with no "app start" line means an old build.
        reflow_log(concat!("app start (built ", env!("BUILD_STAMP"), ")"));
        this.hydrate_from_cache();
        // Kick off avatar loads for the hydrated sidebar immediately — cached
        // photos come off disk before the live refresh returns, so the first
        // frames show real avatars instead of initials.
        this.fetch_avatars(cx);
        if !this.messages.is_empty() {
            let sender_ids: Vec<String> = this
                .messages
                .iter()
                .filter_map(|m| m.sender_id.clone())
                .collect();
            this.fetch_avatars_for(sender_ids, cx);
            let image_ids: Vec<String> = this
                .messages
                .iter()
                .flat_map(|m| m.images.iter().map(|i| i.id.clone()))
                .collect();
            this.fetch_message_images(image_ids, cx);
            this.fetch_recording_thumbs(cx);
            this.fetch_emoji_anims(cx);
        }
        this.start_realtime(cx);
        // Warm the calling session in the background so the first join is fast.
        this.calling.prewarm(&this.rt, this.client.tokens().clone());
        // Dev hook: TEAMS_DEBUG_PREJOIN=<meeting link> opens the pre-join screen
        // at startup so the call UI can be iterated on without clicking around.
        if let Ok(url) = std::env::var("TEAMS_DEBUG_PREJOIN") {
            this.start_call(&url, cx);
            // TEAMS_DEBUG_PREJOIN_PICKER=mic|speaker: open a device list too.
            if let (Some(p), Ok(which)) = (&mut this.prejoin, std::env::var("TEAMS_DEBUG_PREJOIN_PICKER")) {
                p.picker = match which.as_str() {
                    "mic" => Some(DevicePicker::Mic),
                    "speaker" => Some(DevicePicker::Speaker),
                    "camera" => Some(DevicePicker::Camera),
                    _ => None,
                };
            }
        }
        // TEAMS_DEBUG_JOIN=<meeting link>: skip the pre-join and join right away.
        // TEAMS_DEBUG_CAMERA=test additionally sends a synthetic camera pattern
        // once connected (headless video pipeline check).
        if let Ok(url) = std::env::var("TEAMS_DEBUG_JOIN") {
            this.start_call(&url, cx);
            this.join_from_prejoin(cx);
            if std::env::var("TEAMS_DEBUG_CAMERA").as_deref() == Ok("test") {
                cx.spawn(async move |this, cx| {
                    loop {
                        cx.background_executor().timer(Duration::from_millis(500)).await;
                        let done = this
                            .update(cx, |this, cx| {
                                let Some(call) = &this.call else { return true };
                                if !matches!(call.state(), CallState::Connected) {
                                    return false;
                                }
                                this.call_camera = true;
                                call.set_camera(Some(crate::call::media::CameraSource::TestPattern));
                                cx.notify();
                                true
                            })
                            .unwrap_or(true);
                        if done {
                            break;
                        }
                    }
                })
                .detach();
            }
        }
        // Leave any active call gracefully on quit, waiting for the `/leave` to
        // go out so we don't linger as a ghost participant.
        cx.on_app_quit(move |this, _cx| {
            let call = this.call.take();
            async move {
                if let Some(call) = call {
                    call.leave_and_wait().await;
                }
            }
        })
        .detach();
        this.load_updates(false, cx);
        this.refresh_folders(cx);
        // For screenshots: files to stage on the composer at startup
        // (TEAMS_STAGE_FILES, PATH-style list), as a drop would.
        if let Some(list) = std::env::var_os("TEAMS_STAGE_FILES") {
            let paths: Vec<std::path::PathBuf> = std::env::split_paths(&list).collect();
            this.stage_files(&paths, cx);
        }
        this.refresh_presence(cx);
        this.load_recent_reactions(cx);
        this.load_emoji_catalog(cx);
        this.load_notification_sound(cx);
        // A click on a notification brings the window forward and opens the
        // chat it was about (the tag is the conversation id).
        let me = cx.entity().downgrade();
        cx.on_system_notification_response(move |response, cx| {
            let conv = response.tag.to_string();
            cx.activate(true);
            let _ = me.update(cx, |this, cx| {
                let handle = this.window_handle;
                let _ = handle.update(cx, |_, window, _| window.activate_window());
                let title = this.find_chat(&conv).map(|c| c.title.clone()).unwrap_or_else(|| "Chat".into());
                this.view = AppView::Chat;
                this.settings_page = None;
                this.select_conversation(conv, title, cx);
            });
        });
        // If we restored an open conversation, refresh it and jump to the end.
        if this.selected.is_some() {
            this.load_messages(true, cx);
            this.transcript_reset = true;
        }
        this.load_calendar(cx);
        this.scroll_cal_to_morning(cx);
        this
    }

    /// Tell the presence service this client is an online endpoint (see
    /// `TeamsClient::register_presence_endpoint`). Re-sent periodically and
    /// when our activity changes; without it the account sits at Away.
    fn register_presence_endpoint(&mut self, activity: &'static str, cx: &mut Context<Self>) {
        if self.endpoint_id.is_empty() {
            return;
        }
        let client = self.client.clone();
        let epid = self.endpoint_id.clone();
        let availability = if activity == "InACall" { "Busy" } else { "Available" };
        self.spawn_api(
            cx,
            async move { client.register_presence_endpoint(&epid, availability, activity).await },
            |this, result, cx| match result {
                Ok(()) => this.refresh_presence(cx),
                Err(e) => log::warn!("presence endpoint not registered: {e:#}"),
            },
        );
    }

    /// Start the Trouter push client and drain its events on the UI thread.
    /// Real-time updates augment polling; if the socket fails, polling covers it.
    fn start_realtime(&mut self, cx: &mut Context<Self>) {
        use futures::StreamExt as _;
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<TrouterEvent>();
        let tokens = self.client.tokens().clone();
        let epid = uuid::Uuid::new_v4().to_string();
        self.endpoint_id = epid.clone();
        self.rt.spawn(run_trouter(tokens, epid, tx));
        self.register_presence_endpoint("Available", cx);
        cx.spawn(async move |this, cx| {
            while let Some(ev) = rx.next().await {
                if this
                    .update(cx, |this, cx| this.on_trouter_event(ev, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn on_trouter_event(&mut self, ev: TrouterEvent, cx: &mut Context<Self>) {
        // Refresh the open conversation immediately when it gets a new message.
        let open = self.selected.as_deref() == Some(ev.conversation_id.as_str());
        if open {
            self.load_messages(true, cx);
        }
        if let Some(msg) = ev.message {
            self.note_pushed_message(&ev.conversation_id, &msg, open, cx);
            self.maybe_notify(&ev.conversation_id, msg, open, cx);
        }
    }

    /// A pushed message reaches the sidebar at once: the chat's preview,
    /// time and unread badge come from the push, and it moves to the top of
    /// its list; a delta `/updates` follows for the rest (and for a chat
    /// the sidebar doesn't have yet).
    fn note_pushed_message(&mut self, conv_id: &str, msg: &crate::realtime::PushMessage, open: bool, cx: &mut Context<Self>) {
        if !matches!(msg.message_type.as_str(), "RichText/Html" | "Text" | "RichText/Media_Card") {
            return;
        }
        let from_me = msg.sender_mri == format!("8:orgid:{}", self.my_id);
        let preview = Preview::line(&msg.content, from_me);
        // Teams message ids are the send time in epoch milliseconds.
        let time = msg
            .id
            .parse::<i64>()
            .ok()
            .and_then(chrono::DateTime::<chrono::Utc>::from_timestamp_millis)
            .unwrap_or_else(chrono::Utc::now)
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let mut found = false;
        for c in self
            .folders
            .iter_mut()
            .flat_map(|f| f.chats.iter_mut())
            .chain(self.recent.iter_mut())
            .chain(self.teams.iter_mut().flat_map(|t| t.channels.iter_mut()))
        {
            if c.id == conv_id {
                found = true;
                c.preview = preview.text.clone();
                c.preview_icon = preview.icon;
                c.last_time = Some(time.clone());
                c.last_id = Some(msg.id.clone());
                if !from_me && !(open && self.window_active) {
                    c.unread = true;
                }
            }
        }
        if found {
            self.recent.sort_by(|a, b| b.last_time.cmp(&a.last_time));
            cx.notify();
        }
        self.load_updates(true, cx);
    }

    /// Desktop-notify a new message unless it's ours, the chat is open in an
    /// active window, the chat is muted, we're on Do not disturb, or the
    /// user turned notifications off. `TEAMS_NO_NOTIFY=1` disables them
    /// outright (headless runs).
    fn maybe_notify(&self, conv_id: &str, msg: crate::realtime::PushMessage, open: bool, cx: &mut Context<Self>) {
        if !self.prefs.notifications || std::env::var_os("TEAMS_NO_NOTIFY").is_some() {
            return;
        }
        if msg.sender_mri == format!("8:orgid:{}", self.my_id) {
            return;
        }
        if open && self.window_active {
            return;
        }
        if !matches!(msg.message_type.as_str(), "RichText/Html" | "Text" | "RichText/Media_Card") {
            return;
        }
        if self.is_muted(conv_id) {
            return;
        }
        if self.my_presence.as_ref().and_then(|p| p.availability.as_deref()) == Some("DoNotDisturb") {
            return;
        }
        let chat = self.find_chat(conv_id);
        let group = chat.is_some_and(|c| c.user_id.is_none() && c.member_ids.len() >= 2);
        let sender = if msg.sender_name.is_empty() { "Someone".to_string() } else { msg.sender_name.clone() };
        let title = match chat {
            Some(c) if group || c.user_id.is_none() => format!("{sender} in {}", c.title),
            _ => sender.clone(),
        };
        let mut body: String = html_to_text(&msg.content).trim().replace('\n', " ");
        if body.is_empty() {
            body = "Sent a message".into();
        }
        if body.chars().count() > 160 {
            body = body.chars().take(157).collect::<String>() + "…";
        }
        // The tag is the conversation id: a newer message replaces the last
        // notification for the same chat, and the click handler knows where
        // to go.
        // The sender's picture when we have it, else the app icon: GNOME
        // draws the desktop entry's icon desaturated in the banner's header,
        // and only a picture given with the notification shows in colour.
        let image = msg
            .sender_mri
            .strip_prefix("8:orgid:")
            .and_then(|uid| store::load_image(&format!("avatar-{uid}")))
            .and_then(|bytes| crate::notify::notification_avatar(&bytes))
            .or_else(|| crate::notify::installed_icon_path().filter(|p| p.exists()).map(gpui::SystemNotificationImage::Path));
        cx.show_system_notification(gpui::SystemNotification {
            tag: SharedString::from(conv_id.to_string()),
            title: SharedString::from(title),
            body: SharedString::from(body),
            actions: Vec::new(),
            image,
        });
        if self.prefs.notification_sound {
            if let Some(sound) = &self.notify_sound {
                sound.play();
            }
        }
    }

    /// Fetch Teams' notification sound once (disk-cached) and decode it.
    fn load_notification_sound(&mut self, cx: &mut Context<Self>) {
        if let Some(bytes) = store::load_image("notification-sound.mp3") {
            match crate::notify::Sound::from_mp3(bytes) {
                Ok(s) => self.notify_sound = Some(Arc::new(s)),
                Err(e) => log::warn!("notification sound: {e:#}"),
            }
            return;
        }
        let client = self.client.clone();
        self.spawn_api(
            cx,
            async move { client.fetch_public(crate::notify::SOUND_URL).await },
            |this, result, _| match result {
                Ok(bytes) => {
                    store::save_image("notification-sound.mp3", &bytes);
                    match crate::notify::Sound::from_mp3(bytes) {
                        Ok(s) => this.notify_sound = Some(Arc::new(s)),
                        Err(e) => log::warn!("notification sound: {e:#}"),
                    }
                }
                Err(e) => log::warn!("notification sound: {e:#}"),
            },
        );
    }

    /// A meeting link was activated: open the pre-join screen (devices, mute)
    /// rather than joining blind. The actual join is [`Self::join_from_prejoin`].
    fn start_call(&mut self, url: &str, cx: &mut Context<Self>) {
        if self.call.is_some() {
            return; // already in a call
        }
        if let Err(e) = crate::call::Target::parse(url) {
            log::warn!("not a joinable meeting link ({e}): {url}");
            self.status = Some("Can't join: this meeting link isn't in a form the app understands yet.".into());
            cx.notify();
            return;
        }
        self.prejoin = Some(PreJoin::new(url, cx));
        self.open_call_window(cx);
        self.start_call_tick(cx);
        cx.notify();
    }

    /// Repaint ~20×/s while the pre-join or call surface is up, so the level
    /// meter and call timer move. Stops itself when neither is showing.
    fn start_call_tick(&mut self, cx: &mut Context<Self>) {
        if self.call_tick_running {
            return;
        }
        self.call_tick_running = true;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(50)).await;
            let keep = this.update(cx, |this, cx| {
                let alive = this.prejoin.is_some() || this.call.is_some();
                if alive {
                    cx.notify();
                } else {
                    this.call_tick_running = false;
                }
                alive
            });
            if !matches!(keep, Ok(true)) {
                break;
            }
        })
        .detach();
    }

    fn cancel_prejoin(&mut self, cx: &mut Context<Self>) {
        self.prejoin = None;
        self.close_call_window(cx);
        cx.notify();
    }

    /// Join with the choices made on the pre-join screen.
    fn join_from_prejoin(&mut self, cx: &mut Context<Self>) {
        let Some(pre) = self.prejoin.take() else { return };
        let target = match crate::call::Target::parse(&pre.url) {
            Ok(t) => t,
            Err(e) => {
                log::warn!("not a joinable meeting link ({e}): {}", pre.url);
                return;
            }
        };
        let media = MediaOptions {
            mic: MicSource::Default,
            mic_device: pre.mic_device.clone(),
            speaker_device: pre.speaker_device.clone(),
            muted: !pre.mic_on,
        };
        let camera_source = pre.camera_source();
        drop(pre.preview);
        drop(pre.camera_preview); // waits for the capture thread: the call reopens the device
        let handle = crate::call::join_call(
            self.rt.clone(),
            self.client.tokens().clone(),
            self.my_id.clone(),
            self.my_name.clone(),
            target,
            media,
            Some(self.calling.clone()),
        );
        let mut state = handle.state_watch();
        let mut roster = handle.roster_watch();
        self.call_camera_source = camera_source;
        self.call_mic_device = pre.mic_device.clone();
        self.call_speaker_device = pre.speaker_device.clone();
        self.call_devices = None;
        if pre.camera_on {
            handle.set_camera(Some(self.call_camera_source.clone()));
        }
        self.call = Some(handle);
        self.call_muted = !pre.mic_on;
        self.call_camera = pre.camera_on;
        self.video_images.clear();
        self.call_connected_at = None;
        self.call_title = pre.title.clone();
        self.start_call_tick(cx);
        cx.notify();
        // Track state/roster changes; drop the call when it ends.
        cx.spawn(async move |this, cx| loop {
            let ended = tokio::select! {
                r = state.changed() => r.is_err() || {
                    matches!(*state.borrow(), CallState::Ended | CallState::Failed(_))
                },
                r = roster.changed() => r.is_err(),
            };
            let connected = matches!(*state.borrow(), CallState::Connected);
            if this
                .update(cx, |this, cx| {
                    if connected && this.call_connected_at.is_none() {
                        this.call_connected_at = Some(std::time::Instant::now());
                    }
                    cx.notify();
                })
                .is_err()
            {
                break;
            }
            if ended {
                let _ = this.update(cx, |this, cx| {
                    this.call = None;
                    this.call_connected_at = None;
                    this.close_call_window(cx);
                    cx.notify();
                });
                break;
            }
        })
        .detach();
    }

    /// Leave the active call and hide the surface.
    fn end_call(&mut self, cx: &mut Context<Self>) {
        if let Some(call) = self.call.take() {
            call.leave();
        }
        self.call_connected_at = None;
        self.call_camera = false;
        self.call_sharing = false;
        self.call_share_requested = None;
        self.call_devices = None;
        self.video_images.clear();
        self.close_call_window(cx);
        cx.notify();
    }

    /// Toggle the camera on the active call (first camera for now).
    fn toggle_camera(&mut self, cx: &mut Context<Self>) {
        if let Some(call) = &self.call {
            self.call_camera = !self.call_camera;
            call.set_camera(self.call_camera.then(|| self.call_camera_source.clone()));
            if !self.call_camera {
                self.video_images.remove(&LOCAL_PREVIEW);
            }
            cx.notify();
        }
    }

    /// Open/close the in-call device popover (lists refreshed on open).
    fn toggle_call_devices(&mut self, cx: &mut Context<Self>) {
        self.call_devices = match self.call_devices {
            Some(_) => None,
            None => {
                let (inputs, outputs) = list_devices();
                Some(CallDevices { inputs, outputs })
            }
        };
        cx.notify();
    }

    /// Switch a device mid-call and close the popover.
    fn pick_call_device(&mut self, which: DevicePicker, id: Option<String>, cx: &mut Context<Self>) {
        match which {
            DevicePicker::Mic => self.call_mic_device = id,
            DevicePicker::Speaker => self.call_speaker_device = id,
            DevicePicker::Camera => {}
        }
        if let Some(call) = &self.call {
            call.set_devices(self.call_mic_device.clone(), self.call_speaker_device.clone());
        }
        self.call_devices = None;
        cx.notify();
    }

    /// The in-call device popover: mic and speaker lists, current one checked.
    fn render_call_devices(&self, devices: &CallDevices, t: Theme, cx: &mut Context<Self>) -> AnyElement {
        let section = |which: DevicePicker, title: &'static str, list: &[AudioDevice], selected: Option<&str>, cx: &mut Context<Self>| {
            let mut col = v_flex().gap(px(1.)).child(
                div().px(px(10.)).pt(px(8.)).pb(px(4.)).text_size(px(11.)).text_color(t.text_tertiary).child(title),
            );
            let mut entries: Vec<(Option<String>, String)> = vec![(None, "System default".into())];
            entries.extend(list.iter().map(|d| (Some(d.id.clone()), d.name.clone())));
            for (id, name) in entries {
                let is_sel = id.as_deref() == selected;
                let id_for_click = id.clone();
                col = col.child(
                    h_flex()
                        .id(SharedString::from(format!("call-dev-{title}-{}", id.clone().unwrap_or_default())))
                        .h(px(30.))
                        .px(px(10.))
                        .gap(px(8.))
                        .items_center()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(|d| d.bg(t.overlay))
                        .child(div().w(px(14.)).flex_none().child(if is_sel { icon("check", 14., t.accent).into_any_element() } else { div().into_any_element() }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(px(13.))
                                .text_color(t.text)
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .overflow_hidden()
                                .child(name),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.pick_call_device(which, id_for_click.clone(), cx);
                        })),
                );
            }
            col
        };
        v_flex()
            .id("call-devices")
            .w(px(360.))
            .max_h(px(360.))
            .p(px(6.))
            .rounded(px(10.))
            .bg(t.raised)
            .border_1()
            .border_color(t.border_strong)
            .shadow_lg()
            .overflow_y_scroll()
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(|_, _, cx| cx.stop_propagation())
            .child(section(DevicePicker::Mic, "Microphone", &devices.inputs, self.call_mic_device.as_deref(), cx))
            .child(section(DevicePicker::Speaker, "Speaker", &devices.outputs, self.call_speaker_device.as_deref(), cx))
            .into_any_element()
    }

    /// Toggle screen sharing (the desktop's own picker chooses the source).
    fn toggle_share(&mut self, cx: &mut Context<Self>) {
        if let Some(call) = &self.call {
            self.call_sharing = !self.call_sharing;
            self.call_share_requested = Some(std::time::Instant::now());
            call.set_screen_share(self.call_sharing);
            cx.notify();
        }
    }

    /// Latest frame for a video slot as a GPU image (cached per frame seq).
    fn video_image(&mut self, slot: usize, frame: &VideoFrame) -> Arc<gpui::RenderImage> {
        if let Some((seq, img)) = self.video_images.get(&slot) {
            if *seq == frame.seq {
                return img.clone();
            }
        }
        let buf = image::ImageBuffer::<image::Rgba<u8>, Vec<u8>>::from_raw(
            frame.width,
            frame.height,
            (*frame.bgra).clone(),
        )
        .unwrap_or_else(|| image::ImageBuffer::new(1, 1));
        let img = Arc::new(gpui::RenderImage::new(vec![image::Frame::new(buf)]));
        self.video_images.insert(slot, (frame.seq, img.clone()));
        img
    }

    /// Toggle mute on the active call.
    fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        if let Some(call) = &self.call {
            self.call_muted = !self.call_muted;
            call.set_muted(self.call_muted);
            cx.notify();
        }
    }

    fn spawn_api<T, Fut, Done>(&self, cx: &mut Context<Self>, fut: Fut, on_done: Done)
    where
        T: Send + 'static,
        Fut: std::future::Future<Output = Result<T>> + Send + 'static,
        Done: FnOnce(&mut Self, Result<T>, &mut Context<Self>) + 'static,
    {
        let (tx, rx) = oneshot::channel();
        self.rt.spawn(async move {
            let _ = tx.send(fut.await);
        });
        cx.spawn(async move |this, cx| {
            let result = rx
                .await
                .unwrap_or_else(|_| Err(anyhow::anyhow!("background task was dropped")));
            let _ = this.update(cx, |this, cx| on_done(this, result, cx));
        })
        .detach();
    }

    /// Populate the sidebar and last-open conversation from the local cache so
    /// the first frame shows real content instead of an empty list. Live fetches
    /// run afterward and overwrite this with fresh data.
    fn hydrate_from_cache(&mut self) {
        let Some(snap) = store::load::<SidebarSnapshot>("sidebar.json") else {
            return;
        };
        self.folders = snap.folders;
        self.recent = snap.recent;
        self.teams = snap.teams;
        if !snap.names.is_empty() {
            self.names = snap.names;
        }
        if !snap.expanded.is_empty() {
            self.expanded = snap.expanded;
        }
        self.selected = snap.selected;
        self.selected_title = snap.selected_title;
        if let Some(id) = &self.selected {
            if let Some(msgs) =
                store::load::<Vec<MessageVm>>(&format!("msg-{}.json", store::conv_key(id)))
            {
                self.messages = msgs;
                self.last_message_id = self.messages.last().map(|m| m.time.clone());
                if let Some(threads) = store::load(&format!("threads-{}.json", store::conv_key(id))) {
                    self.channel_threads = threads;
                }
            }
        }
    }

    /// Persist the current sidebar + session state to the local cache.
    fn persist_sidebar(&self) {
        let snap = SidebarSnapshot {
            folders: self.folders.clone(),
            recent: self.recent.clone(),
            teams: self.teams.clone(),
            names: self.names.clone(),
            expanded: self.expanded.clone(),
            selected: self.selected.clone(),
            selected_title: self.selected_title.clone(),
        };
        store::save("sidebar.json", &snap);
    }

    /// Persist the currently open conversation's messages to the local cache.
    fn persist_messages(&mut self) {
        if let Some(id) = self.selected.clone() {
            let settled: Vec<&MessageVm> = self.messages.iter().filter(|m| !m.pending).collect();
            store::save(&format!("msg-{}.json", store::conv_key(&id)), &settled);
            if let Some(last) = self.messages.last() {
                self.cache_last_time.insert(id, last.time.clone());
            }
        }
    }

    /// Keep message caches warm: whenever the sidebar shows a chat whose last
    /// message is newer than its cached transcript, fetch and cache it in the
    /// background. Opening a chat then renders content that already matches the
    /// live state, so the open never visibly "settles" a stale cache.
    fn prefetch_stale_chats(&mut self, cx: &mut Context<Self>) {
        let candidates: Vec<(String, String)> = self
            .folders
            .iter()
            .flat_map(|f| f.chats.iter())
            .chain(self.recent.iter().take(15))
            .filter(|c| Some(c.id.as_str()) != self.selected.as_deref())
            .filter_map(|c| {
                c.last_time
                    .as_deref()
                    .map(|iso| (c.id.clone(), short_time(iso)))
            })
            .collect();
        let mut spawned = 0;
        for (conv_id, expected) in candidates {
            // Learn each chat's cached state from disk once per session.
            if self.cache_checked.insert(conv_id.clone()) {
                if let Some(msgs) = store::load::<Vec<MessageVm>>(&format!(
                    "msg-{}.json",
                    store::conv_key(&conv_id)
                )) {
                    if let Some(last) = msgs.last() {
                        self.cache_last_time.insert(conv_id.clone(), last.time.clone());
                    }
                }
            }
            if self.cache_last_time.get(&conv_id).map(String::as_str) == Some(expected.as_str()) {
                continue;
            }
            if spawned >= 6 {
                break;
            }
            spawned += 1;
            let client = self.client.clone();
            let my_id = self.my_id.clone();
            let fetch_id = conv_id.clone();
            self.spawn_api(
                cx,
                async move { client.get_messages(&fetch_id, 50).await },
                move |this, result, _| {
                    let Ok(msgs) = result else { return };
                    // Record the sidebar state this fetch covered — not the
                    // transcript's own last time, which never matches when the
                    // sidebar's lastMessage is a control/event message that the
                    // transcript filters out (that mismatch caused a perpetual
                    // refetch loop for meeting chats).
                    this.cache_last_time.insert(conv_id.clone(), expected);
                    // The user may have opened this chat while we fetched; the
                    // open path owns its cache then.
                    if this.selected.as_deref() == Some(conv_id.as_str()) {
                        return;
                    }
                    let vms = build_message_list(&my_id, msgs);
                    store::save(&format!("msg-{}.json", store::conv_key(&conv_id)), &vms);
                    reflow_log(&format!("prefetched cache for {conv_id}"));
                },
            );
        }
    }

    /// Mark a visible load as begun and arrange a redraw once it has run
    /// long enough to show, so the glyph appears without any other event.
    fn begin_loading(since: &mut Option<std::time::Instant>, cx: &mut Context<Self>) {
        *since = Some(std::time::Instant::now());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(super::motion::LOADING_DELAY + Duration::from_millis(10)).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    fn load_updates(&mut self, silent: bool, cx: &mut Context<Self>) {
        if !silent {
            Self::begin_loading(&mut self.loading_chats_since, cx);
            cx.notify();
        }
        let client = self.client.clone();
        let my_id = self.my_id.clone();
        let my_name = self.my_name.clone();
        // Cold boot on the first load and every 30 minutes; deltas otherwise.
        let cold = !silent
            || self.updates_sync_token.is_none()
            || self.updates_cold_at.is_none_or(|t| t.elapsed() > Duration::from_secs(1800));
        let sync_token = if cold { None } else { self.updates_sync_token.clone() };
        log::debug!(target: "teams_client::api", "updates poll: {}", if cold { "cold boot" } else { "delta" });
        self.spawn_api(
            cx,
            async move { client.list_updates(sync_token.as_deref()).await },
            move |this, result, cx| {
                match result {
                    Ok(updates) => {
                        if let Some(t) = updates.metadata.sync_token.clone() {
                            this.updates_sync_token = Some(t);
                        }
                        if cold {
                            this.updates_cold_at = Some(std::time::Instant::now());
                        }
                        // A partial payload (the service says so, or it plainly
                        // lacks the chats and teams) must never replace a
                        // sidebar we already have: folder items would be left
                        // pointing at chats it didn't send, every one a
                        // placeholder. Fold what came in and try the cold boot
                        // again later.
                        let have_sidebar = !this.folders.is_empty() || !this.recent.is_empty();
                        let partial = updates.metadata.is_partial_data
                            || (updates.chats.is_empty() && updates.teams.is_empty());
                        if partial && have_sidebar {
                            log::warn!(
                                "partial /updates payload ({} chats, {} teams, isPartialData={}, hasMoreChats={}): keeping the sidebar as is",
                                updates.chats.len(),
                                updates.teams.len(),
                                updates.metadata.is_partial_data,
                                updates.metadata.has_more_chats
                            );
                            if cold {
                                // Not a real cold boot: let the next one retry.
                                this.updates_cold_at = None;
                                this.updates_sync_token = None;
                            }
                            this.merge_sidebar_delta(updates);
                            cx.notify();
                            return;
                        }
                        // A delta carries no folder tree, only the chats that
                        // changed: fold them into what we have.
                        if !cold && updates.conversation_folders.conversation_folders.is_empty() {
                            this.merge_sidebar_delta(updates);
                            this.resolve_profiles(cx);
                            this.fetch_avatars(cx);
                            this.backfill_previews(cx);
                            this.prefetch_stale_chats(cx);
                            this.persist_sidebar();
                            cx.notify();
                            return;
                        }
                        this.learn_names_from_updates(&updates);
                        let (mut folders, recent, teams) =
                            build_sidebar(&my_id, &my_name, &this.names, updates);
                        // `/updates` never hydrates some chats' last message
                        // (the "48:notes" self-chat), so a rebuild would blank
                        // their preview and time until the backfill refills
                        // them a second later: a visible flicker every poll.
                        // Keep what the previous build (or backfill) had.
                        let previous: HashMap<String, (String, Option<PreviewIcon>, Option<String>)> = this
                            .folders
                            .iter()
                            .flat_map(|f| f.chats.iter())
                            .filter(|c| !c.preview.is_empty())
                            .map(|c| (c.id.clone(), (c.preview.clone(), c.preview_icon, c.last_time.clone())))
                            .collect();
                        for c in folders.iter_mut().flat_map(|f| f.chats.iter_mut()) {
                            if c.preview.is_empty() {
                                if let Some((preview, icon, last_time)) = previous.get(&c.id) {
                                    c.preview = preview.clone();
                                    c.preview_icon = *icon;
                                    c.last_time = last_time.clone();
                                }
                            }
                        }
                        this.folders = folders;
                        this.recent = recent;
                        this.teams = teams;
                        // Optional: auto-open a conversation on first load (dev aid).
                        if this.selected.is_none() {
                            if let Ok(open) = std::env::var("TEAMS_OPEN") {
                                if let Some(c) = this.find_chat(&open) {
                                    let title = c.title.clone();
                                    this.select_conversation(open, title, cx);
                                }
                            }
                        }
                        if !silent {
                            this.loading_chats_since = None;
                        }
                        this.resolve_profiles(cx);
                        this.fetch_avatars(cx);
                        this.backfill_previews(cx);
                        this.prefetch_stale_chats(cx);
                        this.persist_sidebar();
                    }
                    Err(e) => {
                        if !silent {
                            this.loading_chats_since = None;
                        }
                        this.status = Some(format!("Failed to load chats: {e}"));
                    }
                }
                cx.notify();
            },
        );
    }

    /// The inclusive-start / exclusive-end dates of the currently visible period.
    fn cal_range(&self) -> (chrono::NaiveDate, chrono::NaiveDate) {
        use chrono::{Datelike, Duration};
        let a = self.cal_anchor;
        match self.cal_view {
            CalView::WorkWeek => {
                let monday = a - Duration::days(a.weekday().num_days_from_monday() as i64);
                (monday, monday + Duration::days(5))
            }
            CalView::Week => {
                let sunday = a - Duration::days(a.weekday().num_days_from_sunday() as i64);
                (sunday, sunday + Duration::days(7))
            }
            CalView::Month => {
                let first = a.with_day(1).unwrap();
                // Grid starts on the Sunday on/before the 1st and spans 6 weeks.
                let grid_start =
                    first - Duration::days(first.weekday().num_days_from_sunday() as i64);
                (grid_start, grid_start + Duration::days(42))
            }
        }
    }

    fn load_calendar(&mut self, cx: &mut Context<Self>) {
        let (start_d, end_d) = self.cal_range();
        let start = start_d.and_hms_opt(0, 0, 0).unwrap().and_utc().to_rfc3339();
        let end = end_d.and_hms_opt(0, 0, 0).unwrap().and_utc().to_rfc3339();
        let client = self.client.clone();
        let (s2, e2) = (start.clone(), end.clone());
        self.spawn_api(
            cx,
            async move { client.list_calendar(&start, &end).await },
            |this, result, cx| {
                if let Ok(events) = result {
                    this.own_events = events.into_iter().map(build_event).collect();
                    this.merge_events(cx);
                }
            },
        );
        if self.graph_calendars.is_empty() {
            let client = self.client.clone();
            self.spawn_api(cx, async move { client.graph_calendars().await }, move |this, result, cx| match result {
                Ok(cals) => {
                    this.graph_calendars = cals;
                    this.load_shared_calendars(&s2, &e2, cx);
                }
                Err(e) => log::warn!("graph calendars: {e:#}"),
            });
        } else {
            self.load_shared_calendars(&s2, &e2, cx);
        }
    }

    /// Whether a Graph calendar is drawn: the default one always; every
    /// other one (holidays, birthdays, a department's, a colleague's shared
    /// calendar) only once ticked in the "Calendars" menu. Graph has no
    /// "selected in Outlook" flag to inherit, and a colleague's shared
    /// calendar drawn by default buries your own.
    fn calendar_shown(&self, c: &crate::api::models::GraphCalendar) -> bool {
        c.is_default_calendar || self.prefs.shown_calendars.contains(&c.id)
    }

    fn load_shared_calendars(&mut self, start: &str, end: &str, cx: &mut Context<Self>) {
        let wanted: Vec<(String, String)> = self
            .graph_calendars
            .iter()
            .filter(|c| !c.is_default_calendar && self.calendar_shown(c))
            .map(|c| (c.id.clone(), c.name.clone()))
            .collect();
        if wanted.is_empty() {
            self.shared_events.clear();
            self.merge_events(cx);
            return;
        }
        let client = self.client.clone();
        let (start, end) = (start.to_string(), end.to_string());
        self.spawn_api(
            cx,
            async move {
                let mut all = Vec::new();
                for (id, name) in wanted {
                    match client.graph_calendar_view(&id, &start, &end).await {
                        Ok(events) => all.extend(events.into_iter().map(|e| build_event_from_graph(e, &name))),
                        Err(e) => log::warn!("calendar {name}: {e:#}"),
                    }
                }
                Ok::<_, anyhow::Error>(all)
            },
            |this, result, cx| {
                if let Ok(events) = result {
                    this.shared_events = events;
                    this.merge_events(cx);
                }
            },
        );
    }

    fn merge_events(&mut self, cx: &mut Context<Self>) {
        let mut events: Vec<EventVm> = self.own_events.iter().cloned().collect();
        // A shared calendar can hold the same meeting we were invited to;
        // don't draw it twice.
        let extra: Vec<EventVm> = self
            .shared_events
            .iter()
            .filter(|s| !self.own_events.iter().any(|o| o.id == s.id))
            .cloned()
            .collect();
        events.extend(extra);
        events.sort_by_key(|e| e.start);
        self.events = events;
        cx.notify();
    }

    fn toggle_calendar(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(c) = self.graph_calendars.iter().find(|c| c.id == id).cloned() else { return };
        let shown = self.calendar_shown(&c);
        self.prefs.shown_calendars.retain(|x| *x != id);
        if !shown {
            self.prefs.shown_calendars.push(id);
        }
        self.prefs.save();
        self.load_calendar(cx);
    }

    /// Fetch an event's attendees and full body from Graph, once.
    fn ensure_event_detail(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.event_details.contains_key(id) || !self.event_details_pending.insert(id.to_string()) {
            return;
        }
        let client = self.client.clone();
        let key = id.to_string();
        self.spawn_api(cx, async move { client.graph_event(&key).await }, |this, result, cx| match result {
            Ok(detail) => {
                this.event_details_pending.remove(&detail.id);
                this.event_details.insert(detail.id.clone(), detail);
                cx.notify();
            }
            Err(e) => log::warn!("event detail: {e:#}"),
        });
    }

    /// "Accepted 3, Didn't respond 3" for an event whose details are in.
    fn event_response_summary(&self, id: &str) -> Option<String> {
        let d = self.event_details.get(id)?;
        let counts: Vec<String> = ["Accepted", "Tentative", "Declined", "Didn't respond"]
            .iter()
            .filter_map(|g| {
                let n = d.attendees.iter().filter(|a| response_group(&a.status.response) == *g).count();
                (n > 0).then(|| format!("{g} {n}"))
            })
            .collect();
        (!counts.is_empty()).then(|| counts.join(", "))
    }

    fn cal_shift(&mut self, forward: bool, cx: &mut Context<Self>) {
        use chrono::{Datelike, Duration};
        let delta = match self.cal_view {
            CalView::WorkWeek | CalView::Week => Duration::days(7),
            CalView::Month => {
                // Jump roughly a month by moving to the 15th ± ~30 days.
                let mid = self.cal_anchor.with_day(15).unwrap_or(self.cal_anchor);
                self.cal_anchor = if forward {
                    (mid + Duration::days(31)).with_day(15).unwrap()
                } else {
                    (mid - Duration::days(31)).with_day(15).unwrap()
                };
                self.load_calendar(cx);
                cx.notify();
                return;
            }
        };
        self.cal_anchor = if forward {
            self.cal_anchor + delta
        } else {
            self.cal_anchor - delta
        };
        self.load_calendar(cx);
        cx.notify();
    }

    /// Resolve display names for 1:1 partners and group members, cache them, and
    /// re-title chats. Cached names also make future rebuilds flicker-free.
    fn resolve_profiles(&mut self, cx: &mut Context<Self>) {
        // Every user id referenced by a chat (1:1 partner or group member) whose
        // name we don't already have.
        let mut seen = std::collections::HashSet::new();
        let mut ids: Vec<String> = Vec::new();
        for c in self
            .folders
            .iter()
            .flat_map(|f| f.chats.iter())
            .chain(self.recent.iter())
        {
            for uid in c.user_id.iter().chain(c.member_ids.iter()) {
                if !self.names.contains_key(uid) && seen.insert(uid.clone()) {
                    ids.push(uid.clone());
                }
            }
        }
        ids.retain(|id| self.names_attempted.insert(id.clone()));
        if ids.is_empty() {
            return;
        }
        let mris: Vec<String> = ids.iter().map(|id| format!("8:orgid:{id}")).collect();
        let client = self.client.clone();
        self.spawn_api(
            cx,
            async move { client.fetch_profiles(&mris).await },
            |this, result, cx| {
                if let Ok(map) = result {
                    // fetch_profiles keys by MRI; store by bare object id.
                    for (mri, name) in map {
                        if let Some(id) = mri.strip_prefix("8:orgid:") {
                            this.names.insert(id.to_string(), name);
                        }
                    }
                    this.retitle_chats();
                    cx.notify();
                }
            },
        );
    }

    /// Names that come along with messages (Teams puts the sender's display
    /// name on each): the only source for people the directory won't
    /// resolve any more, such as members from a tenant that has since
    /// dropped out of federation. Only fills gaps; profile lookups win.
    fn learn_names<'a>(&mut self, pairs: impl IntoIterator<Item = (&'a str, &'a str)>) {
        let mut learned = false;
        for (id, name) in pairs {
            let name = name.trim();
            if id.is_empty() || name.is_empty() || id == self.my_id || self.names.contains_key(id) {
                continue;
            }
            self.names.insert(id.to_string(), name.to_string());
            learned = true;
        }
        if learned {
            self.retitle_chats();
        }
    }

    /// See [`Self::learn_names`]: from the loaded transcript.
    fn learn_names_from_messages(&mut self) {
        let pairs: Vec<(String, String)> = self
            .messages
            .iter()
            .filter_map(|m| m.sender_id.clone().map(|id| (id, m.sender.clone())))
            .collect();
        self.learn_names(pairs.iter().map(|(id, name)| (id.as_str(), name.as_str())));
    }

    /// See [`Self::learn_names`]: from each chat's last message.
    fn learn_names_from_updates(&mut self, updates: &UpdatesResponse) {
        let pairs: Vec<(&str, &str)> = updates
            .chats
            .iter()
            .filter_map(|c| c.last_message.as_ref())
            .filter_map(|m| Some((m.from.as_deref()?.strip_prefix("8:orgid:")?, m.im_display_name.as_deref()?)))
            .collect();
        self.learn_names(pairs);
    }

    /// Re-apply cached names to chat titles (1:1 partners and group members).
    fn retitle_chats(&mut self) {
        let names = self.names.clone();
        let my_id = self.my_id.clone();
        let apply = |c: &mut ChatVm| {
            // The self chat is titled "<name> (You)" like the official client;
            // don't let the profile name overwrite that.
            if c.user_id.as_deref() == Some(my_id.as_str()) {
                return;
            }
            if let Some(name) = c.user_id.as_ref().and_then(|u| names.get(u)) {
                c.title = name.clone();
            } else if !c.member_ids.is_empty() {
                if let Some(label) = members_label(&c.member_ids, &names) {
                    if !c.titled {
                        c.title = label.clone();
                    }
                    c.members_label = label;
                }
            }
        };
        for f in self.folders.iter_mut() {
            f.chats.iter_mut().for_each(apply);
        }
        self.recent.iter_mut().for_each(apply);
        if let Some(sel) = self.selected.clone() {
            if let Some(c) = self.find_chat(&sel) {
                self.selected_title = c.title.clone();
            }
        }
    }

    /// Fetch profile pictures for 1:1 chats (and self) that we haven't tried yet.
    fn fetch_avatars(&mut self, cx: &mut Context<Self>) {
        let mut ids: Vec<String> = self
            .folders
            .iter()
            .flat_map(|f| f.chats.iter())
            .chain(self.recent.iter())
            .filter_map(|c| c.user_id.clone())
            .collect();
        ids.push(self.my_id.clone());
        self.fetch_avatars_for(ids, cx);
    }

    /// Fetch avatars for the given user object ids that we haven't tried yet.
    fn fetch_avatars_for(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        for uid in ids {
            if uid.is_empty() || !self.avatars_requested.insert(uid.clone()) {
                continue;
            }
            // Show the cached copy immediately (no initials flash on startup).
            // The service marks photos cacheable for 60 days, which is what
            // the web client's browser cache honours; refresh ours weekly
            // rather than re-downloading every contact on every launch.
            let key = format!("avatar-{uid}");
            if let Some(bytes) = store::load_image(&key) {
                let fmt = guess_image_format(&bytes);
                Arc::make_mut(&mut self.avatars)
                    .insert(uid.clone(), Arc::new(gpui::Image::from_bytes(fmt, bytes)));
                if store::image_age(&key).is_some_and(|age| age < Duration::from_secs(7 * 24 * 3600)) {
                    continue;
                }
            }
            let client = self.client.clone();
            let fetch_id = uid.clone();
            self.spawn_api(
                cx,
                async move { client.fetch_avatar(&fetch_id).await },
                move |this, result, cx| {
                    if let Ok(Some(bytes)) = result {
                        store::save_image(&format!("avatar-{uid}"), &bytes);
                        let fmt = guess_image_format(&bytes);
                        let image = Arc::new(gpui::Image::from_bytes(fmt, bytes));
                        Arc::make_mut(&mut this.avatars).insert(uid, image);
                        cx.notify();
                    }
                },
            );
        }
    }

    /// Fetch the full-resolution rendition of an image for the lightbox (the
    /// inline `imgo` view is downscaled). Cached on disk like the inline one.
    fn fetch_message_image_fullsize(&mut self, oid: String, cx: &mut Context<Self>) {
        if oid.is_empty() || !self.msg_images_full_requested.insert(oid.clone()) {
            return;
        }
        let key = format!("msgimg-full-{oid}");
        if let Some(bytes) = store::load_image(&key) {
            if let Some(dims) = image_dimensions(&bytes) {
                self.msg_image_full_dims.insert(oid.clone(), dims);
            }
            let fmt = guess_image_format(&bytes);
            self.msg_images_full.insert(oid, Arc::new(gpui::Image::from_bytes(fmt, bytes)));
            return;
        }
        let client = self.client.clone();
        let fetch_id = oid.clone();
        self.spawn_api(
            cx,
            async move { client.fetch_object_image_fullsize(&fetch_id).await },
            move |this, result, cx| match result {
                Ok(Some(bytes)) => {
                    store::save_image(&key, &bytes);
                    reflow_log(&format!("msg image loaded (network, fullsize) {oid}"));
                    if let Some(dims) = image_dimensions(&bytes) {
                        this.msg_image_full_dims.insert(oid.clone(), dims);
                    }
                    let fmt = guess_image_format(&bytes);
                    this.msg_images_full.insert(oid.clone(), Arc::new(gpui::Image::from_bytes(fmt, bytes)));
                    this.finish_pending_copy(&oid, true, cx);
                    cx.notify();
                }
                Ok(None) => {
                    log::info!("no full-size rendition for image {oid}; keeping the inline one");
                    this.msg_images_no_full.insert(oid.clone());
                    this.finish_pending_copy(&oid, false, cx);
                }
                Err(e) => {
                    log::warn!("full-size image {oid}: {e:#}");
                    this.msg_images_no_full.insert(oid.clone());
                    this.finish_pending_copy(&oid, false, cx);
                }
            },
        );
    }

    /// Fetch inline message images we haven't requested yet.
    fn fetch_message_images(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        for oid in ids {
            // Remote pictures are drawn from their URL by gpui itself.
            if oid.is_empty() || oid.starts_with("http") || !self.msg_images_requested.insert(oid.clone()) {
                continue;
            }
            // AMS objects are immutable per id: a cached copy never goes stale,
            // so a disk hit skips the network entirely.
            if let Some(bytes) = store::load_image(&format!("msgimg-{oid}")) {
                if let Some(dims) = image_dimensions(&bytes) {
                    self.msg_image_dims.insert(oid.clone(), dims);
                }
                let fmt = guess_image_format(&bytes);
                self.msg_images
                    .insert(oid, Arc::new(gpui::Image::from_bytes(fmt, bytes)));
                continue;
            }
            let client = self.client.clone();
            let fetch_id = oid.clone();
            let oid_check = oid.clone();
            self.spawn_api(
                cx,
                async move { client.fetch_object_image(&fetch_id).await },
                move |this, result, cx| {
                    let bytes = match result {
                        Ok(Some(bytes)) => bytes,
                        // Not a permanent answer: let the next load ask again.
                        Ok(None) => {
                            log::warn!("message image {oid}: no image in the response");
                            this.msg_images_requested.remove(&oid_check);
                            return;
                        }
                        Err(e) => {
                            log::warn!("message image {oid}: {e:#}");
                            this.msg_images_requested.remove(&oid_check);
                            return;
                        }
                    };
                    store::save_image(&format!("msgimg-{oid}"), &bytes);
                    reflow_log(&format!("msg image loaded (network) {oid}"));
                    if let Some(dims) = image_dimensions(&bytes) {
                        this.msg_image_dims.insert(oid.clone(), dims);
                    }
                    let fmt = guess_image_format(&bytes);
                    this.msg_images
                        .insert(oid, Arc::new(gpui::Image::from_bytes(fmt, bytes)));
                    // The image's real size replaces a placeholder; the list
                    // re-measures that message (its content key changes) and,
                    // if following the tail, stays at the end by itself.
                    cx.notify();
                },
            );
        }
    }

    /// Fetch (and transcode) animated artwork for any standalone-emoji messages
    /// currently in the transcript. Cached on disk as ready-to-play GIFs.
    fn fetch_emoji_anims(&mut self, cx: &mut Context<Self>) {
        let t = Theme::current(cx);
        let matte = {
            let rgba = gpui::Rgba::from(t.canvas);
            [
                (rgba.r * 255.) as u8,
                (rgba.g * 255.) as u8,
                (rgba.b * 255.) as u8,
            ]
        };
        let keys: Vec<String> = self
            .messages
            .iter()
            .filter_map(|m| m.standalone_emoji.clone())
            .collect();
        for key in keys {
            if !self.emoji_anim_requested.insert(key.clone()) {
                continue;
            }
            let cache_key = format!("emojianim-{key}-{}", if t.is_dark { "d" } else { "l" });
            if let Some(bytes) = store::load_image(&cache_key) {
                self.emoji_anim.insert(
                    key,
                    Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Gif, bytes)),
                );
                continue;
            }
            let client = self.client.clone();
            let fetch_key = key.clone();
            self.spawn_api(
                cx,
                async move {
                    let url = format!(
                        "https://statics.teams.cdn.office.net/evergreen-assets/personal-expressions/v2/assets/emoticons/{fetch_key}/default/40_anim_f.png"
                    );
                    let strip = client.fetch_public(&url).await?;
                    emoji_strip_to_gif(&strip, matte)
                },
                move |this, result, cx| {
                    if let Ok(gif) = result {
                        store::save_image(&cache_key, &gif);
                        reflow_log(&format!("emoji anim loaded (network) {key}"));
                        this.emoji_anim.insert(
                            key,
                            Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Gif, gif)),
                        );
                        cx.notify();
                    }
                },
            );
        }
    }

    /// The current [`Look`] (streamer mode + loaded pictures) for drawing
    /// people and names; cheap to build (an `Arc` clone).
    pub(super) fn look(&self) -> Look {
        Look { streamer: self.prefs.streamer_mode, avatars: self.avatars.clone() }
    }

    /// See [`Look::avatar_el`].
    fn avatar_el(&self, name: &str, color_key: &str, user_id: Option<&str>, size: f32, _cx: &mut Context<Self>) -> AnyElement {
        self.look().avatar_el(name, color_key, user_id, size)
    }

    /// The transcript is showing its oldest loaded messages: fetch the page
    /// of history before them and splice it in above (the scroll helpers
    /// re-anchor across the splice, so a running fling coasts on).
    fn load_older_messages(&mut self, cx: &mut Context<Self>) {
        if self.messages_back_loading {
            return;
        }
        let Some((conv_id, url)) = self.messages_back.clone() else { return };
        if self.selected.as_deref() != Some(conv_id.as_str()) {
            return;
        }
        self.messages_back_loading = true;
        let my_id = self.my_id.clone();
        let client = self.client.clone();
        let conv_for_check = conv_id.clone();
        self.spawn_api(
            cx,
            async move { client.get_messages_delta(&url).await },
            move |this, result, cx| {
                this.messages_back_loading = false;
                if this.selected.as_deref() != Some(conv_for_check.as_str()) {
                    return;
                }
                match result {
                    Ok(page) => {
                        let older = build_message_list(&my_id, page.messages);
                        reflow_log(&format!(
                            "older page arrived: {} msgs [{}..{}], backward={}",
                            older.len(),
                            older.first().map(|m| m.id.as_str()).unwrap_or("-"),
                            older.last().map(|m| m.id.as_str()).unwrap_or("-"),
                            page.backward_link.is_some(),
                        ));
                        // The next-older page, or the end of the history.
                        this.messages_back = match (&page.backward_link, older.is_empty()) {
                            (Some(u), false) => Some((conv_for_check.clone(), u.clone())),
                            _ => None,
                        };
                        if older.is_empty() {
                            return;
                        }
                        // Prepend what we don't already have.
                        let mut merged: Vec<MessageVm> = older
                            .into_iter()
                            .filter(|m| !this.messages.iter().any(|e| e.id == m.id))
                            .collect();
                        if merged.is_empty() {
                            return;
                        }
                        let image_ids: Vec<String> =
                            merged.iter().flat_map(|m| m.images.iter().map(|i| i.id.clone())).collect();
                        let sender_ids: Vec<String> = merged.iter().filter_map(|m| m.sender_id.clone()).collect();
                        this.transcript_order_base += merged.len() as u64;
                        merged.append(&mut this.messages);
                        merged.sort_by_key(|m| m.id.parse::<i64>().unwrap_or(i64::MAX));
                        this.messages = merged;
                        this.fetch_message_images(image_ids, cx);
                        this.fetch_recording_thumbs(cx);
                        this.fetch_avatars_for(sender_ids, cx);
                        cx.notify();
                    }
                    Err(e) => log::warn!("older messages page failed: {e:#}"),
                }
            },
        );
    }

    /// Add or take back our `key` reaction on a message: apply locally at
    /// once, tell the service, then silently refresh to converge.
    /// The message at `loc`, if it's still there.
    fn msg_at(&self, loc: &MsgLoc) -> Option<&MessageVm> {
        match loc {
            MsgLoc::Feed(ix) => self.messages.get(*ix),
            MsgLoc::ThreadRoot { root } => self.messages.iter().find(|m| m.id == *root),
            MsgLoc::Thread { root, ix } => self.channel_threads.get(root)?.get(*ix),
        }
    }

    /// The conversation the service addresses a message at `loc` by: the
    /// open one, or for a reply in a thread, the thread's own id.
    fn loc_conv(&self, loc: &MsgLoc) -> Option<String> {
        let conv = self.selected.clone()?;
        Some(match loc {
            MsgLoc::Feed(_) | MsgLoc::ThreadRoot { .. } => conv,
            MsgLoc::Thread { root, .. } => format!("{conv};messageid={root}"),
        })
    }

    /// Where a message with this id is, transcript first.
    fn locate_by_id(&self, msg_id: &str) -> Option<MsgLoc> {
        if let Some(ix) = self.messages.iter().position(|m| m.id == msg_id) {
            return Some(MsgLoc::Feed(ix));
        }
        self.channel_threads.iter().find_map(|(root, replies)| {
            replies.iter().position(|m| m.id == msg_id).map(|ix| MsgLoc::Thread { root: root.clone(), ix })
        })
    }

    pub(super) fn toggle_reaction(&mut self, msg_id: &str, key: &str, on: bool, cx: &mut Context<Self>) {
        let Some(loc) = self.locate_by_id(msg_id) else { return };
        let Some(conv_id) = self.loc_conv(&loc) else { return };
        if on {
            *self.reaction_usage.entry(key.to_string()).or_insert(0) += 1;
            store::save("reaction-usage.json", &self.reaction_usage);
            self.note_recent_reaction(key, cx);
        }
        let msg = match &loc {
            MsgLoc::Feed(ix) => self.messages.get_mut(*ix),
            MsgLoc::ThreadRoot { root } => self.messages.iter_mut().find(|m| m.id == *root),
            MsgLoc::Thread { root, ix } => self.channel_threads.get_mut(root).and_then(|r| r.get_mut(*ix)),
        };
        if let Some(msg) = msg {
            match msg.reactions.iter_mut().find(|(k, ..)| k == key) {
                Some((_, count, mine)) => {
                    if on && !*mine {
                        *count += 1;
                        *mine = true;
                    } else if !on && *mine {
                        *count = count.saturating_sub(1);
                        *mine = false;
                    }
                }
                None if on => msg.reactions.push((key.to_string(), 1, true)),
                None => {}
            }
            msg.reactions.retain(|(_, count, _)| *count > 0);
            cx.notify();
        }
        let client = self.client.clone();
        let (msg_id, key) = (msg_id.to_string(), key.to_string());
        self.spawn_api(
            cx,
            async move { client.set_reaction(&conv_id, &msg_id, &key, on).await },
            |this, result, cx| {
                if let Err(e) = result {
                    log::warn!("reaction not saved: {e:#}");
                }
                this.load_messages(true, cx);
            },
        );
    }

    pub(super) fn start_edit(&mut self, loc: MsgLoc, cx: &mut Context<Self>) {
        let Some(msg) = self.msg_at(&loc) else { return };
        if !msg.from_me {
            return;
        }
        // Lossy for rich formatting: the composer edits plain markdown-lite.
        let text = html_to_text(&msg.html).trim().to_string();
        let id = msg.id.clone();
        self.msg_menu = None;
        match loc {
            MsgLoc::Feed(_) | MsgLoc::ThreadRoot { .. } => {
                self.composing_reply = None;
                self.editing_msg = Some(id);
                self.pending_prefill = Some(text);
            }
            // A reply is edited in the thread panel's own box.
            MsgLoc::Thread { .. } => {
                self.thread_editing = Some(id);
                self.thread_prefill_pending = Some(text);
                self.thread_focus_pending = true;
            }
        }
        cx.notify();
    }

    pub(super) fn start_reply(&mut self, loc: MsgLoc, cx: &mut Context<Self>) {
        let Some(msg) = self.msg_at(&loc) else { return };
        // Replying to a reply in a thread is answering that thread.
        if let MsgLoc::Thread { .. } = loc {
            self.thread_focus_pending = true;
            self.msg_menu = None;
            cx.notify();
            return;
        }
        // In a channel, replying means answering the thread, not quoting.
        if let Some(root_id) = msg.thread_root.clone() {
            if self.open_thread.is_none() && !super::motion::reduced() {
                self.thread_slide = Some(WidthTween::new(0.));
            }
            self.open_thread = Some(root_id);
            self.fetch_thread_images(&self.open_thread.clone().unwrap_or_default(), cx);
            self.thread_focus_pending = true;
            self.msg_menu = None;
            cx.notify();
            return;
        }
        let author = if msg.from_me { self.my_name.clone() } else { msg.sender.clone() };
        let mri = format!("8:orgid:{}", msg.sender_id.clone().unwrap_or_else(|| self.my_id.clone()));
        let preview: String = html_to_text(&msg.html).trim().chars().take(150).collect();
        let id = msg.id.clone();
        self.editing_msg = None;
        self.composing_reply = Some(ReplyTo { id, author, mri, preview });
        self.msg_menu = None;
        cx.notify();
    }

    /// Delete one of our messages (soft delete, like the official client),
    /// dropping it locally at once.
    pub(super) fn delete_own_message(&mut self, loc: MsgLoc, cx: &mut Context<Self>) {
        let Some(msg) = self.msg_at(&loc) else { return };
        if !msg.from_me {
            return;
        }
        let Some(conv_id) = self.loc_conv(&loc) else { return };
        let id = msg.id.clone();
        self.msg_menu = None;
        if let MsgLoc::Thread { root, .. } = &loc {
            // A reply: out of its thread, the thread cache updated, and the
            // service told through the thread's own conversation.
            if let Some(replies) = self.channel_threads.get_mut(root) {
                replies.retain(|m| m.id != id);
            }
            if let Some(sel) = &self.selected {
                store::save(&format!("threads-{}.json", store::conv_key(sel)), &self.channel_threads);
            }
            cx.notify();
            let client = self.client.clone();
            self.spawn_api(cx, async move { client.delete_message(&conv_id, &id).await }, |this, result, cx| {
                if let Err(e) = result {
                    this.status = Some(format!("Delete failed: {e}"));
                }
                this.load_messages(true, cx);
            });
            return;
        }
        self.messages.retain(|m| m.id != id);
        self.persist_messages();
        // The sidebar row follows at once: the transcript's newest remaining
        // message is what the service will report as the last one.
        let newest = self.messages.last().map(|m| (Self::preview_of_message(m), m.id.clone(), m.iso.clone()));
        for c in self
            .folders
            .iter_mut()
            .flat_map(|f| f.chats.iter_mut())
            .chain(self.recent.iter_mut())
            .chain(self.teams.iter_mut().flat_map(|t| t.channels.iter_mut()))
            .filter(|c| c.id == conv_id)
        {
            match &newest {
                Some((p, last_id, iso)) => {
                    c.preview = p.text.clone();
                    c.preview_icon = p.icon;
                    c.last_id = Some(last_id.clone());
                    if !iso.is_empty() {
                        c.last_time = Some(iso.clone());
                    }
                }
                None => {
                    let empty = Preview::line("", false);
                    c.preview = empty.text;
                    c.preview_icon = empty.icon;
                    c.last_id = None;
                }
            }
        }
        self.recent.sort_by(|a, b| b.last_time.cmp(&a.last_time));
        self.persist_sidebar();
        cx.notify();
        let client = self.client.clone();
        self.spawn_api(cx, async move { client.delete_message(&conv_id, &id).await }, |this, result, cx| match result {
            Ok(()) => {
                this.load_messages(true, cx);
                this.load_updates(true, cx);
            }
            Err(e) => {
                this.status = Some(format!("Delete failed: {e}"));
                this.load_messages(true, cx);
                this.load_updates(true, cx);
            }
        });
    }

    /// Forward: the search overlay narrowed to chats; picking one forwards the
    /// message through the service's own forward call.
    pub(super) fn start_forward(&mut self, loc: MsgLoc, cx: &mut Context<Self>) {
        let Some(id) = self.msg_at(&loc).map(|m| m.id.clone()) else { return };
        self.forward_source = self.loc_conv(&loc);
        self.search_open = true;
        self.search_mode = SearchMode::Forward(id);
        self.search_focus_pending = true;
        self.msg_menu = None;
        cx.notify();
    }

    fn forward_to(&mut self, conv_id: String, msg_id: &str, cx: &mut Context<Self>) {
        self.close_search(cx);
        let Some(source) = self.forward_source.take().or_else(|| self.selected.clone()) else { return };
        let same = self.selected.as_deref() == Some(conv_id.as_str());
        let client = self.client.clone();
        let msg_id = msg_id.to_string();
        self.spawn_api(
            cx,
            async move { client.forward_messages(&source, &[msg_id], &[conv_id]).await },
            move |this, result, cx| match result {
                Ok(()) => {
                    this.status = None;
                    if same {
                        this.load_messages(true, cx);
                    }
                }
                Err(e) => this.status = Some(format!("Forward failed: {e}")),
            },
        );
        self.status = Some("Forwarding…".into());
        cx.notify();
    }

    /// A meeting recording message as the official client's tile: the
    /// thumbnail under a play badge, then the title and duration; clicking
    /// opens the recording in the browser (SharePoint plays it there).
    /// A meeting recording in the chat, as the official client's card: the
    /// title and when, a View recap button, and under "Content" a
    /// Transcript chip beside the thumbnail. Everything opens the recap.
    fn render_recording_card(&self, msg: &MessageVm, card: &RecordingCard, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let thumb = card.thumbnail_id.as_ref().and_then(|id| self.msg_images.get(id)).cloned();
        let hover_bg = t.overlay;
        let (c_recap, c_chip, c_thumb) = (card.clone(), card.clone(), card.clone());
        let (w_recap, w_chip, w_thumb) = (msg.time.clone(), msg.time.clone(), msg.time.clone());
        let mut tile = div()
            .id(SharedString::from(format!("rec-tile-{}", msg.id)))
            .relative()
            .w(px(108.))
            .h(px(60.))
            .rounded(px(6.))
            .overflow_hidden()
            .flex_none()
            .bg(t.overlay)
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.open_recap(&c_thumb, &w_thumb, cx)));
        tile = match thumb {
            Some(img) => tile.child(gpui::img(img).size_full().object_fit(gpui::ObjectFit::Cover)),
            None => tile.child(div().size_full().flex().items_center().justify_center().child(icon("video", 18., t.text_ghost))),
        };
        tile = tile.when_some(card.duration.clone(), |d, dur| {
            d.child(
                div()
                    .absolute()
                    .right(px(4.))
                    .bottom(px(4.))
                    .px(px(4.))
                    .rounded(px(3.))
                    .bg(gpui::black().opacity(0.65))
                    .text_size(px(10.))
                    .text_color(gpui::white())
                    .child(dur),
            )
        });
        v_flex()
            .w(px(440.))
            .p(px(14.))
            .gap(px(12.))
            .rounded(px(10.))
            .bg(t.raised)
            .border_1()
            .border_color(t.border)
            .child(
                h_flex()
                    .items_start()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        v_flex()
                            .min_w_0()
                            .gap(px(2.))
                            .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(self.text_with_names(&card.title)))
                            .child(div().text_size(px(12.)).text_color(t.text_tertiary).child(match &card.duration {
                                Some(d) => format!("{} · {}", msg.time, d),
                                None => msg.time.clone(),
                            })),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("rec-recap-{}", msg.id)))
                            .flex_none()
                            .h(px(30.))
                            .px(px(12.))
                            .rounded(px(7.))
                            .flex()
                            .items_center()
                            .bg(t.accent)
                            .text_size(px(13.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(gpui::white())
                            .cursor_pointer()
                            .active(|d| d.opacity(0.8))
                            .child("View recap")
                            .on_click(cx.listener(move |this, _, _, cx| this.open_recap(&c_recap, &w_recap, cx))),
                    ),
            )
            .child(div().h(px(1.)).bg(t.border))
            .child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text_secondary).child("Content"))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .child(
                        div()
                            .id(SharedString::from(format!("rec-chip-{}", msg.id)))
                            .h(px(30.))
                            .px(px(10.))
                            .rounded(px(7.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .border_1()
                            .border_color(t.border_strong)
                            .text_size(px(12.5))
                            .text_color(t.text)
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover_bg))
                            .active(|d| d.opacity(0.7))
                            .child(icon("reply", 13., t.text_secondary))
                            .child("Transcript")
                            .on_click(cx.listener(move |this, _, _, cx| this.open_recap(&c_chip, &w_chip, cx))),
                    )
                    .child(tile),
            )
            .into_any_element()
    }

    /// The SharePoint host a recording lives on, from its Play link.
    fn recording_host(card: &RecordingCard) -> Option<String> {
        card.href.strip_prefix("https://")?.split('/').next().map(str::to_string)
    }

    /// Fetch a recording's transcript (through its share link, the drive
    /// item, and its first transcript track) unless it's cached.
    fn fetch_transcript(&mut self, card: &RecordingCard, cx: &mut Context<Self>) {
        if self.transcripts.contains_key(&card.href) {
            return;
        }
        let Some(host) = Self::recording_host(card) else { return };
        let client = self.client.clone();
        let href = card.href.clone();
        let key = card.href.clone();
        self.spawn_api(
            cx,
            async move {
                let (drive, item, _) = client.share_link_item(&href).await?;
                let tracks = client.drive_item_transcripts(&host, &drive, &item).await?;
                let track = tracks.first().context("this recording has no transcript")?;
                client.transcript_vtt(&host, &drive, &item, &track.id).await
            },
            move |this, result, cx| {
                match result {
                    Ok(vtt) => {
                        this.transcripts.insert(key.clone(), crate::util::parse_vtt(&vtt));
                        if let Some(view) = this.recap.as_mut().filter(|v| v.card.href == key) {
                            view.loading = false;
                        }
                    }
                    Err(e) => {
                        if let Some(view) = this.recap.as_mut().filter(|v| v.card.href == key) {
                            view.loading = false;
                            view.error = Some(format!("{e:#}"));
                        }
                    }
                }
                cx.notify();
            },
        );
    }

    fn open_recap(&mut self, card: &RecordingCard, when: &str, cx: &mut Context<Self>) {
        let cached = self.transcripts.contains_key(&card.href);
        self.recap = Some(RecapView { card: card.clone(), when: when.to_string(), loading: !cached, error: None });
        self.fetch_transcript(card, cx);
        cx.notify();
    }

    /// Save the recording's video to Downloads, telling the toast how it went.
    fn download_recording(&mut self, card: &RecordingCard, cx: &mut Context<Self>) {
        let client = self.client.clone();
        let href = card.href.clone();
        let fallback = format!("{}.mp4", card.title.replace('/', "-"));
        let name = card.file_name.clone().unwrap_or(fallback);
        self.status = Some(format!("Downloading {name}…"));
        self.status_shown = None;
        self.downloads_active += 1;
        cx.notify();
        self.spawn_api(
            cx,
            async move {
                let (_, _, info) = client.share_link_item(&href).await?;
                let path = unique_path(&downloads_dir(), &name);
                client.download_to_file(&info.download_url, &path).await?;
                Ok(path)
            },
            |this, result, cx| {
                this.downloads_active = this.downloads_active.saturating_sub(1);
                this.status = Some(match result {
                    Ok(path) => format!("Saved {}", path.display()),
                    Err(e) => format!("Download failed: {e:#}"),
                });
                this.status_shown = None;
                cx.notify();
            },
        );
    }

    /// Save the transcript as a WebVTT file in Downloads.
    fn download_transcript(&mut self, card: &RecordingCard, cx: &mut Context<Self>) {
        let Some(host) = Self::recording_host(card) else { return };
        let client = self.client.clone();
        let href = card.href.clone();
        let name = format!("{}.vtt", card.title.replace('/', "-"));
        self.status = Some(format!("Downloading {name}…"));
        self.status_shown = None;
        self.downloads_active += 1;
        cx.notify();
        self.spawn_api(
            cx,
            async move {
                let (drive, item, _) = client.share_link_item(&href).await?;
                let tracks = client.drive_item_transcripts(&host, &drive, &item).await?;
                let track = tracks.first().context("this recording has no transcript")?;
                let vtt = client.transcript_vtt(&host, &drive, &item, &track.id).await?;
                let path = unique_path(&downloads_dir(), &name);
                tokio::fs::write(&path, vtt).await.with_context(|| format!("writing {}", path.display()))?;
                Ok(path)
            },
            |this, result, cx| {
                this.downloads_active = this.downloads_active.saturating_sub(1);
                this.status = Some(match result {
                    Ok(path) => format!("Saved {}", path.display()),
                    Err(e) => format!("Download failed: {e:#}"),
                });
                this.status_shown = None;
                cx.notify();
            },
        );
    }

    /// The recap: the recording (its thumbnail, playing in the browser) with
    /// Watch and Download beside it, and the transcript with search and
    /// Download in a pane on the right.
    fn render_recap(&self, view: &RecapView, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let card = &view.card;
        let button = |id: &'static str, label: &'static str, glyph: &'static str, filled: bool| {
            div()
                .id(id)
                .h(px(30.))
                .px(px(12.))
                .rounded(px(7.))
                .flex()
                .items_center()
                .gap(px(7.))
                .text_size(px(13.))
                .cursor_pointer()
                .active(|d| d.opacity(0.75))
                .map(|d| {
                    if filled {
                        d.bg(t.accent).text_color(gpui::white()).font_weight(FontWeight::SEMIBOLD).child(icon(glyph, 13., gpui::white()))
                    } else {
                        d.bg(t.sidebar_item_background).text_color(t.text).hover(move |d| d.bg(hover_bg)).child(icon(glyph, 13., t.text_secondary))
                    }
                })
                .child(label)
        };
        let thumb = card.thumbnail_id.as_ref().and_then(|id| self.msg_images.get(id)).cloned();
        let poster = thumb.clone();
        let href = card.href.clone();
        let mut player = div()
            .id("recap-player")
            .relative()
            .w_full()
            .h(px(420.))
            .rounded(px(10.))
            .overflow_hidden()
            .bg(gpui::black())
            .cursor_pointer()
            .on_click({
                let href = href.clone();
                move |_, _, cx| cx.open_url(&href)
            });
        player = match thumb {
            Some(img) => player.child(gpui::img(img).size_full().object_fit(gpui::ObjectFit::Contain)),
            None => player.child(div().size_full().flex().items_center().justify_center().child(icon("video", 40., t.text_ghost))),
        };
        player = player.child(
            div().absolute().inset_0().flex().items_center().justify_center().child(
                div()
                    .size(px(72.))
                    .rounded_full()
                    .bg(gpui::black().opacity(0.6))
                    .border_2()
                    .border_color(gpui::white().opacity(0.9))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(div().text_size(px(28.)).text_color(gpui::white()).child("▶")),
            ),
        );
        let (c_watch, c_video, c_vtt) = (card.clone(), card.clone(), card.clone());
        let play_here = crate::util::FileCard {
            name: card.file_name.clone().unwrap_or_else(|| format!("{}.mp4", card.title)),
            ext: "mp4".into(),
            url: card.href.clone(),
        };
        let video_side = v_flex()
            .flex_1()
            .min_w_0()
            .gap(px(14.))
            .child(player)
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(button("recap-play", "Play here", "play", true).on_click(cx.listener(move |this, _, _, cx| this.open_video(play_here.clone(), poster.clone(), false, cx))))
                    .child(button("recap-watch", "Watch in browser", "video", false).on_click(cx.listener(move |_, _, _, cx| cx.open_url(&c_watch.href))))
                    .child(button("recap-dl-video", "Download video", "image", false).on_click(cx.listener(move |this, _, _, cx| this.download_recording(&c_video, cx)))),
            )
            .child(
                div().text_size(px(12.5)).text_color(t.text_tertiary).child(match &card.duration {
                    Some(d) => format!("Recorded {} · {} · Playback runs in your browser.", view.when, d),
                    None => format!("Recorded {} · Playback runs in your browser.", view.when),
                }),
            );
        let query = self.recap_search.read(cx).value().trim().to_lowercase();
        let cues = self.transcripts.get(&card.href);
        let mut list = v_flex().id("recap-transcript").flex_1().min_h_0().overflow_y_scroll().px(px(14.)).py(px(10.)).gap(px(12.));
        if view.loading {
            list = list.child(div().text_size(px(13.)).text_color(t.text_tertiary).child("Loading the transcript…"));
        } else if let Some(err) = &view.error {
            list = list.child(div().text_size(px(13.)).text_color(t.danger).child(err.clone()));
        } else if let Some(cues) = cues {
            let shown: Vec<(usize, &crate::util::VttCue)> = cues
                .iter()
                .enumerate()
                .filter(|(_, c)| query.is_empty() || c.text.to_lowercase().contains(&query) || c.speaker.as_deref().is_some_and(|sp| sp.to_lowercase().contains(&query)))
                .collect();
            if shown.is_empty() {
                list = list.child(div().text_size(px(13.)).text_color(t.text_tertiary).child(if cues.is_empty() { "The transcript is empty." } else { "Nothing matches." }));
            }
            for (n, cue) in shown {
                let name = cue.speaker.clone().unwrap_or_else(|| "Unknown".into());
                let id = self.names.iter().find(|(_, v)| **v == name).map(|(k, _)| k.clone());
                list = list.child(
                    h_flex()
                        .items_start()
                        .gap(px(10.))
                        .child(div().pt(px(1.)).child(self.look().avatar_el(&self.shown_name(&name), &name, id.as_deref(), 26.)))
                        .child(
                            v_flex()
                                .min_w_0()
                                .flex_1()
                                .gap(px(2.))
                                .child(
                                    h_flex()
                                        .gap(px(8.))
                                        .items_baseline()
                                        .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(self.name_el(&name)))
                                        .child(div().text_size(px(11.)).text_color(t.text_ghost).child(cue.start.clone())),
                                )
                                .child(
                                    div().text_size(px(13.)).text_color(t.text_secondary).child(
                                        TextView::html(SharedString::from(format!("vtt-{}-{n}", card.href.len())), escape_text(&cue.text)).selectable(true),
                                    ),
                                ),
                        ),
                );
            }
        }
        let transcript_side = v_flex()
            .w(px(400.))
            .flex_none()
            .h_full()
            .rounded(px(10.))
            .overflow_hidden()
            .border_1()
            .border_color(t.border)
            .bg(t.inset)
            .child(
                v_flex()
                    .px(px(14.))
                    .pt(px(12.))
                    .pb(px(10.))
                    .gap(px(10.))
                    .border_b_1()
                    .border_color(t.border)
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child("Transcript"))
                            .child(button("recap-dl-vtt", "Download", "paperclip", false).on_click(cx.listener(move |this, _, _, cx| this.download_transcript(&c_vtt, cx)))),
                    )
                    .child(
                        div()
                            .h(px(30.))
                            .px(px(9.))
                            .rounded(px(7.))
                            .border_1()
                            .border_color(t.border_strong)
                            .bg(t.raised)
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .child(icon("search", 13., t.text_tertiary))
                            .child(div().flex_1().min_w_0().child(Input::new(&self.recap_search).appearance(false))),
                    ),
            )
            .child(list);
        let panel = v_flex()
            .id("recap-panel")
            .w(px(1140.))
            .max_w_full()
            .h(px(700.))
            .max_h_full()
            .rounded(px(12.))
            .bg(t.raised)
            .border_1()
            .border_color(t.border_strong)
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .px(px(18.))
                    .h(px(50.))
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(t.border)
                    .child(
                        h_flex()
                            .gap(px(10.))
                            .items_center()
                            .child(icon("video", 16., t.accent))
                            .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(self.text_with_names(&card.title)))
                            .child(div().text_size(px(12.5)).text_color(t.text_tertiary).child(view.when.clone())),
                    )
                    .child(
                        div()
                            .id("recap-close")
                            .size(px(26.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover_bg))
                            .child(icon("x", 14., t.text_secondary))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.recap = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(h_flex().flex_1().min_h_0().p(px(18.)).gap(px(18.)).items_start().child(video_side).child(transcript_side));
        super::motion::modal_in(
            "recap-in",
            div()
                .id("recap-scrim")
                .absolute()
                .inset_0()
                .p(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::hsla(0., 0., 0., 0.6))
                .occlude()
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.recap = None;
                        cx.notify();
                    }),
                )
                .child(panel),
        )
    }

    /// Fetch the thumbnails of the loaded transcript's recording cards: AMS
    /// objects like message images, through their thumbnail rendition.
    fn fetch_recording_thumbs(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = self
            .messages
            .iter()
            .filter_map(|m| m.recording.as_ref()?.thumbnail_id.clone())
            .collect();
        for oid in ids {
            if !self.msg_images_requested.insert(oid.clone()) {
                continue;
            }
            if let Some(bytes) = store::load_image(&format!("msgimg-{oid}")) {
                let fmt = guess_image_format(&bytes);
                self.msg_images.insert(oid, Arc::new(gpui::Image::from_bytes(fmt, bytes)));
                continue;
            }
            let client = self.client.clone();
            let fetch_id = oid.clone();
            self.spawn_api(
                cx,
                async move { client.fetch_object_thumbnail(&fetch_id).await },
                move |this, result, cx| {
                    if let Ok(Some(bytes)) = result {
                        store::save_image(&format!("msgimg-{oid}"), &bytes);
                        let fmt = guess_image_format(&bytes);
                        this.msg_images.insert(oid.clone(), Arc::new(gpui::Image::from_bytes(fmt, bytes)));
                        cx.notify();
                    }
                },
            );
        }
    }

    /// A message's code block, like the official client's: a header with
    /// the language and Copy, then the code in a monospaced, selectable
    /// block that keeps its whitespace.
    fn render_code_block(&self, msg_id: &str, n: usize, language: Option<&str>, code: String, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let hover_bg = t.overlay;
        let (label, fence_lang) = match language.map(|l| l.to_ascii_lowercase()) {
            None => ("Plain Text".to_string(), String::new()),
            Some(l) if matches!(l.as_str(), "plaintext" | "plain" | "text" | "txt") => ("Plain Text".to_string(), String::new()),
            Some(l) => {
                let mut chars = l.chars();
                let label = match chars.next() {
                    Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                    None => String::new(),
                };
                (label, l)
            }
        };
        // A fence longer than any run of backticks in the code.
        let longest_run = code.split(|c| c != '`').map(str::len).max().unwrap_or(0);
        let fence = "`".repeat(longest_run.max(2) + 1);
        let markdown = format!("{fence}{fence_lang}\n{code}\n{fence}");
        let copy_text = code;
        // Long lines scroll sideways, as in the official client, instead of wrapping.
        let mut code_style = gpui::StyleRefinement::default().bg(gpui::transparent_black()).whitespace_nowrap();
        code_style.overflow.x = Some(gpui::Overflow::Scroll);
        v_flex()
            .rounded(px(8.))
            .border_1()
            .border_color(t.border)
            .bg(t.canvas)
            .overflow_hidden()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .px(px(10.))
                    .py(px(4.))
                    .border_b_1()
                    .border_color(t.border)
                    .text_size(px(12.))
                    .text_color(t.text_tertiary)
                    .child(label)
                    .child(
                        div()
                            .id(SharedString::from(format!("copy-{msg_id}-{n}")))
                            .px(px(6.))
                            .py(px(1.))
                            .rounded(px(4.))
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover_bg))
                            .child("Copy")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy_text.clone()));
                                this.status = Some("Code copied.".into());
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div().px(px(4.)).child(
                    TextView::markdown(SharedString::from(format!("m-{msg_id}-{n}")), markdown)
                        .selectable(true)
                        .style(gpui_component::text::TextViewStyle::default().code_block(code_style)),
                ),
            )
            .into_any_element()
    }

    /// The any-emoji reaction picker: a search box over the whole Fluent
    /// catalog and the tenant's custom emoji, sectioned like the official
    /// client's, anchored where the smiley was clicked.
    fn render_reaction_picker(&self, msg_id: String, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let mine = self.my_reactions(&msg_id);
        let rows = std::rc::Rc::new(self.emoji_picker_rows(&mine, msg_id == COMPOSER_PICKER));
        let app = cx.entity();
        let grid = gpui::uniform_list("emoji-picker-grid", rows.len(), {
            let rows = rows.clone();
            move |range, _window, _cx| {
                range
                    .map(|ix| match &rows[ix] {
                        PickerRow::Header(title) => div()
                            .h(px(PICKER_ROW))
                            .px(px(4.))
                            .flex()
                            .items_end()
                            .pb(px(4.))
                            .text_size(px(11.))
                            .text_color(t.text_tertiary)
                            .child(title.clone())
                            .into_any_element(),
                        PickerRow::Cells(cells) => {
                            let mut r = h_flex().h(px(PICKER_ROW)).gap(px(2.));
                            for cell in cells {
                                let face: AnyElement = match &cell.art {
                                    PickerArt::Image(img) => gpui::img(img.clone()).size(px(24.)).into_any_element(),
                                    PickerArt::Cdn(url) => {
                                        gpui::img(gpui::SharedUri::from(url.clone())).size(px(24.)).into_any_element()
                                    }
                                    PickerArt::Pending => div().size(px(24.)).into_any_element(),
                                };
                                let (app, msg_id, key, on) = (app.clone(), msg_id.clone(), cell.key.clone(), cell.on);
                                r = r.child(
                                    div()
                                        .size(px(32.))
                                        .rounded(px(6.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .when(on, |d| d.bg(hover_bg))
                                        .hover(move |d| d.bg(hover_bg))
                                        .child(face)
                                        .on_mouse_down(gpui::MouseButton::Left, move |_, _, cx| {
                                            app.update(cx, |this, cx| {
                                                this.reaction_picker = None;
                                                if msg_id == COMPOSER_PICKER {
                                                    this.insert_emoji_into_composer(&key, cx);
                                                } else {
                                                    this.toggle_reaction(&msg_id, &key, !on, cx);
                                                }
                                            });
                                        }),
                                );
                            }
                            r.into_any_element()
                        }
                    })
                    .collect()
            }
        })
        .track_scroll(&self.emoji_scroll)
        .size_full();
        let emoji_target = uniform_target(&self.emoji_scroll);
        let grid = div()
            .id("emoji-picker-scroll")
            .relative()
            .w_full()
            .h(px(320.))
            .on_scroll_wheel(cx.listener(|this, e: &gpui::ScrollWheelEvent, window, cx| {
                this.emoji_smooth.on_wheel(&uniform_target(&this.emoji_scroll), e, window.viewport_size(), true);
                cx.notify();
            }))
            .map(|d| self.autoscroll_on_middle_click(d, &emoji_target, cx))
            .child(grid)
            .child(super::scrollbar::vertical(&emoji_target, &self.emoji_bar));
        let panel = v_flex()
            .w(px(332.))
            .bg(t.raised)
            .rounded(px(10.))
            .border_1()
            .border_color(t.border_strong)
            .occlude()
            .child(
                h_flex()
                    .px(px(10.))
                    .py(px(4.))
                    .gap(px(6.))
                    .items_center()
                    .border_b_1()
                    .border_color(t.border)
                    .child(icon("search", 14., t.text_tertiary))
                    .child(div().flex_1().child(Input::new(&self.emoji_search).appearance(false))),
            )
            .child(div().p(px(6.)).child(grid))
            .on_mouse_move(cx.listener(|_, _, _, cx| cx.notify()))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation());
        div()
            .id("reaction-picker-scrim")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.reaction_picker = None;
                    cx.notify();
                }),
            )
            .child(
                gpui::deferred(
                    gpui::anchored()
                        .position(pos)
                        .snap_to_window_with_margin(gpui::Edges::all(px(8.)))
                        .child(super::motion::pop_in("reaction-picker-in", panel, 0., -4.)),
                )
                .with_priority(60),
            )
    }

    /// The per-message menu: the "…" overflow button and right-click both
    /// open it (our own panel, themed like the rest of the app).
    fn render_msg_menu(&self, loc: MsgLoc, pos: gpui::Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let msg = self.msg_at(&loc);
        let in_thread = matches!(loc, MsgLoc::Thread { .. });
        let from_me = msg.map(|m| m.from_me).unwrap_or(false);
        let msg_text = msg.map(|m| html_to_text(&m.html).trim().to_string()).unwrap_or_default();
        let link = self
            .menu_link
            .clone()
            .or_else(|| msg.and_then(|m| crate::util::hrefs(&m.html).into_iter().next()));
        let row = move |label: &str| {
            div()
                .id(SharedString::from(format!("msg-menu-{label}")))
                .px(px(10.))
                .py(px(5.))
                .rounded(px(6.))
                .text_size(px(13.))
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .active(|d| d.opacity(0.65))
                .child(label.to_string())
        };
        let selection = gpui_base::TextSelection::selected_text(window, cx).trim().to_string();
        let mut menu = v_flex().p(px(4.)).gap(px(1.)).min_w(px(170.));
        // Quick reactions up top, like Discord's context menu.
        {
            let msg_id = msg.map(|m| m.id.clone()).unwrap_or_default();
            let msg_rx: Vec<(String, bool)> = msg
                .map(|m| m.reactions.iter().map(|(k, _, mine)| (k.clone(), *mine)).collect())
                .unwrap_or_default();
            let mut r = h_flex().gap(px(2.)).px(px(4.)).py(px(2.));
            for key in self.top_reactions() {
                let mine = msg_rx.iter().any(|(k, m)| *k == key && *m);
                let face = self.reaction_face(&key, 18.);
                let id2 = msg_id.clone();
                r = r.child(
                    div()
                        .size(px(30.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .when(mine, |d| d.bg(hover_bg))
                        .hover(move |d| d.bg(hover_bg))
                        .child(face)
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener({
                                let key = key.clone();
                                move |this, _, _, cx| {
                                    this.msg_menu = None;
                                    this.toggle_reaction(&id2, &key, !mine, cx);
                                }
                            }),
                        ),
                );
            }
            let ppos = pos;
            r = r.child(
                div()
                    .size(px(30.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover_bg))
                    .child(icon("smile-plus", 15., t.text_secondary))
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            let Some((loc, _)) = this.msg_menu.take() else { return };
                            if let Some(id) = this.msg_at(&loc).map(|m| m.id.clone()) {
                                this.open_reaction_picker(id, ppos, window, cx);
                            }
                            cx.notify();
                        }),
                    ),
            );
            menu = menu.child(r).child(div().h(px(1.)).my(px(2.)).bg(t.border));
        }
        if !selection.is_empty() {
            let payload = self.selection_as_markdown(&selection).unwrap_or_else(|| selection.clone());
            menu = menu.child(row("Copy").on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.msg_menu = None;
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(payload.clone()));
                    cx.notify();
                }),
            ));
        }
        let (l_reply, l_edit, l_delete, l_forward) = (loc.clone(), loc.clone(), loc.clone(), loc.clone());
        menu = menu.child(row("Reply").on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                this.msg_menu = None;
                this.start_reply(l_reply.clone(), cx);
            }),
        ));
        if from_me {
            menu = menu.child(row("Edit message").on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.msg_menu = None;
                    this.start_edit(l_edit.clone(), cx);
                }),
            ));
            menu = menu.child(row("Delete message").text_color(t.danger).on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.msg_menu = None;
                    this.delete_own_message(l_delete.clone(), cx);
                }),
            ));
        }
        // A thread reply can't be forwarded on its own.
        if !in_thread {
            menu = menu.child(row("Forward").on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.msg_menu = None;
                    this.start_forward(l_forward.clone(), cx);
                }),
            ));
        }
        menu = menu.child(div().h(px(1.)).my(px(3.)).bg(t.border));
        menu = menu.child(row("Copy message").on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                this.msg_menu = None;
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(msg_text.clone()));
                cx.notify();
            }),
        ));
        if let Some(url) = link {
            menu = menu.child(row("Copy link").on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.msg_menu = None;
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(url.clone()));
                    cx.notify();
                }),
            ));
        }
        div()
            .id("msg-menu-scrim")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.msg_menu = None;
                    cx.notify();
                }),
            )
            .child(
                gpui::deferred(
                    gpui::anchored()
                        .position(pos)
                        .snap_to_window_with_margin(gpui::Edges::all(px(8.)))
                        .child(super::motion::pop_in(
                            SharedString::from(format!("msg-menu-in-{}", loc.key())),
                            menu.bg(t.raised)
                                .rounded(px(8.))
                                .border_1()
                                .border_color(t.border_strong)
                                .occlude()
                                .on_mouse_move(cx.listener(|_, _, _, cx| cx.notify())),
                            0.,
                            -4.,
                        )),
                )
                .with_priority(60),
            )
    }

    /// Chip over the composer while editing or replying.
    fn render_compose_context(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = Theme::current(cx);
        let (label, detail): (&str, AnyElement) = if self.editing_msg.is_some() {
            ("Editing message", div().into_any_element())
        } else if let Some(r) = &self.composing_reply {
            ("Replying to", {
                let preview: String = r.preview.chars().take(80).collect();
                h_flex()
                    .min_w_0()
                    .gap(px(4.))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(self.name_el(&r.author)))
                    .child(div().min_w_0().truncate().text_color(t.text_tertiary).child(preview))
                    .into_any_element()
            })
        } else {
            return None;
        };
        Some(
            super::composer::composer_column(
                h_flex()
                // A little inside the box, so its rounded top corners frame
                // the bar's square bottom ones.
                .mx(px(6.))
                .mb(px(-6.))
                .px(px(12.))
                .py(px(6.))
                .gap(px(6.))
                .items_center()
                .rounded_t(px(8.))
                .bg(t.raised)
                .border_1()
                .border_color(t.border)
                .text_size(px(12.5))
                .text_color(t.text_secondary)
                .child(label.to_string())
                .child(div().flex_1().min_w_0().child(detail))
                .child(
                    div()
                        .id("compose-ctx-cancel")
                        .size(px(20.))
                        .rounded(px(5.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|d| d.bg(t.overlay))
                        .child(icon("x", 12., t.text_tertiary))
                        .on_click(cx.listener(|this, _, _, cx| this.cancel_compose_context(cx))),
                )
                .into_any_element(),
            )
            .into_any_element(),
        )
    }

    pub(super) fn cancel_compose_context(&mut self, cx: &mut Context<Self>) {
        if self.editing_msg.take().is_some() {
            self.pending_clear = true;
        }
        self.composing_reply = None;
        self.pending_images.clear();
        self.pending_files.clear();
        cx.notify();
    }

    fn set_chat_unread(&mut self, id: &str, unread: bool) {
        for c in self
            .folders
            .iter_mut()
            .flat_map(|f| f.chats.iter_mut())
            .chain(self.recent.iter_mut())
            .chain(self.teams.iter_mut().flat_map(|t| t.channels.iter_mut()))
        {
            if c.id == id {
                c.unread = unread;
            }
        }
    }

    /// Sidebar "Mark as read": clear the badge, and move our consumption
    /// horizon to the chat's last message (that is what makes it read in
    /// every other Teams client) unless read receipts are off, in which case
    /// the badge clears here only, like reading it here does.
    pub(super) fn mark_chat_read(&mut self, id: &str, cx: &mut Context<Self>) {
        self.set_chat_unread(id, false);
        cx.notify();
        if !self.prefs.read_receipts {
            return;
        }
        let Some(last) = self.find_chat(id).and_then(|c| c.last_id.clone()) else {
            return;
        };
        let Ok(last) = last.parse::<i64>() else { return };
        let conv_id = id.to_string();
        let client = self.client.clone();
        self.spawn_api(
            cx,
            async move { client.set_consumption_horizon(&conv_id, last).await },
            |_, result, _| {
                if let Err(e) = result {
                    log::warn!("mark as read not sent: {e:#}");
                }
            },
        );
    }

    fn find_chat(&self, id: &str) -> Option<&ChatVm> {
        self.folders
            .iter()
            .flat_map(|f| f.chats.iter())
            .chain(self.recent.iter())
            .chain(self.teams.iter().flat_map(|t| t.channels.iter()))
            .find(|c| c.id == id)
    }

    /// Called when the transcript is about to stop being rendered (calendar,
    /// settings): remember whether it sat at the bottom, so
    /// [`Self::transcript_returned`] can put it back there. A list that is
    /// re-laid out from scratch settles its rich text over a few frames, and
    /// keeping a raw offset through that lands somewhere random.
    pub(super) fn transcript_leaving(&mut self) {
        if self.view != AppView::Chat || self.settings_page.is_some() {
            return;
        }
        self.transcript_following_on_leave = self.transcript_list.is_following_tail();
    }

    /// The transcript is being rendered again after a spell away.
    pub(super) fn transcript_returned(&mut self, cx: &mut Context<Self>) {
        if self.view != AppView::Chat {
            return;
        }
        if self.transcript_following_on_leave {
            self.transcript_list.set_follow_mode(FollowMode::Tail);
            cx.notify();
        }
    }

    pub(super) fn select_conversation(&mut self, id: String, title: String, cx: &mut Context<Self>) {
        // Selecting a conversation always returns to the chat view, with
        // the composer ready to type into.
        let was_away = self.view != AppView::Chat;
        self.view = AppView::Chat;
        self.composer_focus_pending = true;
        if self.selected.as_deref() == Some(id.as_str()) {
            if was_away {
                self.transcript_returned(cx);
            }
            cx.notify();
            return;
        }
        let opened_at = std::time::Instant::now();
        // Opening the chat answers its notification.
        cx.dismiss_system_notification(&id);
        self.open_thread = None;
        self.channel_threads.clear();
        // Opening a chat reads it: clear the badge now instead of waiting a
        // sidebar refresh round-trip (the receipt itself goes out once the
        // fresh page lands, in `mark_open_conversation_read`).
        // Where to draw the "new messages" line: the read position of a chat
        // opened while unread.
        self.unread_divider_after = self.find_chat(&id).filter(|c| c.unread).and_then(|c| c.read_until);
        self.set_chat_unread(&id, false);
        self.selected = Some(id);
        self.selected_title = title;
        self.messages.clear();
        self.body_states.clear();
        self.transcript_order_base = 0;
        self.mention_picker = None;
        self.composer_mentions.clear();
        self.last_message_id = None;
        self.read_until = self.selected.as_ref().and_then(|id| self.read_until_by_conv.get(id).copied());
        self.read_by_member.clear();
        self.seen_hover.reset();
        self.reaction_hover.reset();
        self.reaction_hover_key = None;
        self.flash_msg = None;
        // Show cached messages immediately, then refresh live. A channel's
        // threads (its replies) are cached alongside, so an open thread
        // panel is full at once too.
        if let Some(sel) = &self.selected {
            if let Some(msgs) =
                store::load::<Vec<MessageVm>>(&format!("msg-{}.json", store::conv_key(sel)))
            {
                self.messages = msgs;
            }
            if let Some(threads) = store::load(&format!("threads-{}.json", store::conv_key(sel))) {
                self.channel_threads = threads;
            }
        }
        // Replies' pictures too, not just the roots'.
        let reply_image_ids: Vec<String> = self
            .channel_threads
            .values()
            .flatten()
            .flat_map(|m| m.images.iter().map(|i| i.id.clone()))
            .collect();
        self.fetch_message_images(reply_image_ids, cx);
        // Size the cached transcript's images from disk now, so the cached
        // frame already has the real layout and the fresh page doesn't grow
        // it (that growth, plus the re-pin, read as a scroll snap on open).
        let image_ids: Vec<String> = self.messages.iter().flat_map(|m| m.images.iter().map(|i| i.id.clone())).collect();
        self.fetch_message_images(image_ids, cx);
        self.fetch_recording_thumbs(cx);
        // The next render replaces the list's items and lands at the end.
        self.transcript_reset = true;
        self.fetch_emoji_anims(cx);
        self.load_messages(false, cx);
        self.persist_sidebar();
        reflow_log(&format!("select_conversation took {:.1} ms ({} cached msgs)", opened_at.elapsed().as_secs_f32() * 1000., self.messages.len()));
        cx.notify();
    }

    fn load_messages(&mut self, silent: bool, cx: &mut Context<Self>) {
        let Some(conv_id) = self.selected.clone() else {
            return;
        };
        // Channels get the threads view, loaded whole from the posts
        // endpoint instead of the flat message page.
        if let Some(team_id) = self.channel_team(&conv_id) {
            self.load_channel_posts(conv_id, team_id, silent, cx);
            return;
        }
        let conv_for_check = conv_id.clone();
        let my_id = self.my_id.clone();
        let client = self.client.clone();
        if !silent {
            Self::begin_loading(&mut self.loading_messages_since, cx);
            cx.notify();
        }
        // Silent refreshes of a conversation we've already paged ask only for
        // what changed since (the page's `syncState` URL), like the web client.
        let delta_url = if silent {
            self.messages_sync
                .as_ref()
                .filter(|(c, _)| *c == conv_id)
                .map(|(_, url)| url.clone())
        } else {
            None
        };
        let is_delta = delta_url.is_some();
        self.spawn_api(
            cx,
            async move {
                match delta_url {
                    Some(url) => client.get_messages_delta(&url).await,
                    None => client.get_messages_page(&conv_id, 50).await,
                }
            },
            move |this, result, cx| {
                // Ignore results for a conversation the user already navigated away from.
                if this.selected.as_deref() != Some(conv_for_check.as_str()) {
                    return;
                }
                let handled_at = std::time::Instant::now();
                match result {
                    Ok(page) => {
                        if let Some(s) = page.sync_state.clone() {
                            this.messages_sync = Some((conv_for_check.clone(), s));
                        }
                        // A full page names the page before it; a delta knows
                        // nothing about history, so it leaves ours alone.
                        if !is_delta {
                            this.messages_back = page.backward_link.clone().map(|u| (conv_for_check.clone(), u));
                        }
                        let mut fresh = build_message_list(&my_id, page.messages);
                        reflow_log(&format!(
                            "page arrived silent={silent} delta={is_delta}: had {} msgs [{}..{}], fresh {} [{}..{}]",
                            this.messages.len(),
                            this.messages.first().map(|m| m.id.as_str()).unwrap_or("-"),
                            this.messages.last().map(|m| m.id.as_str()).unwrap_or("-"),
                            fresh.len(),
                            fresh.first().map(|m| m.id.as_str()).unwrap_or("-"),
                            fresh.last().map(|m| m.id.as_str()).unwrap_or("-"),
                        ));
                        if is_delta {
                            fresh = merge_message_delta(std::mem::take(&mut this.messages), std::mem::take(&mut fresh));
                        }
                        // The API returns a sliding newest-50 window. Replacing
                        // wholesale on a silent refresh drops the oldest loaded
                        // message whenever a new one arrives, shrinking content
                        // above the viewport and visibly shifting the scroll
                        // position. Merge instead: keep already-loaded older
                        // history, take the fresh window for the overlap.
                        if !this.messages.is_empty() {
                            if let Some(first_id) =
                                fresh.first().and_then(|m| m.id.parse::<i64>().ok())
                            {
                                let (pending, older): (Vec<MessageVm>, Vec<MessageVm>) =
                                    std::mem::take(&mut this.messages).into_iter().partition(|m| m.pending);
                                let mut merged: Vec<MessageVm> = older
                                    .into_iter()
                                    .filter(|m| {
                                        m.id.parse::<i64>().is_ok_and(|v| v < first_id)
                                    })
                                    .collect();
                                merged.extend(fresh);
                                // Ours still on their way stay at the end.
                                merged.extend(pending);
                                this.messages = merged;
                            } else if !fresh.is_empty() {
                                this.messages = fresh;
                            }
                        } else {
                            this.messages = fresh;
                        }
                        this.settle_pending_messages();
                        this.sync_sidebar_row_from_transcript();
                        this.learn_names_from_messages();
                        this.persist_messages();
                        this.fetch_emoji_anims(cx);
                        // Fetch avatars for message senders we don't have yet.
                        let sender_ids: Vec<String> = this
                            .messages
                            .iter()
                            .filter_map(|m| m.sender_id.clone())
                            .chain(
                                this.messages
                                    .iter()
                                    .filter_map(|m| m.forwarded.as_ref().map(|f| f.sender_id.clone())),
                            )
                            .collect();
                        this.fetch_avatars_for(sender_ids.clone(), cx);
                        // Resolve forwarder names too.
                        let missing: Vec<String> = sender_ids
                            .into_iter()
                            .filter(|id| !this.names.contains_key(id))
                            .filter(|id| this.names_attempted.insert(id.clone()))
                            .collect();
                        if !missing.is_empty() {
                            let client = this.client.clone();
                            let mris: Vec<String> =
                                missing.iter().map(|id| format!("8:orgid:{id}")).collect();
                            this.spawn_api(
                                cx,
                                async move { client.fetch_profiles(&mris).await },
                                |this, result, cx| {
                                    if let Ok(map) = result {
                                        for (mri, name) in map {
                                            if let Some(id) = mri.strip_prefix("8:orgid:") {
                                                this.names.insert(id.to_string(), name);
                                            }
                                        }
                                        cx.notify();
                                    }
                                },
                            );
                        }
                        let image_ids: Vec<String> =
                            this.messages
                                .iter()
                                .flat_map(|m| m.images.iter().map(|i| i.id.clone()))
                                .collect();
                        this.fetch_message_images(image_ids, cx);
                        this.fetch_recording_thumbs(cx);
                        let new_last = this.messages.last().map(|m| m.time.clone());
                        let changed = new_last != this.last_message_id;
                        this.last_message_id = new_last;
                        // Read receipts: on open, when something arrived, else
                        // once a minute (the web client fetches them on open
                        // and gets the rest pushed).
                        let receipts_due = this.read_receipts_at.is_none_or(|t| t.elapsed() > Duration::from_secs(60));
                        if !silent || changed || receipts_due {
                            this.read_receipts_at = Some(std::time::Instant::now());
                            this.load_read_receipts(cx);
                        }
                        // A restored chat's first load counts as an open,
                        // read_sent being empty until the first send.
                        if !silent || changed || this.read_sent.is_none() {
                            this.mark_open_conversation_read(cx);
                        }
                        // New messages: the list follows its tail on its own
                        // while the user is at the bottom, and never yanks a
                        // user out of history who scrolled up.
                        let near_bottom = this.transcript_list.is_following_tail();
                        reflow_log(&format!(
                            "messages refreshed silent={silent} changed={changed} near_bottom={near_bottom} count={}",
                            this.messages.len()
                        ));
                        if !silent {
                            this.loading_messages_since = None;
                        }
                        reflow_log(&format!("page handled in {:.1} ms", handled_at.elapsed().as_secs_f32() * 1000.));
                    }
                    Err(e) => {
                        if !silent {
                            this.loading_messages_since = None;
                            this.status = Some(format!("Failed to load messages: {e}"));
                        }
                    }
                }
                cx.notify();
            },
        );
    }

    /// Apply a delta `/updates` response: update the chats it names in place
    /// (title, preview, time, unread), keeping a preview the delta doesn't
    /// carry; chats we don't know yet go to the top of Recent until the next
    /// cold boot places them in their folder.
    fn merge_sidebar_delta(&mut self, updates: UpdatesResponse) {
        self.learn_names_from_updates(&updates);
        let my_mri = format!("8:orgid:{}", self.my_id);
        for c in &updates.chats {
            let fresh = build_chat_vm(&my_mri, &self.my_name, c, &self.names);
            merge_chat_delta(&mut self.folders, &mut self.recent, fresh, !c.listed());
        }
        if let Some(sel) = self.selected.clone() {
            if let Some(c) = self.find_chat(&sel) {
                self.selected_title = c.title.clone();
            }
        }
    }

    /// Some chats come back from /updates without a hydrated lastMessage (the
    /// "48:notes" self-chat, notably), leaving an empty preview line. Fetch
    /// their newest message directly and fill the preview in.
    fn backfill_previews(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<String> = self
            .folders
            .iter()
            .flat_map(|f| f.chats.iter())
            .filter(|c| c.preview.is_empty())
            .map(|c| c.id.clone())
            .collect();
        for chat_id in ids {
            let client = self.client.clone();
            let my_id = self.my_id.clone();
            let fetch_id = chat_id.clone();
            self.spawn_api(
                cx,
                async move { client.get_messages(&fetch_id, 50).await },
                move |this, result, cx| {
                    let Ok(msgs) = result else { return };
                    let last_iso = msgs.last().and_then(|m| m.composetime.clone());
                    let vms = build_message_list(&my_id, msgs);
                    // These chats never get a hydrated lastMessage from the
                    // sidebar API, so the prefetcher can't see them go stale —
                    // warm their message cache here instead (we fetched anyway).
                    if this.selected.as_deref() != Some(chat_id.as_str()) {
                        store::save(&format!("msg-{}.json", store::conv_key(&chat_id)), &vms);
                        if let Some(last) = vms.last() {
                            this.cache_last_time.insert(chat_id.clone(), last.time.clone());
                        }
                        reflow_log(&format!("backfill warmed cache for {chat_id}"));
                    }
                    let Some(last) = vms.into_iter().next_back() else {
                        return;
                    };
                    let p = Preview::line(&last.html, last.from_me);
                    for c in this.folders.iter_mut().flat_map(|f| f.chats.iter_mut()) {
                        if c.id == chat_id {
                            c.preview = p.text.clone();
                            c.preview_icon = p.icon;
                            c.last_time = last_iso.clone();
                        }
                    }
                    this.persist_sidebar();
                    cx.notify();
                },
            );
        }
    }

    /// Fetch the other members' read positions for the open conversation and
    /// record the newest message any of them has read (for "Seen" indicators).
    fn load_read_receipts(&mut self, cx: &mut Context<Self>) {
        let Some(conv_id) = self.selected.clone() else {
            return;
        };
        let conv_for_check = conv_id.clone();
        let my_mri = format!("8:orgid:{}", self.my_id);
        let client = self.client.clone();
        self.spawn_api(
            cx,
            async move { client.get_consumption_horizons(&conv_id).await },
            move |this, result, cx| {
                if this.selected.as_deref() != Some(conv_for_check.as_str()) {
                    return;
                }
                if let Ok(horizons) = result {
                    let mut members_changed = false;
                    for (mri, ms) in &horizons {
                        if *mri == my_mri {
                            continue;
                        }
                        let id = mri.strip_prefix("8:orgid:").unwrap_or(mri).to_string();
                        let entry = this.read_by_member.entry(id).or_insert(0);
                        if *ms > *entry {
                            *entry = *ms;
                            members_changed = true;
                        }
                    }
                    if members_changed {
                        cx.notify();
                    }
                    let fresh = horizons
                        .into_iter()
                        .filter(|(mri, _)| *mri != my_mri)
                        .map(|(_, ms)| ms)
                        .max();
                    // Read positions only move forward; never regress a
                    // cached "Seen" to nothing on a thin response.
                    let merged = match (this.read_until, fresh) {
                        (Some(a), Some(b)) => Some(a.max(b)),
                        (a, b) => a.or(b),
                    };
                    if merged != this.read_until {
                        this.read_until = merged;
                        if let Some(v) = merged {
                            this.read_until_by_conv.insert(conv_for_check.clone(), v);
                            store::save("read-horizons.json", &this.read_until_by_conv);
                        }
                        cx.notify();
                    }
                }
            },
        );
    }

    pub(super) fn send_current_message(&mut self, cx: &mut Context<Self>) {
        if self.sending {
            return;
        }
        let Some(conv_id) = self.selected.clone() else {
            return;
        };
        let text = self.input.read(cx).value().trim().to_string();
        if text.is_empty() && !self.has_pending_attachments() {
            // An edit emptied out and sent is a delete.
            if let Some(edit_id) = self.editing_msg.take() {
                if let Some(loc) = self.locate_by_id(&edit_id) {
                    self.pending_clear = true;
                    self.delete_own_message(loc, cx);
                }
                cx.notify();
            }
            return;
        }
        let (body, mentions) = if text.is_empty() {
            (String::new(), None)
        } else {
            crate::util::compose_html_mentions(&text, &self.composer_mentions)
        };
        self.composer_mentions.clear();
        self.mention_picker = None;
        self.pending_clear = true;
        self.sending = true;
        cx.notify();
        let client = self.client.clone();
        if let Some(edit_id) = self.editing_msg.take() {
            self.spawn_api(
                cx,
                async move { client.edit_message(&conv_id, &edit_id, &body, mentions.as_deref()).await },
                |this, result, cx| {
                    this.sending = false;
                    match result {
                        Ok(()) => this.load_messages(true, cx),
                        Err(e) => this.status = Some(format!("Edit failed: {e}")),
                    }
                    cx.notify();
                },
            );
            return;
        }
        let html = match self.composing_reply.take() {
            // The quote block official clients render as a reply card (the
            // exact shape they send; see `split_reply`'s test fixture).
            Some(r) => format!(
                "<blockquote itemscope=\"\" itemtype=\"http://schema.skype.com/Reply\" itemid=\"{id}\">\r\n<strong itemprop=\"mri\" itemid=\"{mri}\">{author}</strong><span itemprop=\"time\" itemid=\"{id}\"></span>\r\n<p itemprop=\"preview\">{preview}</p>\r\n</blockquote>\r\n{body}",
                id = r.id,
                mri = r.mri,
                author = escape_text(&r.author),
                preview = escape_text(&r.preview),
            ),
            None => body,
        };
        let images: Vec<(Vec<u8>, String, Option<(f32, f32)>)> = std::mem::take(&mut self.pending_images)
            .into_iter()
            .map(|p| {
                let name = p.upload_name().to_string();
                (p.bytes, name, p.dims)
            })
            .collect();
        let files: Vec<(Vec<u8>, String)> = std::mem::take(&mut self.pending_files)
            .into_iter()
            .map(|f| {
                let name = f.upload_name().to_string();
                (f.bytes, name)
            })
            .collect();
        let _ = client;
        let pending_id = self.show_pending_message(&html, &images, &files, cx);
        self.send_payload(conv_id, html, images, files, mentions, pending_id, cx);
    }

    pub(super) fn open_search(&mut self, cx: &mut Context<Self>) {
        self.search_open = true;
        self.search_mode = SearchMode::All;
        self.search_focus_pending = true;
        cx.notify();
    }

    /// The "New chat" flow: the same overlay narrowed to people.
    pub(super) fn open_new_chat(&mut self, cx: &mut Context<Self>) {
        self.search_open = true;
        self.search_mode = SearchMode::People;
        self.search_focus_pending = true;
        cx.notify();
    }

    fn close_search(&mut self, cx: &mut Context<Self>) {
        self.search_open = false;
        self.search_mode = SearchMode::All;
        self.search_query.clear();
        self.people_results.clear();
        self.message_hits.clear();
        cx.notify();
    }

    fn run_people_search(&self, cx: &mut Context<Self>) {
        let q = self.search_query.trim().to_string();
        if q.len() < 2 {
            return;
        }
        let client = self.client.clone();
        let q2 = q.clone();
        self.spawn_api(
            cx,
            async move { client.search_people(&q).await },
            |this, result, cx| {
                if let Ok(people) = result {
                    this.people_results = people;
                    cx.notify();
                }
            },
        );
        let client = self.client.clone();
        self.spawn_api(
            cx,
            async move { client.search_messages(&q2).await },
            |this, result, cx| {
                if let Ok(hits) = result {
                    this.message_hits = hits;
                    cx.notify();
                }
            },
        );
    }

    /// Open (or start) a 1:1 chat with a person by their object id.
    fn open_person_chat(&mut self, person: &Person, cx: &mut Context<Self>) {
        let id = one_on_one_thread_id(&self.my_id, &person.object_id);
        // Ensure we have their avatar and a stable color for the new row.
        if self.avatars_requested.insert(person.object_id.clone()) {
            let client = self.client.clone();
            let uid = person.object_id.clone();
            self.spawn_api(
                cx,
                async move { client.fetch_avatar(&uid).await },
                {
                    let uid = person.object_id.clone();
                    move |this, result, cx| {
                        if let Ok(Some(bytes)) = result {
                            let fmt = guess_image_format(&bytes);
                            Arc::make_mut(&mut this.avatars)
                                .insert(uid, Arc::new(gpui::Image::from_bytes(fmt, bytes)));
                            cx.notify();
                        }
                    }
                },
            );
        }
        self.close_search(cx);
        self.select_conversation(id, person.display_name.clone(), cx);
    }

    /// Apply and persist a theme choice.
    pub(super) fn set_theme_preference(&mut self, pref: ThemePreference, window: &mut Window, cx: &mut Context<Self>) {
        self.prefs.theme = pref;
        self.prefs.save();
        self.dark = prefers_dark(pref, cx);
        CpntTheme::change(if self.dark { ThemeMode::Dark } else { ThemeMode::Light }, Some(window), cx);
        Self::tint_links(cx);
        set_preference(pref, cx);
        self.refresh_child_views(cx);
        cx.notify();
    }

    pub(super) fn toggle_meeting_window_pref(&mut self, cx: &mut Context<Self>) {
        self.prefs.meeting_window = !self.prefs.meeting_window;
        self.prefs.save();
        cx.notify();
    }

    pub(super) fn toggle_notifications_pref(&mut self, cx: &mut Context<Self>) {
        self.prefs.notifications = !self.prefs.notifications;
        self.prefs.save();
        cx.notify();
    }

    pub(super) fn toggle_anonymise_file_names_pref(&mut self, cx: &mut Context<Self>) {
        self.prefs.anonymise_file_names = !self.prefs.anonymise_file_names;
        self.prefs.save();
        cx.notify();
    }

    pub(super) fn toggle_notification_sound_pref(&mut self, cx: &mut Context<Self>) {
        self.prefs.notification_sound = !self.prefs.notification_sound;
        self.prefs.save();
        cx.notify();
    }

    pub(super) fn toggle_streamer_mode_pref(&mut self, cx: &mut Context<Self>) {
        self.prefs.streamer_mode = !self.prefs.streamer_mode;
        self.prefs.save();
        cx.notify();
    }


    /// See [`Look::name_el`].
    fn name_el(&self, name: &str) -> AnyElement {
        self.look().name_el(name)
    }

    /// Names of everyone we know of: message senders, people in 1:1 and
    /// unnamed group chats, resolved ids, and ourselves. Longest first so a
    /// scan matches "Mary Restivo" before "Mary".
    fn collect_known_names(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        names.push(self.my_name.clone());
        names.extend(self.messages.iter().map(|m| m.sender.clone()));
        names.extend(self.messages.iter().filter_map(|m| m.reply.as_ref()).map(|r| r.author.clone()));
        names.extend(self.names.values().cloned());
        for chat in self.folders.iter().flat_map(|f| f.chats.iter()).chain(self.recent.iter()) {
            if chat.user_id.is_some() {
                names.push(chat.title.trim_end_matches(" (You)").to_string());
            } else if !chat.members_label.is_empty() {
                names.extend(chat.members_label.split(", ").map(str::to_string));
            }
        }
        names.retain(|n| n.split_whitespace().count() >= 2);
        names.sort_by(|a, b| b.len().cmp(&a.len()).then(a.cmp(b)));
        names.dedup();
        names
    }

    /// Plain text with any known person's name smudged (streamer mode);
    /// otherwise just the text. Word-wraps like text does.
    fn text_with_names(&self, text: &str) -> AnyElement {
        if !self.prefs.streamer_mode {
            return text.to_string().into_any_element();
        }
        let mut row = div().flex().flex_wrap().items_baseline();
        let mut rest = text;
        let mut word = String::new();
        while !rest.is_empty() {
            let at_boundary = word.is_empty();
            let hit = at_boundary
                .then(|| {
                    self.known_names.iter().find(|n| {
                        rest.starts_with(n.as_str())
                            && rest[n.len()..].chars().next().is_none_or(|c| !c.is_alphanumeric())
                    })
                })
                .flatten();
            if let Some(name) = hit {
                row = row.child(self.name_el(name));
                rest = &rest[name.len()..];
                continue;
            }
            let c = rest.chars().next().unwrap_or(' ');
            word.push(c);
            rest = &rest[c.len_utf8()..];
            if c.is_whitespace() {
                row = row.child(std::mem::take(&mut word));
            }
        }
        if !word.is_empty() {
            row = row.child(word);
        }
        row.into_any_element()
    }

    /// The quoted message a reply answers: author and a preview, in a card.
    fn render_reply_card(&self, reply: &ReplyContext, t: Theme) -> AnyElement {
        let mut preview: String = reply.preview.chars().take(200).collect();
        if preview.len() < reply.preview.len() {
            preview.push('…');
        }
        v_flex()
            .w_full()
            .mb(px(6.))
            .pl(px(10.))
            .pr(px(8.))
            .py(px(5.))
            .gap(px(1.))
            .rounded(px(8.))
            .bg(t.inset)
            .border_l_2()
            .border_color(t.accent)
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.text_secondary)
                    .child(self.name_el(&reply.author)),
            )
            .child(div().text_size(px(12.5)).text_color(t.text_secondary).child(self.quoted_text_el(&reply.author_id, &preview)))
            .into_any_element()
    }

    /// A quoted preview: plain text from the service, with its emoji drawn
    /// as the Fluent pictures the message itself shows. In streamer mode the
    /// name-smudging text path is kept instead.
    fn quoted_text_el(&self, key: &Option<String>, text: &str) -> AnyElement {
        if self.prefs.streamer_mode || self.emoji_by_unicode.is_empty() {
            return self.text_with_names(text);
        }
        let mut html = String::with_capacity(text.len() + 64);
        let mut rest = text;
        while !rest.is_empty() {
            if let Some((unicode, k)) = self.emoji_by_unicode.iter().find(|(u, _)| rest.starts_with(u.as_str())) {
                html.push_str(&fluent_emoji_img(k, unicode));
                rest = &rest[unicode.len()..];
            } else {
                let ch = rest.chars().next().unwrap_or(' ');
                match ch {
                    '&' => html.push_str("&amp;"),
                    '<' => html.push_str("&lt;"),
                    '>' => html.push_str("&gt;"),
                    c => html.push(c),
                }
                rest = &rest[ch.len_utf8()..];
            }
        }
        TextView::html(SharedString::from(format!("quote-{}", key.as_deref().unwrap_or("x"))), html).into_any_element()
    }

    /// `TEAMS_DEBUG_FRAMES`: add this render's element-building time to the
    /// running average.
    fn note_render_time(&mut self, started: std::time::Instant) {
        if let Some((_, _, ms)) = &mut self.frame_counter {
            *ms += started.elapsed().as_secs_f32() * 1000.;
        }
    }

    /// Begin a middle-click autoscroll session on `handle`, anchored at `at`
    /// (window coordinates).
    pub(super) fn start_autoscroll(&mut self, handle: ScrollTarget, at: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        self.autoscroll = Some(AutoScroll::start(handle, at));
        cx.notify();
    }

    /// A middle click on this element starts autoscrolling `handle`.
    pub(super) fn autoscroll_on_middle_click<E: InteractiveElement>(&self, el: E, handle: &ScrollTarget, cx: &mut Context<Self>) -> E {
        let handle = handle.clone();
        el.on_mouse_down(
            gpui::MouseButton::Middle,
            cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                this.start_autoscroll(handle.clone(), e.position, cx);
                cx.stop_propagation();
            }),
        )
        // The pointer feeding the session from here too, not only the root's
        // move handler, since an occluding overlay above the root (a modal
        // viewer, the emoji picker) keeps the bubbled move from reaching it.
        .on_mouse_move(cx.listener(|this, e: &gpui::MouseMoveEvent, _, cx| {
            if let Some(auto) = &mut this.autoscroll {
                auto.moved(e.position);
                cx.notify();
            }
        }))
        // A click ends a sticky session, and a middle release settles it
        // into sticky or ends a drag; from here as well, since the root's
        // handlers are behind any overlay this element sits in.
        .capture_any_mouse_down(cx.listener(|this, _: &gpui::MouseDownEvent, _, cx| {
            if this.autoscroll.as_ref().is_some_and(|a| !a.held()) {
                this.autoscroll = None;
                cx.stop_propagation();
                cx.notify();
            }
        }))
        .capture_any_mouse_up(cx.listener(|this, e: &gpui::MouseUpEvent, _, cx| {
            if e.button == gpui::MouseButton::Middle {
                if let Some(auto) = &mut this.autoscroll {
                    if auto.held() && auto.released() {
                        this.autoscroll = None;
                    }
                    cx.notify();
                }
            }
        }))
    }

    /// `TEAMS_DEBUG_FRAMES`: a red bar across the top with the gap that was
    /// just seen, for a quarter second after a late frame, so dropped frames
    /// are visible while they happen (in the spirit of react-scan's
    /// flashes).
    fn with_frame_hud(&mut self, root: gpui::Div, window: &mut Window) -> gpui::Div {
        let Some((until, label)) = self.frame_flash.clone() else { return root };
        if std::time::Instant::now() >= until {
            self.frame_flash = None;
            return root;
        }
        window.request_animation_frame();
        root.child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .h(px(4.))
                .bg(gpui::red())
                .child(
                    div()
                        .absolute()
                        .top(px(6.))
                        .right(px(60.))
                        .px(px(6.))
                        .py(px(2.))
                        .rounded(px(4.))
                        .bg(gpui::red())
                        .text_size(px(11.))
                        .text_color(gpui::white())
                        .child(label),
                ),
        )
    }

    /// Hand a titlebar drag to the compositor. The mouse-down that armed it
    /// also began a text-selection gesture (any left press does), and the
    /// compositor keeps the release, so that gesture is ended here or every
    /// later pointer move would extend it.
    pub(super) fn begin_window_move(window: &mut Window, cx: &mut App) {
        gpui_base::TextSelection::end(window, cx);
        window.start_window_move();
    }

    /// Window-level plumbing for autoscroll: track the pointer, end the
    /// session on release (drag) or on the next click (sticky), and show
    /// Chromium's panning cursor over everything while it runs.
    fn with_autoscroll(&self, root: gpui::Div, cx: &mut Context<Self>) -> gpui::Div {
        root.on_mouse_up(
            gpui::MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                // A drag that selected text focused the text it began in. That
                // text may scroll out of the transcript's list (and out of
                // the frame) before Copy is pressed, and a keystroke whose
                // focus isn't in the frame falls back to the window's root
                // node alone, above this view and its Copy handler. The
                // selection done, focus moves here, so the keystroke passes
                // through this view whatever has since been scrolled away.
                if gpui_base::TextSelection::has_selection(window, cx) {
                    window.focus(&this.focus_handle, cx);
                }
            }),
        )
        .on_mouse_move(cx.listener(|this, e: &gpui::MouseMoveEvent, window, cx| {
            // A selection gesture outlives a release the app never saw (the
            // compositor took it, for a window move or resize): a move with
            // no button down ends it.
            if e.pressed_button != Some(gpui::MouseButton::Left) {
                gpui_base::TextSelection::end(window, cx);
                this.thread_resize = None;
            }
            if let Some((x0, w0)) = this.thread_resize {
                let w = (w0 + (x0 - f32::from(e.position.x))).clamp(280., 720.);
                if (w - this.prefs.thread_panel_w).abs() > 0.5 {
                    this.prefs.thread_panel_w = w;
                    cx.notify();
                }
            }
            if let Some(auto) = &mut this.autoscroll {
                auto.moved(e.position);
                cx.notify();
            }
        }))
        .capture_any_mouse_down(cx.listener(|this, _: &gpui::MouseDownEvent, _, cx| {
            // Any click while a sticky session runs only ends the session.
            if this.autoscroll.as_ref().is_some_and(|a| !a.held()) {
                this.autoscroll = None;
                cx.stop_propagation();
                cx.notify();
            }
        }))
        .capture_any_mouse_up(cx.listener(|this, e: &gpui::MouseUpEvent, _, cx| {
            if e.button == gpui::MouseButton::Left && this.thread_resize.take().is_some() {
                this.prefs.save();
                cx.notify();
            }
            if e.button != gpui::MouseButton::Middle {
                return;
            }
            if let Some(auto) = &mut this.autoscroll {
                if auto.held() && auto.released() {
                    this.autoscroll = None;
                }
                cx.notify();
            }
        }))
        .when_some(self.autoscroll.as_ref(), |d, auto| {
            // A full-window layer on top so the panning cursor wins over
            // whatever is under the pointer, as Chromium's cursor override
            // does. Deferred above the menus and overlays (which defer at
            // 60-61), so it shows over the emoji picker and the text viewer
            // too, not only the transcript.
            d.child(
                gpui::deferred(
                    div()
                        .id("autoscroll-cursor")
                        .absolute()
                        .inset_0()
                        .cursor(auto.cursor())
                        // This layer is on top during a session, so it, not
                        // the root (whose handlers the deferred dispatch path
                        // skips), drives it: the pointer feeds it, a click
                        // ends a sticky session, a middle release settles a
                        // no-drag click or ends a drag.
                        .on_mouse_move(cx.listener(|this, e: &gpui::MouseMoveEvent, _, cx| {
                            if let Some(auto) = &mut this.autoscroll {
                                auto.moved(e.position);
                                cx.notify();
                            }
                        }))
                        .capture_any_mouse_down(cx.listener(|this, _: &gpui::MouseDownEvent, _, cx| {
                            if this.autoscroll.as_ref().is_some_and(|a| !a.held()) {
                                this.autoscroll = None;
                                cx.notify();
                            }
                        }))
                        .capture_any_mouse_up(cx.listener(|this, e: &gpui::MouseUpEvent, _, cx| {
                            if e.button == gpui::MouseButton::Middle {
                                if let Some(auto) = &mut this.autoscroll {
                                    if auto.held() && auto.released() {
                                        this.autoscroll = None;
                                    }
                                    cx.notify();
                                }
                            }
                        })),
                )
                .with_priority(100),
            )
        })
    }

    /// See [`Look::name_clip`].
    fn name_clip<E: Styled>(&self, e: E) -> E {
        self.look().name_clip(e)
    }

    /// See [`Look::shown_name`].
    fn shown_name(&self, name: &str) -> String {
        self.look().shown_name(name)
    }

    /// See [`Look::chat_title_el`].
    fn chat_title_el(&self, chat: &ChatVm) -> AnyElement {
        self.look().chat_title_el(chat)
    }

    pub(super) fn toggle_read_receipts_pref(&mut self, cx: &mut Context<Self>) {
        self.prefs.read_receipts = !self.prefs.read_receipts;
        self.prefs.save();
        if self.prefs.read_receipts {
            self.mark_open_conversation_read(cx);
        }
        cx.notify();
    }

    /// Send our consumption horizon for the open conversation (its newest
    /// message), once per new message; the web client does this whenever a
    /// chat is open and new messages show.
    fn mark_open_conversation_read(&mut self, cx: &mut Context<Self>) {
        if !self.prefs.read_receipts {
            return;
        }
        let Some(conv_id) = self.selected.clone() else { return };
        // The chat's true last message can be newer than the newest rendered
        // one (recording cards and other system messages aren't rendered):
        // read up to whichever is newest, or the chat comes back unread on
        // the next cold boot.
        let rendered = self.messages.last().and_then(|m| m.id.parse::<i64>().ok());
        let listed = self.find_chat(&conv_id).and_then(|c| c.last_id.as_deref()?.parse::<i64>().ok());
        let Some(id) = rendered.max(listed) else { return };
        let key = (conv_id.clone(), id.to_string());
        if self.read_sent.as_ref() == Some(&key) {
            return;
        }
        self.read_sent = Some(key);
        let client = self.client.clone();
        self.spawn_api(
            cx,
            async move { client.set_consumption_horizon(&conv_id, id).await },
            |_, result, _| {
                if let Err(e) = result {
                    log::warn!("read receipt not sent: {e:#}");
                }
            },
        );
    }

    /// Open the separate meeting window (when the preference is on) hosting
    /// the pre-join/call surface; a no-op if it's already open.
    fn open_call_window(&mut self, cx: &mut Context<Self>) {
        if !self.prefs.meeting_window || self.call_window.is_some() || self.call_window_opening {
            return;
        }
        self.call_window_opening = true;
        let app = cx.entity();
        cx.defer(move |cx| {
            let opened = Self::open_call_window_now(app.clone(), cx);
            app.update(cx, |this, cx| {
                this.call_window_opening = false;
                this.call_window = opened;
                cx.notify();
            });
        });
    }

    fn open_call_window_now(app: Entity<AppRoot>, cx: &mut App) -> Option<gpui::WindowHandle<gpui_component::Root>> {
        let options = gpui::WindowOptions {
            window_bounds: Some(gpui::WindowBounds::centered(size(px(1000.), px(680.)), cx)),
            titlebar: None,
            window_decorations: Some(gpui::WindowDecorations::Client),
            window_background: gpui::WindowBackgroundAppearance::Transparent,
            window_min_size: Some(size(px(640.), px(440.))),
            app_id: Some("teams-client".into()),
            ..Default::default()
        };
        match cx.open_window(options, |window, cx| {
            window.set_window_title("Teams meeting");
            let view = cx.new(|cx| CallWindow::new(app.clone(), cx));
            cx.new(|cx| {
                gpui_component::Root::new(view, window, cx)
                    .bordered(false)
                    .bg(gpui::transparent_black())
            })
        }) {
            Ok(handle) => Some(handle),
            Err(e) => {
                log::warn!("meeting window: {e}; showing the call in the main window");
                None
            }
        }
    }

    /// Close the separate meeting window, if open.
    fn close_call_window(&mut self, cx: &mut Context<Self>) {
        if let Some(handle) = self.call_window.take() {
            // Deferred: this often runs from a handler inside that very window
            // (its close button), where the window can't be updated again.
            cx.defer(move |cx| {
                if let Err(e) = handle.update(cx, |_, window, _| window.remove_window()) {
                    log::debug!("meeting window already gone: {e}");
                }
            });
        }
    }

    /// Whether the meeting surface lives (or is about to live) in its own window.
    fn call_in_own_window(&self) -> bool {
        self.call_window.is_some() || self.call_window_opening
    }

    /// Whether something is drawn over the transcript that should get the
    /// wheel (and other input) instead of it.
    fn transcript_covered(&self) -> bool {
        self.lightbox.is_some()
            || self.text_viewer.is_some()
            || self.recap.is_some()
            || self.video_player.as_ref().is_some_and(|v| !v.inline)
            || self.search_open
            || self.reaction_picker.is_some()
            || self.event_modal.is_some()
            || self.duration_dialog.is_some()
            || self.new_section_dialog.is_some()
            || ((self.call.is_some() || self.prejoin.is_some()) && !self.call_in_own_window())
    }

    fn is_expanded(&self, key: &str) -> bool {
        self.expanded.get(key).copied().unwrap_or(true)
    }

    fn expanded_or(&self, key: &str, default: bool) -> bool {
        self.expanded.get(key).copied().unwrap_or(default)
    }

    /// `default` must match what the row's renderer assumes for an unset key,
    /// otherwise the first click just writes the current state (a visual no-op).
    pub(super) fn toggle(&mut self, key: &str, default: bool, cx: &mut Context<Self>) {
        let cur = self.expanded_or(key, default);
        self.expanded.insert(key.to_string(), !cur);
        self.persist_sidebar();
        cx.notify();
    }

    /// Flatten the chat sidebar tree into virtualizable rows.
    /// The sidebar as a cached child view: push this frame's snapshot (it
    /// re-renders only if that changed), nudge it when its list moved, and in
    /// `TEAMS_DEBUG_FRAMES` mode outline it for a moment after it re-rendered,
    /// react-scan style, so cache misses are visible.
    fn render_sidebar_view(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let data = self.sidebar_data();
        let offset = self.sidebar_scroll.base_handle().offset().y;
        let moved = offset != self.sidebar_offset_seen;
        self.sidebar_offset_seen = offset;
        self.sidebar.update(cx, |v, cx| {
            v.set_data(data, cx);
            if moved {
                v.refresh(cx);
            }
        });
        let debug = std::env::var_os("TEAMS_DEBUG_FRAMES").is_some();
        let rendered_recently = debug && self.sidebar.read(cx).last_render.elapsed() < Duration::from_millis(300);
        div()
            .relative()
            .w(px(SIDEBAR_W))
            .h_full()
            .flex_none()
            .child(self.sidebar.clone().cached(gpui::StyleRefinement::default().w(px(SIDEBAR_W)).h_full()))
            .when(rendered_recently, |d| {
                d.child(div().absolute().inset_0().border_2().border_color(gpui::rgba(0xff5500cc)))
            })
            .into_any_element()
    }

    /// The sidebar's snapshot for this frame; see [`SidebarView`].
    fn sidebar_data(&self) -> SidebarData {
        SidebarData {
            rows: self.sidebar_rows(),
            selected: self.selected.clone(),
            chat_view: self.view == AppView::Chat,
            calendar_active: self.view == AppView::Calendar,
            look: self.look(),
            my_id: self.my_id.clone(),
            my_name: self.my_name.clone(),
            my_availability: self.my_presence.as_ref().and_then(|p| p.availability.clone()),
            presence: self.presence_by_id.clone(),
            loading: super::motion::past_delay(self.loading_chats_since),
        }
    }

    pub(super) fn show_more_recent(&mut self, cx: &mut Context<Self>) {
        self.recent_shown += RECENT_PAGE;
        cx.notify();
    }

    pub(super) fn collapse_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_slide = Some(WidthTween::new(self.sidebar_rendered_width));
        self.sidebar_collapsed = true;
        cx.notify();
    }

    pub(super) fn show_calendar(&mut self, cx: &mut Context<Self>) {
        self.transcript_leaving();
        self.view = AppView::Calendar;
        self.scroll_cal_to_morning(cx);
        cx.notify();
    }

    pub(super) fn sidebar_wheel(&mut self, e: &gpui::ScrollWheelEvent, window: gpui::Size<Pixels>, cx: &mut Context<Self>) {
        self.sidebar_smooth.on_wheel(&ScrollTarget::from(self.sidebar_scroll.base_handle()), e, window, true);
        cx.notify();
    }

    /// Child views render from snapshots and read the theme as a global, so
    /// a palette change has to tell them.
    fn refresh_child_views(&self, cx: &mut Context<Self>) {
        self.sidebar.update(cx, |v, cx| v.refresh(cx));
        self.composer.update(cx, |v, cx| v.refresh(cx));
    }

    fn sidebar_rows(&self) -> Vec<SideRow> {
        let mut rows = Vec::new();

        for f in &self.folders {
            rows.push(SideRow::Section {
                key: f.id.clone(),
                label: f.name.clone(),
                expanded: self.is_expanded(&f.id),
            });
            if self.is_expanded(&f.id) {
                rows.extend(f.chats.iter().cloned().map(SideRow::Conv));
            }
        }
        rows.push(SideRow::Section {
            key: "__recent".into(),
            label: "Recent".into(),
            expanded: self.is_expanded("__recent"),
        });
        if self.is_expanded("__recent") {
            rows.extend(
                self.recent
                    .iter()
                    .take(self.recent_shown)
                    .cloned()
                    .map(SideRow::Conv),
            );
            let remaining = self.recent.len().saturating_sub(self.recent_shown);
            if remaining > 0 {
                rows.push(SideRow::ShowMore { remaining });
            }
        }

        if !self.teams.is_empty() {
            rows.push(SideRow::Section {
                key: "__teams".into(),
                label: "Teams and channels".into(),
                expanded: self.expanded_or("__teams", true),
            });
            if self.expanded_or("__teams", true) {
                for t in &self.teams {
                    rows.push(SideRow::Team {
                        id: t.id.clone(),
                        name: t.name.clone(),
                        expanded: self.expanded_or(&t.id, false),
                    });
                    if self.expanded_or(&t.id, false) {
                        rows.extend(t.channels.iter().cloned().map(SideRow::Channel));
                    }
                }
            }
        }
        rows
    }

    /// Waku-style search / new-chat command palette overlay.
    fn render_search_overlay(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let q = self.search_query.trim().to_lowercase();
        let people_only = self.search_mode == SearchMode::People;
        let forward_msg = match &self.search_mode {
            SearchMode::Forward(id) => Some(id.clone()),
            _ => None,
        };

        let chat_matches: Vec<ChatVm> = self
            .folders
            .iter()
            .flat_map(|f| f.chats.iter())
            .chain(self.recent.iter())
            .chain(self.teams.iter().flat_map(|tm| tm.channels.iter()))
            .filter(|c| q.is_empty() || c.title.to_lowercase().contains(&q))
            .take(8)
            .cloned()
            .collect();
        let chat_matches = if people_only { Vec::new() } else { chat_matches };
        let has_chats = !chat_matches.is_empty();

        let mut results = v_flex().p(px(6.)).gap(px(1.));
        if !chat_matches.is_empty() {
            results = results.child(overlay_section_label("Chats", t));
            for c in chat_matches {
                let avatar = self.look().chat_avatar_el(&c, 26.);
                let (id, title) = (c.id.clone(), c.title.clone());
                let fwd = forward_msg.clone();
                results = results.child(
                    overlay_row(SharedString::from(format!("sr-c-{}", c.id)), avatar, self.chat_title_el(&c), None, t, self.prefs.streamer_mode)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            match &fwd {
                                Some(msg_id) => {
                                    let msg_id = msg_id.clone();
                                    this.forward_to(id.clone(), &msg_id, cx);
                                }
                                None => {
                                    this.close_search(cx);
                                    this.select_conversation(id.clone(), title.clone(), cx);
                                }
                            }
                        })),
                );
            }
        }
        if !self.people_results.is_empty() && forward_msg.is_none() {
            results = results.child(overlay_section_label("People", t));
            for p in &self.people_results {
                let avatar = self.avatar_el(&self.shown_name(&p.display_name), &p.object_id, Some(&p.object_id), 26., cx);
                let person = p.clone();
                results = results.child(
                    overlay_row(
                        SharedString::from(format!("sr-p-{}", p.object_id)),
                        avatar,
                        self.name_el(&p.display_name),
                        p.email.as_deref(),
                        t,
                        self.prefs.streamer_mode,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| this.open_person_chat(&person, cx))),
                );
            }
        }
        if !self.message_hits.is_empty() && !people_only && forward_msg.is_none() {
            results = results.child(overlay_section_label("Messages", t));
            for hit in &self.message_hits {
                let preview = html_to_text(&hit.preview).replace('\n', " ");
                let title = if hit.sender.is_empty() {
                    preview.clone().into_any_element()
                } else {
                    h_flex().child(self.name_el(&hit.sender)).child(format!(": {preview}")).into_any_element()
                };
                let conv = hit.conversation_id.clone();
                let sender = if hit.sender.is_empty() {
                    "Message".to_string()
                } else {
                    hit.sender.clone()
                };
                let subtitle: String = preview.chars().take(80).collect();
                results = results.child(
                    overlay_row(
                        SharedString::from(format!("sr-m-{}", conv)),
                        self.avatar_el(&self.shown_name(&sender), &conv, None, 26., cx),
                        title,
                        Some(subtitle.as_str()),
                        t,
                        self.prefs.streamer_mode,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.close_search(cx);
                        this.select_conversation(conv.clone(), "Chat".into(), cx);
                    })),
                );
            }
        }
        let empty = !has_chats
            && self.people_results.is_empty()
            && (people_only || self.message_hits.is_empty());
        if empty {
            results = results.child(
                div()
                    .p(px(16.))
                    .text_size(px(13.))
                    .text_color(t.text_tertiary)
                    .child(match (q.is_empty(), people_only) {
                        (true, true) => "Type a name to start a chat",
                        (true, false) => "Type to search messages, people, and chats",
                        (false, _) => "No matches",
                    }),
            );
        }

        div()
            .id("search-overlay")
            .absolute()
            .inset_0()
            .occlude()
            .bg(gpui::black().opacity(0.45))
            .flex()
            .justify_center()
            .on_click(cx.listener(|this, _, _, cx| this.close_search(cx)))
            .child(
                v_flex()
                    .id("search-panel")
                    .mt(px(90.))
                    .w(px(560.))
                    .max_h(px(460.))
                    .bg(t.raised)
                    .rounded(px(12.))
                    .border_1()
                    .border_color(t.border_strong)
                    .overflow_hidden()
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        h_flex()
                            .px(px(12.))
                            .h(px(44.))
                            .gap(px(8.))
                            .items_center()
                            .border_b_1()
                            .border_color(t.border)
                            .child(
                                Icon::new(if people_only { IconName::Plus } else { IconName::Search })
                                    .size(px(16.))
                                    .text_color(t.text_tertiary),
                            )
                            .child(div().flex_1().child(Input::new(&self.search).appearance(false)))
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(t.text_ghost)
                                    .child(if forward_msg.is_some() {
                                        "forward to · esc closes"
                                    } else if people_only {
                                        "new chat · esc closes"
                                    } else {
                                        "esc closes"
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .id("search-results")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .child(results),
                    ),
            )
    }

    /// The "Calendars" menu: tick which Graph calendars are drawn.
    fn render_calendars_menu(&self, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let mut menu = v_flex().p(px(4.)).gap(px(1.)).min_w(px(220.));
        for c in &self.graph_calendars {
            let shown = self.calendar_shown(c);
            let id = c.id.clone();
            let owner = c.owner.as_ref().map(|o| o.name.clone()).unwrap_or_default();
            menu = menu.child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .px(px(10.))
                    .py(px(5.))
                    .rounded(px(6.))
                    .text_size(px(13.))
                    .when(c.is_default_calendar, |d| d.text_color(t.text_tertiary))
                    .when(!c.is_default_calendar, |d| d.cursor_pointer().hover(move |d| d.bg(hover_bg)))
                    .child(
                        div()
                            .size(px(14.))
                            .rounded(px(3.))
                            .border_1()
                            .border_color(if shown { t.accent } else { t.border_strong })
                            .when(shown, |d| d.bg(t.accent))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(shown, |d| d.child(icon("check", 10., gpui::white()))),
                    )
                    .child(
                        v_flex()
                            .min_w_0()
                            .child(div().map(|d| self.name_clip(d)).child(self.name_el(&c.name)))
                            .when(!owner.is_empty() && owner != c.name, |d| {
                                d.child(div().text_size(px(11.)).text_color(t.text_tertiary).child(self.name_el(&owner)))
                            }),
                    )
                    .when(!c.is_default_calendar, |d| {
                        d.on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(move |this, _, _, cx| this.toggle_calendar(id.clone(), cx)),
                        )
                    }),
            );
        }
        div()
            .id("calendars-menu-scrim")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.calendars_menu = None;
                    cx.notify();
                }),
            )
            .child(
                gpui::deferred(
                    gpui::anchored()
                        .position(pos + gpui::point(px(0.), px(12.)))
                        .snap_to_window_with_margin(gpui::Edges::all(px(8.)))
                        .child(super::motion::pop_in(
                            "calendars-menu-in",
                            menu.bg(t.raised)
                                .rounded(px(8.))
                                .border_1()
                                .border_color(t.border_strong)
                                .occlude()
                                .on_mouse_move(cx.listener(|_, _, _, cx| cx.notify()))
                                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation()),
                            0.,
                            -4.,
                        )),
                )
                .with_priority(60),
            )
    }

    fn open_event(&mut self, e: EventVm, cx: &mut Context<Self>) {
        self.event_flyout = None;
        self.ensure_event_detail(&e.id, cx);
        self.event_modal = Some(e);
        cx.notify();
    }

    /// A click on a calendar event: single opens the flyout beside it,
    /// double the full dialog (like Teams).
    fn event_clicked(&mut self, e: EventVm, click: &gpui::ClickEvent, cx: &mut Context<Self>) {
        match click {
            gpui::ClickEvent::Mouse(c) if c.up.click_count >= 2 => self.open_event(e, cx),
            gpui::ClickEvent::Mouse(c) => {
                self.ensure_event_detail(&e.id, cx);
                self.event_flyout = Some((e, c.up.position));
                cx.notify();
            }
            _ => self.open_event(e, cx),
        }
    }

    /// Open the meeting's chat thread from an event.
    fn open_event_chat(&mut self, e: &EventVm, cx: &mut Context<Self>) {
        let Some(cid) = e.chat_id.clone() else { return };
        self.event_flyout = None;
        self.event_modal = None;
        self.select_conversation(cid, e.subject.clone(), cx);
    }

    fn event_when(e: &EventVm) -> String {
        if e.all_day {
            return e.start.map(|s| format!("{} · all day", s.format("%a %-m/%-d/%Y"))).unwrap_or_default();
        }
        match (e.start, e.end) {
            (Some(s), Some(en)) => format!("{} – {}", s.format("%a %-m/%-d/%Y %-I:%M %p"), en.format("%-I:%M %p")),
            (Some(s), None) => s.format("%a %-m/%-d/%Y %-I:%M %p").to_string(),
            _ => String::new(),
        }
    }

    /// The single-click flyout: title, Join/Chat, time, place, organizer,
    /// your response, and an expand button for the full dialog.
    fn render_event_flyout(&self, e: EventVm, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let (resp, resp_ok) = response_label(e.response.as_deref());
        let row = |icon_name: &'static str, body: AnyElement| {
            h_flex()
                .gap(px(10.))
                .items_center()
                .py(px(6.))
                .child(icon(icon_name, 15., t.text_tertiary))
                .child(div().flex_1().min_w_0().text_size(px(13.)).text_color(t.text).child(body))
        };
        let e_expand = e.clone();
        let e_join = e.clone();
        let e_chat = e.clone();
        let panel = v_flex()
            .w(px(380.))
            .p(px(16.))
            .gap(px(4.))
            .bg(t.raised)
            .rounded(px(10.))
            .border_1()
            .border_color(t.border_strong)
            .occlude()
            .on_mouse_move(cx.listener(|_, _, _, cx| cx.notify()))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, e: &gpui::MouseDownEvent, _, cx| {
                    // A double-click's second press may land on the panel
                    // itself: that still means "open the full dialog".
                    if e.click_count >= 2 {
                        if let Some((ev, _)) = this.event_flyout.take() {
                            this.open_event(ev, cx);
                        }
                    }
                    cx.stop_propagation();
                }),
            )
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_size(px(12.)).text_color(t.text_tertiary).child("Calendar"))
                    .child(
                        div()
                            .id("ev-expand")
                            .size(px(24.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover_bg))
                            .child(icon("maximize-2", 13., t.text_secondary))
                            .on_click(cx.listener(move |this, _, _, cx| this.open_event(e_expand.clone(), cx))),
                    ),
            )
            .child(
                div()
                    .map(|d| self.name_clip(d))
                    .pt(px(4.))
                    .pb(px(10.))
                    .text_size(px(18.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.name_el(&e.subject)),
            )
            .when(e.join_url.is_some() || e.chat_id.is_some(), |d| {
                d.child(
                    h_flex()
                        .gap(px(8.))
                        .pb(px(10.))
                        .when_some(e.join_url.clone(), |d, url| {
                            d.child(
                                h_flex()
                                    .id("ev-fly-join")
                                    .gap(px(6.))
                                    .items_center()
                                    .px(px(14.))
                                    .py(px(6.))
                                    .rounded(px(7.))
                                    .bg(t.accent)
                                    .text_color(gpui::white())
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .cursor_pointer()
                                    .child(icon("video", 14., gpui::white()))
                                    .child("Join")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.event_flyout = None;
                                        let _ = &e_join;
                                        this.start_call(&url, cx);
                                    })),
                            )
                        })
                        .when(e.chat_id.is_some(), |d| {
                            d.child(
                                h_flex()
                                    .id("ev-fly-chat")
                                    .gap(px(6.))
                                    .items_center()
                                    .px(px(14.))
                                    .py(px(6.))
                                    .rounded(px(7.))
                                    .border_1()
                                    .border_color(t.border_strong)
                                    .text_size(px(13.))
                                    .cursor_pointer()
                                    .hover(move |d| d.bg(hover_bg))
                                    .child("Chat")
                                    .on_click(cx.listener(move |this, _, _, cx| this.open_event_chat(&e_chat, cx))),
                            )
                        }),
                )
            })
            .child(row(
                "clock",
                h_flex()
                    .gap(px(8.))
                    .child(Self::event_when(&e))
                    .when(e.series, |d| d.child(div().text_color(t.text_tertiary).child("Series ↻")))
                    .into_any_element(),
            ))
            .child(row(
                "map-pin",
                if e.location.is_empty() {
                    div().text_color(t.text_tertiary).child("No location added").into_any_element()
                } else {
                    div().map(|d| self.name_clip(d)).child(self.name_el(&e.location)).into_any_element()
                },
            ))
            .when(!e.organizer.is_empty(), |d| {
                d.child(row(
                    "users",
                    v_flex()
                        .gap(px(1.))
                        .child(h_flex().gap(px(4.)).child(self.name_el(&e.organizer)).child("invited you."))
                        .when_some(self.event_response_summary(&e.id), |d, s| {
                            d.child(div().text_size(px(12.)).text_color(t.text_tertiary).child(s))
                        })
                        .into_any_element(),
                ))
            })
            .when_some(e.calendar.clone(), |d, cal| {
                d.child(row("map-pin", div().text_color(t.text_tertiary).child(format!("Calendar: {cal}")).into_any_element()))
            })
            .child(row(
                "check",
                div()
                    .text_color(if resp_ok { t.accent } else { t.text_secondary })
                    .child(resp)
                    .into_any_element(),
            ));
        div()
            .id("event-flyout-scrim")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, e: &gpui::MouseDownEvent, _, cx| {
                    // The second click of a double-click on the event lands
                    // here (the flyout opened on the first): open the full
                    // dialog, as Teams does; any other click just closes.
                    match this.event_flyout.take() {
                        Some((ev, _)) if e.click_count >= 2 => this.open_event(ev, cx),
                        _ => cx.notify(),
                    }
                }),
            )
            .child(
                gpui::deferred(
                    gpui::anchored()
                        // Beside the pointer, not under it: the panel must
                        // not swallow the second press of a double-click.
                        .position(pos + gpui::point(px(18.), px(-12.)))
                        .snap_to_window_with_margin(gpui::Edges::all(px(8.)))
                        .child(super::motion::pop_in("event-flyout-in", panel, -4., 0.)),
                )
                .with_priority(60),
            )
    }

    /// The double-click dialog: Teams' full event view, as far as the
    /// calendar feed goes (no attendee list: that needs the official
    /// client's per-event API, which we haven't captured yet).
    fn render_event_modal(&self, e: &EventVm, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let (resp, resp_ok) = response_label(e.response.as_deref());
        let label = |text: &str| div().w(px(96.)).flex_none().text_size(px(12.)).text_color(t.text_tertiary).child(text.to_string());
        let detail_row = |name: &str, body: AnyElement| {
            h_flex().gap(px(12.)).items_start().py(px(5.)).child(label(name)).child(div().flex_1().min_w_0().text_size(px(13.5)).child(body))
        };
        // The invite body, minus its horizontal rules and the two lines the
        // Join button already stands for.
        let body_lines: Vec<String> = e
            .body_preview
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty() && !l.chars().all(|c| c == '_'))
            .filter(|l| !l.starts_with("Microsoft Teams") && l != "Join the meeting now")
            .collect();
        let e_join = e.clone();
        let e_chat = e.clone();
        let join_url = e.join_url.clone();

        let mut toolbar = h_flex().gap(px(8.)).items_center().px(px(16.)).py(px(10.)).border_b_1().border_color(t.border);
        toolbar = toolbar.child(
            h_flex()
                .gap(px(6.))
                .items_center()
                .px(px(10.))
                .py(px(5.))
                .rounded(px(6.))
                .border_1()
                .border_color(t.border)
                .text_size(px(13.))
                .text_color(if resp_ok { t.accent } else { t.text_secondary })
                .when(resp_ok, |d| d.child(icon("check", 13., t.accent)))
                .child(resp),
        );
        toolbar = toolbar.child(div().flex_1());
        if let Some(url) = join_url.clone() {
            toolbar = toolbar.child(
                h_flex()
                    .id("ev-dlg-join")
                    .gap(px(6.))
                    .items_center()
                    .px(px(14.))
                    .py(px(6.))
                    .rounded(px(7.))
                    .bg(t.accent)
                    .text_color(gpui::white())
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .cursor_pointer()
                    .child(icon("video", 14., gpui::white()))
                    .child("Join")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.event_modal = None;
                        let _ = &e_join;
                        this.start_call(&url, cx);
                    })),
            );
        }
        if e.chat_id.is_some() {
            toolbar = toolbar.child(
                h_flex()
                    .id("ev-dlg-chat")
                    .px(px(14.))
                    .py(px(6.))
                    .rounded(px(7.))
                    .border_1()
                    .border_color(t.border_strong)
                    .text_size(px(13.))
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover_bg))
                    .child("Chat")
                    .on_click(cx.listener(move |this, _, _, cx| this.open_event_chat(&e_chat, cx))),
            );
        }
        if let Some(url) = join_url.clone() {
            toolbar = toolbar.child(
                div()
                    .id("ev-dlg-copy")
                    .px(px(14.))
                    .py(px(6.))
                    .rounded(px(7.))
                    .border_1()
                    .border_color(t.border_strong)
                    .text_size(px(13.))
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover_bg))
                    .child("Copy link")
                    .on_click(move |_, _, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(url.clone()))),
            );
        }

        let details = v_flex()
            .p(px(16.))
            .gap(px(2.))
            .rounded(px(8.))
            .bg(t.canvas)
            .border_1()
            .border_color(t.border)
            .child(
                div()
                    .map(|d| self.name_clip(d))
                    .pb(px(8.))
                    .text_size(px(20.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.name_el(&e.subject)),
            )
            .when(!e.organizer.is_empty(), |d| d.child(detail_row("Organizer", self.name_el(&e.organizer))))
            .child(detail_row(
                "When",
                h_flex()
                    .gap(px(8.))
                    .child(Self::event_when(e))
                    .when(e.series, |d| d.child(div().text_color(t.text_tertiary).child("Series ↻")))
                    .into_any_element(),
            ))
            .child(detail_row(
                "Where",
                if e.location.is_empty() {
                    div().text_color(t.text_tertiary).child("No location added").into_any_element()
                } else {
                    div().map(|d| self.name_clip(d)).child(self.name_el(&e.location)).into_any_element()
                },
            ))
            .child(detail_row(
                "Teams meeting",
                div().text_color(if e.online { t.text } else { t.text_tertiary }).child(if e.online { "Yes" } else { "No" }).into_any_element(),
            ));

        let mut body = v_flex()
            .p(px(16.))
            .gap(px(6.))
            .rounded(px(8.))
            .bg(t.canvas)
            .border_1()
            .border_color(t.border)
            .text_size(px(13.5));
        if e.online {
            body = body.child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child("Microsoft Teams"));
            if let Some(url) = join_url.clone() {
                body = body.child(
                    div()
                        .id("ev-dlg-join-link")
                        .text_color(t.accent)
                        .underline()
                        .cursor_pointer()
                        .child("Join the meeting now")
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.event_modal = None;
                            this.start_call(&url, cx);
                        })),
                );
            }
        }
        let detail = self.event_details.get(&e.id);
        match detail.and_then(|d| d.body.as_ref()).filter(|b| b.content_type.eq_ignore_ascii_case("html") && !b.content.trim().is_empty()) {
            // The whole invitation, as Graph hands it over.
            Some(b) => {
                let html = match &self.body_smudge {
                    Some(style) => super::streamer::redact_mentions(&b.content, style),
                    None => b.content.clone(),
                };
                body = body.child(
                    div()
                        .text_color(t.text_secondary)
                        .child(TextView::html(SharedString::from(format!("ev-{}", e.id)), html).selectable(true)),
                );
            }
            None => {
                for line in &body_lines {
                    let strong = line == "Dial in by phone" || line.starts_with("For organizers");
                    body = body.child(
                        div()
                            .when(strong, |d| d.font_weight(FontWeight::SEMIBOLD).pt(px(6.)))
                            .text_color(t.text_secondary)
                            .child(line.clone()),
                    );
                }
                if body_lines.is_empty() && !e.online {
                    body = body.child(div().text_color(t.text_tertiary).child("No details in the invitation."));
                }
            }
        }

        let tracking = v_flex()
            .w(px(240.))
            .flex_none()
            .p(px(16.))
            .gap(px(10.))
            .rounded(px(8.))
            .bg(t.canvas)
            .border_1()
            .border_color(t.border)
            .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child("Tracking"))
            .when(!e.organizer.is_empty(), |d| {
                d.child(div().text_size(px(12.)).text_color(t.text_tertiary).child("Organizer")).child(
                    h_flex()
                        .gap(px(8.))
                        .items_center()
                        .child(self.look().avatar_el(&self.shown_name(&e.organizer), &e.organizer, None, 28.))
                        .child(div().text_size(px(13.)).child(self.name_el(&e.organizer))),
                )
            })
            .child(div().text_size(px(12.)).text_color(t.text_tertiary).pt(px(4.)).child("Attendees"))
            .child(div().text_size(px(13.)).child(format!("You responded \"{resp}\"")))
            .map(|panel| match detail {
                None => panel.child(div().text_size(px(12.)).text_color(t.text_ghost).child("Loading attendees…")),
                Some(d) => {
                    let mut panel = panel;
                    for group in ["Accepted", "Tentative", "Declined", "Didn't respond"] {
                        let members: Vec<&crate::api::models::GraphAttendee> =
                            d.attendees.iter().filter(|a| response_group(&a.status.response) == group).collect();
                        if members.is_empty() {
                            continue;
                        }
                        panel = panel.child(
                            div().pt(px(6.)).text_size(px(12.)).text_color(t.text_secondary).child(format!("{group}: {}", members.len())),
                        );
                        for a in members {
                            let name = a.email_address.name.clone();
                            panel = panel.child(
                                h_flex()
                                    .gap(px(8.))
                                    .items_center()
                                    .py(px(2.))
                                    .child(self.look().avatar_el(&self.shown_name(&name), &a.email_address.address, None, 26.))
                                    .child(
                                        v_flex()
                                            .min_w_0()
                                            .child(div().map(|x| self.name_clip(x)).text_size(px(13.)).child(self.name_el(&name)))
                                            .child(div().text_size(px(11.)).text_color(t.text_tertiary).child(if a.kind == "optional" { "Optional" } else { "Required" })),
                                    ),
                            );
                        }
                    }
                    panel
                }
            });

        super::motion::modal_in("event-modal-in", div()
            .id("event-modal")
            .absolute()
            .inset_0()
            .occlude()
            .bg(gpui::black().opacity(0.45))
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _, _, cx| {
                this.event_modal = None;
                cx.notify();
            }))
            .child(
                v_flex()
                    .w(px(960.))
                    .max_w_full()
                    .max_h(px(720.))
                    .bg(t.raised)
                    .rounded(px(12.))
                    .border_1()
                    .border_color(t.border_strong)
                    .overflow_hidden()
                    .on_mouse_move(cx.listener(|_, _, _, cx| cx.notify()))
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        h_flex()
                            .items_center()
                            .justify_between()
                            .px(px(16.))
                            .h(px(40.))
                            .border_b_1()
                            .border_color(t.border)
                            .child(
                                h_flex()
                                    .min_w_0()
                                    .gap(px(4.))
                                    .text_size(px(13.))
                                    .text_color(t.text_secondary)
                                    .child(div().map(|d| self.name_clip(d)).child(self.name_el(&e.subject)))
                                    .child(if e.series { " - Event instance - Calendar" } else { " - Event - Calendar" }),
                            )
                            .child(
                                div()
                                    .id("ev-dlg-close")
                                    .size(px(26.))
                                    .rounded(px(6.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(move |d| d.bg(hover_bg))
                                    .child(icon("x", 14., t.text_secondary))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.event_modal = None;
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(toolbar)
                    .child(
                        h_flex()
                            .flex_1()
                            .min_h_0()
                            .items_start()
                            .gap(px(12.))
                            .p(px(12.))
                            .child(
                                v_flex()
                                    .id("ev-dlg-main")
                                    .flex_1()
                                    .min_w_0()
                                    .h_full()
                                    .overflow_y_scroll()
                                    .gap(px(12.))
                                    .child(details)
                                    .child(body),
                            )
                            .child(tracking),
                    ),
            ))
    }

    /// Beside the chat's title: a person's presence, or a group's member
    /// count (opening the member list).
    fn render_header_extra(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.view != AppView::Chat {
            return None;
        }
        let t = Theme::current(cx);
        let chat = self.selected.as_deref().and_then(|id| self.find_chat(id))?;
        // The notes chat is "with" myself: no presence to show there, as the
        // official client has none.
        if chat.user_id.as_deref() == Some(self.my_id.as_str()) {
            return None;
        }
        if let Some(uid) = chat.user_id.as_deref() {
            let availability = self.presence_by_id.get(uid).cloned();
            return Some(
                h_flex()
                    .ml(px(10.))
                    .gap(px(6.))
                    .items_center()
                    .child(div().size(px(8.)).rounded_full().bg(presence_color(availability.as_deref(), &t)))
                    .child(
                        div()
                            .text_size(px(12.))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(t.text_tertiary)
                            .child(availability_label(availability.as_deref())),
                    )
                    .into_any_element(),
            );
        }
        if chat.member_ids.len() < 2 {
            return None;
        }
        let count = chat.member_ids.len() + 1;
        let hover_bg = t.overlay;
        // A meeting chat whose call is running: how long it's been on, and
        // a Join button (the pre-join screen, not the call itself).
        let join = match (self.live_meeting(), chat.meeting_join_url.clone()) {
            (Some(live), Some(url)) => {
                let elapsed = (chrono::Utc::now().timestamp_millis() - live.started_ms).max(0) / 1000;
                let (h, m, s) = (elapsed / 3600, (elapsed % 3600) / 60, elapsed % 60);
                let clock = if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m:02}:{s:02}") };
                // Who's in it, from the roster peek: the first two faces and
                // the count, as the official header shows.
                let in_call: Vec<&crate::call::CallParticipant> = self.meeting_roster.iter().filter(|p| p.active).collect();
                let faces: Vec<AnyElement> = in_call
                    .iter()
                    .take(2)
                    .enumerate()
                    .map(|(i, p)| {
                        let id = p.id.strip_prefix("8:orgid:").unwrap_or(&p.id).to_string();
                        div()
                            .when(i > 0, |d| d.ml(px(-8.)))
                            .child(self.avatar_el(&self.shown_name(&p.name), &id, Some(&id), 24., cx))
                            .into_any_element()
                    })
                    .collect();
                Some(
                    h_flex()
                        .gap(px(8.))
                        .items_center()
                        .child(div().text_size(px(12.)).font_weight(FontWeight::NORMAL).text_color(t.text_tertiary).child(clock))
                        .when(!in_call.is_empty(), |d| {
                            d.child(h_flex().items_center().children(faces)).child(
                                div()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::NORMAL)
                                    .text_color(t.text_tertiary)
                                    .child(format!("{}", in_call.len())),
                            )
                        })
                        .child(
                            div()
                                .id("join-meeting")
                                .px(px(12.))
                                .h(px(26.))
                                .rounded(px(7.))
                                .flex()
                                .items_center()
                                .bg(t.accent)
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(gpui::white())
                                .cursor_pointer()
                                .active(|d| d.opacity(0.8))
                                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.start_call(&url, cx);
                                }))
                                .child("Join"),
                        ),
                )
            }
            _ => None,
        };
        Some(
            h_flex()
                .gap(px(10.))
                .items_center()
                .children(join)
                .child(
            h_flex()
                .id("members-count")
                .ml(px(10.))
                .px(px(8.))
                .h(px(24.))
                .gap(px(5.))
                .items_center()
                .rounded(px(6.))
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .active(|d| d.opacity(0.65))
                .relative()
                .child(zone_recorder(&self.members_btn_zone))
                .child(icon("users", 14., t.text_tertiary))
                .child(div().text_size(px(12.)).font_weight(FontWeight::NORMAL).text_color(t.text_tertiary).child(format!("{count}")))
                // The click is the button's: not a titlebar press (which
                // would arm a window move) nor half of a titlebar double
                // click (which would zoom the window).
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|this, e: &gpui::ClickEvent, _, cx| {
                    cx.stop_propagation();
                    // From the button's bottom-left corner, wherever on it
                    // the click landed.
                    this.members_menu = Some(
                        this.members_btn_zone
                            .get()
                            .map(|b| gpui::point(b.origin.x, b.origin.y + b.size.height + px(4.)))
                            .unwrap_or_else(|| e.position()),
                    );
                    this.refresh_presence(cx);
                    cx.notify();
                })),
                )
                .into_any_element(),
        )
    }

    /// The open group's members with their presence.
    fn render_members_menu(&self, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let chat = self.selected.as_deref().and_then(|id| self.find_chat(id));
        let mut people: Vec<(String, String)> = vec![(self.my_id.clone(), format!("{} (you)", self.my_name))];
        if let Some(chat) = chat {
            for id in &chat.member_ids {
                let name = self.names.get(id).cloned().unwrap_or_else(|| "Unknown".into());
                people.push((id.clone(), name));
            }
        }
        people[1..].sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()));
        let mut list = v_flex().p(px(4.)).gap(px(1.)).min_w(px(240.)).max_h(px(420.));
        list = list.child(
            div()
                .px(px(10.))
                .pt(px(6.))
                .pb(px(4.))
                .text_size(px(11.))
                .text_color(t.text_tertiary)
                .child(format!("{} members", people.len())),
        );
        let mut rows = v_flex().id("members-list").gap(px(1.)).overflow_y_scroll().max_h(px(370.));
        for (id, name) in people {
            let availability = if id == self.my_id {
                self.my_presence.as_ref().and_then(|p| p.availability.clone())
            } else {
                self.presence_by_id.get(&id).cloned()
            };
            rows = rows.child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .px(px(10.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .child(self.look().avatar_el(&self.shown_name(&name), &id, Some(&id), 22.))
                    .child(div().flex_1().min_w_0().map(|d| self.name_clip(d)).text_size(px(13.)).child(self.name_el(&name)))
                    .child(div().size(px(8.)).rounded_full().bg(presence_color(availability.as_deref(), &t))),
            );
        }
        list = list.child(rows);
        div()
            .id("members-menu-scrim")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.members_menu = None;
                    cx.notify();
                }),
            )
            .child(
                gpui::deferred(
                    gpui::anchored()
                        .position(pos + gpui::point(px(0.), px(12.)))
                        .snap_to_window_with_margin(gpui::Edges::all(px(8.)))
                        .child(super::motion::pop_in(
                            "members-menu-in",
                            list.bg(t.raised)
                                .rounded(px(8.))
                                .border_1()
                                .border_color(t.border_strong)
                                .occlude()
                                .on_mouse_move(cx.listener(|_, _, _, cx| cx.notify()))
                                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation()),
                            0.,
                            -4.,
                        )),
                )
                .with_priority(60),
            )
    }

    /// The status toast over the transcript: a line of text that dismisses
    /// itself, with Retry when it's about a send that failed.
    fn render_toast(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        const SHOWN_FOR: Duration = Duration::from_secs(8);
        let status = self.status.clone()?;
        match &self.status_shown {
            Some((shown, at)) if *shown == status => {
                if at.elapsed() > SHOWN_FOR && self.failed_send.is_none() && self.downloads_active == 0 {
                    self.status = None;
                    self.status_shown = None;
                    return None;
                }
            }
            _ => {
                self.status_shown = Some((status.clone(), std::time::Instant::now()));
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(SHOWN_FOR + Duration::from_millis(50)).await;
                    let _ = this.update(cx, |_, cx| cx.notify());
                })
                .detach();
            }
        }
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let retry = self.failed_send.is_some();
        let toast = h_flex()
            .id("toast")
            .on_click(|_, _, cx| cx.stop_propagation())
            .gap(px(10.))
            .items_center()
            .px(px(12.))
            .py(px(7.))
            .rounded(px(9.))
            .bg(t.raised)
            .border_1()
            .border_color(t.border_strong)
            .text_size(px(12.5))
            .text_color(t.text)
            .child(div().max_w(px(520.)).child(status))
            .when(retry, |d| {
                d.child(
                    div()
                        .id("toast-retry")
                        .px(px(8.))
                        .py(px(2.))
                        .rounded(px(6.))
                        .text_color(t.accent)
                        .cursor_pointer()
                        .hover(move |d| d.bg(hover_bg))
                        .active(|d| d.opacity(0.65))
                        .child("Retry")
                        .on_click(cx.listener(|this, _, _, cx| this.retry_failed_send(cx))),
                )
            })
            .child(
                div()
                    .id("toast-close")
                    .p(px(2.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover_bg))
                    .child(icon("x", 12., t.text_tertiary))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.status = None;
                        this.status_shown = None;
                        if this.failed_send.take().is_some() {
                            // Giving up on it: the placeholder goes too.
                            this.messages.retain(|m| !m.pending);
                        }
                        cx.notify();
                    })),
            );
        Some(
            div()
                .absolute()
                .bottom(px(12.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(super::motion::pop_in(SharedString::from(format!("toast-{}", self.status_shown.as_ref().map(|(_, at)| at.elapsed().as_secs()).unwrap_or(0) / 100)), toast, 0., 6.))
                .into_any_element(),
        )
    }

    /// Put the message just sent into the transcript at once, marked
    /// pending, so it reads as sent the moment Enter is pressed; the
    /// service's copy replaces it when the next page lands.
    fn show_pending_message(&mut self, html: &str, images: &[(Vec<u8>, String, Option<(f32, f32)>)], files: &[(Vec<u8>, String)], cx: &mut Context<Self>) -> String {
        let now = chrono::Utc::now();
        let ms = now.timestamp_millis();
        let id = format!("{PENDING_ID}{ms}");
        let pending_id = id.clone();
        let (body, mut vm_images) = process_message_html(html);
        let (body, reply) = split_reply(&body);
        for (n, (bytes, _name, dims)) in images.iter().enumerate() {
            let img_id = format!("{id}-img{n}");
            let fmt = guess_image_format(bytes);
            let dims = dims.or_else(|| image_dimensions(bytes));
            if let Some(d) = dims {
                self.msg_image_dims.insert(img_id.clone(), d);
            }
            self.msg_images.insert(img_id.clone(), Arc::new(gpui::Image::from_bytes(fmt, bytes.clone())));
            vm_images.push(MsgImage { id: img_id, w: dims.map(|d| d.0), h: dims.map(|d| d.1), url: None });
        }
        let iso = now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        self.messages.push(MessageVm {
            id,
            sender: self.my_name.clone(),
            sender_id: Some(self.my_id.clone()),
            html: body,
            time: crate::util::short_time(&iso),
            iso,
            from_me: true,
            reactions: Vec::new(),
            reaction_users: HashMap::new(),
            images: vm_images,
            files: files
                .iter()
                .map(|(_, name)| crate::util::FileCard {
                    name: name.clone(),
                    ext: name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default(),
                    url: String::new(),
                })
                .collect(),
            forwarded: None,
            recording: None,
            thread_root: None,
            standalone_emoji: None,
            reply,
            call_event: None,
            subject: None,
            pending: true,
        });
        self.transcript_list.set_follow_mode(FollowMode::Tail);
        cx.notify();
        pending_id
    }

    /// A sidebar preview for a transcript message. The transcript strips a
    /// message's pictures out of its HTML, so an image-only message has no
    /// text left for the preview to see; put the pictures back into the
    /// reckoning.
    fn preview_of_message(msg: &MessageVm) -> Preview {
        if html_to_text(&msg.html).trim().is_empty() && msg.images.is_empty() {
            if let Some(file) = msg.files.first() {
                let prefix = if msg.from_me { "You: " } else { "" };
                return Preview { icon: Some(crate::util::PreviewIcon::File), text: format!("{prefix}{}", file.name) };
            }
        }
        if html_to_text(&msg.html).trim().is_empty() && !msg.images.is_empty() {
            let placeholders: String = msg.images.iter().map(|_| "<img>").collect();
            return Preview::line(&placeholders, msg.from_me);
        }
        Preview::line(&msg.html, msg.from_me)
    }

    /// The open conversation's sidebar row follows the transcript's newest
    /// settled message when that is newer than what the row shows. The
    /// notes chat never gets a hydrated last message from the service, and
    /// a delta can lag a send; the transcript is the truth once loaded.
    fn sync_sidebar_row_from_transcript(&mut self) {
        let Some(conv_id) = self.selected.clone() else { return };
        let Some(newest) = self.messages.iter().rev().find(|m| !m.pending && m.call_event.is_none()) else { return };
        let newest_ms = newest.id.parse::<i64>().unwrap_or(0);
        let preview = Self::preview_of_message(newest);
        let (id, iso) = (newest.id.clone(), newest.iso.clone());
        let mut changed = false;
        for c in self
            .folders
            .iter_mut()
            .flat_map(|f| f.chats.iter_mut())
            .chain(self.recent.iter_mut())
            .chain(self.teams.iter_mut().flat_map(|t| t.channels.iter_mut()))
            .filter(|c| c.id == conv_id)
        {
            let row_ms = c.last_id.as_deref().and_then(|l| l.parse::<i64>().ok()).unwrap_or(0);
            if newest_ms > row_ms {
                c.preview = preview.text.clone();
                c.preview_icon = preview.icon;
                c.last_id = Some(id.clone());
                if !iso.is_empty() {
                    c.last_time = Some(iso.clone());
                }
                changed = true;
            }
        }
        if changed {
            self.recent.sort_by(|a, b| b.last_time.cmp(&a.last_time));
            self.persist_sidebar();
        }
    }

    /// Drop pending placeholders the service has since answered for: any
    /// from before its newest message of ours (a minute of clock slack).
    fn settle_pending_messages(&mut self) {
        let newest_mine = self
            .messages
            .iter()
            .filter(|m| m.from_me && !m.pending)
            .filter_map(|m| m.id.parse::<i64>().ok())
            .max();
        let Some(newest) = newest_mine else { return };
        self.messages.retain(|m| !m.pending || pending_created_ms(&m.id).is_none_or(|created| created > newest + 60_000));
    }

    /// Send a composed message (text with any quote, plus staged images) to
    /// a conversation; on failure the toast offers Retry.
    fn send_payload(
        &mut self,
        conv_id: String,
        html: String,
        images: Vec<(Vec<u8>, String, Option<(f32, f32)>)>,
        files: Vec<(Vec<u8>, String)>,
        mentions: Option<String>,
        pending_id: String,
        cx: &mut Context<Self>,
    ) {
        let client = self.client.clone();
        let retry = FailedSend { conv_id: conv_id.clone(), html: html.clone(), images: images.clone(), files: files.clone(), mentions: mentions.clone(), pending_id: pending_id.clone() };
        // Each file's upload reports how far it is to the pending card.
        let files: Vec<(Vec<u8>, String, Arc<std::sync::atomic::AtomicU64>)> = files
            .into_iter()
            .map(|(bytes, name)| {
                let done = Arc::new(std::sync::atomic::AtomicU64::new(0));
                self.upload_progress.insert(format!("{pending_id}/{name}"), (done.clone(), bytes.len() as u64));
                (bytes, name, done)
            })
            .collect();
        let progress_prefix = format!("{pending_id}/");
        self.spawn_api(
            cx,
            async move {
                let mut properties = serde_json::Map::new();
                if let Some(m) = mentions {
                    properties.insert("mentions".into(), serde_json::Value::String(m));
                }
                // Files go to my OneDrive's chat folder, each shared to the
                // organisation, and ride along as the message's file cards.
                if !files.is_empty() {
                    let (_, site) = client.my_drive().await?;
                    let mut entries = Vec::new();
                    for (bytes, name, done) in files {
                        let uploaded = client.upload_chat_file(&name, bytes, Some(done)).await?;
                        let (share_url, share_id) = client.create_org_link(&uploaded.id).await?;
                        entries.push(crate::util::file_property_entry(&uploaded, &site, &share_url, &share_id));
                    }
                    properties.insert("files".into(), serde_json::Value::String(serde_json::Value::Array(entries).to_string()));
                }
                let properties = serde_json::Value::Object(properties);
                // A message that is only files still needs a body.
                let html = if html.is_empty() && images.is_empty() { "<p></p>".to_string() } else { html };
                if images.is_empty() {
                    return client.send_message_with(&conv_id, &html, properties, &[]).await;
                }
                // Upload each image, then send one message referencing them
                // all (the official client's AMSImage markup).
                let mut html = html;
                let mut ids = Vec::new();
                for (bytes, name, dims) in images {
                    let ext = name.rsplit('.').next().unwrap_or("png").to_ascii_lowercase();
                    let id = client.upload_image(&conv_id, &name, bytes).await?;
                    let (w, h) = dims.unwrap_or((300., 200.));
                    html.push_str(&format!(
                        "<p><img alt=\"image\" src=\"https://us-api.asm.skype.com/v1/objects/{id}/views/imgo\" itemtype=\"http://schema.skype.com/AMSImage\" width=\"{w}\" height=\"{h}\" itemscope=\"{ext}\" itemid=\"{id}\"></p>"
                    ));
                    ids.push(id);
                }
                client.send_message_with(&conv_id, &html, properties, &ids).await
            },
            move |this, result, cx| {
                this.sending = false;
                this.upload_progress.retain(|key, _| !key.starts_with(&progress_prefix));
                match result {
                    Ok(()) => {
                        this.failed_send = None;
                        this.load_messages(false, cx);
                    }
                    Err(e) => {
                        this.status = Some(format!("Send failed: {e}"));
                        this.failed_send = Some(retry);
                    }
                }
                cx.notify();
            },
        );
    }

    fn retry_failed_send(&mut self, cx: &mut Context<Self>) {
        let Some(failed) = self.failed_send.take() else { return };
        self.status = None;
        self.status_shown = None;
        self.sending = true;
        cx.notify();
        self.send_payload(failed.conv_id, failed.html, failed.images, failed.files, failed.mentions, failed.pending_id, cx);
    }

    /// Alt+Up / Alt+Down: the previous or next conversation in the sidebar.
    fn select_adjacent_conversation(&mut self, next: bool, cx: &mut Context<Self>) {
        let convs: Vec<(String, String)> = self
            .sidebar_rows()
            .into_iter()
            .filter_map(|row| match row {
                SideRow::Conv(c) | SideRow::Channel(c) => Some((c.id, c.title)),
                _ => None,
            })
            .collect();
        if convs.is_empty() {
            return;
        }
        let current = self.selected.as_deref().and_then(|id| convs.iter().position(|(cid, _)| cid == id));
        let target = match (current, next) {
            (Some(i), true) => (i + 1).min(convs.len() - 1),
            (Some(i), false) => i.saturating_sub(1),
            (None, _) => 0,
        };
        let (id, title) = convs[target].clone();
        self.select_conversation(id, title, cx);
    }

    /// Main-pane top bar: current title on the left, actions on the right.
    fn render_topbar(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let title: AnyElement = match self.view {
            AppView::Calendar => self.cal_title().into_any_element(),
            AppView::Chat => match self.selected.as_deref().and_then(|id| self.find_chat(id)) {
                Some(chat) if chat.title == self.selected_title => self.chat_title_el(chat),
                _ => self.selected_title.clone().into_any_element(),
            },
        };
        h_flex()
            .h(px(44.))
            .px(px(16.))
            .items_center()
            .gap(px(8.))
            .border_b_1()
            .border_color(t.border)
            .when(self.sidebar_collapsed, |this| {
                this.child(
                    div()
                        .id("expand-sidebar")
                        .size(px(26.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|e| e.bg(t.overlay))
                        .child(
                            Icon::new(IconName::PanelLeft)
                                .size(px(16.))
                                .text_color(t.text_tertiary),
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.sidebar_slide =
                                Some(WidthTween::new(this.sidebar_rendered_width));
                            this.sidebar_collapsed = false;
                            cx.notify();
                        })),
                )
            })
            .child(
                div()
                    .id("topbar-drag")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .map(|d| self.name_clip(d))
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.text)
                    .on_double_click(cx.listener(|_, _, window, cx| {
                        window.zoom_window();
                        cx.notify();
                    }))
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _, _, _| this.titlebar_move_armed = true),
                    )
                    .on_mouse_up(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _, _, _| this.titlebar_move_armed = false),
                    )
                    .on_mouse_move(cx.listener(|this, _, window, cx| {
                        if this.titlebar_move_armed {
                            this.titlebar_move_armed = false;
                            Self::begin_window_move(window, cx);
                        }
                    }))
                    .child(title)
                    .children(self.render_header_extra(cx))
                    .when(self.view == AppView::Chat && super::motion::past_delay(self.loading_messages_since), |d| {
                        d.child(div().ml(px(10.)).child(super::motion::spinner("header-loading", 14., t.text_tertiary)))
                    }),
            )
            .when(self.view == AppView::Calendar, |bar| {
                let pill = |id: &'static str, label: &'static str, selected: bool| {
                    div()
                        .id(id)
                        .px(px(10.))
                        .h(px(26.))
                        .rounded(px(7.))
                        .flex()
                        .items_center()
                        .text_size(px(12.5))
                        .cursor_pointer()
                        .when(selected, |d| d.bg(t.sidebar_item_background).text_color(t.text))
                        .when(!selected, |d| d.text_color(t.text_secondary))
                        .hover(|d| d.bg(t.sidebar_item_background))
                        .child(label)
                };
                bar.child(
                    div()
                        .id("cal-prev")
                        .size(px(26.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|d| d.bg(t.overlay))
                        .child(Icon::new(IconName::ChevronLeft).size(px(16.)).text_color(t.text_secondary))
                        .on_click(cx.listener(|this, _, _, cx| this.cal_shift(false, cx))),
                )
                .child(pill("cal-today", "Today", false).on_click(cx.listener(|this, _, _, cx| {
                    this.cal_anchor = chrono::Local::now().date_naive();
                    this.load_calendar(cx);
                    cx.notify();
                })))
                .child(
                    div()
                        .id("cal-next")
                        .size(px(26.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|d| d.bg(t.overlay))
                        .child(Icon::new(IconName::ChevronRight).size(px(16.)).text_color(t.text_secondary))
                        .on_click(cx.listener(|this, _, _, cx| this.cal_shift(true, cx))),
                )
                .child(div().w(px(8.)))
                .child(pill("cal-ww", "Work week", self.cal_view == CalView::WorkWeek).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.cal_view = CalView::WorkWeek;
                        this.load_calendar(cx);
                        this.scroll_cal_to_morning(cx);
                        cx.notify();
                    }),
                ))
                .child(pill("cal-w", "Week", self.cal_view == CalView::Week).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.cal_view = CalView::Week;
                        this.load_calendar(cx);
                        this.scroll_cal_to_morning(cx);
                        cx.notify();
                    },
                )))
                .child(pill("cal-m", "Month", self.cal_view == CalView::Month).on_click(cx.listener(
                    |this, _, _, cx| {
                        this.cal_view = CalView::Month;
                        this.load_calendar(cx);
                        cx.notify();
                    },
                )))
                .when(!self.graph_calendars.is_empty(), |d| {
                    d.child(div().w(px(8.))).child(pill("cal-list", "Calendars", self.calendars_menu.is_some()).on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, e: &gpui::MouseDownEvent, _, cx| {
                            this.calendars_menu = Some(e.position);
                            cx.notify();
                        }),
                    ))
                })
            })
            .child(window_controls(window, cx))
    }

    /// `Some(true)` if the other member has read `msg`, `Some(false)` if merely
    /// delivered, or `None` if we have no read-position data yet.
    /// The "Seen by" list over a group's receipt: everyone whose read
    /// position covers the message, with their avatars.
    fn render_seen_by(&self, people: &[(String, String)], t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let mut list = v_flex()
            .p(px(4.))
            .gap(px(1.))
            .bg(t.raised)
            .rounded(px(8.))
            .border_1()
            .border_color(t.border_strong)
            .text_color(t.text)
            .child(
                div()
                    .px(px(8.))
                    .pt(px(4.))
                    .pb(px(2.))
                    .text_size(px(11.))
                    .text_color(t.text_tertiary)
                    .child(format!("Seen by {}", people.len())),
            );
        for (id, name) in people {
            list = list.child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .px(px(8.))
                    .py(px(3.))
                    .child(self.avatar_el(&self.shown_name(name), id, Some(id), 18., cx))
                    .child(div().map(|d| self.name_clip(d)).text_size(px(12.5)).whitespace_nowrap().child(self.selectable_name(id, name))),
            );
        }
        // The wrapper reaches down over the label itself (the bottom
        // padding), so the pointer never crosses a gap on its way up into
        // the list, and its own hover keeps the list open once there.
        div()
            .id("seen-by")
            .absolute()
            .bottom(px(0.))
            .right(px(0.))
            .pb(px(16.))
            .child(zone_recorder(&self.seen_hover.panel_zone))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                if this.seen_hover.note_panel(*h, false) {
                    cx.notify();
                }
            }))
            // Occluding: a press inside it selects its names, never the
            // bubble text painted behind it. It covers the label too (the
            // bridge), so it carries the label's pointer cursor.
            .occlude()
            .cursor_pointer()
            .child(if self.seen_hover.instant() {
                list.into_any_element()
            } else {
                super::motion::pop_in("seen-by-in", list, 0., 4.)
            })
            .into_any_element()
    }

    /// A person's name that can be selected and copied (the smudge in
    /// streamer mode can't be, and shouldn't).
    fn selectable_name(&self, id: &str, name: &str) -> AnyElement {
        if self.look().streamer {
            return self.name_el(name);
        }
        TextView::html(SharedString::from(format!("name-{id}")), escape_text(name))
            .selectable(true)
            .into_any_element()
    }

    /// Reaction badges under a message; hovering one lists who reacted.
    fn render_reactions(&self, msg: &MessageVm, t: Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let mut row = h_flex().gap(px(4.));
        for (key, count, mine) in &msg.reactions {
            let open = self.reaction_hover.is_open()
                && self.reaction_hover_key.as_ref().is_some_and(|(m, k)| *m == msg.id && k == key);
            // Nothing to learn from a list of just me.
            let people: Vec<(String, String)> = msg
                .reaction_users
                .get(key)
                .filter(|ids| ids.iter().any(|id| *id != self.my_id))
                .map(|ids| {
                    ids.iter()
                        .map(|id| {
                            let name = if *id == self.my_id {
                                "You".to_string()
                            } else {
                                self.names.get(id).cloned().unwrap_or_else(|| "Unknown".into())
                            };
                            (id.clone(), name)
                        })
                        .collect()
                })
                .unwrap_or_default();
            let (toggle_msg, toggle_key, was_mine) = (msg.id.clone(), key.clone(), *mine);
            let (hover_msg, hover_key) = (msg.id.clone(), key.clone());
            let (move_msg, move_key) = (msg.id.clone(), key.clone());
            let badge = h_flex()
                .id(SharedString::from(format!("rx-{}-{}", msg.id, key)))
                .relative()
                .gap(px(3.))
                .items_center()
                .px(px(6.))
                .py(px(1.))
                .rounded(px(10.))
                .cursor_pointer()
                .bg(t.sidebar_item_background)
                .border_1()
                .border_color(if *mine { t.accent } else { t.border })
                .child(reaction_face(&self.reaction_images, &self.emoji_unicode, key, 15.))
                .when(*count > 1, |d| {
                    d.child(div().text_size(px(12.)).text_color(t.text_tertiary).child(count.to_string()))
                })
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, _, _, cx| this.toggle_reaction(&toggle_msg, &toggle_key, !was_mine, cx)),
                )
                .when(!people.is_empty(), |d| {
                    d.on_hover(cx.listener(move |this, h: &bool, _, cx| this.note_reaction_hover(&hover_msg, &hover_key, *h, cx)))
                        .on_mouse_move(cx.listener(move |this, _, _, cx| this.note_reaction_hover(&move_msg, &move_key, true, cx)))
                })
                .when(open, |d| {
                    d.child(zone_recorder(&self.reaction_hover.anchor_zone))
                        .child(self.render_reaction_people(key, &people, &t, cx))
                });
            row = row.child(badge);
        }
        row
    }

    fn note_reaction_hover(&mut self, msg_id: &str, key: &str, hovered: bool, cx: &mut Context<Self>) {
        let same = self.reaction_hover_key.as_ref().is_some_and(|(m, k)| m == msg_id && k == key);
        if hovered {
            let mut changed = false;
            if !same {
                self.reaction_hover_key = Some((msg_id.to_string(), key.to_string()));
                self.reaction_hover.reset();
                changed = true;
            }
            changed |= self.reaction_hover.note_anchor(true, false);
            if changed {
                cx.notify();
            }
        } else if same && self.reaction_hover.note_anchor(false, false) {
            cx.notify();
        }
    }

    /// The list over a reaction badge: who reacted with it.
    fn render_reaction_people(&self, key: &str, people: &[(String, String)], t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let mut list = v_flex()
            .p(px(4.))
            .gap(px(1.))
            .bg(t.raised)
            .rounded(px(8.))
            .border_1()
            .border_color(t.border_strong)
            .text_color(t.text)
            .child(
                h_flex()
                    .gap(px(6.))
                    .items_center()
                    .px(px(8.))
                    .pt(px(4.))
                    .pb(px(2.))
                    .child(reaction_face(&self.reaction_images, &self.emoji_unicode, key, 14.))
                    .child(div().text_size(px(11.)).text_color(t.text_tertiary).child(format!("{}", people.len()))),
            );
        for (id, name) in people {
            list = list.child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .px(px(8.))
                    .py(px(3.))
                    .child(self.avatar_el(&self.shown_name(name), id, Some(id), 18., cx))
                    .child(div().map(|d| self.name_clip(d)).text_size(px(12.5)).whitespace_nowrap().child(self.selectable_name(id, name))),
            );
        }
        // Reaches down over the badge (the bottom padding): no gap on the
        // way up, and its own hover keeps it open once there.
        div()
            .id("reaction-people")
            .absolute()
            .bottom(px(0.))
            .left(px(0.))
            .pb(px(24.))
            .child(zone_recorder(&self.reaction_hover.panel_zone))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                if this.reaction_hover.note_panel(*h, false) {
                    cx.notify();
                }
            }))
            .occlude()
            .cursor_pointer()
            .child(if self.reaction_hover.instant() {
                list.into_any_element()
            } else {
                super::motion::pop_in("reaction-people-in", list, 0., 4.)
            })
            .into_any_element()
    }

    /// Open `conv` and land on `msg_id` (a forwarded message's original).
    fn jump_to_message(&mut self, conv: String, msg_id: Option<String>, title: String, cx: &mut Context<Self>) {
        self.select_conversation(conv.clone(), title, cx);
        self.pending_jump = msg_id.map(|id| PendingJump { conv, id, pages_left: 8 });
        cx.notify();
    }

    /// Once per frame while a jump is pending: scroll to the message when
    /// it's loaded (one message of context above it, and a flash), else
    /// fetch the next older page, up to a limit.
    fn advance_pending_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(jump) = self.pending_jump.clone() else { return };
        if self.selected.as_deref() != Some(jump.conv.as_str()) {
            self.pending_jump = None;
            return;
        }
        // Not before the fresh page has landed and the list has settled on
        // its end; the reset would undo the scroll.
        if self.transcript_reset || self.loading_messages_since.is_some() || self.messages_back_loading {
            window.request_animation_frame();
            return;
        }
        if let Some(ix) = self.messages.iter().position(|m| m.id == jump.id) {
            self.transcript_list
                .scroll_to(gpui::ListOffset { item_ix: ix.saturating_sub(1), offset_in_item: px(0.) });
            self.flash_msg = Some((jump.id, std::time::Instant::now()));
            self.pending_jump = None;
            window.request_animation_frame();
        } else if jump.pages_left > 0 && self.messages_back.is_some() {
            self.pending_jump = Some(PendingJump { pages_left: jump.pages_left - 1, ..jump });
            self.load_older_messages(cx);
        } else {
            self.pending_jump = None;
            self.status = Some("The original message is further back than the loaded history".into());
        }
    }

    /// "Meeting started" / "Meeting ended: 23m 56s", a quiet line with the
    /// call's time, as the official client shows a meeting chat's calls.
    fn render_call_event(&self, msg: &MessageVm, event: &CallEvent, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        let mut row = h_flex()
            .gap(px(8.))
            .items_center()
            .pt(px(10.))
            .pb(px(2.))
            .pl(px(4.))
            .text_size(px(12.))
            .text_color(t.text_tertiary)
            .child(icon("video", 14., t.text_ghost))
            .child(div().text_color(t.text_ghost).child(msg.time.clone()));
        row = if event.ended {
            row.child(div().child("Meeting ended:")).child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(event.duration_secs.map(short_duration).unwrap_or_default()),
            )
        } else {
            row.child(div().child("Meeting started"))
        };
        row.into_any_element()
    }

    /// The open meeting chat's call that has started and not ended, with
    /// its start (the event's id is its time in ms).
    fn live_meeting(&self) -> Option<LiveMeeting> {
        let mut live: Option<LiveMeeting> = None;
        for m in &self.messages {
            let Some(event) = &m.call_event else { continue };
            if event.ended {
                if live.as_ref().is_some_and(|l| l.call_id == event.call_id) {
                    live = None;
                }
            } else {
                live = Some(LiveMeeting {
                    call_id: event.call_id.clone(),
                    started_ms: m.id.parse().unwrap_or(0),
                    conversation_url: event.conversation_url.clone(),
                });
            }
        }
        live
    }

    /// Keep a roster peek attached to the open chat's live call, and none
    /// otherwise: started when a live call shows up, dropped (which leaves
    /// its signaling) when the chat changes or the call ends.
    fn sync_meeting_peek(&mut self, cx: &mut Context<Self>) {
        let live = self.live_meeting();
        let wanted = live.as_ref().and_then(|l| l.conversation_url.clone().map(|url| (l.call_id.clone(), url)));
        let Some((call_id, url)) = wanted else {
            if self.meeting_peek.take().is_some() {
                self.meeting_roster.clear();
                cx.notify();
            }
            return;
        };
        if self.meeting_peek.as_ref().is_some_and(|(id, _)| *id == call_id) {
            return;
        }
        let Some(conv_id) = self.selected.clone() else { return };
        let organizer_id = self.find_chat(&conv_id).and_then(|c| c.meeting_organizer_id.clone());
        let peek = crate::call::start_roster_peek(
            &self.rt,
            self.client.tokens().clone(),
            self.calling.clone(),
            self.my_id.clone(),
            self.my_name.clone(),
            crate::call::PeekTarget { conversation_url: url, thread_id: conv_id, organizer_id },
        );
        let mut roster = peek.roster_watch();
        let mut ended = peek.ended_watch();
        let for_call = call_id.clone();
        self.meeting_roster.clear();
        self.meeting_peek = Some((call_id, peek));
        self.start_meeting_tick(cx);
        cx.spawn(async move |this, cx| {
            loop {
                tokio::select! {
                    changed = roster.changed() => {
                        if changed.is_err() {
                            break;
                        }
                        let people = roster.borrow().clone();
                        let alive = this.update(cx, |this, cx| {
                            let same = this.meeting_peek.as_ref().is_some_and(|(id, _)| *id == for_call);
                            if same {
                                this.meeting_roster = people;
                                cx.notify();
                            }
                            same
                        });
                        if !matches!(alive, Ok(true)) {
                            break;
                        }
                    }
                    changed = ended.changed() => {
                        if changed.is_err() || *ended.borrow() {
                            let _ = this.update(cx, |this, cx| {
                                if this.meeting_peek.as_ref().is_some_and(|(id, _)| *id == for_call) {
                                    this.meeting_peek = None;
                                    this.meeting_roster.clear();
                                    cx.notify();
                                }
                            });
                            break;
                        }
                    }
                }
            }
        })
        .detach();
    }

    /// A thread just opened: make sure its replies' pictures are on their way.
    fn fetch_thread_images(&mut self, root_id: &str, cx: &mut Context<Self>) {
        let ids: Vec<String> = self
            .channel_threads
            .get(root_id)
            .map(|replies| replies.iter().flat_map(|m| m.images.iter().map(|i| i.id.clone())).collect())
            .unwrap_or_default();
        self.fetch_message_images(ids, cx);
    }

    /// Repaint once a second while a live meeting's timer is showing.
    fn start_meeting_tick(&mut self, cx: &mut Context<Self>) {
        if self.meeting_tick_running {
            return;
        }
        self.meeting_tick_running = true;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let keep = this.update(cx, |this, cx| {
                let alive = this.live_meeting().is_some();
                if alive {
                    cx.notify();
                } else {
                    this.meeting_tick_running = false;
                }
                alive
            });
            if !matches!(keep, Ok(true)) {
                break;
            }
        })
        .detach();
    }

    /// Links and mentions in message text take our accent, as the official
    /// client draws them, instead of the HTML renderer's default link colour.
    fn tint_links(cx: &mut App) {
        let accent = Theme::current(cx).accent;
        let theme = CpntTheme::global_mut(cx);
        theme.link = accent;
        theme.link_hover = accent;
        theme.link_active = accent;
    }

    /// A channel post's title, over its body.
    fn subject_el(&self, msg: &MessageVm, t: &Theme) -> Option<AnyElement> {
        let subject = msg.subject.as_ref()?;
        Some(
            div()
                .pb(px(6.))
                .text_size(px(15.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.text)
                .child(self.text_with_names(subject))
                .into_any_element(),
        )
    }

    /// A translucent accent wash over a just-jumped-to bubble, fading out.
    fn flash_overlay(&self, msg_id: &str, t: &Theme) -> Option<AnyElement> {
        let (id, at) = self.flash_msg.as_ref()?;
        if id != msg_id {
            return None;
        }
        let k = (at.elapsed().as_secs_f32() / FLASH.as_secs_f32()).clamp(0., 1.);
        let wash = gpui::Hsla { a: 0.35 * (1. - k), ..t.accent };
        Some(div().absolute().inset_0().rounded(px(12.)).bg(wash).into_any_element())
    }

    fn is_seen(&self, msg: &MessageVm) -> Option<bool> {
        let read_until = self.read_until?;
        let id = msg.id.parse::<i64>().ok()?;
        Some(read_until >= id)
    }

    /// Everything about a message that decides its laid-out height (at a
    /// given column width); when it changes, the list re-measures the item.
    fn message_height_key(&self, msg: &MessageVm) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        msg.html.len().hash(&mut h);
        msg.reactions.hash(&mut h);
        msg.reply.is_some().hash(&mut h);
        msg.standalone_emoji.is_some().hash(&mut h);
        msg.forwarded.is_some().hash(&mut h);
        for img in &msg.images {
            self.msg_image_dims.get(&img.id).map(|d| (d.0.to_bits(), d.1.to_bits())).hash(&mut h);
            self.msg_images.contains_key(&img.id).hash(&mut h);
        }
        h.finish()
    }

    /// Height assumed for a message the list hasn't measured yet.
    const TYPICAL_MESSAGE_H: f32 = 80.;

    /// Bring the list's items in line with `messages`: splice the changed
    /// run (an appended page, prepended history, or a whole new chat) and
    /// re-measure messages whose content changed in place (an image that
    /// got its size, an edit).
    fn reconcile_transcript_list(&mut self) {
        let new: Vec<(String, u64)> = self.messages.iter().map(|m| (m.id.clone(), self.message_height_key(m))).collect();
        if new == self.transcript_items {
            return;
        }
        let old = std::mem::take(&mut self.transcript_items);
        let prefix = old.iter().zip(&new).take_while(|(a, b)| a.0 == b.0).count();
        let suffix = old[prefix..]
            .iter()
            .rev()
            .zip(new[prefix..].iter().rev())
            .take_while(|(a, b)| a.0 == b.0)
            .count();
        let old_mid = prefix..old.len() - suffix;
        let new_mid = new.len() - suffix - prefix;
        if prefix == 0 && suffix == 0 {
            // A different conversation: start over, with every item carrying
            // a typical height until measured, so the scroll range and the
            // scrollbar are sensible before the history is laid out.
            self.transcript_list.reset_with_uniform_height(new.len(), px(Self::TYPICAL_MESSAGE_H));
            self.transcript_smooth = SmoothScroll::default();
            if std::env::var_os("TEAMS_DEBUG_LIST").is_some() {
                eprintln!("list reset: {} items, max_offset_for_scrollbar={:?}", new.len(), self.transcript_list.max_offset_for_scrollbar().y);
            }
        } else if !old_mid.is_empty() || new_mid > 0 {
            if std::env::var_os("TEAMS_DEBUG_LIST").is_some() {
                eprintln!("list splice: {old_mid:?} -> {new_mid} (prefix {prefix}, suffix {suffix}, old {} new {})", old.len(), new.len());
            }
            self.transcript_list.splice(old_mid, new_mid);
            // Items spliced in above the view shift the list's item indices
            // and pixel offsets under a running wheel curve or fling (older
            // messages loading in while a swipe coasts up); keep it going.
            self.transcript_smooth.rebase(&ScrollTarget::from(&self.transcript_list));
        }
        for i in 0..prefix {
            if old[i].1 != new[i].1 {
                self.transcript_list.remeasure_items(i..i + 1);
            }
        }
        for k in 0..suffix {
            let (oi, ni) = (old.len() - suffix + k, new.len() - suffix + k);
            if old[oi].1 != new[ni].1 {
                self.transcript_list.remeasure_items(ni..ni + 1);
            }
        }
        self.transcript_items = new;
        self.transcript_last_own = self.messages.iter().rposition(|m| m.from_me);
    }

    /// One list item: the message in the capped, centred column.
    fn render_message_item(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        if let Some(msg) = self.messages.get(ix) {
            let (id, html, files) = (msg.id.clone(), self.body_html(msg), msg.files.clone());
            self.ensure_body_states(&id, &html, cx);
            self.ensure_file_previews(&files, cx);
        }
        // Items order their text for window selection by index (plus what
        // was put in front since), stable across frames and scrolling.
        let base = self.transcript_order_base + ix as u64;
        gpui_component::text::with_document_order_base(base, || self.render_message_item_inner(ix, cx))
    }

    /// A message's body HTML as drawn: redacted under streamer mode.
    fn body_html(&self, msg: &MessageVm) -> String {
        match &self.body_smudge {
            Some(style) => super::streamer::redact_mentions(&msg.html, style),
            None => msg.html.clone(),
        }
    }

    /// Create or refresh the text states of a message's body segments (see
    /// `body_states`).
    fn ensure_body_states(&mut self, id: &str, html: &str, cx: &mut Context<Self>) {
        for (n, segment) in crate::util::split_code_blocks(html).into_iter().enumerate() {
            let BodySegment::Html(h) = segment else { continue };
            let key = format!("m-{id}-{n}");
            match self.body_states.get_mut(&key) {
                Some((last, state)) if *last != h => {
                    state.update(cx, |state, cx| state.set_text(&h, cx));
                    *last = h;
                }
                Some(_) => {}
                None => {
                    let state = cx.new(|cx| TextViewState::html(&h, cx));
                    self.body_states.insert(key, (h, state));
                }
            }
        }
    }

    fn render_message_item_inner(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        const MAX_W: f32 = 900.;
        const GAP: f32 = 12.;
        let Some(msg) = self.messages.get(ix) else {
            return div().into_any_element();
        };
        let is_last_own = self.transcript_last_own == Some(ix);
        // The inter-message gap lives inside the message's bubble column
        // (see `render_message`), where the hover bar floats.
        let _ = GAP;
        let t = Theme::current(cx);
        let prev = ix.checked_sub(1).and_then(|p| self.messages.get(p));
        // A day label above the first message of each day.
        let day = day_label(&msg.iso);
        let new_day = day.is_some() && prev.map(|p| day_label(&p.iso)) != Some(day.clone());
        // The "new messages" line before the first message from someone else
        // past where the chat had been read.
        let msg_at = msg.id.parse::<i64>().unwrap_or(0);
        let unread_line = self.unread_divider_after.is_some_and(|after| {
            !msg.from_me
                && msg_at > after
                && prev.is_none_or(|p| p.id.parse::<i64>().unwrap_or(0) <= after || p.from_me)
        });
        let divider = |label: String, color: gpui::Hsla| {
            h_flex()
                .w_full()
                .max_w(px(MAX_W))
                .items_center()
                .gap(px(10.))
                .pt(px(14.))
                .child(div().flex_1().h(px(1.)).bg(color))
                .child(div().text_size(px(11.)).text_color(color).child(label))
                .child(div().flex_1().h(px(1.)).bg(color))
        };
        v_flex()
            .w_full()
            .items_center()
            .when(new_day, |col| col.child(divider(day.clone().unwrap_or_default(), t.text_ghost)))
            .when(unread_line, |col| col.child(divider("New messages".into(), t.accent)))
            .child(div().w_full().max_w(px(MAX_W)).child(self.render_message(msg, ix, is_last_own, cx)))
            .into_any_element()
    }

    /// The team a channel belongs to, when the conversation is a channel.
    fn channel_team(&self, conv_id: &str) -> Option<String> {
        self.teams
            .iter()
            .find(|t| t.channels.iter().any(|c| c.id == conv_id))
            .map(|t| t.id.clone())
    }

    /// Channels: load the whole threads view (every root with its replies).
    /// Replies move threads around, so each refresh rebuilds the list; the
    /// generic transcript sync turns that into a splice.
    fn load_channel_posts(&mut self, conv_id: String, team_id: String, silent: bool, cx: &mut Context<Self>) {
        if !silent {
            Self::begin_loading(&mut self.loading_messages_since, cx);
            cx.notify();
        }
        let my_id = self.my_id.clone();
        let client = self.client.clone();
        let conv_for_check = conv_id.clone();
        self.spawn_api(
            cx,
            async move { client.get_channel_posts(&conv_id, &team_id).await },
            move |this, result, cx| {
                if this.selected.as_deref() != Some(conv_for_check.as_str()) {
                    return;
                }
                match result {
                    Ok(page) => {
                        let (roots, threads) = build_thread_view(&my_id, page.posts);
                        let changed = roots != this.messages || threads != this.channel_threads;
                        if !silent {
                            this.loading_messages_since = None;
                        }
                        if changed || !silent {
                            let image_ids = roots
                                .iter()
                                .chain(threads.values().flatten())
                                .flat_map(|m| m.images.iter().map(|i| i.id.clone()))
                                .collect();
                            this.messages = roots;
                            this.channel_threads = threads;
                            if this.open_thread.as_ref().is_some_and(|root| !this.messages.iter().any(|m| &m.id == root)) {
                                this.open_thread = None;
                            }
                            store::save(&format!("msg-{}.json", store::conv_key(&conv_for_check)), &this.messages);
                            store::save(&format!("threads-{}.json", store::conv_key(&conv_for_check)), &this.channel_threads);
                            this.fetch_message_images(image_ids, cx);
                            this.fetch_recording_thumbs(cx);
                            this.fetch_emoji_anims(cx);
                            this.fetch_reaction_art(cx);
                            this.learn_names_from_messages();
                            if !silent {
                                this.transcript_reset = true;
                            }
                            this.last_message_id = this.messages.last().map(|m| m.time.clone());
                            this.mark_open_conversation_read(cx);
                        }
                        cx.notify();
                    }
                    Err(e) => {
                        if !silent {
                            this.loading_messages_since = None;
                        }
                        this.status = Some(format!("Couldn't load posts: {e}"));
                        cx.notify();
                    }
                }
            },
        );
    }

    /// Track which message's bubble the pointer is over. Leaving starts a
    /// short grace window instead of unmounting the reactor bar at once, so
    /// the pointer can travel onto the parts of the bar that stick out past
    /// the bubble (hover intent, the moral equivalent of a safe triangle).
    fn note_hover(&mut self, loc: MsgLoc, hovered: bool, cx: &mut Context<Self>) {
        let pinned = self.hover_pinned_now();
        if hovered {
            let mut changed = false;
            if self.hovered_msg.as_ref() != Some(&loc) {
                self.hovered_msg = Some(loc);
                self.msg_hover.reset();
                changed = true;
            }
            // Also driven by every mouse move over the bubble.
            changed |= self.msg_hover.note_anchor(true, pinned);
            if changed {
                cx.notify();
            }
        } else if self.hovered_msg.as_ref() == Some(&loc) && self.msg_hover.note_anchor(false, pinned) {
            cx.notify();
        }
    }

    /// An overlay belonging to the hovered message (its overflow menu or
    /// reaction picker) is open: its scrim takes the pointer, but the bar
    /// should stay put under it, like Discord's.
    fn hover_pinned_now(&self) -> bool {
        let Some(loc) = &self.hovered_msg else { return false };
        if matches!(&self.msg_menu, Some((menu_loc, _)) if menu_loc == loc) {
            return true;
        }
        match (&self.reaction_picker, self.msg_at(loc)) {
            (Some((id, _)), Some(m)) => *id == m.id,
            _ => false,
        }
    }

    /// The pointer entered or left the reactor bar itself: while on it, the
    /// bar stays regardless of the bubble's hover state.
    fn note_bar_hover(&mut self, loc: &MsgLoc, hovered: bool, cx: &mut Context<Self>) {
        if self.hovered_msg.as_ref() != Some(loc) {
            return;
        }
        let pinned = self.hover_pinned_now();
        self.msg_hover.note_panel(hovered, pinned);
        cx.notify();
    }

    pub(super) fn open_sidebar_menu(&mut self, id: String, unread: bool, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        let section = self.section_of(&id);
        let muted = self.is_muted(&id);
        self.sidebar_menu = Some(SidebarMenu { id, unread, section, sections_open: false, muted, pos });
        cx.notify();
    }

    // ---- Presence: the avatar menu ----

    /// Ours, plus everyone the sidebar and the open chat show a dot for.
    fn refresh_presence(&mut self, cx: &mut Context<Self>) {
        let client = self.client.clone();
        let me = format!("8:orgid:{}", self.my_id);
        let mut ids: Vec<String> = Vec::new();
        for c in self.folders.iter().flat_map(|f| f.chats.iter()).chain(self.recent.iter().take(80)) {
            ids.extend(c.user_id.iter().cloned());
        }
        if let Some(chat) = self.selected.as_deref().and_then(|id| self.find_chat(id)) {
            ids.extend(chat.member_ids.iter().take(40).cloned());
        }
        ids.retain(|id| *id != self.my_id);
        ids.sort();
        ids.dedup();
        let mut mris = vec![me.clone()];
        mris.extend(ids.iter().map(|id| format!("8:orgid:{id}")));
        self.spawn_api(cx, async move { client.get_presence(&mris).await }, move |this, result, cx| match result {
            Ok(entries) => {
                for entry in entries {
                    if entry.mri == me {
                        this.my_presence = entry.presence;
                        continue;
                    }
                    if let (Some(id), Some(availability)) =
                        (entry.mri.strip_prefix("8:orgid:"), entry.presence.and_then(|p| p.availability))
                    {
                        this.presence_by_id.insert(id.to_string(), availability);
                    }
                }
                cx.notify();
            }
            Err(e) => log::warn!("presence: {e:#}"),
        });
    }

    /// Run a presence write, then re-read our presence.
    fn presence_write<F>(&mut self, what: &'static str, fut: F, cx: &mut Context<Self>)
    where
        F: std::future::Future<Output = anyhow::Result<()>> + Send + 'static,
    {
        self.spawn_api(cx, fut, move |this, result, cx| {
            if let Err(e) = result {
                this.status = Some(format!("Couldn't {what}: {e}"));
            }
            this.refresh_presence(cx);
        });
    }

    fn set_my_availability(&mut self, availability: &'static str, duration: PresenceDuration, cx: &mut Context<Self>) {
        let client = self.client.clone();
        let expires = duration.expires_at();
        self.presence_menu = None;
        self.duration_dialog = None;
        self.presence_write("set status", async move { client.set_availability(availability, expires.as_deref()).await }, cx);
    }

    fn reset_my_availability(&mut self, cx: &mut Context<Self>) {
        let client = self.client.clone();
        self.presence_menu = None;
        self.presence_write("reset status", async move { client.reset_availability().await }, cx);
    }

    fn save_status_message(&mut self, cx: &mut Context<Self>) {
        let text = self.status_input.read(cx).value().trim().to_string();
        self.status_editing = false;
        let client = self.client.clone();
        self.presence_write("set the status message", async move { client.publish_note(&text, None).await }, cx);
    }

    fn clear_status_message(&mut self, cx: &mut Context<Self>) {
        let client = self.client.clone();
        self.presence_write("clear the status message", async move { client.publish_note("", None).await }, cx);
    }

    /// 1 = Office, 2 = Remote, 0 = clear; set ones lapse at the end of the day.
    fn set_my_work_location(&mut self, location: u8, cx: &mut Context<Self>) {
        let client = self.client.clone();
        let expires = (location != 0).then(|| end_of_local_day().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
        self.presence_write("set the work location", async move { client.set_work_location(location, expires.as_deref()).await }, cx);
    }

    fn sign_out(&mut self, cx: &mut Context<Self>) {
        match crate::auth::Session::delete() {
            Ok(()) => cx.quit(),
            Err(e) => {
                self.status = Some(format!("Couldn't sign out: {e}"));
                cx.notify();
            }
        }
    }

    pub(super) fn open_presence_menu(&mut self, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        self.presence_menu = Some(pos);
        self.presence_submenu = None;
        self.status_editing = false;
        self.refresh_presence(cx);
        cx.notify();
    }

    /// The avatar menu, laid out like the official client's: who and how,
    /// then a status row and a work-location row whose submenus open beside
    /// them on hover, the status message, and Sign out.
    fn render_presence_menu(&self, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let presence = self.my_presence.clone().unwrap_or_default();
        let availability = presence.availability.clone();
        let note = presence.note.as_ref().map(|n| html_to_text(&n.message).trim().to_string()).unwrap_or_default();
        let location = presence.work_location.as_ref().and_then(|w| w.location.clone());
        let row = move |id: &'static str, label: &str| {
            h_flex()
                .id(id)
                .gap(px(8.))
                .items_center()
                .px(px(10.))
                .py(px(5.))
                .rounded(px(6.))
                .text_size(px(13.))
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .active(|d| d.opacity(0.65))
                .child(label.to_string())
        };
        let panel = |menu: gpui::Div| {
            menu.bg(t.raised)
                .rounded(px(10.))
                .border_1()
                .border_color(t.border_strong)
                .occlude()
                .on_mouse_move(cx.listener(|_, _, _, cx| cx.notify()))
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        };
        // Hovering a plain row puts any submenu away; hovering a submenu's
        // row brings that one out.
        let close_sub = || {
            cx.listener(|this, hovered: &bool, _, cx| {
                if *hovered && this.presence_submenu.is_some() {
                    this.presence_submenu = None;
                    cx.notify();
                }
            })
        };
        let open_sub = |which: PresenceSub| {
            cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered && this.presence_submenu != Some(which) {
                    this.presence_submenu = Some(which);
                    cx.notify();
                }
            })
        };
        let toggle_sub = |which: PresenceSub| {
            cx.listener(move |this, _, _, cx| {
                this.presence_submenu = if this.presence_submenu == Some(which) { None } else { Some(which) };
                cx.notify();
            })
        };
        let chevron = || icon("chevron-right", 13., t.text_tertiary);

        let mut menu = v_flex().p(px(4.)).gap(px(1.)).w(px(260.));
        // Header: who and how.
        menu = menu.child(
            h_flex()
                .gap(px(10.))
                .items_center()
                .px(px(10.))
                .py(px(8.))
                .child(self.look().avatar_el(&self.shown_name(&self.my_name), &self.my_id, Some(&self.my_id), 36.))
                .child(
                    v_flex()
                        .min_w_0()
                        .child(div().map(|d| self.name_clip(d)).text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child(self.name_el(&self.my_name)))
                        .child(div().text_size(px(12.)).text_color(t.text_secondary).child(if note.is_empty() { "No status message".to_string() } else { note.clone() })),
                ),
        );
        menu = menu.child(div().h(px(1.)).my(px(3.)).bg(t.border));
        // Status: the current one, submenu to change it.
        let status_open = self.presence_submenu == Some(PresenceSub::Status);
        menu = menu.child(
            row("presence-status", availability_label(availability.as_deref()))
                .relative()
                .when(status_open, |d| d.bg(hover_bg))
                .child(div().flex_1())
                .child(div().size(px(8.)).rounded_full().bg(presence_color(availability.as_deref(), &t)))
                .child(chevron())
                .child(zone_recorder(&self.status_row_zone))
                .on_hover(open_sub(PresenceSub::Status))
                .on_mouse_down(gpui::MouseButton::Left, toggle_sub(PresenceSub::Status)),
        );
        // Status message.
        if self.status_editing {
            menu = menu.child(
                div()
                    .px(px(10.))
                    .py(px(4.))
                    .child(Input::new(&self.status_input))
                    .child(div().pt(px(2.)).text_size(px(11.)).text_color(t.text_ghost).child("Enter saves · Esc cancels")),
            );
        } else {
            let note_for_edit = note.clone();
            menu = menu.child(
                row("presence-note", if note.is_empty() { "Set status message" } else { "Edit status message" })
                    .on_hover(close_sub())
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.status_editing = true;
                            this.presence_submenu = None;
                            this.pending_prefill_status = Some(note_for_edit.clone());
                            cx.notify();
                        }),
                    ),
            );
            if !note.is_empty() {
                menu = menu.child(row("presence-note-clear", "Clear status message").on_hover(close_sub()).on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _, _, cx| this.clear_status_message(cx)),
                ));
            }
        }
        // Work location: the current one, submenu to change it.
        let location_open = self.presence_submenu == Some(PresenceSub::Location);
        menu = menu.child(
            row("presence-location", "Work location")
                .relative()
                .when(location_open, |d| d.bg(hover_bg))
                .child(div().flex_1())
                .child(div().text_color(t.text_secondary).child(location.clone().unwrap_or_else(|| "Not set".into())))
                .child(chevron())
                .child(zone_recorder(&self.location_row_zone))
                .on_hover(open_sub(PresenceSub::Location))
                .on_mouse_down(gpui::MouseButton::Left, toggle_sub(PresenceSub::Location)),
        );
        menu = menu.child(div().h(px(1.)).my(px(3.)).bg(t.border));
        menu = menu.child(row("presence-sign-out", "Sign out").text_color(t.danger).on_hover(close_sub()).on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(|this, _, _, cx| this.sign_out(cx)),
        ));

        // The submenu beside its row (the row's bounds come from the frame
        // that opened it).
        let submenu = match self.presence_submenu {
            Some(PresenceSub::Status) => self.status_row_zone.get().map(|bounds| {
                let mut sub = v_flex().p(px(4.)).gap(px(1.)).w(px(220.));
                for (key, label) in AVAILABILITIES {
                    let current = availability.as_deref() == Some(key);
                    sub = sub.child(
                        row("presence-choice", label)
                            .child(div().flex_1())
                            .when(current, |d| d.child(icon("check", 13., t.accent)))
                            .child(div().size(px(8.)).rounded_full().bg(presence_color(Some(key), &t)))
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(move |this, _, _, cx| this.set_my_availability(key, PresenceDuration::UntilReset, cx)),
                            ),
                    );
                }
                // "Duration" opens the dialog with the current status drafted.
                let drafted = AVAILABILITIES
                    .iter()
                    .find(|(key, _)| availability.as_deref() == Some(key))
                    .map(|(key, _)| *key)
                    .unwrap_or("Busy");
                sub = sub
                    .child(div().h(px(1.)).my(px(3.)).bg(t.border))
                    .child(row("presence-duration", "Duration").on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.presence_menu = None;
                            this.presence_submenu = None;
                            this.duration_dialog =
                                Some(DurationDraft { availability: drafted, reset_after: PresenceDuration::Minutes(30) });
                            cx.notify();
                        }),
                    ))
                    .child(row("presence-reset", "Reset status").on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _, _, cx| this.reset_my_availability(cx)),
                    ));
                (bounds, sub)
            }),
            Some(PresenceSub::Location) => self.location_row_zone.get().map(|bounds| {
                let loc = location.as_deref();
                let mut sub = v_flex().p(px(4.)).gap(px(1.)).w(px(160.));
                for (code, label, on) in [(1u8, "Office", loc == Some("Office")), (2u8, "Remote", loc == Some("Remote"))] {
                    sub = sub.child(
                        row("presence-location-choice", label)
                            .child(div().flex_1())
                            .when(on, |d| d.child(icon("check", 13., t.accent)))
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(move |this, _, _, cx| this.set_my_work_location(code, cx)),
                            ),
                    );
                }
                if loc.is_some() {
                    sub = sub.child(div().h(px(1.)).my(px(3.)).bg(t.border)).child(
                        row("presence-location-clear", "Clear work location").on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(move |this, _, _, cx| this.set_my_work_location(0, cx)),
                        ),
                    );
                }
                (bounds, sub)
            }),
            None => None,
        }
        .map(|(bounds, sub)| {
            gpui::deferred(
                gpui::anchored()
                    .position(gpui::point(bounds.right() - px(2.), bounds.top() - px(5.)))
                    .snap_to_window_with_margin(gpui::Edges::all(px(8.)))
                    .child(super::motion::pop_in(SharedString::from(format!("presence-sub-in-{}", self.presence_submenu == Some(PresenceSub::Status))), panel(sub), -4., 0.)),
            )
            .with_priority(61)
        });

        div()
            .id("presence-menu-scrim")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.presence_menu = None;
                    this.presence_submenu = None;
                    this.status_editing = false;
                    cx.notify();
                }),
            )
            .child(
                gpui::deferred(
                    gpui::anchored()
                        .position(pos)
                        .anchor(gpui::Anchor::BottomLeft)
                        .snap_to_window_with_margin(gpui::Edges::all(px(8.)))
                        .child(super::motion::pop_in("presence-menu-in", panel(menu), 0., 4.)),
                )
                .with_priority(60),
            )
            .children(submenu)
    }

    /// The "Set status duration" dialog: a status and how long until it
    /// resets, applied together by Done.
    fn render_duration_dialog(&self, draft: DurationDraft, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let label = |text: &str| div().text_size(px(12.)).text_color(t.text_tertiary).child(text.to_string());
        let chip = move |label: &str, on: bool| {
            h_flex()
                .gap(px(6.))
                .items_center()
                .px(px(10.))
                .py(px(5.))
                .rounded(px(6.))
                .text_size(px(13.))
                .cursor_pointer()
                .border_1()
                .border_color(if on { t.accent } else { t.border })
                .when(on, |d| d.text_color(t.accent))
                .hover(move |d| d.bg(hover_bg))
                .child(label.to_string())
        };
        let mut statuses = h_flex().flex_wrap().gap(px(6.));
        for (key, name) in AVAILABILITIES {
            let on = draft.availability == key;
            statuses = statuses.child(
                chip(name, on)
                    .child(div().size(px(8.)).rounded_full().bg(presence_color(Some(key), &t)))
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            if let Some(d) = this.duration_dialog.as_mut() {
                                d.availability = key;
                                cx.notify();
                            }
                        }),
                    ),
            );
        }
        let mut durations = h_flex().flex_wrap().gap(px(6.));
        for choice in PresenceDuration::CHOICES {
            durations = durations.child(chip(choice.label(), draft.reset_after == choice).on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    if let Some(d) = this.duration_dialog.as_mut() {
                        d.reset_after = choice;
                        cx.notify();
                    }
                }),
            ));
        }
        let button = move |text: &str, primary: bool| {
            div()
                .px(px(14.))
                .py(px(6.))
                .rounded(px(6.))
                .text_size(px(13.))
                .cursor_pointer()
                .border_1()
                .border_color(if primary { t.accent } else { t.border })
                .when(primary, |d| d.bg(t.accent).text_color(gpui::white()))
                .when(!primary, |d| d.hover(move |d| d.bg(hover_bg)))
                .child(text.to_string())
        };
        super::motion::modal_in("duration-dialog-in", div()
            .id("duration-dialog")
            .absolute()
            .inset_0()
            .occlude()
            .bg(gpui::black().opacity(0.45))
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _, _, cx| {
                this.duration_dialog = None;
                cx.notify();
            }))
            .child(
                v_flex()
                    .w(px(440.))
                    .max_w_full()
                    .bg(t.raised)
                    .rounded(px(12.))
                    .border_1()
                    .border_color(t.border_strong)
                    .on_mouse_move(cx.listener(|_, _, _, cx| cx.notify()))
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .px(px(20.))
                            .pt(px(16.))
                            .pb(px(8.))
                            .text_size(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Set status duration"),
                    )
                    .child(v_flex().px(px(20.)).py(px(6.)).gap(px(6.)).child(label("Status")).child(statuses))
                    .child(v_flex().px(px(20.)).py(px(6.)).gap(px(6.)).child(label("Reset status after")).child(durations))
                    .child(
                        h_flex()
                            .justify_end()
                            .gap(px(8.))
                            .px(px(20.))
                            .pt(px(12.))
                            .pb(px(16.))
                            .child(button("Cancel", false).on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.duration_dialog = None;
                                    cx.notify();
                                }),
                            ))
                            .child(button("Done", true).on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.set_my_availability(draft.availability, draft.reset_after, cx);
                                }),
                            )),
                    ),
            ))
    }

    // ---- Recent reactions, synced with the official client ----

    fn load_recent_reactions(&mut self, cx: &mut Context<Self>) {
        let client = self.client.clone();
        self.spawn_api(cx, async move { client.get_user_properties().await }, |this, result, cx| {
            if let Ok(props) = result {
                if let Some(list) = props.get("recentReactions").and_then(|r| r.as_str()) {
                    if let Ok(keys) = serde_json::from_str::<Vec<String>>(list) {
                        this.recent_reactions = keys;
                        cx.notify();
                    }
                }
            }
        });
    }

    /// A reaction was used: move it to the front of the recent list and
    /// tell the service (the official client shows the same list).
    fn note_recent_reaction(&mut self, key: &str, cx: &mut Context<Self>) {
        self.recent_reactions.retain(|k| k != key);
        self.recent_reactions.insert(0, key.to_string());
        self.recent_reactions.truncate(48);
        let keys = self.recent_reactions.clone();
        let client = self.client.clone();
        self.spawn_api(cx, async move { client.set_recent_reactions(&keys).await }, |_, result, _| {
            if let Err(e) = result {
                log::warn!("recent reactions not saved: {e:#}");
            }
        });
    }

    // ---- Conversation folders: pinning and the muted-chats folder ----

    fn refresh_folders(&mut self, cx: &mut Context<Self>) {
        let client = self.client.clone();
        self.spawn_api(cx, async move { client.get_folders().await }, |this, result, cx| match result {
            Ok(f) => {
                this.folders_state = Some(f);
                cx.notify();
            }
            Err(e) => log::warn!("folders: {e:#}"),
        });
    }

    /// The user's sections: the folders chats can be filed under (the ones
    /// they created, and the renameable Favorites one), in the sidebar's
    /// order (the folder service lists them differently). System folders
    /// (recent, muted, meetings, ...) aren't sections.
    fn sections(&self) -> Vec<(String, String)> {
        let Some(state) = self.folders_state.as_ref() else { return Vec::new() };
        let mut sections: Vec<(String, String)> = state
            .conversation_folders
            .iter()
            .filter(|f| matches!(f.folder_type.as_deref(), Some("UserCreated" | "Favorites")))
            .map(|f| (f.id.clone(), f.name.clone().unwrap_or_else(|| "Section".into())))
            .collect();
        let shown = |id: &str| self.folders.iter().position(|f| f.id == id).unwrap_or(usize::MAX);
        sections.sort_by_key(|(id, _)| shown(id));
        sections
    }

    /// The section a chat is filed under, if any.
    fn section_of(&self, conv_id: &str) -> Option<String> {
        self.sections().into_iter().map(|(id, _)| id).find(|id| self.folder_has(id, conv_id))
    }

    fn folder_has(&self, folder_id: &str, conv_id: &str) -> bool {
        self.folders_state
            .as_ref()
            .and_then(|s| s.conversation_folders.iter().find(|f| f.id == folder_id))
            .is_some_and(|f| f.conversation_folder_items.iter().any(|i| i.conversation_id == conv_id))
    }

    fn is_muted(&self, conv_id: &str) -> bool {
        self.find_chat(conv_id).is_some_and(|c| c.muted)
    }

    fn set_chat_muted(&mut self, id: &str, muted: bool) {
        for c in self
            .folders
            .iter_mut()
            .flat_map(|f| f.chats.iter_mut())
            .chain(self.recent.iter_mut())
            .chain(self.teams.iter_mut().flat_map(|t| t.channels.iter_mut()))
        {
            if c.id == id {
                c.muted = muted;
            }
        }
    }

    /// File a chat under a section (taking it out of the one it's in), or
    /// under none; then refresh the sidebar from a full `/updates` (deltas
    /// don't carry the folder tree).
    fn move_to_section(&mut self, conv_id: &str, target: Option<String>, cx: &mut Context<Self>) {
        let Some(state) = self.folders_state.as_ref() else {
            self.status = Some("Sections haven't loaded yet; try again in a moment.".into());
            cx.notify();
            return;
        };
        let current = self.section_of(conv_id);
        if current == target {
            return;
        }
        let version = state.folder_hierarchy_version;
        let mut actions = Vec::new();
        // As the official client does: into the new section at its top,
        // then out of the old one.
        if let Some(to) = target {
            actions.push(serde_json::json!({ "action": "AddItem", "folderId": to, "itemId": conv_id, "itemIndex": 0 }));
        }
        if let Some(from) = current {
            actions.push(serde_json::json!({ "action": "RemoveItem", "folderId": from, "itemId": conv_id }));
        }
        self.run_folder_actions(version, actions, cx);
    }

    /// Open the "New section" dialog for a chat.
    fn open_new_section_dialog(&mut self, conv_id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_menu = None;
        self.section_name_input.update(cx, |state, cx| state.set_value("", window, cx));
        self.new_section_dialog = Some(conv_id);
        self.new_section_focus_pending = true;
        cx.notify();
    }

    /// Create the section named in the dialog with its chat inside (taken
    /// out of the section it was in, if any).
    fn create_section(&mut self, cx: &mut Context<Self>) {
        let Some(conv_id) = self.new_section_dialog.clone() else { return };
        let name = self.section_name_input.read(cx).value().trim().to_string();
        if name.is_empty() {
            self.status = Some("Give the section a name first.".into());
            cx.notify();
            return;
        }
        let Some(state) = self.folders_state.as_ref() else {
            self.status = Some("Sections haven't loaded yet; try again in a moment.".into());
            cx.notify();
            return;
        };
        let version = state.folder_hierarchy_version;
        let previous = self.section_of(&conv_id);
        self.new_section_dialog = None;
        cx.notify();
        let client = self.client.clone();
        let conv = conv_id.clone();
        self.spawn_api(cx, async move { client.create_folder(version, &name, &conv).await }, move |this, result, cx| match result {
            Ok(f) => {
                let version = f.folder_hierarchy_version;
                match this.folders_state.as_mut() {
                    Some(state) => state.merge(f),
                    None => this.folders_state = Some(f),
                }
                match previous {
                    Some(from) => this.run_folder_actions(
                        version,
                        vec![serde_json::json!({ "action": "RemoveItem", "folderId": from, "itemId": conv_id })],
                        cx,
                    ),
                    None => {
                        this.updates_sync_token = None;
                        this.load_updates(true, cx);
                    }
                }
            }
            Err(e) => {
                this.status = Some(format!("Couldn't create the section: {e}"));
                cx.notify();
            }
        });
    }

    /// The "New section" dialog: a name, Cancel, Create.
    fn render_new_section_dialog(&self, conv_id: String, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let chat_title = self.find_chat(&conv_id).map(|c| c.title.clone()).unwrap_or_default();
        let button = move |text: &str, primary: bool| {
            div()
                .px(px(14.))
                .py(px(6.))
                .rounded(px(6.))
                .text_size(px(13.))
                .cursor_pointer()
                .border_1()
                .border_color(if primary { t.accent } else { t.border })
                .when(primary, |d| d.bg(t.accent).text_color(gpui::white()))
                .when(!primary, |d| d.hover(move |d| d.bg(hover_bg)))
                .child(text.to_string())
        };
        super::motion::modal_in("new-section-dialog-in", div()
            .id("new-section-dialog")
            .absolute()
            .inset_0()
            .occlude()
            .bg(gpui::black().opacity(0.45))
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _, _, cx| {
                this.new_section_dialog = None;
                cx.notify();
            }))
            .child(
                v_flex()
                    .w(px(400.))
                    .max_w_full()
                    .bg(t.raised)
                    .rounded(px(12.))
                    .border_1()
                    .border_color(t.border_strong)
                    .on_mouse_move(cx.listener(|_, _, _, cx| cx.notify()))
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(div().px(px(20.)).pt(px(16.)).pb(px(4.)).text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child("New section"))
                    .child(
                        div()
                            .px(px(20.))
                            .pb(px(10.))
                            .text_size(px(12.))
                            .text_color(t.text_tertiary)
                            .child(self.text_with_names(&format!("{chat_title} will be the first chat in it."))),
                    )
                    .child(
                        div()
                            .mx(px(20.))
                            .px(px(10.))
                            .py(px(4.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(t.border)
                            .bg(t.canvas)
                            .child(Input::new(&self.section_name_input).appearance(false)),
                    )
                    .child(
                        h_flex()
                            .justify_end()
                            .gap(px(8.))
                            .px(px(20.))
                            .pt(px(14.))
                            .pb(px(16.))
                            .child(button("Cancel", false).on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.new_section_dialog = None;
                                    cx.notify();
                                }),
                            ))
                            .child(button("Create", true).on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _, _, cx| this.create_section(cx)),
                            )),
                    ),
            ))
    }

    fn run_folder_actions(&mut self, version: u64, actions: Vec<serde_json::Value>, cx: &mut Context<Self>) {
        let client = self.client.clone();
        self.spawn_api(cx, async move { client.folder_actions(version, actions).await }, |this, result, cx| match result {
            Ok(f) => {
                // The response carries only the folders the actions touched.
                match this.folders_state.as_mut() {
                    Some(state) => state.merge(f),
                    None => this.folders_state = Some(f),
                }
                this.updates_sync_token = None;
                this.load_updates(true, cx);
            }
            Err(e) => {
                this.status = Some(format!("Couldn't update folders: {e}"));
                cx.notify();
            }
        });
    }

    fn mark_chat_unread(&mut self, conv_id: &str, cx: &mut Context<Self>) {
        self.set_chat_unread(conv_id, true);
        if self.selected.as_deref() == Some(conv_id) {
            // Reading it here would flip it straight back.
            self.read_sent = None;
        }
        cx.notify();
        let client = self.client.clone();
        let id = conv_id.to_string();
        self.spawn_api(cx, async move { client.mark_unread(&id).await }, |this, result, cx| {
            if let Err(e) = result {
                this.status = Some(format!("Couldn't mark unread: {e}"));
                cx.notify();
            }
        });
    }

    fn toggle_chat_mute(&mut self, conv_id: &str, cx: &mut Context<Self>) {
        let muted = !self.is_muted(conv_id);
        self.set_chat_muted(conv_id, muted);
        cx.notify();
        let client = self.client.clone();
        let id = conv_id.to_string();
        let id_back = id.clone();
        self.spawn_api(cx, async move { client.set_muted(&id, muted).await }, move |this, result, cx| match result {
            Ok(()) => this.load_updates(true, cx),
            Err(e) => {
                this.set_chat_muted(&id_back, !muted);
                this.status = Some(format!("Couldn't change mute: {e}"));
                cx.notify();
            }
        });
    }

    fn hide_chat(&mut self, conv_id: &str, cx: &mut Context<Self>) {
        let client = self.client.clone();
        let id = conv_id.to_string();
        self.spawn_api(cx, async move { client.hide_chat(&id).await }, |this, result, cx| match result {
            Ok(()) => {
                this.updates_sync_token = None;
                this.load_updates(true, cx);
            }
            Err(e) => {
                this.status = Some(format!("Couldn't hide chat: {e}"));
                cx.notify();
            }
        });
    }

    /// The sidebar chat's right-click menu, themed like the message menus.
    /// Sections sit behind "Move to section", a submenu that opens beside
    /// the row on hover and closes when another row is hovered.
    fn render_sidebar_menu(&self, m: SidebarMenu, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let pos = m.pos;
        let row = move |id: &'static str, label: &str| {
            div()
                .id(id)
                .px(px(10.))
                .py(px(5.))
                .rounded(px(6.))
                .text_size(px(13.))
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .active(|d| d.opacity(0.65))
                .child(label.to_string())
        };
        // Hovering any plain row puts the submenu away.
        let close_sections = || {
            cx.listener(|this, hovered: &bool, _, cx| {
                if let Some(m) = this.sidebar_menu.as_mut() {
                    if *hovered && m.sections_open {
                        m.sections_open = false;
                        cx.notify();
                    }
                }
            })
        };
        let mut menu = v_flex().p(px(4.)).gap(px(1.)).min_w(px(170.));
        let sections = self.sections();
        if !sections.is_empty() {
            menu = menu.child(
                row("sidebar-menu-sections", "Move to section")
                    .relative()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.))
                    .when(m.sections_open, |d| d.bg(hover_bg))
                    .child(icon("chevron-right", 13., t.text_tertiary))
                    .child(zone_recorder(&self.section_row_zone))
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        if let Some(m) = this.sidebar_menu.as_mut() {
                            if *hovered && !m.sections_open {
                                m.sections_open = true;
                                cx.notify();
                            }
                        }
                    }))
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            if let Some(m) = this.sidebar_menu.as_mut() {
                                m.sections_open = !m.sections_open;
                                cx.notify();
                            }
                        }),
                    ),
            );
        }
        {
            let id = m.id.clone();
            let unread = m.unread;
            menu = menu.child(
                row("sidebar-menu-read", if unread { "Mark as read" } else { "Mark as unread" })
                    .on_hover(close_sections())
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.sidebar_menu = None;
                            if unread {
                                this.mark_chat_read(&id, cx);
                            } else {
                                this.mark_chat_unread(&id, cx);
                            }
                        }),
                    ),
            );
        }
        {
            let id = m.id.clone();
            menu = menu.child(
                row("sidebar-menu-mute", if m.muted { "Unmute" } else { "Mute" })
                    .on_hover(close_sections())
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.sidebar_menu = None;
                            this.toggle_chat_mute(&id, cx);
                        }),
                    ),
            );
        }
        menu = menu.child(div().h(px(1.)).my(px(3.)).bg(t.border));
        {
            let id = m.id.clone();
            menu = menu.child(row("sidebar-menu-hide", "Hide").on_hover(close_sections()).on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.sidebar_menu = None;
                    this.hide_chat(&id, cx);
                }),
            ));
        }
        let panel = |menu: gpui::Div| {
            menu.bg(t.raised)
                .rounded(px(8.))
                .border_1()
                .border_color(t.border_strong)
                .occlude()
                .on_mouse_move(cx.listener(|_, _, _, cx| cx.notify()))
        };

        // The submenu, beside the row it hangs off (its bounds come from the
        // frame that opened it).
        let submenu = (m.sections_open && !sections.is_empty())
            .then(|| self.section_row_zone.get())
            .flatten()
            .map(|row_bounds| {
                let mut sub = v_flex().p(px(4.)).gap(px(1.)).min_w(px(150.));
                for (sid, name) in sections {
                    let on = m.section.as_deref() == Some(sid.as_str());
                    let id = m.id.clone();
                    sub = sub.child(
                        div()
                            .px(px(10.))
                            .py(px(5.))
                            .rounded(px(6.))
                            .text_size(px(13.))
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover_bg))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(12.))
                            .child(name)
                            .when(on, |d| d.child(icon("check", 13., t.accent)))
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.sidebar_menu = None;
                                    this.move_to_section(&id, Some(sid.clone()), cx);
                                }),
                            ),
                    );
                }
                sub = sub.child(div().h(px(1.)).my(px(3.)).bg(t.border)).child(
                    div()
                        .px(px(10.))
                        .py(px(5.))
                        .rounded(px(6.))
                        .text_size(px(13.))
                        .cursor_pointer()
                        .hover(move |d| d.bg(hover_bg))
                        .child("New section…")
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener({
                                let id = m.id.clone();
                                move |this, _, window, cx| this.open_new_section_dialog(id.clone(), window, cx)
                            }),
                        ),
                );
                if m.section.is_some() {
                    let id = m.id.clone();
                    sub = sub.child(
                        div()
                            .px(px(10.))
                            .py(px(5.))
                            .rounded(px(6.))
                            .text_size(px(13.))
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover_bg))
                            .child("Remove from section")
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.sidebar_menu = None;
                                    this.move_to_section(&id, None, cx);
                                }),
                            ),
                    );
                }
                gpui::deferred(
                    gpui::anchored()
                        .position(gpui::point(row_bounds.right() - px(2.), row_bounds.top() - px(5.)))
                        .snap_to_window_with_margin(gpui::Edges::all(px(8.)))
                        .child(super::motion::pop_in("section-submenu-in", panel(sub), -4., 0.)),
                )
                .with_priority(61)
            });

        div()
            .id("sidebar-menu-scrim")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.sidebar_menu = None;
                    cx.notify();
                }),
            )
            .child(
                gpui::deferred(
                    gpui::anchored()
                        .position(pos)
                        .snap_to_window_with_margin(gpui::Edges::all(px(8.)))
                        .child(super::motion::pop_in("sidebar-menu-in", panel(menu), 0., -4.)),
                )
                .with_priority(60),
            )
            .children(submenu)
    }

    fn open_image_menu(&mut self, oid: String, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        self.reaction_picker = None;
        self.msg_menu = None;
        self.image_menu = Some((oid, pos));
        cx.notify();
    }

    /// Copy a message image at full resolution: right away when that
    /// rendition is here (or known not to exist), else once it arrives.
    fn copy_image(&mut self, oid: String, cx: &mut Context<Self>) {
        if let Some(full) = self.msg_images_full.get(&oid) {
            cx.write_to_clipboard(gpui::ClipboardItem::new_image(full));
            self.status = Some("Image copied".into());
        } else if self.msg_images_no_full.contains(&oid) {
            if let Some(inline) = self.msg_images.get(&oid) {
                cx.write_to_clipboard(gpui::ClipboardItem::new_image(inline));
                self.status = Some("Image copied".into());
            }
        } else {
            self.copy_image_pending = Some(oid.clone());
            self.status = Some("Fetching the full-size image…".into());
            self.fetch_message_image_fullsize(oid.clone(), cx);
            // A disk hit loads synchronously, with no completion to finish it.
            if self.msg_images_full.contains_key(&oid) {
                self.finish_pending_copy(&oid, true, cx);
            }
        }
        cx.notify();
    }

    /// The full-size fetch for `oid` is over (`have_full` when it arrived):
    /// finish a pending copy with the best rendition there is.
    fn finish_pending_copy(&mut self, oid: &str, have_full: bool, cx: &mut Context<Self>) {
        if self.copy_image_pending.as_deref() != Some(oid) {
            return;
        }
        self.copy_image_pending = None;
        let image = if have_full { self.msg_images_full.get(oid) } else { self.msg_images.get(oid) };
        if let Some(image) = image {
            cx.write_to_clipboard(gpui::ClipboardItem::new_image(image));
            self.status = Some(if have_full {
                "Image copied".into()
            } else {
                "Image copied at preview size; there is no full-size rendition".into()
            });
        } else {
            self.status = Some("Couldn't copy the image: it isn't loaded".into());
        }
        cx.notify();
    }

    fn render_image_menu(&self, oid: String, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let close = |this: &mut Self, cx: &mut Context<Self>| {
            this.image_menu = None;
            cx.notify();
        };
        let menu = v_flex().p(px(4.)).gap(px(1.)).min_w(px(150.)).child(
            div()
                .id("image-menu-copy")
                .px(px(10.))
                .py(px(5.))
                .rounded(px(6.))
                .text_size(px(13.))
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .active(|d| d.opacity(0.65))
                .child("Copy image")
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.image_menu = None;
                        this.copy_image(oid.clone(), cx);
                    }),
                ),
        );
        div()
            .id("image-menu-scrim")
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, cx.listener(move |this, _, _, cx| close(this, cx)))
            .on_mouse_down(gpui::MouseButton::Right, cx.listener(move |this, _, _, cx| close(this, cx)))
            .child(
                gpui::deferred(
                    gpui::anchored()
                        .position(pos)
                        .snap_to_window_with_margin(gpui::Edges::all(px(8.)))
                        .child(super::motion::pop_in(
                            "image-menu-in",
                            menu.bg(t.raised)
                                .rounded(px(8.))
                                .border_1()
                                .border_color(t.border_strong)
                                .occlude()
                                .on_mouse_move(cx.listener(|_, _, _, cx| cx.notify())),
                            0.,
                            -4.,
                        )),
                )
                .with_priority(60),
            )
    }

    fn open_msg_menu(&mut self, loc: MsgLoc, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        self.reaction_picker = None;
        // The link under the pointer, if the click was on one (the renderer
        // reports it with its text's bounds; a mention is not a link).
        self.menu_link = gpui_component::text::link_under_pointer()
            .filter(|(bounds, url)| bounds.contains(&pos) && !url.starts_with("mention:"))
            .map(|(_, url)| url.to_string());
        self.msg_menu = Some((loc, pos));
        cx.notify();
    }

    /// Fetch artwork for reaction keys with no bundled image: Fluent ones
    /// from the CDN (a static 40 px frame, drawn at badge size), custom
    /// emoji from their AMS document; both cached on disk.
    fn fetch_reaction_art(&mut self, cx: &mut Context<Self>) {
        let keys: Vec<String> = self
            .messages
            .iter()
            .flat_map(|m| m.reactions.iter().map(|(k, ..)| k.clone()))
            .chain(REACTION_SET.iter().map(|(k, _)| k.to_string()))
            .chain(self.recent_reactions.iter().take(PICKER_COLS * 2).cloned())
            .chain(self.custom_emoji.iter().map(|e| e.id.clone()))
            .filter(|k| !self.reaction_images.contains_key(k))
            .collect();
        for key in keys {
            if !self.reaction_art_requested.insert(key.clone()) {
                continue;
            }
            let cache_key = format!("reaction-{key}");
            if let Some(bytes) = store::load_image(&cache_key) {
                self.reaction_images.insert(key, image_from_bytes(bytes));
                continue;
            }
            let client = self.client.clone();
            let fetch_key = key.clone();
            self.spawn_api(
                cx,
                async move {
                    match fetch_key.split_once(';') {
                        Some((_, document_id)) => client
                            .fetch_custom_emoji_image(document_id)
                            .await?
                            .ok_or_else(|| anyhow::anyhow!("no artwork for custom emoji {fetch_key}")),
                        None => client.fetch_public(&emoticon_art_url(&fetch_key)).await,
                    }
                },
                move |this, result, cx| match result {
                    Ok(bytes) => {
                        store::save_image(&cache_key, &bytes);
                        this.reaction_images.insert(key.clone(), image_from_bytes(bytes));
                        cx.notify();
                    }
                    Err(e) => log::warn!("reaction art for {key} not loaded: {e:#}"),
                },
            );
        }
    }

    /// The emoji the picker offers: the Fluent catalog from the cache, then
    /// refreshed weekly; the tenant's custom emoji likewise, refreshed every
    /// start (they come and go).
    fn load_emoji_catalog(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = store::load::<EmojiCatalog>("emoji-catalog.json") {
            self.set_emoji_catalog(c);
        }
        if let Some(c) = store::load::<EmojiCatalog>("custom-emoji.json") {
            self.set_custom_emoji(c, cx);
        }
        let fresh = store::age("emoji-catalog.json").is_some_and(|a| a < Duration::from_secs(7 * 86_400));
        if !fresh || self.emoji_catalog.is_empty() {
            let client = self.client.clone();
            self.spawn_api(cx, async move { client.emoji_catalog().await }, |this, result, cx| match result {
                Ok(c) => {
                    store::save("emoji-catalog.json", &c);
                    this.set_emoji_catalog(c);
                    cx.notify();
                }
                Err(e) => log::warn!("emoji catalog not loaded: {e:#}"),
            });
        }
        let client = self.client.clone();
        self.spawn_api(cx, async move { client.custom_emoji().await }, |this, result, cx| match result {
            Ok(c) => {
                store::save("custom-emoji.json", &c);
                this.set_custom_emoji(c, cx);
                cx.notify();
            }
            Err(e) => log::warn!("custom emoji not loaded: {e:#}"),
        });
    }

    fn set_emoji_catalog(&mut self, catalog: EmojiCatalog) {
        self.emoji_unicode = catalog
            .categories
            .iter()
            .flat_map(|c| c.emoticons.iter())
            .filter_map(|e| e.unicode.clone().map(|u| (e.id.clone(), u)))
            .collect();
        self.emoji_by_unicode = self.emoji_unicode.iter().map(|(k, u)| (u.clone(), k.clone())).collect();
        self.emoji_by_unicode.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.0.cmp(&b.0)));
        self.emoji_catalog = catalog.categories;
    }

    fn set_custom_emoji(&mut self, catalog: EmojiCatalog, cx: &mut Context<Self>) {
        self.custom_emoji = catalog
            .categories
            .into_iter()
            .flat_map(|c| c.emoticons)
            .filter(|e| !e.is_deleted)
            .collect();
        self.fetch_reaction_art(cx);
    }

    /// See [`reaction_face`].
    fn reaction_face(&self, key: &str, size: f32) -> AnyElement {
        reaction_face(&self.reaction_images, &self.emoji_unicode, key, size)
    }

    fn open_reaction_picker(&mut self, msg_id: String, pos: gpui::Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.msg_menu = None;
        self.emoji_search.update(cx, |state, cx| state.set_value("", window, cx));
        self.emoji_query.clear();
        self.emoji_focus_pending = true;
        self.reaction_picker = Some((msg_id, pos));
        cx.notify();
    }

    /// Enter in the picker's search: react with the first match.
    fn pick_first_emoji(&mut self, cx: &mut Context<Self>) {
        let Some((msg_id, _)) = self.reaction_picker.clone() else { return };
        let mine = self.my_reactions(&msg_id);
        let first = self.emoji_picker_rows(&mine, msg_id == COMPOSER_PICKER).into_iter().find_map(|row| match row {
            PickerRow::Cells(cells) => cells.into_iter().next(),
            PickerRow::Header(_) => None,
        });
        if let Some(cell) = first {
            self.reaction_picker = None;
            if msg_id == COMPOSER_PICKER {
                self.insert_emoji_into_composer(&cell.key, cx);
            } else {
                self.toggle_reaction(&msg_id, &cell.key, !cell.on, cx);
            }
        }
    }

    /// The keys of the reactions I have on a message.
    fn my_reactions(&self, msg_id: &str) -> Vec<String> {
        self.messages
            .iter()
            .find(|m| m.id == msg_id)
            .map(|m| m.reactions.iter().filter(|(_, _, mine)| *mine).map(|(k, ..)| k.clone()).collect())
            .unwrap_or_default()
    }

    /// The picker's rows: section headers and rows of cells. Without a
    /// query, the sections are recent, the tenant's custom emoji, and the
    /// catalog's categories; with one, whatever matches by name, shortcut
    /// or keyword. Before the catalog has loaded, the built-in set.
    fn emoji_picker_rows(&self, mine: &[String], for_composer: bool) -> Vec<PickerRow> {
        let cell = |key: &str| PickerCell {
            key: key.to_string(),
            on: mine.iter().any(|k| k == key),
            art: if key.contains(';') {
                match self.reaction_images.get(key) {
                    Some(img) => PickerArt::Image(img.clone()),
                    None => PickerArt::Pending,
                }
            } else {
                PickerArt::Cdn(emoticon_art_url(key))
            },
        };
        let q = self.emoji_query.trim().to_lowercase();
        let mut sections: Vec<(String, Vec<PickerCell>)> = Vec::new();
        // Custom emoji are pictures, not characters: they can react to a
        // message but can't be typed into one.
        let usable = |key: &str| !for_composer || !key.contains(';');
        if q.is_empty() {
            let recent: Vec<PickerCell> =
                self.recent_reactions.iter().filter(|k| usable(k)).take(PICKER_COLS * 2).map(|k| cell(k)).collect();
            if !recent.is_empty() {
                sections.push(("Recent".into(), recent));
            }
            if !self.custom_emoji.is_empty() && !for_composer {
                sections.push(("Custom emoji".into(), self.custom_emoji.iter().map(|e| cell(&e.id)).collect()));
            }
            if self.emoji_catalog.is_empty() {
                sections.push(("Reactions".into(), REACTION_SET.iter().map(|(k, _)| cell(k)).collect()));
            }
            for c in &self.emoji_catalog {
                sections.push((c.title.clone(), c.emoticons.iter().map(|e| cell(&e.id)).collect()));
            }
        } else {
            let matches = |e: &Emoticon| {
                e.id.to_lowercase().contains(&q)
                    || e.description.to_lowercase().contains(&q)
                    || e.shortcuts.iter().any(|s| s.to_lowercase().contains(&q))
                    || e.keywords.iter().any(|k| k.to_lowercase().contains(&q))
            };
            let found: Vec<PickerCell> = self
                .custom_emoji
                .iter()
                .filter(|_| !for_composer)
                .chain(self.emoji_catalog.iter().flat_map(|c| c.emoticons.iter()))
                .filter(|e| matches(e))
                .take(PICKER_COLS * 12)
                .map(|e| cell(&e.id))
                .collect();
            let title = if found.is_empty() { "No matches" } else { "Results" };
            sections.push((title.into(), found));
        }
        let mut rows = Vec::new();
        for (title, cells) in sections {
            rows.push(PickerRow::Header(title));
            for chunk in cells.chunks(PICKER_COLS) {
                rows.push(PickerRow::Cells(chunk.to_vec()));
            }
        }
        rows
    }

    /// The three reactions the hover bar offers: the official client's
    /// recent list, topped up from local usage.
    fn top_reactions(&self) -> Vec<String> {
        let mut keys: Vec<String> = self.recent_reactions.iter().take(3).cloned().collect();
        let mut fallback: Vec<&'static str> = REACTION_SET.iter().map(|(k, _)| *k).collect();
        fallback.sort_by_key(|k| std::cmp::Reverse(self.reaction_usage.get(*k).copied().unwrap_or(0)));
        for k in fallback {
            if keys.len() >= 3 {
                break;
            }
            if !keys.iter().any(|x| x == k) {
                keys.push(k.to_string());
            }
        }
        keys
    }

    /// Discord's "reactor": top reactions, any-emoji picker, edit or reply,
    /// forward, and the overflow menu, floated over the hovered message.
    fn render_msg_toolbar(&self, loc: MsgLoc, cx: &mut Context<Self>) -> AnyElement {
        let Some(msg) = self.msg_at(&loc) else { return div().into_any_element() };
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let msg_id = msg.id.clone();
        let from_me = msg.from_me;
        let in_thread = matches!(loc, MsgLoc::Thread { .. });
        let key = loc.key();
        // The bar hangs off the bubble's right edge, like the official
        // client's, unless the bubble is narrower than the bar: an incoming
        // "ok" near the left would push it out of the transcript. Then it
        // hangs off the left edge instead. Width from the button count.
        let buttons = self.top_reactions().len() + 3 + usize::from(from_me);
        let bar_w = buttons as f32 * 26. + (buttons.saturating_sub(1)) as f32 * 1. + 8.;
        let bubble_w = self.msg_hover.anchor_zone.get().map(|b| f32::from(b.size.width)).unwrap_or(f32::MAX);
        let from_right = from_me || bubble_w >= bar_w;
        // Feedback on press, not release: a pressed button dims at once.
        let btn_key = key.clone();
        let btn = move |id: &'static str| {
            div()
                .id(SharedString::from(format!("{id}-{btn_key}")))
                .size(px(26.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .active(|d| d.opacity(0.65))
        };
        let mut bar = h_flex()
            .id(SharedString::from(format!("msg-bar-{key}")))
            .on_hover({
                let loc = loc.clone();
                cx.listener(move |this, h: &bool, _, cx| this.note_bar_hover(&loc, *h, cx))
            })
            .on_mouse_move({
                let loc_move = loc.clone();
                cx.listener(move |this, _, _, cx| {
                if !this.msg_hover.on_panel() || this.msg_hover.leaving() {
                    this.note_bar_hover(&loc_move, true, cx);
                }
                // Redraw so the button under the pointer lights up.
                cx.notify();
                })
            })
            .absolute()
            // Anchored to the bubble's wrapper (so incoming messages, whose
            // column starts with the sender line, get the same placement as
            // our own): mostly above the bubble (its own hover keeps it
            // alive out there), overlapping only its top 10 px.
            .top(px(-22.))
            .map(|d| if from_right { d.right(px(0.)) } else { d.left(px(0.)) })
            .gap(px(1.))
            .p(px(3.))
            .rounded(px(8.))
            .bg(t.raised)
            .border_1()
            .border_color(t.border_strong)
            .child(zone_recorder(&self.msg_hover.panel_zone));
        for key in self.top_reactions() {
            let mine = msg.reactions.iter().any(|(k, _, m)| *k == key && *m);
            let face = self.reaction_face(&key, 16.);
            bar = bar.child(
                btn("bar-1")
                    .when(mine, |d| d.bg(hover_bg))
                    .child(face)
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener({
                            let (msg_id, key) = (msg_id.clone(), key.clone());
                            move |this, _, _, cx| this.toggle_reaction(&msg_id, &key, !mine, cx)
                        }),
                    ),
            );
        }
        bar = bar.child(
            btn("bar-2").child(icon("smile-plus", 15., t.text_secondary)).on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener({
                    let msg_id = msg_id.clone();
                    move |this, e: &gpui::MouseDownEvent, window, cx| {
                        this.msg_menu = None;
                        this.open_reaction_picker(msg_id.clone(), e.position, window, cx);
                    }
                }),
            ),
        );
        bar = bar.child(div().w(px(1.)).h(px(16.)).my_auto().bg(t.border));
        bar = bar.child(btn("bar-4").child(icon("reply", 15., t.text_secondary)).on_mouse_down(
            gpui::MouseButton::Left,
            {
                let loc = loc.clone();
                cx.listener(move |this, _, _, cx| this.start_reply(loc.clone(), cx))
            },
        ));
        if !in_thread {
            bar = bar.child(btn("bar-5").child(icon("forward", 15., t.text_secondary)).on_mouse_down(
                gpui::MouseButton::Left,
                {
                    let loc = loc.clone();
                    cx.listener(move |this, _, _, cx| this.start_forward(loc.clone(), cx))
                },
            ));
        }
        if from_me {
            bar = bar.child(btn("bar-3").child(icon("pencil", 14., t.text_secondary)).on_mouse_down(
                gpui::MouseButton::Left,
                {
                    let loc = loc.clone();
                    cx.listener(move |this, _, _, cx| this.start_edit(loc.clone(), cx))
                },
            ));
        }
        bar = bar.child(btn("bar-6").child(icon("more-horizontal", 15., t.text_secondary)).on_mouse_down(
            gpui::MouseButton::Left,
            {
                let loc_more = loc.clone();
                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                this.reaction_picker = None;
                // Just below the bar, so the menu doesn't cover the bar it
                // came from (the bar stays pinned while the menu is open).
                this.msg_menu = Some((loc_more.clone(), e.position + gpui::point(px(0.), px(18.))));
                cx.notify();
            })
            },
        ));
        // Not deferred: it is the last child of the bubble's column, so it
        // paints over the bubble, and it stays inside the list's clip (a
        // deferred bar drew over the header when its bubble was scrolled
        // partly under it).
        bar.into_any_element()
    }

    /// The messages of `list` a window selection touches, as `(first,
    /// last)` indices: the selection's first and last lines matched against
    /// the messages' texts (only message bodies take part in a selection).
    fn selection_range_in(list: &[&MessageVm], selection: &str) -> Option<(usize, usize)> {
        let norm = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        let lines: Vec<String> = selection.lines().map(norm).filter(|l| !l.is_empty()).collect();
        let (first, last) = (lines.first()?, lines.last()?);
        let texts: Vec<String> = list.iter().map(|m| norm(&html_to_text(&m.html))).collect();
        let start = texts.iter().position(|t| t.contains(first.as_str()))?;
        let end = start + texts[start..].iter().position(|t| t.contains(last.as_str()))?;
        Some((start, end))
    }

    /// A selection spanning messages, rendered as a markdown transcript
    /// (name, time, reply/forward context, body with links and fences);
    /// `None` within a single message, where the plain text is less
    /// surprising. The open thread panel's messages are tried first, then
    /// the feed.
    fn selection_as_markdown(&self, selection: &str) -> Option<String> {
        let thread: Vec<&MessageVm> = self
            .open_thread
            .as_ref()
            .map(|root| {
                self.messages
                    .iter()
                    .filter(|m| &m.id == root)
                    .chain(self.channel_threads.get(root).into_iter().flatten())
                    .collect()
            })
            .unwrap_or_default();
        let feed: Vec<&MessageVm> = self.messages.iter().collect();
        for list in [&thread, &feed] {
            let Some((first, last)) = Self::selection_range_in(list, selection) else { continue };
            if first == last {
                return None;
            }
            let blocks: Vec<String> = list[first..=last].iter().map(|m| self.message_markdown(m)).collect();
            return Some(blocks.join("\n").trim_end().to_string());
        }
        None
    }

    /// One message's block of the copied markdown transcript.
    fn message_markdown(&self, m: &MessageVm) -> String {
        let mut out = String::new();
        let name = if m.from_me { self.my_name.clone() } else { m.sender.clone() };
        out.push_str(&format!("**{name}** · {}\n", m.time));
        if let Some(fwd) = &m.forwarded {
            let who = self.names.get(&fwd.sender_id).cloned().unwrap_or_else(|| "someone".into());
            let when = fwd.time.as_deref().map(short_time).unwrap_or_default();
            let when = if when.is_empty() { String::new() } else { format!(" · {when}") };
            out.push_str(&format!("> ↪ Forwarded from **{who}**{when}\n"));
        }
        if let Some(r) = &m.reply {
            let preview: String = r.preview.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(100).collect();
            out.push_str(&format!("> ↩ Replying to **{}**: {preview}\n", r.author));
        }
        match &m.recording {
            Some(card) => {
                let duration = card.duration.as_deref().map(|d| format!(" ({d})")).unwrap_or_default();
                out.push_str(&format!("[Meeting recording: {}]({}){duration}\n", card.title, card.href));
            }
            None => {
                let body = crate::util::html_to_markdown(&m.html);
                if !body.is_empty() {
                    out.push_str(&body);
                    out.push('\n');
                }
            }
        }
        for _ in &m.images {
            out.push_str("[Image]\n");
        }
        out
    }

    /// The "N replies" pill under a channel root, opening its thread panel.
    fn render_thread_pill(&self, msg: &MessageVm, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let root = msg.thread_root.as_deref()?;
        if root != msg.id {
            return None;
        }
        let replies = self.channel_threads.get(root);
        let count = replies.map(|r| r.len()).unwrap_or(0);
        let label = match count {
            0 => "Reply".to_string(),
            1 => "1 reply".to_string(),
            n => format!("{n} replies"),
        };
        let last_time = replies.and_then(|r| r.last()).map(|m| m.time.clone());
        let open = self.open_thread.as_deref() == Some(root);
        let id = msg.id.clone();
        let hover_bg = t.overlay;
        let pill = h_flex()
            .id(SharedString::from(format!("th-{}", msg.id)))
            .gap(px(6.))
            .mt(px(4.))
            .px(px(10.))
            .py(px(3.))
            .rounded(px(8.))
            .border_1()
            .border_color(if open { t.accent } else { t.border })
            .cursor_pointer()
            .hover(move |d| d.bg(hover_bg))
            .active(|d| d.opacity(0.65))
            .child(icon("reply", 13., t.accent))
            .child(div().text_size(px(12.5)).text_color(t.accent).child(label))
            .children(last_time.map(|time| div().text_size(px(11.)).text_color(t.text_tertiary).child(time)))
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.open_thread.is_none() && !super::motion::reduced() {
                    this.thread_slide = Some(WidthTween::new(0.));
                }
                this.open_thread = Some(id.clone());
            this.fetch_thread_images(&this.open_thread.clone().unwrap_or_default(), cx);
                this.thread_focus_pending = true;
                cx.notify();
            }));
        Some(pill.into_any_element())
    }

    /// One message inside the thread panel: avatar, name and time, body.
    fn render_thread_message(&self, m: &MessageVm, loc: MsgLoc, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let color_key = m.sender_id.clone().unwrap_or_else(|| m.sender.clone());
        let name = if m.from_me { self.my_name.clone() } else { m.sender.clone() };
        let hovered = self.hovered_msg.as_ref() == Some(&loc);
        // The same hover bar and menu as the transcript's, on the whole row.
        let toolbar = (hovered && self.lightbox.is_none()).then(|| self.render_msg_toolbar(loc.clone(), cx));
        let (l_hover, l_move, l_menu) = (loc.clone(), loc.clone(), loc.clone());
        h_flex()
            .id(SharedString::from(format!("thread-msg-{}", loc.key())))
            .relative()
            .pt(px(8.))
            .mt(px(-8.))
            .when(hovered, |d| d.child(zone_recorder(&self.msg_hover.anchor_zone)))
            .on_hover(cx.listener(move |this, h: &bool, _, cx| this.note_hover(l_hover.clone(), *h, cx)))
            .on_mouse_move(cx.listener(move |this, _, _, cx| this.note_hover(l_move.clone(), true, cx)))
            .on_mouse_down(
                gpui::MouseButton::Right,
                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| this.open_msg_menu(l_menu.clone(), e.position, cx)),
            )
            .children(toolbar)
            .items_start()
            .gap(px(8.))
            .child(div().pt(px(2.)).child(self.look().avatar_el(&self.shown_name(&name), &color_key, m.sender_id.as_deref(), 26.)))
            .child(
                v_flex()
                    .min_w_0()
                    .flex_1()
                    .gap(px(2.))
                    .child(
                        h_flex()
                            .gap(px(6.))
                            .items_center()
                            .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).child(self.name_el(&name)))
                            .child(div().text_size(px(10.5)).text_color(t.text_ghost).child(m.time.clone())),
                    )
                    .child(
                        div()
                            .text_size(px(13.5))
                            .child(TextView::html(SharedString::from(format!("tp-{}", m.id)), m.html.clone()).selectable(true)),
                    )
                    // The panel's column: its width less padding, avatar and gap.
                    .children(self.render_msg_images(m, t, self.prefs.thread_panel_w - 28. - 26. - 8. - 4., cx))
                    .when(!m.reactions.is_empty(), |d| {
                        d.child(self.render_reactions(m, *t, cx))
                    }),
            )
            .into_any_element()
    }

    /// The thread panel: the root post and its replies with a reply box,
    /// beside the feed like the official client's.
    fn render_thread_panel(&self, root_id: &str, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        let root = self.messages.iter().find(|m| m.id == root_id);
        let replies = self.channel_threads.get(root_id);
        // Room above the first row for its hover bar, which sits above the
        // message it belongs to.
        let mut items = v_flex().gap(px(14.)).px(px(14.)).pt(px(34.)).pb(px(14.));
        if let Some(root) = root {
            items = items.child(self.render_thread_message(root, MsgLoc::ThreadRoot { root: root_id.to_string() }, &t, cx));
            if replies.is_some_and(|r| !r.is_empty()) {
                items = items.child(div().h(px(1.)).bg(t.border));
            }
        }
        for (ix, reply) in replies.into_iter().flatten().enumerate() {
            let loc = MsgLoc::Thread { root: root_id.to_string(), ix };
            items = items.child(self.render_thread_message(reply, loc, &t, cx));
        }
        let hover_bg = t.overlay;
        // Clipped to the sliding width while opening; the content keeps its
        // resting width so nothing reflows mid-slide.
        // Dragging the panel's edge resizes it; the width is kept in prefs.
        let resize_handle = div()
            .id("thread-resize")
            .absolute()
            .left(px(-4.))
            .top_0()
            .bottom_0()
            .w(px(8.))
            .cursor(gpui::CursorStyle::ResizeLeftRight)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, e: &gpui::MouseDownEvent, _, cx| {
                    this.thread_resize = Some((f32::from(e.position.x), this.prefs.thread_panel_w));
                    cx.stop_propagation();
                    cx.notify();
                }),
            );
        let panel = v_flex()
            .w(px(self.prefs.thread_panel_w))
            .relative()
            .flex_none()
            .h_full()
            .border_l_1()
            .border_color(t.border)
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .px(px(14.))
                    .h(px(40.))
                    .border_b_1()
                    .border_color(t.border)
                    .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child("Thread"))
                    .child(
                        div()
                            .id("thread-close")
                            .p(px(4.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover_bg))
                            .child(icon("x", 14., t.text_secondary))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_thread = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .id("thread-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.thread_scroll)
                    .on_scroll_wheel(cx.listener(|this, e: &gpui::ScrollWheelEvent, window, cx| {
                        this.thread_smooth.on_wheel(&ScrollTarget::from(&this.thread_scroll), e, window.viewport_size(), true);
                        cx.notify();
                    }))
                    .map(|d| self.autoscroll_on_middle_click(d, &ScrollTarget::from(&self.thread_scroll), cx))
                    .child(items),
            )
            .child(
                div().p(px(10.)).border_t_1().border_color(t.border).child(
                    div()
                        .px(px(10.))
                        .py(px(4.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(t.border)
                        .bg(t.raised)
                        .child(Textarea::new(&self.thread_input).appearance(false)),
                ),
            );
        div().w(px(width)).flex_none().h_full().overflow_hidden().child(panel.child(resize_handle)).into_any_element()
    }

    /// Send the thread panel's reply: to the chain's own conversation
    /// (`…;messageid=<root>`), as classic clients post channel replies.
    fn send_thread_reply(&mut self, cx: &mut Context<Self>) {
        if self.thread_sending {
            return;
        }
        let (Some(conv_id), Some(root)) = (self.selected.clone(), self.open_thread.clone()) else { return };
        let text = self.thread_input.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        let html = crate::util::compose_html(&text);
        self.thread_sending = true;
        self.thread_clear_pending = true;
        cx.notify();
        let client = self.client.clone();
        let target = format!("{conv_id};messageid={root}");
        // Editing a reply: the thread's box sends the edit instead.
        if let Some(edit_id) = self.thread_editing.take() {
            self.spawn_api(
                cx,
                async move { client.edit_message(&target, &edit_id, &html, None).await },
                |this, result, cx| {
                    this.thread_sending = false;
                    if let Err(e) = result {
                        this.status = Some(format!("Edit failed: {e}"));
                    }
                    this.load_messages(true, cx);
                },
            );
            return;
        }
        self.spawn_api(
            cx,
            async move { client.send_message(&target, &html).await },
            |this, result, cx| {
                this.thread_sending = false;
                match result {
                    Ok(()) => this.load_messages(true, cx),
                    Err(e) => this.status = Some(format!("Reply failed: {e}")),
                }
                cx.notify();
            },
        );
    }

    /// Stage image files on the composer (dropped or picked); other kinds
    /// are skipped with a note, since files go through OneDrive, which
    /// isn't wired up.
    fn stage_files(&mut self, paths: &[std::path::PathBuf], cx: &mut Context<Self>) {
        // Graph takes files of this size through an upload session; past
        // it, keep the composer honest rather than tie the app up.
        const MAX_FILE: u64 = 250 * 1024 * 1024;
        let mut skipped: Vec<String> = Vec::new();
        for path in paths {
            let name = path.file_name().and_then(|n| n.to_str()).map(str::to_string).unwrap_or_else(|| "file".into());
            let too_big = std::fs::metadata(path).map(|m| m.len() > MAX_FILE).unwrap_or(false);
            let bytes = (!too_big).then(|| std::fs::read(path).ok()).flatten();
            let Some(bytes) = bytes else {
                skipped.push(name);
                continue;
            };
            let is_image = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp"));
            let anonymise = self.prefs.anonymise_file_names;
            if is_image {
                let format = guess_image_format(&bytes);
                let dims = image_dimensions(&bytes);
                self.pending_images.push(PendingImage::new(bytes, format, dims, name, anonymise));
            } else {
                self.pending_files.push(PendingFile::new(bytes, name, anonymise));
            }
        }
        if !skipped.is_empty() {
            self.status = Some(format!(
                "Couldn't stage {}: unreadable, or over 250 MB (the limit here for now).",
                skipped.join(", ")
            ));
        }
        cx.notify();
    }

    pub(super) fn has_pending_attachments(&self) -> bool {
        !self.pending_images.is_empty() || !self.pending_files.is_empty()
    }

    /// The composer's attach button: a file picker, staged like a drop.
    pub(super) fn pick_files_to_send(&mut self, cx: &mut Context<Self>) {
        if self.selected.is_none() {
            return;
        }
        let picked = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some("Attach".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await {
                let _ = this.update(cx, |this, cx| this.stage_files(&paths, cx));
            }
        })
        .detach();
    }

    /// The composer's emoji button: the same picker as reactions, inserting
    /// the emoji into the message instead.
    pub(super) fn open_composer_emoji(&mut self, pos: gpui::Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        self.open_reaction_picker(COMPOSER_PICKER.to_string(), pos, window, cx);
    }

    /// Insert an emoji (by catalog key) into the composer at the cursor.
    fn insert_emoji_into_composer(&mut self, key: &str, cx: &mut Context<Self>) {
        let glyph = self.emoji_unicode.get(key).cloned().unwrap_or_else(|| reaction_fallback(key).to_string());
        self.composer_insert_pending = Some(glyph);
        cx.notify();
    }

    /// Who can be @mentioned here: the chat's members, or, in a channel
    /// (whose roster isn't loaded), everyone we know by name. `(object id,
    /// name)`, by name.
    fn mention_candidates(&self) -> Vec<(String, String)> {
        let chat = self.selected.as_deref().and_then(|id| self.find_chat(id));
        let ids: Vec<String> = match chat {
            Some(c) if c.user_id.is_some() => c.user_id.clone().into_iter().collect(),
            Some(c) if !c.member_ids.is_empty() => c.member_ids.clone(),
            _ => self.names.keys().filter(|id| **id != self.my_id).cloned().collect(),
        };
        let mut people: Vec<(String, String)> = ids
            .into_iter()
            .filter_map(|id| {
                let name = self.names.get(&id).cloned().or_else(|| (id == self.my_id).then(|| self.my_name.clone()))?;
                Some((id, name))
            })
            .collect();
        people.sort_by(|a, b| a.1.to_lowercase().cmp(&b.1.to_lowercase()));
        people.dedup_by(|a, b| a.0 == b.0);
        people
    }

    /// The `@query` the cursor is at the end of, as `(offset of the '@',
    /// query)`: an `@` at the start of a line or after whitespace, with no
    /// line break since.
    fn mention_query(text: &str, cursor: usize) -> Option<(usize, &str)> {
        let before = text.get(..cursor)?;
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        let at = before[line_start..].rfind('@').map(|i| i + line_start)?;
        if at > line_start && !before[..at].ends_with(char::is_whitespace) {
            return None;
        }
        Some((at, &before[at + 1..]))
    }

    /// Recompute the mention picker from the composer's text and cursor.
    fn update_mention_picker(&mut self, cx: &mut Context<Self>) {
        let (text, cursor) = {
            let state = self.input.read(cx);
            (state.value().to_string(), state.cursor())
        };
        let picker = Self::mention_query(&text, cursor).and_then(|(at, query)| {
            let query = query.trim_end();
            // A pick just made: the name sits complete after its `@`.
            if self.composer_mentions.iter().any(|m| m.name == query) {
                return None;
            }
            let query = query.to_lowercase();
            let items: Vec<(String, String)> = self
                .mention_candidates()
                .into_iter()
                .filter(|(_, name)| {
                    let name = name.to_lowercase();
                    query.is_empty() || name.starts_with(&query) || name.split_whitespace().any(|w| w.starts_with(&query))
                })
                .take(8)
                .collect();
            (!items.is_empty()).then(|| MentionPicker { at, items, selected: 0 })
        });
        self.set_mention_picker(picker, cx);
    }

    fn set_mention_picker(&mut self, picker: Option<MentionPicker>, cx: &mut Context<Self>) {
        self.mention_picker = picker;
        self.composer.update(cx, |v, cx| v.refresh(cx));
        cx.notify();
    }

    fn move_mention_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(picker) = &mut self.mention_picker {
            let n = picker.items.len() as isize;
            picker.selected = (picker.selected as isize + delta).rem_euclid(n) as usize;
            self.composer.update(cx, |v, cx| v.refresh(cx));
            cx.notify();
        }
    }

    fn pick_selected_mention(&mut self, cx: &mut Context<Self>) {
        if let Some(ix) = self.mention_picker.as_ref().map(|p| p.selected) {
            self.pick_mention(ix, cx);
        }
    }

    /// Put the picker's `ix`th person into the composer over the `@query`
    /// as `@Name `, and remember them for the send.
    pub(super) fn pick_mention(&mut self, ix: usize, cx: &mut Context<Self>) {
        let Some(picker) = self.mention_picker.take() else { return };
        let Some((id, name)) = picker.items.get(ix).cloned() else { return };
        let cursor = self.input.read(cx).cursor().max(picker.at);
        self.composer_replace_pending = Some((picker.at..cursor, format!("@{name} ")));
        if !self.composer_mentions.iter().any(|m| m.name == name) {
            self.composer_mentions.push(crate::util::Mention { name, mri: format!("8:orgid:{id}") });
        }
        self.composer.update(cx, |v, cx| v.refresh(cx));
        cx.notify();
    }

    /// Thumbnails of images staged for the next send, each removable.
    fn render_pending_images(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        let mut strip = h_flex().mx(px(4.)).mt(px(4.)).mb(px(2.)).gap(px(8.)).flex_wrap();
        for (ix, pending) in self.pending_images.iter().enumerate() {
            // A small round button over the thumbnail's top-right corner.
            let corner_button = |id: String, glyph: &'static str, on: bool| {
                div()
                    .id(SharedString::from(id))
                    .size(px(20.))
                    .rounded_full()
                    .bg(if on { t.accent } else { gpui::black().opacity(0.6) })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .active(|d| d.opacity(0.7))
                    .child(icon(glyph, 12., gpui::white()))
            };
            let anonymised = pending.anonymise;
            strip = strip.child(
                v_flex()
                    .w(px(132.))
                    .gap(px(3.))
                    .child(
                        div()
                            .relative()
                            .h(px(80.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(t.border)
                            .overflow_hidden()
                            .bg(t.inset)
                            .child(gpui::img(pending.preview.clone()).size_full().object_fit(gpui::ObjectFit::Cover))
                            .child(
                                h_flex()
                                    .absolute()
                                    .top(px(3.))
                                    .right(px(3.))
                                    .gap(px(3.))
                                    // Anonymise: the file goes out under a
                                    // made-up name (lit when it will).
                                    .child(
                                        corner_button(format!("anon-img-{ix}"), "venetian-mask", anonymised)
                                            .tooltip(move |window, cx| {
                                                gpui_component::tooltip::Tooltip::new(if anonymised { "Sent under a made-up name; click to send its real name" } else { "Sent under its real name; click to make one up" }).build(window, cx)
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(p) = this.pending_images.get_mut(ix) {
                                                    p.anonymise = !p.anonymise;
                                                }
                                                cx.notify();
                                            })),
                                    )
                                    .child(corner_button(format!("rm-img-{ix}"), "x", false).on_click(cx.listener(move |this, _, _, cx| {
                                        if ix < this.pending_images.len() {
                                            this.pending_images.remove(ix);
                                        }
                                        cx.notify();
                                    }))),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .px(px(2.))
                            .text_size(px(11.))
                            .text_color(if anonymised { t.text_tertiary } else { t.text_secondary })
                            .truncate()
                            .child(pending.upload_name().to_string()),
                    ),
            );
        }
        for (ix, pending) in self.pending_files.iter().enumerate() {
            let corner_button = |id: String, glyph: &'static str, on: bool| {
                div()
                    .id(SharedString::from(id))
                    .size(px(20.))
                    .rounded_full()
                    .bg(if on { t.accent } else { gpui::black().opacity(0.6) })
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .active(|d| d.opacity(0.7))
                    .child(icon(glyph, 12., gpui::white()))
            };
            let anonymised = pending.anonymise;
            let ext = pending.name.rsplit_once('.').map(|(_, e)| e.to_uppercase()).unwrap_or_default();
            strip = strip.child(
                v_flex()
                    .w(px(132.))
                    .gap(px(3.))
                    .child(
                        div()
                            .relative()
                            .h(px(80.))
                            .rounded(px(8.))
                            .border_1()
                            .border_color(t.border)
                            .bg(t.inset)
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap(px(4.))
                            .child(icon("file", 26., t.text_tertiary))
                            .child(div().text_size(px(10.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.text_tertiary).child(ext))
                            .child(
                                h_flex()
                                    .absolute()
                                    .top(px(3.))
                                    .right(px(3.))
                                    .gap(px(3.))
                                    .child(
                                        corner_button(format!("anon-file-{ix}"), "venetian-mask", anonymised)
                                            .tooltip(move |window, cx| {
                                                gpui_component::tooltip::Tooltip::new(if anonymised { "Sent under a made-up name; click to send its real name" } else { "Sent under its real name; click to make one up" }).build(window, cx)
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if let Some(p) = this.pending_files.get_mut(ix) {
                                                    p.anonymise = !p.anonymise;
                                                }
                                                cx.notify();
                                            })),
                                    )
                                    .child(corner_button(format!("rm-file-{ix}"), "x", false).on_click(cx.listener(move |this, _, _, cx| {
                                        if ix < this.pending_files.len() {
                                            this.pending_files.remove(ix);
                                        }
                                        cx.notify();
                                    }))),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .px(px(2.))
                            .text_size(px(11.))
                            .text_color(if anonymised { t.text_tertiary } else { t.text_secondary })
                            .truncate()
                            .child(pending.upload_name().to_string()),
                    ),
            );
        }
        super::composer::composer_column(strip).into_any_element()
    }

    /// The drop zone over the transcript while files are dragged over the
    /// window: a dashed frame with what dropping does.
    fn render_drop_zone(&self, t: &Theme) -> AnyElement {
        div()
            .absolute()
            .inset(px(10.))
            .rounded(px(12.))
            .border_2()
            .border_dashed()
            .border_color(t.accent)
            .bg(t.accent.opacity(0.08))
            .flex()
            .items_center()
            .justify_center()
            .child(
                v_flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(24.))
                    .py(px(18.))
                    .rounded(px(12.))
                    .bg(t.raised)
                    .border_1()
                    .border_color(t.border_strong)
                    .child(icon("paperclip", 28., t.accent))
                    .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child("Drop to attach"))
                    .child(div().text_size(px(12.)).text_color(t.text_tertiary).child(format!("Staged on the message to {}", self.selected_title))),
            )
            .into_any_element()
    }

    /// Start fetching what a message's shared files show inline, once per
    /// file: text-like files up to 512 KB and pictures up to 20 MB, through
    /// the shares API.
    fn ensure_file_previews(&mut self, files: &[crate::util::FileCard], cx: &mut Context<Self>) {
        for file in files {
            let Some(kind) = FilePreview::kind(&file.ext) else { continue };
            if file.url.is_empty() || self.file_previews.contains_key(&file.url) {
                continue;
            }
            self.file_previews.insert(file.url.clone(), FilePreview::Loading);
            let client = self.client.clone();
            let url = file.url.clone();
            let key = url.clone();
            self.spawn_api(
                cx,
                async move {
                    if kind == PreviewKind::Video {
                        // The poster only; the file itself comes on play.
                        return client.share_item_thumbnail(&url).await;
                    }
                    let (_, _, info) = client.share_link_item(&url).await?;
                    let cap: u64 = match kind {
                        PreviewKind::Text => 512 * 1024,
                        PreviewKind::Image => 20 * 1024 * 1024,
                        PreviewKind::Video => u64::MAX,
                    };
                    if info.size > cap {
                        return Ok(None);
                    }
                    let bytes = client.fetch_public(&info.download_url).await?;
                    Ok(Some(bytes))
                },
                move |this, result, cx| {
                    let preview = match result {
                        Ok(None) if kind == PreviewKind::Video => FilePreview::Video { poster: None },
                        Err(_) if kind == PreviewKind::Video => FilePreview::Video { poster: None },
                        Ok(Some(bytes)) => match kind {
                            PreviewKind::Text => {
                                const SHOWN: usize = 256 * 1024;
                                let truncated = bytes.len() > SHOWN;
                                let text = String::from_utf8_lossy(&bytes[..bytes.len().min(SHOWN)]).replace("\r\n", "\n");
                                let lines = std::rc::Rc::new(text.lines().map(SharedString::from).collect::<Vec<_>>());
                                FilePreview::Text { text: Arc::from(text), lines, truncated }
                            }
                            PreviewKind::Image => {
                                let format = guess_image_format(&bytes);
                                if let Some(dims) = image_dimensions(&bytes) {
                                    this.msg_image_dims.insert(format!("file:{key}"), dims);
                                }
                                let image = Arc::new(gpui::Image::from_bytes(format, bytes));
                                this.msg_images.insert(format!("file:{key}"), image.clone());
                                FilePreview::Image(image)
                            }
                            PreviewKind::Video => {
                                let format = guess_image_format(&bytes);
                                FilePreview::Video { poster: Some(Arc::new(gpui::Image::from_bytes(format, bytes))) }
                            }
                        },
                        Ok(None) => FilePreview::Unavailable("Too big to show here".into()),
                        Err(e) => FilePreview::Unavailable(format!("Couldn't fetch: {e:#}")),
                    };
                    this.file_previews.insert(key, preview);
                    cx.notify();
                },
            );
        }
    }

    /// The language a text-like file's preview is fenced as, by extension.
    fn preview_language(ext: &str) -> Option<&'static str> {
        Some(match ext {
            "rs" => "rust",
            "py" => "python",
            "js" | "jsx" => "javascript",
            "ts" | "tsx" => "typescript",
            "sh" | "bash" | "zsh" => "bash",
            "json" => "json",
            "toml" => "toml",
            "yaml" | "yml" => "yaml",
            "html" | "htm" => "html",
            "css" | "scss" | "less" => "css",
            "md" | "markdown" => "markdown",
            "sql" => "sql",
            "go" => "go",
            "c" | "h" => "c",
            "cpp" | "hpp" => "cpp",
            "cs" => "csharp",
            "java" => "java",
            "kt" => "kotlin",
            "rb" => "ruby",
            "php" => "php",
            "xml" => "xml",
            "diff" | "patch" => "diff",
            _ => return None,
        })
    }

    /// The whole text file over the chat: the text as a code block, with
    /// Download and Open in browser.
    fn render_text_viewer(&self, view: &TextViewer, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let card = crate::util::FileCard { name: view.title.clone(), ext: view.ext.clone(), url: view.url.clone() };
        let (open_url, download) = (view.url.clone(), card);
        let button = |id: &'static str, label: &'static str, glyph: &'static str| {
            div()
                .id(id)
                .h(px(28.))
                .px(px(10.))
                .rounded(px(7.))
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.5))
                .text_color(t.text)
                .bg(t.sidebar_item_background)
                .hover(move |d| d.bg(hover_bg))
                .cursor_pointer()
                .active(|d| d.opacity(0.75))
                .child(icon(glyph, 13., t.text_secondary))
                .child(label)
        };
        // The lines as a virtual list: only what's in view is laid out, so a
        // transcript of thousands of lines opens and scrolls at once.
        let mono = gpui_component::ActiveTheme::theme(&**cx).mono_font_family.clone();
        let lines = view.lines.clone();
        let line_h = px(20.);
        let list = gpui::uniform_list("text-viewer-lines", lines.len(), {
            let lines = lines.clone();
            let mono = mono.clone();
            move |range, _window, _cx| {
                range
                    .map(|ix| {
                        div()
                            .h(line_h)
                            .px(px(12.))
                            .flex()
                            .items_center()
                            .whitespace_nowrap()
                            .font_family(mono.clone())
                            .text_size(px(12.5))
                            .child(TextView::html(SharedString::from(format!("text-viewer-line-{ix}")), escape_text(&lines[ix])).selectable(true))
                            .into_any_element()
                    })
                    .collect()
            }
        })
        .track_scroll(&self.viewer_scroll)
        .size_full();
        let viewer_target = uniform_target(&self.viewer_scroll);
        let list = div()
            .id("text-viewer-scroll")
            .relative()
            .size_full()
            .on_scroll_wheel(cx.listener(|this, e: &gpui::ScrollWheelEvent, window, cx| {
                this.viewer_smooth.on_wheel(&uniform_target(&this.viewer_scroll), e, window.viewport_size(), true);
                cx.notify();
            }))
            .map(|d| self.autoscroll_on_middle_click(d, &viewer_target, cx))
            .child(list)
            .child(super::scrollbar::vertical(&viewer_target, &self.viewer_bar));
        let language = match Self::preview_language(&view.ext) {
            Some(l) => {
                let mut chars = l.chars();
                chars.next().map(|c| c.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default()
            }
            None => "Plain Text".to_string(),
        };
        let copy_text = view.text.clone();
        let body = v_flex()
            .size_full()
            .rounded(px(8.))
            .border_1()
            .border_color(t.border)
            .bg(t.canvas)
            .overflow_hidden()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .px(px(10.))
                    .py(px(4.))
                    .border_b_1()
                    .border_color(t.border)
                    .text_size(px(12.))
                    .text_color(t.text_tertiary)
                    .child(format!("{language} · {} lines", lines.len()))
                    .child(
                        div()
                            .id("text-viewer-copy")
                            .px(px(6.))
                            .py(px(1.))
                            .rounded(px(4.))
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover_bg))
                            .child("Copy")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy_text.to_string()));
                                this.status = Some("Copied".into());
                                this.status_shown = None;
                                cx.notify();
                            })),
                    ),
            )
            .child(div().flex_1().min_h_0().py(px(6.)).child(list));
        let panel = v_flex()
            .id("text-viewer-panel")
            .w(px(900.))
            .max_w_full()
            .h(px(700.))
            .max_h_full()
            .rounded(px(12.))
            .bg(t.raised)
            .border_1()
            .border_color(t.border_strong)
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .px(px(16.))
                    .h(px(48.))
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(t.border)
                    .child(
                        h_flex()
                            .gap(px(10.))
                            .items_center()
                            .min_w_0()
                            .child(icon("file", 16., t.accent))
                            .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).truncate().child(view.title.clone()))
                            .when(view.truncated, |d| d.child(div().text_size(px(12.)).text_color(t.text_tertiary).child("first 256 KB"))),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.))
                            .child(button("text-viewer-open", "Open in browser", "video").on_click(move |_, _, cx| cx.open_url(&open_url)))
                            .child(button("text-viewer-dl", "Download", "download").on_click(cx.listener(move |this, _, _, cx| this.download_file_card(&download, cx))))
                            .child(
                                div()
                                    .id("text-viewer-close")
                                    .size(px(26.))
                                    .rounded(px(6.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(move |d| d.bg(hover_bg))
                                    .child(icon("x", 14., t.text_secondary))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.text_viewer = None;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(div().id("text-viewer-body").flex_1().min_h_0().p(px(16.)).child(body));
        super::motion::modal_in(
            "text-viewer-in",
            div()
                .id("text-viewer-scrim")
                .absolute()
                .inset_0()
                .p(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::hsla(0., 0., 0., 0.6))
                .occlude()
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.text_viewer = None;
                        cx.notify();
                    }),
                )
                .child(panel),
        )
    }

    /// Play a shared video over the chat: fetched to the cache (kept for
    /// the next time), then handed to the player.
    fn open_video(&mut self, card: crate::util::FileCard, poster: Option<Arc<gpui::Image>>, inline: bool, cx: &mut Context<Self>) {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        card.url.hash(&mut hasher);
        let ext = if card.ext.is_empty() { "mp4".to_string() } else { card.ext.clone() };
        let path = store::video_path(&format!("{:016x}.{ext}", hasher.finish()));
        self.video_player = Some(VideoPlayerView {
            title: card.name.clone(),
            url: card.url.clone(),
            poster,
            player: None,
            loading: true,
            error: None,
            scrub_bounds: Default::default(),
            volume_bounds: Default::default(),
            inline,
        });
        self.video_focus_pending = true;
        cx.notify();
        let client = self.client.clone();
        let url = card.url.clone();
        let key = url.clone();
        self.spawn_api(
            cx,
            async move {
                let cached = std::fs::metadata(&path).map(|m| m.len() > 0).unwrap_or(false);
                if !cached {
                    let (_, _, info) = client.share_link_item(&url).await?;
                    client.download_to_file(&info.download_url, &path).await?;
                }
                Ok(path)
            },
            move |this, result, cx| {
                let Some(view) = this.video_player.as_mut().filter(|v| v.url == key) else { return };
                view.loading = false;
                match result.and_then(|path| crate::player::Player::open(&path)) {
                    Ok(player) => {
                        player.set_volume(this.prefs.video_volume);
                        if std::env::var_os("TEAMS_MUTE_VIDEO").is_some() {
                            player.set_muted(true);
                        }
                        view.player = Some(player);
                    }
                    Err(e) => view.error = Some(format!("{e:#}")),
                }
                cx.notify();
            },
        );
    }

    /// The player's newest picture as an image for this frame, the
    /// pipeline polled on the way; None when there is nothing to draw.
    fn player_frame_image(&mut self, window: &mut Window) -> Option<Arc<gpui::RenderImage>> {
        let view = self.video_player.as_mut()?;
        let player = view.player.as_mut()?;
        player.poll();
        // Keep frames coming while the pipeline runs: its state changes
        // (starting, ending) come without a repaint of their own.
        if !player.has_ended() && player.error().is_none() {
            window.request_animation_frame();
        }
        let frame = player.latest_frame()?;
        Some(self.video_image(PLAYER_SLOT, &frame))
    }

    /// Set the player's loudness from the slider, and remember it.
    fn set_video_volume(&mut self, volume: f32, cx: &mut Context<Self>) {
        let volume = volume.clamp(0., 1.);
        self.prefs.video_volume = volume;
        self.prefs.save();
        if let Some(player) = self.video_player.as_mut().and_then(|v| v.player.as_mut()) {
            player.set_volume(volume);
            if volume > 0. && player.is_muted() {
                player.set_muted(false);
            }
        }
        cx.notify();
    }

    fn seek_video_to(&mut self, fraction: f32, cx: &mut Context<Self>) {
        if let Some(player) = self.video_player.as_mut().and_then(|v| v.player.as_mut()) {
            let to = player.duration().mul_f32(fraction.clamp(0., 1.));
            player.seek(to);
            cx.notify();
        }
    }

    /// The player's controls: play/pause, the time, a scrub bar, mute, and
    /// (unless `compact`) a volume slider; compact adds expand and stop
    /// for the card in the chat.
    fn render_video_controls(&self, view: &VideoPlayerView, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let (position, duration, playing, muted, ended) = match &view.player {
            Some(p) => (p.position(), p.duration(), p.is_playing(), p.is_muted(), p.has_ended()),
            None => (Duration::ZERO, Duration::ZERO, false, false, false),
        };
        let volume = self.prefs.video_volume;
        let silent = muted || volume <= 0.;
        let clock = |d: Duration| {
            let s = d.as_secs();
            if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
        };
        let fraction = if duration.is_zero() { 0. } else { (position.as_secs_f32() / duration.as_secs_f32()).clamp(0., 1.) };
        let fg = if compact { gpui::white() } else { t.text };
        let round = |id: &'static str, glyph: &'static str, size: f32| {
            div()
                .id(id)
                .size(px(size))
                .rounded_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .active(|d| d.opacity(0.7))
                .child(icon(glyph, size * 0.5, fg))
        };
        let scrub_bounds = view.scrub_bounds.clone();
        let record = view.scrub_bounds.clone();
        let scrub = div()
            .id("video-scrub")
            .relative()
            .flex_1()
            .h(px(18.))
            .flex()
            .items_center()
            .cursor_pointer()
            .child(
                div()
                    .w_full()
                    .h(px(if compact { 4. } else { 5. }))
                    .rounded(px(3.))
                    .bg(if compact { gpui::white().opacity(0.25) } else { t.overlay })
                    .child(div().h_full().w(gpui::relative(fraction)).rounded(px(3.)).bg(t.accent)),
            )
            .child(gpui::canvas(move |bounds, _, _| record.set(Some(bounds)), |_, _, _, _| {}).absolute().size_full())
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if let Some(b) = scrub_bounds.get() {
                        let f = f32::from((e.position.x - b.origin.x) / b.size.width);
                        this.seek_video_to(f, cx);
                    }
                }),
            );
        // Loudness: a short slider, set by a click or a drag along it.
        let volume_bounds = view.volume_bounds.clone();
        let record_volume = view.volume_bounds.clone();
        let set_from = move |this: &mut Self, x: Pixels, cx: &mut Context<Self>| {
            if let Some(b) = volume_bounds.get() {
                let f = f32::from((x - b.origin.x) / b.size.width);
                this.set_video_volume(f, cx);
            }
        };
        let set_from_move = set_from.clone();
        let volume_slider = div()
            .id("video-volume")
            .relative()
            .w(px(if compact { 60. } else { 90. }))
            .h(px(18.))
            .flex()
            .items_center()
            .cursor_pointer()
            .child(
                div()
                    .w_full()
                    .h(px(4.))
                    .rounded(px(2.))
                    .bg(if compact { gpui::white().opacity(0.25) } else { t.overlay })
                    .child(div().h_full().w(gpui::relative(if muted { 0. } else { volume })).rounded(px(2.)).bg(if compact { gpui::white() } else { t.text_secondary })),
            )
            .child(gpui::canvas(move |bounds, _, _| record_volume.set(Some(bounds)), |_, _, _, _| {}).absolute().size_full())
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    set_from(this, e.position.x, cx)
                }),
            )
            .on_mouse_move(cx.listener(move |this, e: &gpui::MouseMoveEvent, _, cx| {
                if e.pressed_button == Some(gpui::MouseButton::Left) {
                    set_from_move(this, e.position.x, cx);
                }
            }));
        h_flex()
            .px(px(if compact { 6. } else { 12. }))
            .h(px(if compact { 34. } else { 48. }))
            .items_center()
            .gap(px(if compact { 4. } else { 10. }))
            .text_color(fg)
            .child(round("video-play", if playing { "pause" } else { "play" }, if compact { 28. } else { 34. }).on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                if let Some(p) = this.video_player.as_mut().and_then(|v| v.player.as_mut()) {
                    p.toggle();
                    cx.notify();
                }
            })))
            .child(
                div()
                    .text_size(px(if compact { 11. } else { 12. }))
                    .text_color(if compact { gpui::white().opacity(0.85) } else { t.text_secondary })
                    .child(format!("{} / {}", clock(if ended { duration } else { position }), clock(duration))),
            )
            .child(scrub)
            .child(round("video-mute", if silent { "volume-x" } else { "volume-2" }, if compact { 26. } else { 30. }).on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                if let Some(p) = this.video_player.as_mut().and_then(|v| v.player.as_mut()) {
                    p.set_muted(!p.is_muted());
                    cx.notify();
                }
            })))
            .child(volume_slider)
            .when(compact, |d| {
                d.child(
                    round("video-expand", "maximize-2", 26.)
                        .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new("Open over the chat").build(window, cx))
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            if let Some(v) = this.video_player.as_mut() {
                                v.inline = false;
                            }
                            this.video_focus_pending = true;
                            cx.notify();
                        })),
                )
            })
            .into_any_element()
    }

    /// What lies over the picture while the file is on its way or failed.
    fn render_video_status(view: &VideoPlayerView, t: &Theme) -> Option<AnyElement> {
        if !(view.loading || view.error.is_some()) {
            return None;
        }
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .px(px(14.))
                        .py(px(8.))
                        .rounded(px(8.))
                        .bg(gpui::black().opacity(0.7))
                        .text_size(px(13.))
                        .text_color(if view.error.is_some() { t.danger } else { gpui::white() })
                        .child(view.error.clone().unwrap_or_else(|| "Fetching the video…".into())),
                )
                .into_any_element(),
        )
    }

    /// The video playing in its card: the picture at the tile's size with
    /// the compact controls along its bottom.
    fn render_inline_video(&self, view: &VideoPlayerView, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let mut tile = div()
            .relative()
            .w(px(376.))
            .h(px(212.))
            .rounded(px(6.))
            .overflow_hidden()
            .bg(gpui::black())
            // The picture fitted whole (letterboxed) rather than filling
            // the tile, which cut it.
            .flex()
            .items_center()
            .justify_center();
        tile = match (self.player_frame.clone(), &view.poster) {
            (Some(img), _) => tile.child(gpui::img(img).size_full().object_fit(gpui::ObjectFit::Contain)),
            (None, Some(poster)) => tile.child(gpui::img(poster.clone()).size_full().object_fit(gpui::ObjectFit::Contain).opacity(0.6)),
            (None, None) => tile,
        };
        tile.child(
            // The picture itself: a click plays or pauses, and takes focus
            // so Space does the same.
            div()
                .id("inline-video-picture")
                .absolute()
                .inset_0()
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        window.focus(&this.video_focus, cx);
                        if let Some(p) = this.video_player.as_mut().and_then(|v| v.player.as_mut()) {
                            p.toggle();
                        }
                        cx.notify();
                    }),
                ),
        )
        .children(Self::render_video_status(view, t))
        .child(
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .bg(gpui::black().opacity(0.55))
                .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(self.render_video_controls(view, true, cx)),
        )
        .track_focus(&self.video_focus)
        .into_any_element()
    }

    /// The video over the chat: the picture, then the controls; Open in
    /// browser and Download above.
    fn render_video_player(&self, image: Option<Arc<gpui::RenderImage>>, cx: &mut Context<Self>) -> AnyElement {
        let Some(view) = &self.video_player else { return div().into_any_element() };
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let card = crate::util::FileCard { name: view.title.clone(), ext: String::new(), url: view.url.clone() };
        let (open_url, download) = (view.url.clone(), card);
        let button = |id: &'static str, label: &'static str, glyph: &'static str| {
            div()
                .id(id)
                .h(px(28.))
                .px(px(10.))
                .rounded(px(7.))
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.5))
                .text_color(t.text)
                .bg(t.sidebar_item_background)
                .hover(move |d| d.bg(hover_bg))
                .cursor_pointer()
                .active(|d| d.opacity(0.75))
                .child(icon(glyph, 13., t.text_secondary))
                .child(label)
        };
        let mut picture = div().relative().w_full().h(px(540.)).bg(gpui::black()).flex().items_center().justify_center();
        picture = match (image, &view.poster) {
            (Some(img), _) => picture.child(gpui::img(img).size_full().object_fit(gpui::ObjectFit::Contain)),
            (None, Some(poster)) => picture.child(gpui::img(poster.clone()).size_full().object_fit(gpui::ObjectFit::Contain).opacity(0.6)),
            (None, None) => picture,
        };
        picture = picture.children(Self::render_video_status(view, &t)).on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                window.focus(&this.video_focus, cx);
                if let Some(p) = this.video_player.as_mut().and_then(|v| v.player.as_mut()) {
                    p.toggle();
                }
                cx.notify();
            }),
        );
        let panel = v_flex()
            .id("video-panel")
            .track_focus(&self.video_focus)
            .w(px(960.))
            .max_w_full()
            .rounded(px(12.))
            .bg(t.raised)
            .border_1()
            .border_color(t.border_strong)
            .overflow_hidden()
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .px(px(16.))
                    .h(px(48.))
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(t.border)
                    .child(
                        h_flex()
                            .gap(px(10.))
                            .items_center()
                            .min_w_0()
                            .child(icon("video", 16., t.accent))
                            .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).truncate().child(view.title.clone())),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.))
                            .child(button("video-open", "Open in browser", "video").on_click(move |_, _, cx| cx.open_url(&open_url)))
                            .child(button("video-dl", "Download", "download").on_click(cx.listener(move |this, _, _, cx| this.download_file_card(&download, cx))))
                            .child(
                                div()
                                    .id("video-close")
                                    .size(px(26.))
                                    .rounded(px(6.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(move |d| d.bg(hover_bg))
                                    .child(icon("x", 14., t.text_secondary))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.video_player = None;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(picture)
            .child(self.render_video_controls(view, false, cx));
        super::motion::modal_in(
            "video-in",
            div()
                .id("video-scrim")
                .absolute()
                .inset_0()
                .p(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::hsla(0., 0., 0., 0.7))
                .occlude()
                .on_mouse_down(
                    gpui::MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.video_player = None;
                        cx.notify();
                    }),
                )
                .child(panel),
        )
    }

    /// A message's shared files as cards: the name and kind, opening in the
    /// browser, with a button that saves the file to Downloads.
    fn render_file_cards(&self, msg: &MessageVm, t: &Theme, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let hover_bg = t.overlay;
        msg.files
            .iter()
            .enumerate()
            .map(|(n, file)| {
                let (open_url, download) = (file.url.clone(), file.clone());
                let pending = file.url.is_empty();
                let preview = self.file_previews.get(&file.url).cloned();
                // What the card shows of the file, under its name. Each
                // kind has one box, the same while it loads and once it
                // has, so nothing jumps.
                let kind = FilePreview::kind(&file.ext);
                let skeleton = |w: Option<f32>, h: f32, label: String| {
                    div()
                        .map(|d| match w {
                            Some(w) => d.w(px(w)),
                            None => d.w_full(),
                        })
                        .h(px(h))
                        .rounded(px(6.))
                        .bg(t.inset)
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(12.))
                        .text_color(t.text_tertiary)
                        .child(label)
                        .into_any_element()
                };
                const TEXT_H: f32 = 214.;
                const IMAGE_W: f32 = 360.;
                const IMAGE_H: f32 = 240.;
                let video_tile = |poster: Option<Arc<gpui::Image>>| {
                    div()
                        .relative()
                        .w(px(376.))
                        .h(px(212.))
                        .rounded(px(6.))
                        .overflow_hidden()
                        .bg(gpui::black())
                        .flex()
                        .items_center()
                        .justify_center()
                        .children(poster.map(|p| gpui::img(p).size_full().object_fit(gpui::ObjectFit::Contain)))
                        .child(
                            div().absolute().inset_0().flex().items_center().justify_center().child(
                                div()
                                    .size(px(56.))
                                    .rounded_full()
                                    .bg(gpui::black().opacity(0.55))
                                    .border_2()
                                    .border_color(gpui::white().opacity(0.9))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon("play", 22., gpui::white())),
                            ),
                        )
                        .into_any_element()
                };
                let inline_here = self.video_player.as_ref().is_some_and(|v| v.inline && v.url == file.url);
                let (preview_el, wide): (Option<AnyElement>, bool) = match (&preview, kind) {
                    (Some(FilePreview::Text { lines, .. }), _) => {
                        let first: String = lines.iter().take(8).map(|l| l.as_ref()).collect::<Vec<_>>().join("\n");
                        let more = lines.len() > 8;
                        let shown = if more { format!("{first}\n…") } else { first };
                        (
                            Some(
                                div()
                                    .w_full()
                                    .h(px(TEXT_H))
                                    .overflow_hidden()
                                    .child(self.render_code_block(&msg.id, 1000 + n, Self::preview_language(&file.ext), shown, t, cx))
                                    .into_any_element(),
                            ),
                            true,
                        )
                    }
                    (Some(FilePreview::Image(image)), _) => (
                        Some(
                            div()
                                .w(px(IMAGE_W))
                                .h(px(IMAGE_H))
                                .rounded(px(6.))
                                .overflow_hidden()
                                .bg(t.inset)
                                .child(gpui::img(image.clone()).size_full().object_fit(gpui::ObjectFit::Contain))
                                .into_any_element(),
                        ),
                        true,
                    ),
                    (Some(FilePreview::Video { .. }), _) if inline_here => {
                        let view = self.video_player.as_ref().expect("checked");
                        (Some(self.render_inline_video(view, t, cx)), true)
                    }
                    (Some(FilePreview::Video { poster }), _) => (Some(video_tile(poster.clone())), true),
                    (Some(FilePreview::Unavailable(why)), Some(PreviewKind::Text)) => (Some(skeleton(None, TEXT_H, why.clone())), true),
                    (Some(FilePreview::Unavailable(why)), Some(PreviewKind::Image)) => (Some(skeleton(Some(IMAGE_W), IMAGE_H, why.clone())), true),
                    (_, Some(PreviewKind::Text)) => (Some(skeleton(None, TEXT_H, "Loading preview…".into())), true),
                    (_, Some(PreviewKind::Image)) => (Some(skeleton(Some(IMAGE_W), IMAGE_H, "Loading preview…".into())), true),
                    (_, Some(PreviewKind::Video)) if !pending => (Some(video_tile(None)), true),
                    _ => (None, false),
                };
                // A video plays on a click of its tile, poster or not yet.
                let video = match (&preview, kind) {
                    (Some(FilePreview::Video { poster }), _) => Some((file.clone(), poster.clone())),
                    (_, Some(PreviewKind::Video)) if !pending => Some((file.clone(), None)),
                    _ => None,
                };
                let viewer = match &preview {
                    Some(FilePreview::Text { text, lines, truncated }) => Some(TextViewer {
                        title: file.name.clone(),
                        ext: file.ext.clone(),
                        text: text.clone(),
                        lines: lines.clone(),
                        truncated: *truncated,
                        url: file.url.clone(),
                    }),
                    _ => None,
                };
                let lightbox_key = matches!(preview, Some(FilePreview::Image(_))).then(|| format!("file:{}", file.url));
                // Sending: how far the upload is, as a bar under the name.
                let upload = pending
                    .then(|| self.upload_progress.get(&format!("{}/{}", msg.id, file.name)))
                    .flatten()
                    .map(|(done, total)| {
                        let done = done.load(std::sync::atomic::Ordering::Relaxed);
                        if *total == 0 { 1.0 } else { (done as f32 / *total as f32).clamp(0., 1.) }
                    });
                let upload_label = match upload {
                    Some(f) if f >= 1. => "Uploaded, sharing…".to_string(),
                    Some(f) => format!("Uploading… {}%", (f * 100.) as u32),
                    None if pending => "Uploading…".to_string(),
                    None => String::new(),
                };
                let header = h_flex()
                    .items_center()
                    .gap(px(10.))
                    .child(icon("file", 22., t.accent))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).truncate().child(file.name.clone()))
                            .child(div().text_size(px(11.)).text_color(t.text_tertiary).child(match &preview {
                                _ if pending => upload_label.clone(),
                                Some(FilePreview::Loading) => "Loading preview…".to_string(),
                                Some(FilePreview::Unavailable(why)) => format!("{} · {why}", file.ext.to_uppercase()),
                                _ if file.ext.is_empty() => "File".to_string(),
                                _ => file.ext.to_uppercase(),
                            })),
                    )
                    .when(!pending, |d| {
                        d.child(
                            div()
                                .id(SharedString::from(format!("file-dl-{}-{n}", msg.id)))
                                .size(px(26.))
                                .rounded(px(6.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(move |d| d.bg(hover_bg))
                                .child(icon("download", 14., t.text_secondary))
                                .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new("Save to Downloads").build(window, cx))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.download_file_card(&download, cx);
                                })),
                        )
                    });
                v_flex()
                    .id(SharedString::from(format!("file-{}-{n}", msg.id)))
                    .mt(px(6.))
                    .w(px(if wide { 400. } else { 300. }))
                    .max_w_full()
                    .gap(px(8.))
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(8.))
                    .bg(t.raised)
                    .border_1()
                    .border_color(t.border)
                    .when(!pending, |d| d.cursor_pointer().hover(move |d| d.bg(hover_bg)))
                    .child(header)
                    .children(upload.map(|f| {
                        div()
                            .w_full()
                            .h(px(4.))
                            .rounded(px(2.))
                            .bg(t.overlay)
                            .child(div().h_full().w(gpui::relative(f)).rounded(px(2.)).bg(t.accent))
                            .into_any_element()
                    }))
                    .children(preview_el)
                    // Click: a text file opens in full here, a picture in the
                    // lightbox, anything else in the browser.
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(view) = &viewer {
                            this.text_viewer = Some(view.clone());
                            uniform_target(&this.viewer_scroll).set_offset(gpui::point(px(0.), px(0.)));
                        } else if let Some((card, poster)) = &video {
                            this.open_video(card.clone(), poster.clone(), true, cx);
                            return;
                        } else if let Some(key) = &lightbox_key {
                            this.lightbox = Some(key.clone());
                        } else if !open_url.is_empty() {
                            cx.open_url(&open_url);
                            return;
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect()
    }

    /// Save a shared file to Downloads, resolved through the shares API so
    /// the link's own permissions apply.
    fn download_file_card(&mut self, file: &crate::util::FileCard, cx: &mut Context<Self>) {
        let client = self.client.clone();
        let (url, name) = (file.url.clone(), file.name.clone());
        self.status = Some(format!("Downloading {name}…"));
        self.status_shown = None;
        self.downloads_active += 1;
        cx.notify();
        self.spawn_api(
            cx,
            async move {
                let (_, _, info) = client.share_link_item(&url).await?;
                let path = unique_path(&downloads_dir(), &name);
                client.download_to_file(&info.download_url, &path).await?;
                Ok(path)
            },
            |this, result, cx| {
                this.downloads_active = this.downloads_active.saturating_sub(1);
                this.status = Some(match result {
                    Ok(path) => format!("Saved {}", path.display()),
                    Err(e) => format!("Download failed: {e:#}"),
                });
                this.status_shown = None;
                cx.notify();
            },
        );
    }

    fn render_transcript(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let has_selection = self.selected.is_some();
        let sending = self.sending;
        let t = Theme::current(cx);
        // The thread panel slides open like the sidebar; frames keep coming
        // through `frame_expected` while the tween is live.
        let panel_w = self.prefs.thread_panel_w;
        let thread_w = match self.thread_slide.as_ref().and_then(|s| s.width_toward(panel_w)) {
            Some(w) => w,
            None => {
                self.thread_slide = None;
                panel_w
            }
        };

        self.reconcile_transcript_list();
        self.fetch_reaction_art(cx);
        if std::mem::take(&mut self.transcript_reset) {
            self.transcript_list.set_follow_mode(FollowMode::Tail);
        }
        // Endless history: nearing the top of what is loaded pulls the page
        // before it (15 items is about two viewports of headroom). Only once
        // the user has left the tail: a short chat sits with its first item
        // in view and would otherwise page its whole history in.
        if !self.messages.is_empty()
            && !self.transcript_list.is_following_tail()
            && self.transcript_list.logical_scroll_top().item_ix < 15
        {
            self.load_older_messages(cx);
        }
        let target = ScrollTarget::from(&self.transcript_list);

        // The list scrolls itself on wheel events; ours are eased along
        // Chromium's curve instead, so take the event ahead of it (capture
        // phase) from a layer over the list. The layer has no hitbox: it
        // blocks nothing else.
        let wheel_capture = {
            let app = cx.entity();
            let target = target.clone();
            gpui::canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    let app = app.clone();
                    let target = target.clone();
                    window.on_mouse_event(move |e: &gpui::ScrollWheelEvent, phase, window, cx| {
                        if phase != gpui::DispatchPhase::Capture || !bounds.contains(&e.position) {
                            return;
                        }
                        // An overlay above the transcript (the image lightbox,
                        // search, an event card, a call surface) owns the
                        // wheel: this capture listener fires regardless of
                        // what's on top, and stealing the event scrolled and
                        // zoomed the chat behind the overlay.
                        if app.read(cx).transcript_covered() {
                            return;
                        }
                        let e = e.clone();
                        let size = window.viewport_size();
                        app.update(cx, |this, cx| {
                            this.transcript_smooth.on_wheel(&target, &e, size, false);
                            cx.notify();
                        });
                        cx.stop_propagation();
                    });
                },
            )
            .absolute()
            .inset_0()
        };

        let column = v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        // The column's horizontal padding lives on this
                        // wrapper (the list lays its items out edge to edge);
                        // the vertical padding is an item's own bottom gap
                        // plus the list's top inset.
                        div()
                            .id("transcript")
                            .size_full()
                            .px(px(20.))
                            .map(|d| self.autoscroll_on_middle_click(d, &target, cx))
                            .child(
                                list(
                                    self.transcript_list.clone(),
                                    cx.processor(|this, ix: usize, _window, cx| this.render_message_item(ix, cx)),
                                )
                                .size_full()
                                .pt(px(14.))
                                .pb(px(14.)),
                            ),
                    )
                    .child(wheel_capture)
                    .child(zone_recorder(&self.transcript_zone))
                    .child(super::scrollbar::vertical(&target, &self.transcript_bar))
                    // Under the lightbox the toast is drawn by the lightbox
                    // itself, above its backdrop.
                    .children(if self.lightbox.is_none() { self.render_toast(cx) } else { None })
                    .when(self.file_drag_over && has_selection, |d| d.child(self.render_drop_zone(&t)))
                    // Scrolled up into history: a way back to the newest.
                    .when(!self.messages.is_empty() && !self.transcript_list.is_following_tail(), |d| {
                        let hover_bg = t.overlay;
                        d.child(
                            div()
                                .id("jump-to-latest")
                                .absolute()
                                .bottom(px(12.))
                                .right(px(28.))
                                .size(px(34.))
                                .rounded_full()
                                .bg(t.raised)
                                .border_1()
                                .border_color(t.border_strong)
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |d| d.bg(hover_bg))
                                .active(|d| d.opacity(0.65))
                                .child(icon("chevron-down", 16., t.text_secondary))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.transcript_list.set_follow_mode(FollowMode::Tail);
                                    cx.notify();
                                })),
                        )
                    })
                    // Right-click → Copy for selected message text. The text is
                    // captured when the menu opens: the later left-click on the
                    // menu item clears the window selection before any action
                    // could read it, so dispatching Copy would copy nothing.
            )
            .children(self.has_pending_attachments().then(|| self.render_pending_images(cx)))
            .children(has_selection.then(|| self.render_compose_context(cx)).flatten())
            .child(self.render_composer_view(has_selection, sending, cx));
        div()
            .flex()
            .flex_row()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(column)
            .children(self.open_thread.clone().map(|root| self.render_thread_panel(&root, thread_w, cx)))
    }

    /// The composer as a cached child view (see `render_sidebar_view` for
    /// the pattern and the debug outline).
    fn render_composer_view(&self, visible: bool, sending: bool, cx: &mut Context<Self>) -> AnyElement {
        self.composer.update(cx, |v, cx| v.set_state(visible, sending, cx));
        if !visible {
            return div().into_any_element();
        }
        let debug = std::env::var_os("TEAMS_DEBUG_FRAMES").is_some();
        let rendered_recently = debug && self.composer.read(cx).last_render.elapsed() < Duration::from_millis(300);
        // Not cached: the composer grows with its text, so it sizes itself.
        div()
            .relative()
            .w_full()
            .child(self.composer.clone())
            .when(rendered_recently, |d| {
                d.child(div().absolute().inset_0().border_2().border_color(gpui::rgba(0xff5500cc)))
            })
            .into_any_element()
    }

    fn render_calendar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (start, _end) = self.cal_range();
        match self.cal_view {
            CalView::Month => div()
                .id("calendar")
                .size_full()
                .overflow_y_scroll()
                .child(self.render_month_grid(start, cx))
                .into_any_element(),
            CalView::WorkWeek => self.render_time_grid(start, 5, cx).into_any_element(),
            CalView::Week => self.render_time_grid(start, 7, cx).into_any_element(),
        }
    }

    /// Scroll the calendar time grid so the working day is visible on open,
    /// deferred one tick so the grid is laid out first.
    fn scroll_cal_to_morning(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(40))
                .await;
            let _ = this.update(cx, |this, cx| {
                // 7 AM near the top; offsets grow negative as content scrolls up.
                this.cal_scroll
                    .set_offset(gpui::point(px(0.), px(-7.0 * HOUR_H)));
                cx.notify();
            });
        })
        .detach();
    }

    fn cal_title(&self) -> String {
        let (start, _) = self.cal_range();
        match self.cal_view {
            CalView::Month => self.cal_anchor.format("%B %Y").to_string(),
            CalView::WorkWeek => {
                let end = start + chrono::Duration::days(4);
                format!("{} – {}", start.format("%b %-d"), end.format("%b %-d, %Y"))
            }
            CalView::Week => {
                let end = start + chrono::Duration::days(6);
                format!("{} – {}", start.format("%b %-d"), end.format("%b %-d, %Y"))
            }
        }
    }

    fn events_on(&self, day: chrono::NaiveDate) -> Vec<&EventVm> {
        self.events
            .iter()
            .filter(|e| e.start.map(|s| s.date_naive() == day).unwrap_or(false))
            .collect::<Vec<_>>()
            .tap_sort()
    }

    /// A day/week view rendered as a real time grid: an hour axis down the left,
    /// events positioned and sized by their start/end times, all-day events in a
    /// header band, and a live "now" line on today's column.
    fn render_time_grid(
        &self,
        start: chrono::NaiveDate,
        days: i64,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        use chrono::{Duration, Timelike};
        let t = Theme::current(cx);
        let app = cx.entity();
        let now = chrono::Local::now();
        let today = now.date_naive();
        let now_frac = now.hour() as f32 + now.minute() as f32 / 60.0;

        // ---- Day header + all-day band ----
        let mut header = h_flex().w_full().border_b_1().border_color(t.border);
        header = header.child(div().w(px(GUTTER_W)).flex_none());
        let mut allday_cells: Vec<AnyElement> = Vec::new();
        let mut any_allday = false;
        for i in 0..days {
            let day = start + Duration::days(i);
            let is_today = day == today;
            header = header.child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .items_center()
                    .py_2()
                    .gap(px(1.))
                    .child(
                        div()
                            .text_size(px(11.))
                            .text_color(t.text_tertiary)
                            .child(day.format("%a").to_string()),
                    )
                    .child(
                        div()
                            .text_size(px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if is_today { t.accent } else { t.text })
                            .child(day.format("%-d").to_string()),
                    ),
            );
            let mut cell = v_flex()
                .flex_1()
                .min_w_0()
                .p(px(2.))
                .gap(px(2.))
                .border_r_1()
                .border_color(t.border);
            for e in self.events_on(day).into_iter().filter(|e| e.all_day) {
                any_allday = true;
                let ev = e.clone();
                cell = cell.child(
                    div()
                        .id(SharedString::from(format!("eva-{}", e.id)))
                        .cursor_pointer()
                        .on_mouse_down(gpui::MouseButton::Left, {
                            let ev = ev.clone();
                            cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                                if e.click_count >= 2 {
                                    this.open_event(ev.clone(), cx);
                                }
                            })
                        })
                        .on_click(cx.listener(move |this, c: &gpui::ClickEvent, _, cx| this.event_clicked(ev.clone(), c, cx)))
                        .child(allday_chip(e, &t, self.prefs.streamer_mode)),
                );
            }
            allday_cells.push(cell.into_any_element());
        }
        let allday_row = any_allday.then(|| {
            let mut row = h_flex()
                .w_full()
                .items_start()
                .border_b_1()
                .border_color(t.border);
            row = row.child(
                div()
                    .w(px(GUTTER_W))
                    .flex_none()
                    .py(px(4.))
                    .pr_2()
                    .text_right()
                    .text_size(px(10.))
                    .text_color(t.text_tertiary)
                    .child("all day"),
            );
            for c in allday_cells {
                row = row.child(c);
            }
            row
        });

        // ---- Time body ----
        let mut gutter = v_flex().w(px(GUTTER_W)).flex_none();
        for h in 0..24u32 {
            gutter = gutter.child(
                div()
                    .h(px(HOUR_H))
                    .w_full()
                    .flex()
                    .justify_end()
                    .items_start()
                    .pr_2()
                    .pt(px(2.))
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(t.text_tertiary)
                            .child(format_hour(h)),
                    ),
            );
        }

        let mut grid = h_flex().w_full().items_start().child(gutter);
        for i in 0..days {
            let day = start + Duration::days(i);
            let is_today = day == today;
            let mut col = div()
                .relative()
                .flex_1()
                .min_w_0()
                .h(px(24.0 * HOUR_H))
                .border_r_1()
                .border_color(t.border);
            // Hour gridlines.
            let mut lines = v_flex().absolute().inset_0();
            for _ in 0..24 {
                lines = lines.child(
                    div()
                        .h(px(HOUR_H))
                        .w_full()
                        .border_t_1()
                        .border_color(t.border),
                );
            }
            col = col.child(lines);
            // Timed events, overlapping ones side by side: each cluster of
            // mutually overlapping events shares the column's width.
            let mut timed: Vec<(f32, f32, &EventVm)> = self
                .events_on(day)
                .into_iter()
                .filter(|e| !e.all_day)
                .filter_map(|e| {
                    let s = e.start?;
                    let sf = s.hour() as f32 + s.minute() as f32 / 60.0;
                    let ef = e
                        .end
                        .map(|en| {
                            if en.date_naive() == day {
                                en.hour() as f32 + en.minute() as f32 / 60.0
                            } else {
                                24.0
                            }
                        })
                        .unwrap_or(sf + 0.5)
                        .max(sf + 0.25);
                    Some((sf, ef, e))
                })
                .collect();
            timed.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
            for (lane, lanes, (sf, ef, e)) in lay_out_lanes(&timed) {
                col = col.child(event_block(
                    e,
                    &t,
                    sf * HOUR_H,
                    ((ef - sf) * HOUR_H).max(18.0),
                    lane,
                    lanes,
                    &app,
                    self.prefs.streamer_mode,
                ));
            }
            // Live "now" line.
            if is_today {
                col = col.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .top(px(now_frac * HOUR_H))
                        .h(px(2.))
                        .bg(t.accent)
                        .child(
                            div()
                                .absolute()
                                .top(px(-3.))
                                .left(px(-3.))
                                .size(px(8.))
                                .rounded_full()
                                .bg(t.accent),
                        ),
                );
            }
            grid = grid.child(col);
        }

        v_flex()
            .size_full()
            .child(header)
            .children(allday_row)
            .child(
                div()
                    .id("cal-body")
                    .flex_1()
                    .overflow_y_scroll()
                    .track_scroll(&self.cal_scroll)
                    .on_scroll_wheel(cx.listener(|this, e: &gpui::ScrollWheelEvent, window, cx| {
                        this.cal_smooth.on_wheel(&ScrollTarget::from(&this.cal_scroll), e, window.viewport_size(), true);
                        cx.notify();
                    }))
                    .map(|d| self.autoscroll_on_middle_click(d, &ScrollTarget::from(&self.cal_scroll), cx))
                    .child(grid),
            )
    }

    fn render_month_grid(
        &self,
        grid_start: chrono::NaiveDate,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        use chrono::Datelike;
        let t = Theme::current(cx);
        let today = chrono::Local::now().date_naive();
        let month = self.cal_anchor.month();
        let weekdays = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
        let mut grid = v_flex().h_full();
        grid = grid.child(
            h_flex().border_b_1().border_color(t.border).children(weekdays.iter().map(|w| {
                div()
                    .flex_1()
                    .py_1()
                    .text_size(px(11.))
                    .text_color(t.text_tertiary)
                    .child(*w)
            })),
        );
        for week in 0..6 {
            let mut row = h_flex().flex_1().min_h_0();
            for dow in 0..7 {
                let day = grid_start + chrono::Duration::days(week * 7 + dow);
                let in_month = day.month() == month;
                let is_today = day == today;
                let mut cell = v_flex()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .p_1()
                    .gap_0p5()
                    .border_1()
                    .border_color(t.border)
                    .when(!in_month, |d| d.opacity(0.45));
                cell = cell.child(
                    div()
                        .text_size(px(12.))
                        .text_color(t.text_secondary)
                        .when(is_today, |d| {
                            d.font_weight(FontWeight::BOLD).text_color(t.accent)
                        })
                        .child(day.format("%-d").to_string()),
                );
                let evs = self.events_on(day);
                for e in evs.iter().take(3) {
                    let ev = (*e).clone();
                    cell = cell.child(
                        div()
                            .id(SharedString::from(format!("evm-{}", e.id)))
                            .map(|d| self.name_clip(d))
                            .text_size(px(11.))
                            .px_1()
                            .rounded_sm()
                            .bg(t.sidebar_item_background)
                            .text_color(t.text_secondary)
                            .cursor_pointer()
                            .on_mouse_down(gpui::MouseButton::Left, {
                                let ev = ev.clone();
                                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                                    if e.click_count >= 2 {
                                        this.open_event(ev.clone(), cx);
                                    }
                                })
                            })
                            .on_click(cx.listener(move |this, c: &gpui::ClickEvent, _, cx| this.event_clicked(ev.clone(), c, cx)))
                            .child(self.name_el(&e.subject)),
                    );
                }
                if evs.len() > 3 {
                    cell = cell.child(
                        div()
                            .text_size(px(11.))
                            .text_color(t.text_tertiary)
                            .child(format!("+{} more", evs.len() - 3)),
                    );
                }
                row = row.child(cell);
            }
            grid = grid.child(row);
        }
        grid
    }
}

/// A compact event card used inside week-view day columns.
/// Format a 0..24 hour as a compact 12-hour label, e.g. `9 AM`, `12 PM`.
fn format_hour(h: u32) -> String {
    let (h12, ap) = match h {
        0 => (12, "AM"),
        1..=11 => (h, "AM"),
        12 => (12, "PM"),
        _ => (h - 12, "PM"),
    };
    format!("{} {}", h12, ap)
}

/// A pill shown in the all-day band above the time grid.
fn allday_chip(e: &EventVm, t: &Theme, streamer: bool) -> AnyElement {
    let mut bg = t.accent;
    bg.a = 0.18;
    div()
        .map(|d| clip_name(d, streamer))
        .px_1()
        .py(px(1.))
        .rounded(px(4.))
        .bg(bg)
        .border_l_2()
        .border_color(t.accent)
        .text_size(px(11.))
        .text_color(t.text)
        .child(title_el(&e.subject, streamer))
        .into_any_element()
}

/// An event positioned within a day column: `top`/`height` are pixel offsets
/// from the top of the 24-hour grid.
/// Assign each (start, end, event) a lane within its cluster of overlapping
/// events, returning `(lane, lanes in cluster, item)`. Input sorted by start.
fn lay_out_lanes<T: Copy>(items: &[(f32, f32, T)]) -> Vec<(usize, usize, (f32, f32, T))> {
    let mut out: Vec<(usize, usize, (f32, f32, T))> = Vec::with_capacity(items.len());
    let mut cluster_start = 0;
    let mut lane_ends: Vec<f32> = Vec::new();
    for (i, &(s, e, item)) in items.iter().enumerate() {
        // No lane still busy at this start: the previous cluster is done.
        if !lane_ends.is_empty() && lane_ends.iter().all(|end| *end <= s) {
            let lanes = lane_ends.len();
            for entry in &mut out[cluster_start..] {
                entry.1 = lanes;
            }
            cluster_start = i;
            lane_ends.clear();
        }
        let lane = match lane_ends.iter().position(|end| *end <= s) {
            Some(l) => {
                lane_ends[l] = e;
                l
            }
            None => {
                lane_ends.push(e);
                lane_ends.len() - 1
            }
        };
        out.push((lane, 1, (s, e, item)));
    }
    let lanes = lane_ends.len().max(1);
    for entry in &mut out[cluster_start..] {
        entry.1 = lanes;
    }
    out
}

fn event_block(
    e: &EventVm,
    t: &Theme,
    top: f32,
    height: f32,
    lane: usize,
    lanes: usize,
    app: &Entity<AppRoot>,
    streamer: bool,
) -> AnyElement {
    // Shared calendars get the second hue so they read apart from your own.
    let hue = if e.calendar.is_some() { t.success } else { t.accent };
    let mut bg = hue;
    bg.a = 0.16;
    let time = e
        .start
        .map(|s| s.format("%-I:%M %p").to_string())
        .unwrap_or_default();
    let subtitle = if e.online {
        "Microsoft Teams".to_string()
    } else {
        e.location.clone()
    };
    let compact = height < 34.0;
    let ev = e.clone();
    let app = app.clone();
    let lanes = lanes.max(1) as f32;
    v_flex()
        .id(SharedString::from(format!("evb-{}", e.id)))
        .absolute()
        .top(px(top))
        .left(gpui::relative(lane as f32 / lanes))
        .w(gpui::relative(1.0 / lanes))
        .h(px(height))
        .overflow_hidden()
        .cursor_pointer()
        // A double-click's second press can land before the flyout from the
        // first has painted; take it here as well as at the flyout's scrim.
        .on_mouse_down(gpui::MouseButton::Left, {
            let (app, ev) = (app.clone(), ev.clone());
            move |e: &gpui::MouseDownEvent, _, cx| {
                if e.click_count >= 2 {
                    app.update(cx, |this, cx| this.open_event(ev.clone(), cx));
                }
            }
        })
        .on_click(move |c: &gpui::ClickEvent, _, cx| {
            app.update(cx, |this, cx| this.event_clicked(ev.clone(), c, cx));
        })
        .px_1()
        .py(px(1.))
        .rounded(px(5.))
        .bg(bg)
        .border_l_2()
        .border_color(hue)
        .child(
            div()
                .map(|d| clip_name(d, streamer))
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.text)
                .child(title_el(&e.subject, streamer)),
        )
        .when(!compact, |d| {
            d.child(
                div()
                    .truncate()
                    .text_size(px(10.))
                    .text_color(t.text_secondary)
                    .child(if subtitle.is_empty() {
                        time.clone()
                    } else {
                        format!("{} · {}", time, subtitle)
                    }),
            )
        })
        .into_any_element()
}

/// Helper to sort a borrowed event list by start time.
trait TapSort {
    fn tap_sort(self) -> Self;
}
impl TapSort for Vec<&EventVm> {
    fn tap_sort(mut self) -> Self {
        self.sort_by_key(|e| e.start);
        self
    }
}

impl Focusable for AppRoot {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for AppRoot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.player_frame = self.player_frame_image(window);
        // Uploads move on their own thread: keep the bars fresh meanwhile.
        if !self.upload_progress.is_empty() {
            window.request_animation_frame();
        }
        let player_image = self.player_frame.clone();
        // TEAMS_DEBUG_DROPZONE keeps the drop zone up for a look at it.
        if self.file_drag_over && !cx.has_active_drag() && std::env::var_os("TEAMS_DEBUG_DROPZONE").is_none() {
            self.file_drag_over = false;
        }
        let frames_debug = std::env::var_os("TEAMS_DEBUG_FRAMES").is_some();
        let render_started = std::time::Instant::now();
        if frames_debug {
            // A render that comes much later than the running average did
            // so because a frame was dropped or something stalled the main
            // thread; log it with its timestamp (the reflow log around it
            // says what else was going on) and flash the on-screen marker.
            // "Typical" is a running average that adapts to whatever rate the
            // window actually runs at (the Xvfb harness manages ~20 fps),
            // with each sample clamped so one stall doesn't skew it. Only
            // frames that were asked for count: a pause while idle isn't a
            // stall.
            let expected = std::mem::take(&mut self.frame_expected);
            if let Some((last, ema)) = self.frame_gap {
                let gap = render_started.duration_since(last).as_secs_f32() * 1000.;
                let (ema, count) = (ema.0, ema.1);
                if expected && count >= 10 && gap > ema * 1.6 {
                    let label = format!("frame gap {gap:.0} ms (typical {ema:.1})");
                    reflow_log(&format!("{label}; autoscroll {}", self.autoscroll.is_some()));
                    self.frame_flash = Some((render_started + Duration::from_millis(250), label));
                }
                let ema = if expected { ema * 0.9 + gap.min(ema * 2.) * 0.1 } else { ema };
                self.frame_gap = Some((render_started, (ema, count + u32::from(expected))));
            } else {
                self.frame_gap = Some((render_started, (16.7, 0)));
            }
            // Frames per second while something keeps notifying (e.g. a
            // scroll animation), and the average time `render()` itself
            // takes, logged to the reflow log once a second.
            let now = render_started;
            let (since, count, ms) = self.frame_counter.get_or_insert((now, 0, 0.));
            *count += 1;
            if now.duration_since(*since) >= Duration::from_secs(1) {
                let mut line = format!("frames/s {} (render avg {:.1} ms)", *count, *ms / (*count as f32).max(1.));
                let summary_started = std::time::Instant::now();
                line.push_str(&frame_profile_summary(window, &mut self.frame_profile_prev));
                let summary_ms = summary_started.elapsed().as_secs_f32() * 1000.;
                if summary_ms > 1. {
                    line.push_str(&format!(", summary took {summary_ms:.1} ms"));
                }
                line.push_str(&longest_polls_summary());
                reflow_log(&line);
                *since = now;
                *count = 0;
                *ms = 0.;
            }
        }
        #[cfg(feature = "frame-profiler")]
        if std::env::var("TEAMS_DEBUG_FRAMES").is_ok_and(|v| v == "overlay")
            && window.debug_frame_overlay_mode() == gpui::DebugFrameOverlayMode::Hidden
        {
            window.set_debug_frame_overlay_mode(gpui::DebugFrameOverlayMode::Full);
        }

        self.body_smudge = self.prefs.streamer_mode.then(|| {
            let t = Theme::current(cx);
            let family = window.text_style().font().family;
            super::streamer::SmudgeStyle::new(window, &family, 400., gpui::FontStyle::Normal, 14., 14. * 1.5, t.text)
        });
        self.known_names = if self.prefs.streamer_mode { self.collect_known_names() } else { Vec::new() };
        if self.pending_clear {
            self.pending_clear = false;
            self.input
                .update(cx, |state, cx| state.set_value("", window, cx));
        }
        if let Some(text) = self.pending_prefill.take() {
            // Editing continues from the end of the text, not its start.
            let end = text.len();
            self.input.update(cx, |state, cx| {
                state.set_value(&text, window, cx);
                state.set_selected_range(end..end, cx);
            });
        }
        if let Some(text) = self.pending_prefill_status.take() {
            let handle = self.status_input.read(cx).focus_handle(cx);
            self.status_input
                .update(cx, |state, cx| state.set_value(&text, window, cx));
            window.focus(&handle, cx);
        }

        let was_active = std::mem::replace(&mut self.window_active, window.is_window_active());
        // Coming back to the window with a chat open answers that chat's
        // notification, as clicking it would have.
        if self.window_active && !was_active {
            if let Some(open) = self.selected.clone() {
                cx.dismiss_system_notification(&open);
            }
        }
        // Reactor-bar hover grace: unmount only after the pointer has been
        // off both the bubble and the bar for a beat. While the message's
        // menu or picker is open the bar is pinned; when that closes, the
        // grace starts (a move over the bubble or bar re-arms it).
        let pinned = self.hover_pinned_now();
        let pointer = window.mouse_position();
        // A bubble half-scrolled under the header still reports its full
        // bounds; only the part inside the column counts.
        let clip = self.transcript_zone.get();
        match self.msg_hover.tick(pinned, pointer, clip) {
            Tick::Closed => self.hovered_msg = None,
            Tick::Waiting => window.request_animation_frame(),
            Tick::Idle => {}
        }
        if self.seen_hover.tick(false, pointer, clip) == Tick::Waiting {
            window.request_animation_frame();
        }
        if self.reaction_hover.tick(false, pointer, clip) == Tick::Waiting {
            window.request_animation_frame();
        }
        self.advance_pending_jump(window, cx);
        self.sync_meeting_peek(cx);
        if let Some((_, at)) = self.flash_msg {
            if at.elapsed() > FLASH {
                self.flash_msg = None;
            } else {
                window.request_animation_frame();
            }
        }
        // Middle-click autoscroll: step it every frame while a session runs.
        if let Some(auto) = &mut self.autoscroll {
            auto.tick(std::time::Instant::now(), window.scale_factor());
            window.request_animation_frame();
        }
        // Step any eased wheel scroll; keep frames coming while one is live.
        let animating = self.sidebar_smooth.tick(&ScrollTarget::from(self.sidebar_scroll.base_handle()))
            | self.transcript_smooth.tick(&ScrollTarget::from(&self.transcript_list))
            | self.cal_smooth.tick(&ScrollTarget::from(&self.cal_scroll))
            | self.settings_smooth.tick(&ScrollTarget::from(&self.settings_scroll))
            | self.thread_smooth.tick(&ScrollTarget::from(&self.thread_scroll))
            | self.viewer_smooth.tick(&uniform_target(&self.viewer_scroll))
            | self.emoji_smooth.tick(&uniform_target(&self.emoji_scroll));
        if animating {
            window.request_animation_frame();
        }
        if self.thread_slide.is_some() {
            window.request_animation_frame();
        }
        self.frame_expected = animating
            || self.autoscroll.is_some()
            || self.sidebar_slide.is_some()
            || self.thread_slide.is_some()
            || self.frame_flash.is_some();
        if self.settings_page.is_some() {
            let settings = self.render_settings(window, cx);
            let root = self.with_frame_hud(self.with_autoscroll(div().size_full().child(settings), cx), window);
            self.note_render_time(render_started);
            return super::chrome::window_frame(root.into_any_element(), window, cx);
        }
        let t = Theme::current(cx);
        let body = match self.view {
            AppView::Calendar => self.render_calendar(cx).into_any_element(),
            AppView::Chat => self.render_transcript(cx).into_any_element(),
        };
        let main = v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(t.canvas)
            .child(self.render_topbar(window, cx))
            .child(div().flex_1().min_h_0().child(body));

        // Waku-style panel slide: ease the sidebar's rendered width toward its
        // target; while a tween is live, keep frames coming.
        let target = if self.sidebar_collapsed { 0.0 } else { SIDEBAR_W };
        let width = match self.sidebar_slide.as_ref().and_then(|s| s.width_toward(target)) {
            Some(w) => {
                window.request_animation_frame();
                w
            }
            None => {
                self.sidebar_slide = None;
                target
            }
        };
        self.sidebar_rendered_width = width;

        if self.search_open && std::mem::take(&mut self.search_focus_pending) {
            let handle = self.search.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
        if self.reaction_picker.is_some() && std::mem::take(&mut self.emoji_focus_pending) {
            let handle = self.emoji_search.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
        if self.new_section_dialog.is_some() && std::mem::take(&mut self.new_section_focus_pending) {
            let handle = self.section_name_input.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
        if self.open_thread.is_some() && std::mem::take(&mut self.thread_focus_pending) {
            let handle = self.thread_input.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
        if self.view == AppView::Chat && !self.search_open && std::mem::take(&mut self.composer_focus_pending) {
            let handle = self.input.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
        if std::mem::take(&mut self.thread_clear_pending) {
            self.thread_input.update(cx, |state, cx| state.set_value("", window, cx));
        }
        if let Some(text) = self.thread_prefill_pending.take() {
            let end = text.len();
            self.thread_input.update(cx, |state, cx| {
                state.set_value(text, window, cx);
                state.set_selected_range(end..end, cx);
            });
        }
        if std::mem::take(&mut self.video_focus_pending) && self.video_player.is_some() {
            window.focus(&self.video_focus, cx);
        }
        if let Some(text) = self.composer_insert_pending.take() {
            self.input.update(cx, |state, cx| state.insert(text, window, cx));
            let handle = self.input.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
        if let Some((range, text)) = self.composer_replace_pending.take() {
            self.input.update(cx, |state, cx| {
                state.set_selected_range(range, cx);
                state.replace(text, window, cx);
            });
            let handle = self.input.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
        let content = div()
            .size_full()
            .relative()
            .bg(t.canvas)
            .text_color(t.text)
            .track_focus(&self.focus_handle)
            // Ahead of the focused TextView's own Copy: a selection spanning
            // messages goes out as a markdown transcript.
            // Up in an empty composer edits the last thing I said. The
            // composer binds Up to cursor movement, and a bound keystroke
            // becomes its action before any key-down listener sees it, so
            // the action is taken here, ahead of the composer, and let
            // through whenever there is text to move around in.
            .capture_action(cx.listener(|this, _: &gpui_component::input::MoveUp, window, cx| {
                if this.mention_picker.is_some() {
                    this.move_mention_selection(-1, cx);
                    cx.stop_propagation();
                    return;
                }
                let composer_empty_and_focused = {
                    let input = this.input.read(cx);
                    input.value().trim().is_empty() && input.focus_handle(cx).is_focused(window)
                };
                if this.view != AppView::Chat || this.editing_msg.is_some() || !composer_empty_and_focused {
                    return;
                }
                if let Some(ix) = this.messages.iter().rposition(|m| m.from_me && m.recording.is_none() && !m.pending) {
                    this.start_edit(MsgLoc::Feed(ix), cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &gpui_component::input::MoveDown, _, cx| {
                if this.mention_picker.is_some() {
                    this.move_mention_selection(1, cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &gpui_component::input::Escape, _, cx| {
                if this.mention_picker.is_some() {
                    this.set_mention_picker(None, cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &gpui_component::input::Copy, window, cx| {
                let selection = gpui_base::TextSelection::selected_text(window, cx).trim().to_string();
                if let Some(markdown) = this.selection_as_markdown(&selection) {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(markdown));
                    cx.stop_propagation();
                }
            }))
            // Files dropped onto the window: images are staged on the
            // composer like pasted ones.
            .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, _, cx| {
                this.file_drag_over = false;
                if this.selected.is_some() {
                    this.stage_files(paths.paths(), cx);
                }
                cx.notify();
            }))
            // Files carried over the window light the drop zone; the drag
            // leaving the window (or ending) puts it out, see `render`.
            .on_drag_move(cx.listener(|this, _: &gpui::DragMoveEvent<gpui::ExternalPaths>, _, cx| {
                if !this.file_drag_over {
                    this.file_drag_over = true;
                    cx.notify();
                }
            }))
            // Pasted images are staged on the composer; text falls through
            // to the input as usual.
            .capture_action(cx.listener(|this, _: &gpui_component::input::Paste, _, cx| {
                if this.selected.is_none() {
                    return;
                }
                let Some(item) = cx.read_from_clipboard() else { return };
                let images: Vec<gpui::Image> = item
                    .into_entries()
                    .filter_map(|entry| match entry {
                        gpui::ClipboardEntry::Image(image) => Some(image),
                        _ => None,
                    })
                    .collect();
                if images.is_empty() {
                    return;
                }
                for image in images {
                    let dims = image_dimensions(&image.bytes);
                    let name = format!("image.{}", image.format.extension());
                    let anonymise = this.prefs.anonymise_file_names;
                    this.pending_images.push(PendingImage::new(image.bytes, image.format, dims, name, anonymise));
                }
                cx.notify();
                cx.stop_propagation();
            }))
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                let ks = &ev.keystroke;
                if ks.modifiers.control && ks.key == "k" {
                    this.open_search(cx);
                    cx.stop_propagation();
                } else if ks.modifiers.alt && !ks.modifiers.control && (ks.key == "up" || ks.key == "down") {
                    // Alt+Up / Alt+Down walk the sidebar.
                    this.select_adjacent_conversation(ks.key == "down", cx);
                    cx.stop_propagation();
                } else if ks.key == "space" && this.video_player.is_some() && this.video_focus.is_focused(window) {
                    // Space plays and pauses the video that has focus.
                    if let Some(p) = this.video_player.as_mut().and_then(|v| v.player.as_mut()) {
                        p.toggle();
                    }
                    cx.notify();
                    cx.stop_propagation();
                } else if ks.key == "escape" && this.video_player.is_some() {
                    this.video_player = None;
                    cx.notify();
                } else if ks.key == "escape" && this.text_viewer.is_some() {
                    this.text_viewer = None;
                    this.autoscroll = None;
                    cx.notify();
                } else if ks.key == "escape" && this.recap.is_some() {
                    this.recap = None;
                    cx.notify();
                    cx.stop_propagation();
                } else if ks.key == "escape"
                    && (this.reaction_picker.is_some()
                        || this.msg_menu.is_some()
                        || this.image_menu.is_some()
                        || this.sidebar_menu.is_some()
                        || this.event_flyout.is_some()
                        || this.presence_menu.is_some()
                        || this.members_menu.is_some()
                        || this.calendars_menu.is_some())
                {
                    this.reaction_picker = None;
                    this.autoscroll = None;
                    this.msg_menu = None;
                    this.image_menu = None;
                    this.sidebar_menu = None;
                    this.event_flyout = None;
                    this.presence_menu = None;
                    this.members_menu = None;
                    this.calendars_menu = None;
                    this.status_editing = false;
                    cx.notify();
                    cx.stop_propagation();
                } else if ks.key == "escape" && (this.editing_msg.is_some() || this.composing_reply.is_some() || !this.pending_images.is_empty()) && !this.search_open && this.event_modal.is_none() {
                    this.cancel_compose_context(cx);
                    cx.stop_propagation();
                } else if ks.key == "escape" && this.event_modal.is_some() {
                    this.event_modal = None;
                    cx.notify();
                    cx.stop_propagation();
                } else if ks.key == "escape" && this.duration_dialog.is_some() {
                    this.duration_dialog = None;
                    cx.notify();
                    cx.stop_propagation();
                } else if ks.key == "escape" && this.new_section_dialog.is_some() {
                    this.new_section_dialog = None;
                    cx.notify();
                    cx.stop_propagation();
                } else if ks.key == "escape" && this.open_thread.is_some() {
                    this.open_thread = None;
                    cx.notify();
                    cx.stop_propagation();
                } else if ks.key == "escape" && this.search_open {
                    this.close_search(cx);
                    cx.stop_propagation();
                }
            }))
            .child(
                h_flex()
                    .size_full()
                    .when(width > 0.5, |r| {
                        r.child(
                            div()
                                .w(px(width))
                                .h_full()
                                .flex_none()
                                .overflow_hidden()
                                .child(self.render_sidebar_view(cx)),
                        )
                    })
                    .child(main),
            )
            .when(self.search_open, |d| d.child(self.render_search_overlay(cx)))
            .when_some(self.event_modal.clone(), |d, e| d.child(self.render_event_modal(&e, cx)))
            .when_some(self.event_flyout.clone(), |d, (e, pos)| d.child(self.render_event_flyout(e, pos, cx)))
            .when_some(self.reaction_picker.clone(), |d, (id, pos)| d.child(self.render_reaction_picker(id, pos, cx)))
            .when_some(self.msg_menu.clone(), |d, (loc, pos)| d.child(self.render_msg_menu(loc, pos, window, cx)))
            .when_some(self.sidebar_menu.clone(), |d, m| d.child(self.render_sidebar_menu(m, cx)))
            .when_some(self.presence_menu, |d, pos| d.child(self.render_presence_menu(pos, cx)))
            .when_some(self.duration_dialog, |d, draft| d.child(self.render_duration_dialog(draft, cx)))
            .when_some(self.new_section_dialog.clone(), |d, conv| d.child(self.render_new_section_dialog(conv, cx)))
            .when_some(self.calendars_menu, |d, pos| d.child(self.render_calendars_menu(pos, cx)))
            .when_some(self.members_menu, |d, pos| d.child(self.render_members_menu(pos, cx)))
            .when_some(self.lightbox.clone(), |d, oid| {
                d.child(self.render_lightbox(&oid, window, cx))
            })
            // Above the lightbox: the image menu opens from there too.
            .when_some(self.image_menu.clone(), |d, (oid, pos)| d.child(self.render_image_menu(oid, pos, cx)))
            .when_some(self.recap.clone(), |d, view| d.child(self.render_recap(&view, cx)))
            .when_some(self.text_viewer.clone(), |d, view| d.child(self.render_text_viewer(&view, cx)))
            .when(self.video_player.as_ref().is_some_and(|v| !v.inline), |d| d.child(self.render_video_player(player_image.clone(), cx)))
            .when(self.call.is_some() && !self.call_in_own_window(), |d| d.child(self.render_call_overlay(window, cx)))
            .when(self.prejoin.is_some() && !self.call_in_own_window(), |d| d.child(self.render_prejoin(window, cx)));
        let content = self.with_frame_hud(self.with_autoscroll(content, cx), window);
        self.note_render_time(render_started);
        super::chrome::window_frame(content.into_any_element(), window, cx)
    }
}

impl AppRoot {
    fn render_message(
        &self,
        msg: &MessageVm,
        ix: usize,
        is_last_own: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(event) = &msg.call_event {
            return self.render_call_event(msg, event, cx);
        }
        // The hover "reactor" bar floats in this message's own top padding,
        // anchored to the bubble column so hovering beside the bubble does
        // nothing.
        // Deferred, so it would draw over the lightbox: not while that's open.
        let toolbar = (self.hovered_msg == Some(MsgLoc::Feed(ix)) && self.lightbox.is_none()).then(|| self.render_msg_toolbar(MsgLoc::Feed(ix), cx));
        let t = Theme::current(cx);
        let entity = cx.entity();
        let html = self.body_html(msg);
        let on_link = move |url: &SharedString, event: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                // A right-click is for the context menu, not a visit (without
                // this it joined meetings); left and middle open, like a
                // browser.
                let activates = match event {
                    gpui::ClickEvent::Mouse(c) => {
                        matches!(c.up.button, gpui::MouseButton::Left | gpui::MouseButton::Middle)
                    }
                    gpui::ClickEvent::Keyboard(_) => true,
                    gpui::ClickEvent::Touch(t) => !t.long_press,
                };
                if !activates {
                    return;
                }
                if url.starts_with("mention:") {
                    return;
                }
                if is_meeting_link(url) {
                    entity.update(cx, |this, cx| this.start_call(url, cx));
                } else {
                    cx.open_url(url);
                }
        };
        // Code blocks are drawn apart from the prose: the HTML renderer would
        // flatten their whitespace and line breaks.
        let body = if let Some(card) = &msg.recording {
            self.render_recording_card(msg, card, &t, cx)
        } else {
            let mut body_col = v_flex().gap(px(6.));
            for (n, segment) in crate::util::split_code_blocks(&html).into_iter().enumerate() {
                body_col = body_col.child(match segment {
                    BodySegment::Html(h) => {
                        let key = format!("m-{}-{n}", msg.id);
                        // The state held in `body_states` when it has this
                        // text; a throwaway keyed one otherwise.
                        let view = match self.body_states.get(&key) {
                            Some((last, state)) if *last == h => TextView::new(state),
                            _ => TextView::html(SharedString::from(key), h),
                        };
                        view.selectable(true).on_link_click(on_link.clone()).into_any_element()
                    }
                    BodySegment::Code { language, code } => self.render_code_block(&msg.id, n, language.as_deref(), code, &t, cx),
                });
            }
            body_col.into_any_element()
        };
        // Sending, Not sent, Sent or Seen under our newest message.
        let receipt: Option<Receipt> = if msg.pending {
            Some(if self.failed_send.is_some() && !self.sending { Receipt::Failed } else { Receipt::Sending })
        } else {
            is_last_own.then(|| self.is_seen(msg)).flatten().map(|seen| if seen { Receipt::Seen } else { Receipt::Sent })
        };
        // In a group, who has read this far (a 1:1 needs no list).
        let seen_by: Vec<(String, String)> = match (receipt, self.selected.as_deref().and_then(|id| self.find_chat(id))) {
            (Some(Receipt::Seen), Some(chat)) if chat.user_id.is_none() && chat.member_ids.len() >= 2 => {
                let id_ms = msg.id.parse::<i64>().unwrap_or(i64::MAX);
                let mut people: Vec<(String, String)> = chat
                    .member_ids
                    .iter()
                    .filter(|id| self.read_by_member.get(*id).is_some_and(|ms| *ms >= id_ms))
                    .map(|id| (id.clone(), self.names.get(id).cloned().unwrap_or_else(|| "Unknown".into())))
                    .collect();
                people.sort_by_key(|(_, name)| name.to_lowercase());
                people
            }
            _ => Vec::new(),
        };
        // Standalone emoji play their animated artwork bare (no bubble), like
        // Teams; until it loads, the static bubble below is the fallback.
        let anim = msg
            .standalone_emoji
            .as_ref()
            .and_then(|k| self.emoji_anim.get(k))
            .cloned();

        // An image-only message is just its images: no empty bubble, and the
        // images themselves are the hover and right-click target.
        let image_only = msg.standalone_emoji.is_none()
            && msg.reply.is_none()
            && msg.recording.is_none()
            && !msg.images.is_empty()
            && !msg.html.contains("<img")
            && html_to_text(&msg.html).trim().is_empty();
        let align_end = msg.from_me;
        // Images go inside the bubble under the text, or stand alone when
        // there is no text; a little air above them either way.
        let images: Vec<AnyElement> = self
            .render_msg_images(msg, &t, 380., cx)
            .into_iter()
            .map(|img| div().pt(px(6.)).child(img).into_any_element())
            .collect();
        let (bubble_images, bare_images): (Vec<AnyElement>, Vec<AnyElement>) =
            if image_only { (Vec::new(), images) } else { (images, Vec::new()) };
        let file_cards = self.render_file_cards(msg, &t, cx);
        if msg.from_me {
            // Own messages: right-aligned rounded bubble.
            return h_flex()
                .w_full()
                .justify_end()
                .child(
                    v_flex()
                        .relative()
                        .pt(px(12.))
                        .max_w(px(560.))
                        // Narrow transcripts (thread panel open): shrink and
                        // wrap rather than overflow off the left edge.
                        .min_w_0()
                        .max_w_full()
                        .items_end()
                        .gap(px(2.))
                        .when_some(msg.forwarded.as_ref(), |d, fwd| {
                            d.child(self.render_forward_header(fwd, cx))
                        })
                        .child(
                            div()
                                .id(("hz", ix))
                                .relative()
                                .min_w_0()
                                .max_w_full()
                                .when(self.hovered_msg == Some(MsgLoc::Feed(ix)), |d| d.child(zone_recorder(&self.msg_hover.anchor_zone)))
                                .on_hover(cx.listener(move |this, h: &bool, _, cx| this.note_hover(MsgLoc::Feed(ix), *h, cx)))
                                .on_mouse_move(cx.listener(move |this, _, _, cx| this.note_hover(MsgLoc::Feed(ix), true, cx)))
                                .on_mouse_down(
                                    gpui::MouseButton::Right,
                                    cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| this.open_msg_menu(MsgLoc::Feed(ix), e.position, cx)),
                                )
                                .child(
                                    v_flex()
                                        .gap(px(6.))
                                        .map(|col| if align_end { col.items_end() } else { col.items_start() })
                                        .when(!image_only, |col| {
                                            col.child(if let Some(key) = &msg.standalone_emoji {
                                                // Fixed 40x40 slot whether the animated artwork has
                                                // loaded yet or not, so the swap never reflows the
                                                // transcript.
                                                standalone_emoji_el(&msg.id, key, anim)
                                            } else {
                                                // The pixel max_w must be on the bubble itself: an
                                                // auto-width div sizes to max-content, so list-heavy
                                                // HTML would otherwise lay out unwrapped and overflow
                                                // the transcript (percentage caps collapse here since
                                                // the parent's width is content-determined).
                                                div()
                                                    // Lists report min-content width inside an
                                                    // auto-sized bubble (every word wraps); pin
                                                    // list-bearing bubbles to the cap instead.
                                                    .map(|d| if msg.html.contains("<li") { d.w(px(560.)) } else { d.max_w(px(560.)) })
                                                    .rounded(px(12.))
                                                    // A recording card frames itself; no bubble around it.
                                                    .when(msg.recording.is_none(), |d| d.bg(t.raised).px(px(12.)).py(px(8.)))
                                                    .text_size(px(14.))
                                                    .text_color(t.text)
                                                    .when_some(msg.reply.as_ref(), |d, r| d.child(self.render_reply_card(r, t)))
                                                    .children(self.subject_el(msg, &t))
                                                    .child(body)
                                                    .relative()
                                                    .children(self.flash_overlay(&msg.id, &t))
                                                    // Images sent with text sit inside the bubble,
                                                    // under it, as the official client lays them out.
                                                    .children(bubble_images)
                                                    .children(file_cards)
                                                    .into_any_element()
                                            })
                                        })
                                        .children(bare_images),
                                )
                                // Last, so it paints over the bubble (absolute;
                                // no part in the layout).
                                .children(toolbar),
                        )
                        .when(!msg.reactions.is_empty(), |d| {
                            // Overlap the badge onto the bubble's bottom edge,
                            // like Teams, instead of floating detached below it.
                            d.child(
                                div()
                                    .mt(px(-11.))
                                    .pr(px(8.))
                                    .child(self.render_reactions(msg, t, cx)),
                            )
                        })
                        .children(self.render_thread_pill(msg, &t, cx))
                        .child(
                            h_flex()
                                .gap(px(6.))
                                .items_center()
                                .child(
                                    div()
                                        .text_size(px(11.))
                                        .text_color(t.text_ghost)
                                        .child(msg.time.clone()),
                                )
                                .when_some(receipt, |d, receipt| {
                                    let (label, color) = match receipt {
                                        Receipt::Seen => ("Seen", t.accent),
                                        Receipt::Sent => ("Sent", t.text_ghost),
                                        Receipt::Sending => ("Sending", t.text_ghost),
                                        Receipt::Failed => ("Not sent", t.danger),
                                    };
                                    let listed = !seen_by.is_empty();
                                    d.child(
                                        div()
                                            .id(("seen", ix))
                                            .relative()
                                            .text_size(px(10.))
                                            .text_color(color)
                                            .child(label)
                                            .when(listed, |d| {
                                                d.cursor_pointer()
                                                    .child(zone_recorder(&self.seen_hover.anchor_zone))
                                                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                                                        if this.seen_hover.note_anchor(*h, false) {
                                                            cx.notify();
                                                        }
                                                    }))
                                                    .on_mouse_move(cx.listener(|this, _, _, cx| {
                                                        if this.seen_hover.note_anchor(true, false) {
                                                            cx.notify();
                                                        }
                                                    }))
                                            })
                                            .when(listed && self.seen_hover.is_open(), |d| {
                                                d.child(self.render_seen_by(&seen_by, &t, cx))
                                            }),
                                    )
                                }),
                        ),
                )
                .into_any_element();
        }

        // Incoming: avatar on the left, sender + time header, then body.
        let avatar = self.avatar_el(
            &self.shown_name(&msg.sender),
            msg.sender_id.as_deref().unwrap_or(&msg.sender),
            msg.sender_id.as_deref(),
            32.,
            cx,
        );
        h_flex()
            .w_full()
            .gap(px(10.))
            .items_start()
            .child(div().pt(px(14.)).child(avatar))
            .child(
                v_flex()
                    .relative()
                    .pt(px(12.))
                    .min_w_0()
                    .items_start()
                    .gap(px(3.))
                    .child(
                        h_flex()
                            .gap(px(6.))
                            .items_baseline()
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(t.text)
                                    .child(self.name_el(&msg.sender)),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(t.text_ghost)
                                    .child(msg.time.clone()),
                            ),
                    )
                    .when_some(msg.forwarded.as_ref(), |d, fwd| {
                        d.child(self.render_forward_header(fwd, cx))
                    })
                    .child(
                        div()
                            .id(("hz-in", ix))
                            .relative()
                            .when(self.hovered_msg == Some(MsgLoc::Feed(ix)), |d| d.child(zone_recorder(&self.msg_hover.anchor_zone)))
                            .on_hover(cx.listener(move |this, h: &bool, _, cx| this.note_hover(MsgLoc::Feed(ix), *h, cx)))
                            .on_mouse_move(cx.listener(move |this, _, _, cx| this.note_hover(MsgLoc::Feed(ix), true, cx)))
                            .on_mouse_down(
                                gpui::MouseButton::Right,
                                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| this.open_msg_menu(MsgLoc::Feed(ix), e.position, cx)),
                            )
                            .child(
                                v_flex()
                                    .gap(px(6.))
                                    .map(|col| if align_end { col.items_end() } else { col.items_start() })
                                    .when(!image_only, |col| {
                                        col.child(if let Some(key) = &msg.standalone_emoji {
                                            standalone_emoji_el(&msg.id, key, anim)
                                        } else {
                                            div()
                                                .map(|d| if msg.html.contains("<li") { d.w(px(560.)) } else { d.max_w(px(560.)) })
                                                .rounded(px(12.))
                                                // A recording card frames itself; no bubble around it.
                                                .when(msg.recording.is_none(), |d| d.bg(t.raised).px(px(12.)).py(px(8.)))
                                                .text_size(px(14.))
                                                .text_color(t.text)
                                                .when_some(msg.reply.as_ref(), |d, r| d.child(self.render_reply_card(r, t)))
                                                .children(self.subject_el(msg, &t))
                                                    .child(body)
                                                    .relative()
                                                    .children(self.flash_overlay(&msg.id, &t))
                                                .children(bubble_images)
                                                .children(file_cards)
                                                .into_any_element()
                                        })
                                    })
                                    .children(bare_images),
                            )
                            .children(toolbar),
                    )
                    .when(!msg.reactions.is_empty(), |d| {
                        d.child(
                            div()
                                .mt(px(-11.))
                                .ml(px(8.))
                                .child(self.render_reactions(msg, t, cx)),
                        )
                    })
                    .children(self.render_thread_pill(msg, &t, cx)),
            )
            .into_any_element()
    }

    /// A "Forwarded from <name> · <time>" header, clickable to open the source.
    fn render_forward_header(&self, fwd: &ForwardContext, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        let name = self
            .names
            .get(&fwd.sender_id)
            .cloned()
            .unwrap_or_else(|| "someone".into());
        let when = fwd
            .time
            .as_deref()
            .map(short_time)
            .unwrap_or_default();
        let label = if when.is_empty() {
            format!("↪ Forwarded from {name}")
        } else {
            format!("↪ Forwarded from {name} · {when}")
        };
        let thread = fwd.thread_id.clone();
        let target = fwd.message_id.clone();
        let name2 = name.clone();
        div()
            .id(SharedString::from(format!("fwd-{}", fwd.sender_id)))
            .text_size(px(11.5))
            .text_color(t.text_tertiary)
            .when(thread.is_some(), |d| {
                d.cursor_pointer().hover(|d| d.text_color(t.accent)).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if let Some(tid) = thread.clone() {
                            this.jump_to_message(tid, target.clone(), name2.clone(), cx);
                        }
                    },
                ))
            })
            .child(label)
            .into_any_element()
    }

    /// Rendered inline images for a message (only those already fetched).
    fn render_msg_images(
        &self,
        msg: &MessageVm,
        t: &Theme,
        max_w: f32,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        msg.images
            .iter()
            .filter_map(|im| {
                // Fit the declared size within the same box the image renders
                // at, so a placeholder of that exact size holds the layout
                // steady until the bytes arrive (no scroll jump on load). When
                // the HTML declares no size, fall back to the decoded intrinsic
                // dimensions (available once bytes arrive), else a fixed guess —
                // never zero, so late loads can't insert unreserved height.
                let fit = |(w, h): (f32, f32)| {
                    let scale = (max_w / w).min(320. / h).min(1.0);
                    (w * scale, h * scale)
                };
                let (w, h) = im
                    .w
                    .zip(im.h)
                    .or_else(|| self.msg_image_dims.get(&im.id).copied())
                    .map(fit)
                    .unwrap_or((max_w, 240.));
                if let Some(url) = &im.url {
                    // Fetched, decoded and (for a GIF) animated by gpui's
                    // image loader; sized from the tag's declared size. The
                    // id matters: the frame index is element state, and
                    // gpui only steps (and requests frames for) an image
                    // that has one.
                    return Some(
                        div()
                            .w(px(w))
                            .h(px(h))
                            .mt(px(4.))
                            .rounded(px(8.))
                            .overflow_hidden()
                            .bg(t.sidebar_item_background)
                            .child(
                                gpui::img(gpui::SharedUri::from(url.clone()))
                                    .id(SharedString::from(format!("remote-{}", im.id)))
                                    .size_full()
                                    .object_fit(gpui::ObjectFit::Contain),
                            )
                            .into_any_element(),
                    );
                }
                let oid1 = im.id.clone();
                let oid2 = im.id.clone();
                match self.msg_images.get(&im.id) {
                    Some(image) => Some(
                        div()
                            .id(SharedString::from(format!("img-{}", im.id)))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.lightbox = Some(oid1.clone());
                                this.lightbox_zoom = 1.0;
                                this.lightbox_pan = (0., 0.);
                                this.fetch_message_image_fullsize(oid1.clone(), cx);
                                cx.notify();
                            }))
                            // Right-click on the picture itself is the image
                            // menu, not the message's: stop it here so the
                            // bubble's handler doesn't open that one too.
                            .on_mouse_down(
                                gpui::MouseButton::Right,
                                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                                    this.open_image_menu(oid2.clone(), e.position, cx);
                                    cx.stop_propagation();
                                }),
                            )
                            .w(px(w))
                            .h(px(h))
                            .mt(px(4.))
                            .child(gpui::img(image.clone()).rounded(px(8.)).size_full())
                            .into_any_element(),
                    ),
                    None => Some(
                        div()
                            .w(px(w))
                            .h(px(h))
                            .rounded(px(8.))
                            .mt(px(4.))
                            .bg(t.sidebar_item_background)
                            .into_any_element(),
                    ),
                }
            })
            .collect()
    }

    /// Cursor-anchored zoom, ported from Zed's image viewer: keep the point
    /// under `center` stationary while the scale changes.
    fn lightbox_set_zoom(&mut self, new_zoom: f32, center: Option<(f32, f32)>, viewport: (f32, f32)) {
        let old_zoom = self.lightbox_zoom;
        self.lightbox_zoom = new_zoom.clamp(1.0, 20.0);
        if let Some((cx_, cy)) = center {
            let rel = (cx_ - viewport.0 / 2., cy - viewport.1 / 2.);
            let off = (rel.0 - self.lightbox_pan.0, rel.1 - self.lightbox_pan.1);
            let ratio = self.lightbox_zoom / old_zoom;
            self.lightbox_pan.0 += off.0 * (1.0 - ratio);
            self.lightbox_pan.1 += off.1 * (1.0 - ratio);
        }
        if self.lightbox_zoom <= 1.0 + f32::EPSILON {
            self.lightbox_pan = (0., 0.);
        }
    }

    /// Full-window dimmed overlay showing one message image at full available
    /// resolution. Scroll wheel and pinch zoom anchored at the cursor (fit →
    /// A round icon button for the call surfaces (44px, label underneath).
    fn call_button(
        id: &'static str,
        icon_name: &'static str,
        label: &'static str,
        bg: Hsla,
        fg: Hsla,
        enabled: bool,
        t: Theme,
    ) -> gpui::Stateful<gpui::Div> {
        v_flex()
            .id(id)
            .items_center()
            .gap(px(6.))
            .when(enabled, |d| d.cursor_pointer())
            .when(!enabled, |d| d.opacity(0.4))
            .child(
                div()
                    .size(px(44.))
                    .rounded_full()
                    .bg(bg)
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(enabled, |d| d.hover(|d| d.opacity(0.85)))
                    .child(icon(icon_name, 20., fg)),
            )
            .child(div().text_size(px(11.)).text_color(t.text_secondary).child(label))
    }

    /// Pre-join screen: preview yourself, pick devices, decide mute, then join.
    fn render_prejoin(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        // Camera frame → GPU image first (needs `&mut self` for the cache).
        let cam_frame = self.prejoin.as_ref().and_then(|p| p.camera_preview.as_ref().and_then(|c| c.frame()));
        let cam_img = cam_frame.map(|f| self.video_image(LOCAL_PREVIEW, &f));
        let Some(pre) = &self.prejoin else {
            return div().into_any_element();
        };
        if !pre.focus.is_focused(window) {
            window.focus(&pre.focus, cx);
        }
        let level = pre.preview.as_ref().map(|p| p.level()).unwrap_or(0.0);
        let speaking = pre.preview.as_ref().is_some_and(|p| p.is_speaking());
        let mic_on = pre.mic_on;
        let camera_on = pre.camera_on;
        let has_camera = !pre.cameras.is_empty();
        let mic_name = PreJoin::device_name(&pre.inputs, pre.mic_device.as_deref());
        let spk_name = PreJoin::device_name(&pre.outputs, pre.speaker_device.as_deref());
        let cam_default = pre.camera_default_label();
        let cam_id = pre.camera_device.map(|i| i.to_string());
        let cam_name = PreJoin::device_name_or(&pre.cameras, cam_id.as_deref(), &cam_default);

        // A device row: label, current choice, chevron; expands into the list.
        let device_row = |which: DevicePicker,
                          label: &'static str,
                          current: String,
                          list: &[AudioDevice],
                          selected: Option<&str>,
                          default_label: String,
                          open: bool,
                          cx: &mut Context<Self>| {
            let mut col = v_flex().gap(px(2.));
            col = col.child(
                h_flex()
                    .id(SharedString::from(format!("prejoin-dev-{label}")))
                    .h(px(36.))
                    .px(px(12.))
                    .gap(px(10.))
                    .items_center()
                    .rounded(px(8.))
                    .cursor_pointer()
                    .hover(|d| d.bg(t.overlay))
                    .when(open, |d| d.bg(t.overlay))
                    .child(icon(
                        match which {
                            DevicePicker::Mic => "mic",
                            DevicePicker::Speaker => "volume-2",
                            DevicePicker::Camera => "video",
                        },
                        15.,
                        t.text_secondary,
                    ))
                    .child(div().text_size(px(12.)).text_color(t.text_tertiary).w(px(78.)).child(label))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(px(13.))
                            .text_color(t.text)
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .overflow_hidden()
                            .child(current),
                    )
                    .child(icon("chevron-down", 14., t.text_tertiary))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        // Don't let this click reach the card, whose handler
                        // closes any open picker (that's for clicks elsewhere).
                        cx.stop_propagation();
                        if let Some(p) = &mut this.prejoin {
                            p.picker = if p.picker == Some(which) { None } else { Some(which) };
                            cx.notify();
                        }
                    })),
            );
            if open {
                let mut options = v_flex()
                    .id(SharedString::from(format!("prejoin-list-{label}")))
                    .w(px(480.))
                    .max_h(px(240.))
                    .p(px(6.))
                    .gap(px(1.))
                    .rounded(px(10.))
                    .bg(t.raised)
                    .border_1()
                    .border_color(t.border_strong)
                    .shadow_lg()
                    .overflow_y_scroll()
                    .occlude()
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation());
                let mut entries: Vec<(Option<String>, String)> = vec![(None, default_label)];
                entries.extend(list.iter().map(|d| (Some(d.id.clone()), d.name.clone())));
                for (id, name) in entries {
                    let is_sel = id.as_deref() == selected;
                    let id_for_click = id.clone();
                    options = options.child(
                        h_flex()
                            .id(SharedString::from(format!("prejoin-opt-{label}-{}", id.clone().unwrap_or_default())))
                            .h(px(32.))
                            .px(px(10.))
                            .gap(px(8.))
                            .items_center()
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(|d| d.bg(t.overlay))
                            .child(div().w(px(14.)).flex_none().child(if is_sel { icon("check", 14., t.accent).into_any_element() } else { div().into_any_element() }))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(13.))
                                    .text_color(t.text)
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .overflow_hidden()
                                    .child(name),
                            )
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if let Some(p) = &mut this.prejoin {
                                    match which {
                                        DevicePicker::Mic => {
                                            p.mic_device = id_for_click.clone();
                                            p.restart_preview();
                                        }
                                        DevicePicker::Speaker => p.speaker_device = id_for_click.clone(),
                                        DevicePicker::Camera => {
                                            p.camera_device = id_for_click.as_deref().and_then(|s| s.parse().ok());
                                            p.restart_camera_preview();
                                        }
                                    }
                                    p.picker = None;
                                    cx.notify();
                                }
                            })),
                    );
                }
                // Float the list just below the row, above everything else, and
                // keep it inside the window.
                col = col.child(
                    gpui::deferred(
                        gpui::anchored()
                            .anchor(gpui::Anchor::TopLeft)
                            .offset(gpui::point(px(0.), px(40.)))
                            .snap_to_window_with_margin(gpui::Edges::all(px(8.)))
                            .child(super::motion::pop_in("cal-view-options-in", options, 0., -4.)),
                    )
                    .with_priority(10),
                );
            }
            col
        };

        let mic_row = device_row(
            DevicePicker::Mic,
            "Microphone",
            mic_name,
            &pre.inputs,
            pre.mic_device.as_deref(),
            "System default".into(),
            pre.picker == Some(DevicePicker::Mic),
            cx,
        );
        let spk_row = device_row(
            DevicePicker::Speaker,
            "Speaker",
            spk_name,
            &pre.outputs,
            pre.speaker_device.as_deref(),
            "System default".into(),
            pre.picker == Some(DevicePicker::Speaker),
            cx,
        );
        let cam_row = device_row(
            DevicePicker::Camera,
            "Camera",
            cam_name,
            &pre.cameras,
            cam_id.as_deref(),
            cam_default.clone(),
            pre.picker == Some(DevicePicker::Camera),
            cx,
        );

        let avatar = self.avatar_el(&self.shown_name(&self.my_name), &self.my_id, Some(&self.my_id), 72., cx);
        let title = pre.title.clone();

        // Level meter: 24 cells, filled by level, accent when speaking.
        let cells = 24usize;
        let lit = ((level * cells as f32).round() as usize).min(cells);
        let mut meter = h_flex().gap(px(3.)).h(px(10.)).items_end();
        for i in 0..cells {
            let on = mic_on && i < lit;
            meter = meter.child(
                div()
                    .w(px(6.))
                    .h(px(10.))
                    .rounded(px(2.))
                    .bg(if !on { t.overlay_strong } else if speaking { t.accent } else { t.text_tertiary }),
            );
        }

        let own_window = self.call_in_own_window();
        div()
            .id("prejoin-backdrop")
            .track_focus(&pre.focus)
            // In its own window the backdrop doubles as the titlebar: drag to
            // move, with window controls top-right (close = cancel).
            .when(own_window, |d| {
                d.on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, _| this.titlebar_move_armed = true))
                    .on_mouse_up(gpui::MouseButton::Left, cx.listener(|this, _, _, _| this.titlebar_move_armed = false))
                    .on_mouse_move(cx.listener(|this, _, window, cx| {
                        if this.titlebar_move_armed {
                            this.titlebar_move_armed = false;
                            Self::begin_window_move(window, cx);
                        }
                    }))
                    .child(
                        div()
                            .absolute()
                            .top(px(9.))
                            .right(px(12.))
                            .child(window_controls_with(window, CloseAction::CancelPrejoin, cx)),
                    )
            })
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                match ev.keystroke.key.as_str() {
                    "escape" => {
                        match &mut this.prejoin {
                            Some(p) if p.picker.is_some() => {
                                p.picker = None;
                                cx.notify();
                            }
                            _ => this.cancel_prejoin(cx),
                        }
                        cx.stop_propagation();
                    }
                    "enter" => {
                        this.join_from_prejoin(cx);
                        cx.stop_propagation();
                    }
                    _ => {}
                }
            }))
            .absolute()
            .inset_0()
            .occlude()
            // Over the main window: a dim scrim. As a window of its own: the
            // app canvas (the window itself is transparent for the chrome).
            .bg(if own_window { t.canvas } else { gpui::black().opacity(0.55) })
            .flex()
            .items_center()
            .justify_center()
            .on_click(cx.listener(|this, _, _, cx| {
                match &mut this.prejoin {
                    Some(p) if p.picker.is_some() => {
                        p.picker = None;
                        cx.notify();
                    }
                    _ => this.cancel_prejoin(cx),
                }
            }))
            .child(
                v_flex()
                    .id("prejoin-card")
                    .w(px(520.))
                    .bg(t.raised)
                    .rounded(px(14.))
                    .border_1()
                    .border_color(t.border_strong)
                    .overflow_hidden()
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        if let Some(p) = &mut this.prejoin {
                            if p.picker.is_some() {
                                p.picker = None;
                                cx.notify();
                            }
                        }
                    }))
                    // Header
                    .child(
                        v_flex()
                            .px(px(20.))
                            .pt(px(18.))
                            .pb(px(12.))
                            .gap(px(2.))
                            .child(div().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(self.name_el(&title)))
                            .child(div().text_size(px(12.)).text_color(t.text_tertiary).child("Choose your audio and video settings before joining")),
                    )
                    // Preview panel
                    .child(
                        v_flex()
                            .mx(px(20.))
                            .h(px(200.))
                            .rounded(px(12.))
                            .bg(t.canvas)
                            .border_1()
                            .border_color(t.border)
                            .items_center()
                            .justify_center()
                            .gap(px(10.))
                            .child(match cam_img {
                                // Camera on: the live picture instead of the avatar.
                                Some(img) => div()
                                    .w(px(232.))
                                    .h(px(130.))
                                    .rounded(px(10.))
                                    .overflow_hidden()
                                    .border_2()
                                    .border_color(if speaking && mic_on { t.accent } else { gpui::transparent_black() })
                                    .child(gpui::img(img).size_full().rounded(px(8.)).object_fit(gpui::ObjectFit::Cover))
                                    .into_any_element(),
                                None => div()
                                    .rounded_full()
                                    .p(px(3.))
                                    .border_2()
                                    .border_color(if speaking && mic_on { t.accent } else { gpui::transparent_black() })
                                    .child(avatar)
                                    .into_any_element(),
                            })
                            .child(div().text_size(px(13.)).text_color(t.text).child(self.name_el(&self.my_name)))
                            .child(meter),
                    )
                    // Mic toggle + devices
                    .child(
                        v_flex()
                            .px(px(20.))
                            .pt(px(14.))
                            .pb(px(6.))
                            .gap(px(6.))
                            .child(
                                h_flex()
                                    .justify_center()
                                    .gap(px(16.))
                                    .pb(px(8.))
                                    .child(
                                        Self::call_button(
                                            "prejoin-mic",
                                            if mic_on { "mic" } else { "mic-off" },
                                            if mic_on { "Mic on" } else { "Mic off" },
                                            if mic_on { t.overlay_strong } else { t.danger },
                                            if mic_on { t.text } else { gpui::white() },
                                            true,
                                            t,
                                        )
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            if let Some(p) = &mut this.prejoin {
                                                p.mic_on = !p.mic_on;
                                                p.restart_preview();
                                                cx.notify();
                                            }
                                        })),
                                    )
                                    .child(
                                        Self::call_button(
                                            "prejoin-camera",
                                            if camera_on { "video" } else { "video-off" },
                                            if camera_on { "Camera on" } else { "Camera off" },
                                            if camera_on { t.accent } else { t.overlay_strong },
                                            if camera_on { gpui::white() } else { t.text },
                                            has_camera,
                                            t,
                                        )
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(p) = &mut this.prejoin {
                                                if has_camera {
                                                    p.camera_on = !p.camera_on;
                                                    p.restart_camera_preview();
                                                    cx.notify();
                                                }
                                            }
                                        })),
                                    ),
                            )
                            .child(mic_row)
                            .child(spk_row)
                            .child(cam_row),
                    )
                    // Footer
                    .child(
                        h_flex()
                            .px(px(20.))
                            .py(px(14.))
                            .gap(px(10.))
                            .justify_end()
                            .border_t_1()
                            .border_color(t.border)
                            .child(
                                div()
                                    .id("prejoin-cancel")
                                    .px(px(14.))
                                    .h(px(34.))
                                    .flex()
                                    .items_center()
                                    .rounded(px(8.))
                                    .text_size(px(13.))
                                    .text_color(t.text_secondary)
                                    .cursor_pointer()
                                    .hover(|d| d.bg(t.overlay))
                                    .child("Cancel")
                                    .on_click(cx.listener(|this, _, _, cx| this.cancel_prejoin(cx))),
                            )
                            .child(
                                div()
                                    .id("prejoin-join")
                                    .px(px(18.))
                                    .h(px(34.))
                                    .flex()
                                    .items_center()
                                    .rounded(px(8.))
                                    .bg(t.accent)
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(gpui::white())
                                    .cursor_pointer()
                                    .hover(|d| d.opacity(0.9))
                                    .child("Join now")
                                    .on_click(cx.listener(|this, _, _, cx| this.join_from_prejoin(cx))),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// In-call surface: header (title, timer), participant tiles, control bar.
    fn render_call_overlay(&mut self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        // Video: resolve frames into GPU images up front (needs &mut for the cache).
        let frames: Vec<(usize, VideoFrame)> = self.call.as_ref().map(|c| c.video_frames()).unwrap_or_default();
        let mut video: HashMap<usize, Arc<gpui::RenderImage>> = HashMap::new();
        for (slot, f) in &frames {
            let img = self.video_image(*slot, f);
            video.insert(*slot, img);
        }
        let Some(call) = &self.call else {
            return div().into_any_element();
        };
        let state = call.state();
        let roster = call.roster();
        let me_id = format!("8:orgid:{}", self.my_id);
        let muted = self.call_muted;
        let speaking = !muted && call.is_speaking();
        let remote_speaking = call.remote_speaking();
        // Share ends without a click when the picker is cancelled or the
        // source goes away; give the request a moment to reach the media plane.
        if self.call_sharing
            && !call.is_sharing()
            && self.call_share_requested.is_none_or(|t| t.elapsed() > std::time::Duration::from_secs(2))
        {
            self.call_sharing = false;
        }
        let status: String = match &state {
            CallState::Connecting => "Connecting…".into(),
            CallState::Connected => match self.call_connected_at {
                Some(t0) => {
                    let s = t0.elapsed().as_secs();
                    if s >= 3600 {
                        format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
                    } else {
                        format!("{}:{:02}", s / 60, s % 60)
                    }
                }
                None => "Connected".into(),
            },
            CallState::Ended => "Call ended".into(),
            CallState::Failed(e) => format!("Call failed: {e}"),
        };

        // Participant tiles (us first).
        let mut people: Vec<&crate::call::CallParticipant> = roster.iter().filter(|p| p.active).collect();
        people.sort_by_key(|p| p.id != me_id);
        let in_roster = people.iter().any(|p| p.id == me_id);
        let count = people.len() + usize::from(!in_roster);
        // With a shared screen on stage (someone else's, or our own as sent)
        // the tiles become one small strip.
        let stage_slot = if video.contains_key(&SHARE_SLOT) {
            Some(SHARE_SLOT)
        } else if video.contains_key(&LOCAL_SHARE) {
            Some(LOCAL_SHARE)
        } else {
            None
        };
        let has_stage = stage_slot.is_some();
        let cols = if has_stage {
            count.max(1)
        } else {
            match count {
                0..=1 => 1,
                2 => 2,
                3..=4 => 2,
                _ => 3,
            }
        };
        let tile_w = if has_stage {
            160.
        } else {
            match cols {
                1 => 420.,
                2 => 340.,
                _ => 280.,
            }
        };
        let avatar_size = if has_stage { 36. } else { 64. };
        let tile = |name: String, id: String, user_id: Option<String>, is_me: bool, show_mute: bool, ring: bool, video: Option<Arc<gpui::RenderImage>>, cx: &mut Context<Self>| {
            let label = h_flex()
                .gap(px(6.))
                .items_center()
                .child(
                    // A row, not a block: as block children the name and
                    // "(You)" stacked on two lines with the second one
                    // hanging left.
                    h_flex()
                        .gap(px(4.))
                        .items_center()
                        .min_w_0()
                        .text_size(px(if has_stage { 11. } else { 13. }))
                        .text_color(t.text)
                        .child(div().min_w_0().map(|d| self.name_clip(d)).child(self.name_el(&name)))
                        .when(is_me, |d| d.child(div().flex_none().text_color(t.text_secondary).child("(You)"))),
                )
                .when(show_mute, |d| d.child(icon("mic-off", 13., t.danger)));
            let base = div()
                .w(px(tile_w))
                .h(px(tile_w * 0.62))
                .rounded(px(12.))
                .bg(t.surface)
                .border_2()
                .border_color(if ring { t.accent } else { t.border })
                .relative()
                .overflow_hidden();
            match video {
                // `overflow_hidden` clips to the rectangle, not the rounded
                // border; the image has to carry the (inner) radius itself.
                Some(img) => base
                    .child(gpui::img(img).size_full().rounded(px(10.)).object_fit(gpui::ObjectFit::Cover))
                    .child(
                        div()
                            .absolute()
                            .bottom(px(8.))
                            .left(px(10.))
                            .px(px(8.))
                            .py(px(3.))
                            .rounded(px(6.))
                            .bg(gpui::black().opacity(0.55))
                            .child(label),
                    ),
                None => {
                    let avatar = self.avatar_el(&self.shown_name(&name), &id, user_id.as_deref(), avatar_size, cx);
                    base.flex().flex_col().items_center().justify_center().gap(px(if has_stage { 4. } else { 10. })).child(avatar).child(label)
                }
            }
        };
        let mut grid = v_flex().gap(px(12.)).items_center();
        let mut row = h_flex().gap(px(12.));
        let mut in_row = 0;
        let push = |el: gpui::Div, grid: &mut gpui::Div, row: &mut gpui::Div, in_row: &mut usize| {
            let r = std::mem::replace(row, h_flex().gap(px(12.)));
            *row = r.child(el);
            *in_row += 1;
            if *in_row == cols {
                let full = std::mem::replace(row, h_flex().gap(px(12.)));
                let g = std::mem::replace(grid, v_flex().gap(px(12.)).items_center());
                *grid = g.child(full);
                *in_row = 0;
            }
        };
        if !in_roster {
            let el = tile(self.my_name.clone(), self.my_id.clone(), Some(self.my_id.clone()), true, muted, speaking, video.get(&LOCAL_PREVIEW).cloned(), cx);
            push(el, &mut grid, &mut row, &mut in_row);
        }
        // Incoming audio is one mix; the SFU names the dominant speaker on
        // its control channel. Until it has, with exactly one other
        // participant the audio is unambiguously theirs.
        let others = people.iter().filter(|p| p.id != me_id).count();
        let any_dominant = people.iter().any(|p| p.dominant);
        for p in &people {
            let is_me = p.id == me_id;
            let user_id = p.id.strip_prefix("8:orgid:").map(String::from);
            let ring = if is_me {
                speaking
            } else if any_dominant {
                p.dominant && remote_speaking
            } else {
                others == 1 && remote_speaking
            };
            // Remote video sits on the slot the session subscribed for them;
            // our own tile shows the local preview, or our other device's
            // camera when it's the one sending.
            let slot_frame = p.video_slot.and_then(|s| video.get(&s).cloned());
            let vid = if is_me {
                video.get(&LOCAL_PREVIEW).cloned().or(slot_frame)
            } else {
                slot_frame
            };
            let el = tile(p.name.clone(), p.id.clone(), user_id, is_me, is_me && muted, ring, vid, cx);
            push(el, &mut grid, &mut row, &mut in_row);
        }
        if in_row > 0 {
            grid = grid.child(row);
        }

        div()
            .id("call-surface")
            .absolute()
            .inset_0()
            .occlude()
            .bg(t.canvas)
            .flex()
            .flex_col()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, _, cx| {
                if this.call_devices.is_some() {
                    this.call_devices = None;
                    cx.notify();
                }
            }))
            // Header: doubles as the window titlebar (drag to move, double-click
            // to maximize) and keeps the window controls reachable during a call.
            .child(
                h_flex()
                    .h(px(44.))
                    .pl(px(20.))
                    .pr(px(12.))
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(t.border)
                    .child(
                        h_flex()
                            .id("call-titlebar")
                            .flex_1()
                            .h_full()
                            .gap(px(10.))
                            .items_center()
                            .on_double_click(cx.listener(|_, _, window, cx| {
                                window.zoom_window();
                                cx.notify();
                            }))
                            .on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _, _, _| this.titlebar_move_armed = true),
                            )
                            .on_mouse_up(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _, _, _| this.titlebar_move_armed = false),
                            )
                            .on_mouse_move(cx.listener(|this, _, window, cx| {
                                if this.titlebar_move_armed {
                                    this.titlebar_move_armed = false;
                                    Self::begin_window_move(window, cx);
                                }
                            }))
                            .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(self.call_title.clone()))
                            .child(div().text_size(px(12.)).text_color(t.text_tertiary).child(status))
                            .child(div().flex_1())
                            .child(icon("users", 14., t.text_tertiary))
                            .child(div().text_size(px(12.)).text_color(t.text_tertiary).mr(px(12.)).child(format!("{count}"))),
                    )
                    .child(window_controls_with(
                        window,
                        if self.call_in_own_window() { CloseAction::EndCall } else { CloseAction::Window },
                        cx,
                    )),
            )
            // Stage (shared screen, when someone is sharing) + tiles. `min_h_0`
            // lets the stage shrink to what's left above the control bar
            // instead of growing to the image's natural size.
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(16.))
                    .p(px(24.))
                    .when_some(stage_slot.and_then(|s| video.get(&s).cloned().map(|img| (s, img))), |d, (slot, img)| {
                        // Whose screen this is: ours as sent, or the participant
                        // with a share source in the roster.
                        let sharer = if slot == LOCAL_SHARE {
                            "You are sharing your screen".to_string()
                        } else {
                            people
                                .iter()
                                .find(|p| p.id != me_id && p.share_source.is_some())
                                .map(|p| format!("{} is sharing", p.name))
                                .unwrap_or_else(|| "Shared screen".to_string())
                        };
                        // Explicit height: header 44 + bar 92 + padding 48 + gap 16
                        // + the tile strip; with an indefinite box the image
                        // scaled to width and got clipped instead of letterboxed.
                        let strip_h = tile_w * 0.62 + 4.;
                        let stage_h = (window.viewport_size().height - px(44. + 92. + 48. + 16. + strip_h)).max(px(120.));
                        let stage_w = (window.viewport_size().width - px(48.)).max(px(160.));
                        // Letterbox by hand (gpui's Contain scaled to width here).
                        let (fw, fh) = frames
                            .iter()
                            .find(|(s, _)| *s == slot)
                            .map(|(_, f)| (f.width.max(1) as f32, f.height.max(1) as f32))
                            .unwrap_or((16., 9.));
                        let scale = (f32::from(stage_w) / fw).min(f32::from(stage_h) / fh);
                        d.child(
                            div()
                                .h(stage_h)
                                .w_full()
                                .flex_none()
                                .rounded(px(12.))
                                .overflow_hidden()
                                .bg(gpui::black())
                                .relative()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(gpui::img(img).w(px(fw * scale)).h(px(fh * scale)).rounded(px(12.)).object_fit(gpui::ObjectFit::Fill))
                                .child(
                                    div()
                                        .absolute()
                                        .top(px(10.))
                                        .left(px(10.))
                                        .px(px(8.))
                                        .py(px(3.))
                                        .rounded(px(6.))
                                        .bg(t.overlay_strong)
                                        .text_size(px(12.))
                                        .text_color(t.text)
                                        .child(sharer),
                                ),
                        )
                    })
                    .when(self.call_sharing && stage_slot.is_none(), |d| {
                        d.child(div().text_size(px(12.)).text_color(t.text_secondary).child("Starting your screen share…"))
                    })
                    .child(grid),
            )
            // Control bar
            .child(
                h_flex()
                    .h(px(92.))
                    .px(px(20.))
                    .gap(px(22.))
                    .items_center()
                    .justify_center()
                    .border_t_1()
                    .border_color(t.border)
                    .bg(t.surface)
                    .child(
                        Self::call_button(
                            "call-mic",
                            if muted { "mic-off" } else { "mic" },
                            if muted { "Unmute" } else { "Mute" },
                            if muted { t.danger } else { t.overlay_strong },
                            if muted { gpui::white() } else { t.text },
                            true,
                            t,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_mute(cx))),
                    )
                    .child({
                        let cam = self.call_camera;
                        Self::call_button(
                            "call-video",
                            if cam { "video" } else { "video-off" },
                            if cam { "Camera on" } else { "Camera" },
                            if cam { t.accent } else { t.overlay_strong },
                            if cam { gpui::white() } else { t.text },
                            true,
                            t,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_camera(cx)))
                    })
                    .child({
                        let sharing = self.call_sharing;
                        Self::call_button(
                            "call-share",
                            "screen-share",
                            if sharing { "Stop sharing" } else { "Share" },
                            if sharing { t.accent } else { t.overlay_strong },
                            if sharing { gpui::white() } else { t.text },
                            true,
                            t,
                        )
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_share(cx)))
                    })
                    .child({
                        // Devices: mic/speaker switch, as a popover above the button.
                        let open = self.call_devices.is_some();
                        let mut wrap = div().relative().child(
                            Self::call_button(
                                "call-devices",
                                "settings",
                                "Devices",
                                if open { t.accent } else { t.overlay_strong },
                                if open { gpui::white() } else { t.text },
                                true,
                                t,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.toggle_call_devices(cx)
                            })),
                        );
                        if let Some(devices) = &self.call_devices {
                            wrap = wrap.child(
                                gpui::deferred(
                                    gpui::anchored()
                                        // The anchored child is laid out below the
                                        // button, so lift it by the button's height.
                                        .anchor(gpui::Anchor::BottomLeft)
                                        .offset(gpui::point(px(-150.), px(-78.)))
                                        .snap_to_window_with_margin(gpui::Edges::all(px(8.)))
                                        .child(super::motion::pop_in("call-devices-in", div().child(self.render_call_devices(devices, t, cx)), 0., 4.)),
                                )
                                .with_priority(10),
                            );
                        }
                        wrap
                    })
                    .child(
                        Self::call_button("call-leave", "phone-off", "Leave", t.danger, gpui::white(), true, t)
                            .on_click(cx.listener(|this, _, _, cx| this.end_call(cx))),
                    ),
            )
            .into_any_element()
    }

    /// 20x), dragging pans, clicking the image toggles fit/2x, clicking the
    /// backdrop dismisses.
    fn render_lightbox(&mut self, oid: &str, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The full-resolution rendition once it's here; the inline one until then.
        let (image, dims) = match self.msg_images_full.get(oid) {
            Some(full) => (Some(full.clone()), self.msg_image_full_dims.get(oid).copied()),
            None => (self.msg_images.get(oid).cloned(), self.msg_image_dims.get(oid).copied()),
        };
        let viewport = window.viewport_size();
        let (vw, vh) = (f32::from(viewport.width), f32::from(viewport.height));
        // Fit the intrinsic size into 92% of the window, then apply zoom.
        let (iw, ih) = dims.unwrap_or((1280., 960.));
        let fit = (vw * 0.92 / iw).min(vh * 0.92 / ih).min(1.0);
        let scale = fit * self.lightbox_zoom;
        let (w, h) = (iw * scale, ih * scale);
        let (pan_x, pan_y) = self.lightbox_pan;
        let menu_oid = oid.to_string();
        super::motion::modal_in("lightbox-in", div()
            .id("lightbox")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .bg(gpui::hsla(0., 0., 0., 0.75))
            .occlude()
            .when(self.lightbox_drag.is_some(), |d| d.cursor_grabbing())
            .children(self.render_toast(cx))
            .on_click(cx.listener(|this, _, _, cx| {
                // A pan that happens to end over the backdrop is not a dismiss.
                if !this.lightbox_dragged {
                    this.lightbox = None;
                }
                this.lightbox_dragged = false;
                cx.notify();
            }))
            .on_scroll_wheel(cx.listener(move |this, e: &gpui::ScrollWheelEvent, _, cx| {
                // Zed's delta -> factor mapping (SCROLL_LINE_MULTIPLIER = 20).
                let dy = match e.delta {
                    gpui::ScrollDelta::Pixels(p) => f32::from(p.y),
                    gpui::ScrollDelta::Lines(l) => l.y * 20.0,
                };
                let factor = if dy > 0.0 {
                    1.0 + dy.abs() * 0.01
                } else {
                    1.0 / (1.0 + dy.abs() * 0.01)
                };
                this.lightbox_set_zoom(
                    this.lightbox_zoom * factor,
                    Some((f32::from(e.position.x), f32::from(e.position.y))),
                    (vw, vh),
                );
                cx.notify();
            }))
            .on_pinch(cx.listener(move |this, e: &gpui::PinchEvent, _, cx| {
                this.lightbox_set_zoom(
                    this.lightbox_zoom * (1.0 + e.delta),
                    Some((f32::from(e.position.x), f32::from(e.position.y))),
                    (vw, vh),
                );
                cx.notify();
            }))
            .on_mouse_move(cx.listener(|this, e: &gpui::MouseMoveEvent, _, cx| {
                if let Some((lx, ly)) = this.lightbox_drag {
                    let (x, y) = (f32::from(e.position.x), f32::from(e.position.y));
                    if (x - lx).abs() + (y - ly).abs() > 1.0 {
                        this.lightbox_dragged = true;
                    }
                    this.lightbox_pan.0 += x - lx;
                    this.lightbox_pan.1 += y - ly;
                    this.lightbox_drag = Some((x, y));
                    cx.notify();
                }
            }))
            .on_mouse_up(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, _| this.lightbox_drag = None),
            )
            .children(image.map(|image| {
                div()
                    .id("lightbox-img")
                    .on_mouse_down(
                        gpui::MouseButton::Right,
                        cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                            this.open_image_menu(menu_oid.clone(), e.position, cx);
                            cx.stop_propagation();
                        }),
                    )
                    .relative()
                    .left(px(pan_x))
                    .top(px(pan_y))
                    .w(px(w))
                    .h(px(h))
                    .flex_none()
                    .map(|d| {
                        if self.lightbox_drag.is_some() {
                            d.cursor_grabbing()
                        } else if self.lightbox_zoom > 1.0 {
                            d.cursor_grab()
                        } else {
                            d.cursor_pointer()
                        }
                    })
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, e: &gpui::MouseDownEvent, _, cx| {
                            this.lightbox_drag =
                                Some((f32::from(e.position.x), f32::from(e.position.y)));
                            this.lightbox_dragged = false;
                            cx.notify();
                        }),
                    )
                    // Click listeners run before the overlay's mouse-up in the
                    // bubble, so the drag must also be cleared here — otherwise
                    // stop_propagation would leave the pan stuck to the cursor.
                    .on_click(cx.listener(move |this, e: &gpui::ClickEvent, _, cx| {
                        cx.stop_propagation();
                        this.lightbox_drag = None;
                        // A drag that ends here is a pan, not a toggle request.
                        if !this.lightbox_dragged {
                            if this.lightbox_zoom > 1.0 {
                                this.lightbox_set_zoom(1.0, None, (vw, vh));
                            } else {
                                let p = e.position();
                                this.lightbox_set_zoom(
                                    2.0,
                                    Some((f32::from(p.x), f32::from(p.y))),
                                    (vw, vh),
                                );
                            }
                        }
                        this.lightbox_dragged = false;
                        cx.notify();
                    }))
                    .child(gpui::img(image).size_full().rounded(px(6.)))
            })))
    }
}

/// Render reaction badges (Fluent emoji image + count) as a small row.
/// Clicking a badge toggles your own reaction of that kind; yours is tinted.
/// Prepare Teams message HTML for the native renderer and collect inline image
/// object ids. Emoji images become their Unicode `alt`; AMS/asyncgw images are
/// removed from the text (their object id is returned so they can be fetched and
/// rendered as real images).
fn process_message_html(html: &str) -> (String, Vec<MsgImage>) {
    // Mentions become links the renderer colours (their href is inert), and
    // the composer's spacing spans are unwrapped: a lone space inside its
    // own span is dropped by the renderer, which glued "Adrian Pierce"
    // into one word.
    let html = unwrap_spacing_spans(&mentions_to_links(html));
    let html = html.as_str();
    let mut out = String::with_capacity(html.len());
    let mut images = Vec::new();
    let mut rest = html;
    while let Some(start) = rest.find("<img") {
        out.push_str(&rest[..start]);
        let Some(end) = rest[start..].find('>') else {
            rest = &rest[start + 4..];
            continue;
        };
        let tag = &rest[start..start + end + 1];
        if tag.contains("schema.skype.com/Emoji") {
            out.push_str(&attr(tag, "alt").unwrap_or_else(|| "🙂".into()));
        } else if let Some(id) = attr(tag, "src").as_deref().and_then(ams_object_id) {
            let dim = |name| attr(tag, name).and_then(|v| v.parse::<f32>().ok());
            images.push(MsgImage {
                id,
                w: dim("width"),
                h: dim("height"),
                url: None,
            });
            out.push_str(PICTURE_MARK);
        } else if let Some(src) = attr(tag, "src").filter(|s| s.starts_with("https://") || s.starts_with("http://")) {
            // A picture hosted elsewhere (Giphy GIFs come this way).
            let dim = |name| attr(tag, name).and_then(|v| v.parse::<f32>().ok());
            images.push(MsgImage {
                id: src.clone(),
                w: dim("width"),
                h: dim("height"),
                url: Some(src),
            });
            out.push_str(PICTURE_MARK);
        }
        rest = &rest[start + end + 1..];
    }
    out.push_str(rest);
    // The composer wraps an inserted picture in empty paragraphs; with the
    // picture drawn on its own, they'd be blank lines in the bubble. Only
    // those right around a picture go: an empty paragraph elsewhere is a
    // blank line the sender typed, and stays one.
    let out = strip_picture_padding(&out);
    // The composer writes ordinary spacing as non-breaking spaces (before an
    // emoji, at a line's end); as glue they'd forbid wrapping there and make
    // ragged lines. Emoji sit in the flow as pictures, so a plain space does.
    // A paragraph that is nothing but one stays as it is: that's a blank line.
    let out = out.replace(BLANK_LINE, "\u{0}").replace("&nbsp;", " ").replace('\u{0}', BLANK_LINE);
    // Blank lines at the very end (a post's padding) would only lengthen
    // the bubble.
    let mut out = out;
    loop {
        let trimmed = out.trim_end();
        match trimmed.strip_suffix(BLANK_LINE) {
            Some(rest) => {
                let keep = rest.len();
                out.truncate(keep);
            }
            None => {
                let keep = trimmed.len();
                out.truncate(keep);
                break;
            }
        }
    }
    let mut html = rewrite_emoticon_spans(&out);
    // Emoji-only messages render large, like Teams does.
    if html_to_text(&html).trim().is_empty() && html.contains("/emoticons/") {
        html = html.replace(r#"width="20" height="20""#, r#"width="40" height="40""#);
    }
    (html, images)
}

/// Replace Teams emoticon spans
/// (`<span type="(key)" class="animated-emoticon-…">🙂</span>`) with `<img>`
/// tags pointing at the Fluent emoji assets on the Teams CDN, so inline emoji
/// render as the real Teams artwork instead of relying on an emoji font. The
/// span's `type` key doubles as the CDN asset id; the Unicode inner text is
/// kept as `alt`, which is also the fallback when the key can't be parsed.
fn rewrite_emoticon_spans(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find("<span") {
        let Some(tag_end) = rest[start..].find('>') else {
            break;
        };
        let tag = &rest[start..start + tag_end + 1];
        let after_tag = &rest[start + tag_end + 1..];
        let close = after_tag.find("</span>");
        if !tag.contains("animated-emoticon") || close.is_none() {
            out.push_str(&rest[..start + tag_end + 1]);
            rest = after_tag;
            continue;
        }
        let close = close.unwrap();
        let unicode = &after_tag[..close];
        out.push_str(&rest[..start]);
        let key = attr(tag, "type")
            .map(|t| t.trim_matches(['(', ')']).to_string())
            .filter(|k| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
        match key {
            // Inside a span: the HTML renderer treats a bare <img> in a
            // paragraph as a block of its own (breaking the line before
            // and after), but one wrapped in an inline element flows with
            // the text.
            Some(key) => out.push_str(&fluent_emoji_img(&key, unicode)),
            None => out.push_str(unicode),
        }
        rest = &after_tag[close + "</span>".len()..];
    }
    out.push_str(rest);
    out
}

/// `<span itemtype="http://schema.skype.com/Mention" itemid="N">Name</span>`
/// becomes `<a href="mention:N">Name</a>`: the renderer colours links, and
/// the href is intercepted so it never opens.
fn mentions_to_links(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find("<span") {
        let Some(tag_end) = rest[start..].find('>') else { break };
        let tag = &rest[start..start + tag_end + 1];
        let after = &rest[start + tag_end + 1..];
        let is_mention = tag.contains("schema.skype.com/Mention");
        let Some(close) = after.find("</span>") else { break };
        let inner = &after[..close];
        if !is_mention || inner.contains("<span") {
            out.push_str(&rest[..start + tag_end + 1]);
            rest = after;
            continue;
        }
        out.push_str(&rest[..start]);
        let id = attr(tag, "itemid").unwrap_or_default();
        out.push_str(&format!(r#"<a href="mention:{id}">{inner}</a>"#));
        rest = &after[close + "</span>".len()..];
    }
    out.push_str(rest);
    out
}

/// Unwrap `<span style="font-size:inherit">…</span>` (the composer's
/// wrapper around plain runs), when it holds no further span.
fn unwrap_spacing_spans(html: &str) -> String {
    const OPEN: &str = r#"<span style="font-size:inherit">"#;
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(start) = rest.find(OPEN) {
        let after = &rest[start + OPEN.len()..];
        let Some(close) = after.find("</span>") else { break };
        let inner = &after[..close];
        if inner.contains("<span") {
            out.push_str(&rest[..start + OPEN.len()]);
            rest = after;
            continue;
        }
        out.push_str(&rest[..start]);
        out.push_str(inner);
        rest = &after[close + "</span>".len()..];
    }
    out.push_str(rest);
    out
}

/// Where a picture was pulled out of the text, until its padding is dealt with.
const PICTURE_MARK: &str = "<!--picture-->";
/// The composer's blank line.
const BLANK_LINE: &str = "<p>&nbsp;</p>";

/// Remove the blank paragraphs directly before and after each picture mark,
/// and the marks themselves.
fn strip_picture_padding(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    while let Some(at) = rest.find(PICTURE_MARK) {
        out.push_str(&rest[..at]);
        // Before: trailing whitespace, then a blank line, then whitespace.
        loop {
            let trimmed = out.trim_end();
            if let Some(stripped) = trimmed.strip_suffix(BLANK_LINE) {
                let keep = stripped.len();
                out.truncate(keep);
            } else {
                let keep = trimmed.len();
                out.truncate(keep);
                break;
            }
        }
        rest = &rest[at + PICTURE_MARK.len()..];
        // After: the same, forward.
        loop {
            let trimmed = rest.trim_start();
            if let Some(stripped) = trimmed.strip_prefix(BLANK_LINE) {
                rest = stripped;
            } else {
                rest = trimmed;
                break;
            }
        }
        out.push('\n');
    }
    out.push_str(rest);
    out
}

/// An inline Fluent emoji picture for the HTML renderer, wrapped so it flows
/// with the text around it; `alt` is the Unicode fallback.
fn fluent_emoji_img(key: &str, unicode: &str) -> String {
    format!(
        r#"<span><img src="https://statics.teams.cdn.office.net/evergreen-assets/personal-expressions/v2/assets/emoticons/{key}/default/20_f.png" width="20" height="20" alt="{unicode}"></span>"#
    )
}

/// Extract the AMS object id from an image src (`.../objects/<id>/views/...`).
fn ams_object_id(src: &str) -> Option<String> {
    let after = src.split("/objects/").nth(1)?;
    let id = after.split('/').next()?;
    (!id.is_empty()).then(|| id.to_string())
}

/// Extract an HTML attribute value (double-quoted) from a tag string.
fn attr(tag: &str, name: &str) -> Option<String> {
    let key = format!("{name}=\"");
    let start = tag.find(&key)? + key.len();
    let end = tag[start..].find('"')? + start;
    Some(tag[start..end].to_string())
}

// ---- view-model builders ----

fn build_sidebar(
    my_id: &str,
    my_name: &str,
    names: &HashMap<String, String>,
    updates: UpdatesResponse,
) -> (Vec<FolderVm>, Vec<ChatVm>, Vec<TeamVm>) {
    let my_mri = format!("8:orgid:{my_id}");

    // Index every chat (including hidden ones, since foldered/favorited chats are
    // frequently marked hidden so they don't also appear under Recent).
    let mut chat_by_id: HashMap<String, ChatVm> = HashMap::new();
    for c in &updates.chats {
        chat_by_id.insert(c.id.clone(), build_chat_vm(&my_mri, my_name, c, names));
    }

    // Assign chats to their folders in the given order.
    let order = &updates.conversation_folders.conversation_folder_order;
    let folder_by_id: HashMap<&str, &crate::api::models::Folder> = updates
        .conversation_folders
        .conversation_folders
        .iter()
        .map(|f| (f.id.as_str(), f))
        .collect();

    let mut foldered: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut folders = Vec::new();
    // Only user-visible folder types with members.
    let visible = |ft: Option<&str>| {
        matches!(
            ft,
            Some("Favorites") | Some("UserCreated")
        )
    };
    for fid in order {
        let Some(folder) = folder_by_id.get(fid.as_str()) else {
            continue;
        };
        if !visible(folder.folder_type.as_deref()) {
            continue;
        }
        let mut chats = Vec::new();
        for item in &folder.conversation_folder_items {
            foldered.insert(item.conversation_id.clone());
            if let Some(vm) = chat_by_id.get(&item.conversation_id) {
                chats.push(vm.clone());
            } else {
                // Folder references a conversation not present in the chat list
                // (e.g. the self "notes" chat). Synthesize a minimal entry.
                chats.push(synthesize_chat(&item.conversation_id, my_id, my_name));
            }
        }
        if chats.is_empty() {
            continue;
        }
        folders.push(FolderVm {
            id: folder.id.clone(),
            name: folder.name.clone().unwrap_or_else(|| "Folder".into()),
            chats,
        });
    }

    // Everything not in a folder becomes "Recent", newest first: every
    // chat with a message, unless the user hid it and nothing came since.
    let mut recent: Vec<(String, ChatVm)> = updates
        .chats
        .iter()
        .filter(|c| c.listed() && !foldered.contains(&c.id))
        .filter_map(|c| {
            let key = c
                .last_message
                .as_ref()
                .and_then(|m| m.compose_time.clone())
                .unwrap_or_default();
            chat_by_id.get(&c.id).map(|vm| (key, vm.clone()))
        })
        .collect();
    recent.sort_by(|a, b| b.0.cmp(&a.0));
    let recent = recent.into_iter().map(|(_, vm)| vm).collect();

    // Teams and their channels. In a delta payload the full channel set is the
    // union of hydrated `channels` and stub `availableChannels`; dedup by id and
    // sort with General first, then alphabetically.
    let teams = updates
        .teams
        .iter()
        .filter(|t| !t.is_deleted)
        .map(|t| {
            let mut seen = std::collections::HashSet::new();
            // Private and shared channels aren't in the team's own lists;
            // they're in the top-level channels, keyed to the team.
            let extra = updates
                .channels
                .iter()
                .filter(|c| c.parent_team_id.as_deref() == Some(t.id.as_str()) && c.is_member);
            let mut channels: Vec<ChatVm> = t
                .channels
                .iter()
                .chain(t.available_channels.iter())
                .chain(extra)
                .filter(|c| !c.is_deleted)
                .filter(|c| seen.insert(c.id.clone()))
                .map(|c| ChatVm {
                    id: c.id.clone(),
                    title: c.display_name.clone().unwrap_or_else(|| "Channel".into()),
                    preview: if c.is_general { "general".into() } else { String::new() },
                    preview_icon: None,
                    unread: false,
                    read_until: None,
                    user_id: None,
                    member_ids: Vec::new(),
                    titled: true,
                    members_label: String::new(),
                    last_time: None,
                    last_id: None,
                    muted: false,
                    private_channel: c.channel_type != 0,
                    meeting_join_url: None,
                    meeting_organizer_id: None,
                })
                .collect();
            channels.sort_by(|a, b| {
                let ga = a.preview == "general";
                let gb = b.preview == "general";
                gb.cmp(&ga).then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase()))
            });
            TeamVm {
                id: t.id.clone(),
                name: t.display_name.clone().unwrap_or_else(|| "Team".into()),
                channels,
            }
        })
        .collect();

    (folders, recent, teams)
}

/// Fold one chat from a delta `/updates` into the sidebar: update it where it
/// lives (keeping a preview the delta doesn't carry and a title the delta
/// can't name), or add it to the top of Recent when it's new. Recent stays
/// newest-first.
fn merge_chat_delta(folders: &mut [FolderVm], recent: &mut Vec<ChatVm>, fresh: ChatVm, hidden: bool) {
    let mut found = false;
    for existing in folders.iter_mut().flat_map(|f| f.chats.iter_mut()).chain(recent.iter_mut()) {
        if existing.id != fresh.id {
            continue;
        }
        found = true;
        existing.unread = fresh.unread;
        existing.muted = fresh.muted;
        if fresh.last_id.is_some() {
            existing.last_id = fresh.last_id.clone();
        }
        if !fresh.preview.is_empty() {
            existing.preview = fresh.preview.clone();
            existing.preview_icon = fresh.preview_icon;
            existing.last_time = fresh.last_time.clone();
        }
        if !fresh.title.is_empty() && !matches!(fresh.title.as_str(), "Direct chat" | "Group chat") {
            existing.title = fresh.title.clone();
        }
        if fresh.user_id.is_some() {
            existing.user_id = fresh.user_id.clone();
        }
        if !fresh.member_ids.is_empty() {
            existing.member_ids = fresh.member_ids.clone();
            existing.members_label = fresh.members_label.clone();
        }
        existing.titled = fresh.titled;
    }
    if !found && !hidden {
        recent.insert(0, fresh);
    }
    recent.sort_by(|a, b| b.last_time.cmp(&a.last_time));
}

/// Fold a delta page of messages into the loaded list: edits and deletions
/// come back under their original id and replace it; new ones are appended;
/// the result stays in id order. Messages older than what's loaded are
/// dropped: a delta page can reach further back than our window, and
/// prepending content above the viewport shifts what the user is looking at
/// to older messages (the "scroll jumped way up" bug).
fn merge_message_delta(mut existing: Vec<MessageVm>, delta: Vec<MessageVm>) -> Vec<MessageVm> {
    let floor = existing.first().and_then(|m| m.id.parse::<i64>().ok());
    for m in delta {
        let id = m.id.parse::<i64>().ok();
        if let (Some(floor), Some(id)) = (floor, id) {
            if id < floor && !existing.iter().any(|e| e.id == m.id) {
                continue;
            }
        }
        match existing.iter_mut().find(|e| e.id == m.id) {
            Some(e) => *e = m,
            None => existing.push(m),
        }
    }
    existing.sort_by_key(|m| m.id.parse::<i64>().unwrap_or(i64::MAX));
    existing
}

/// Build a placeholder chat for a folder item with no entry in the chat list.
fn synthesize_chat(conv_id: &str, my_id: &str, my_name: &str) -> ChatVm {
    let is_self = conv_id == "48:notes" || conv_id.starts_with("48:");
    let title = if is_self {
        if my_name.is_empty() {
            "You".to_string()
        } else {
            format!("{my_name} (You)")
        }
    } else {
        "Chat".to_string()
    };
    ChatVm {
        id: conv_id.to_string(),
        title,
        preview: String::new(),
        preview_icon: None,
        unread: false,
        read_until: None,
        user_id: is_self.then(|| my_id.to_string()),
        member_ids: Vec::new(),
        titled: true,
        members_label: String::new(),
        last_time: None,
        last_id: None,
        muted: false,
        private_channel: false,
        meeting_join_url: None,
        meeting_organizer_id: None,
    }
}

/// "A, B, C +2": the first three members' names as resolved so far, with a
/// count of the rest; `None` until any is known.
fn members_label(member_ids: &[String], names: &HashMap<String, String>) -> Option<String> {
    let resolved: Vec<&str> = member_ids
        .iter()
        .filter_map(|id| names.get(id).map(|s| s.as_str()))
        .collect();
    if resolved.is_empty() {
        return None;
    }
    let shown: Vec<&str> = resolved.iter().take(3).copied().collect();
    let mut label = shown.join(", ");
    if resolved.len() > 3 {
        label.push_str(&format!(" +{}", resolved.len() - 3));
    }
    Some(label)
}

fn build_chat_vm(my_mri: &str, my_name: &str, c: &Chat, names: &HashMap<String, String>) -> ChatVm {
    // The notes/self chat: ours, titled like the official client.
    if c.id.starts_with("48:") {
        let mut vm = synthesize_chat(&c.id, my_mri.strip_prefix("8:orgid:").unwrap_or(""), my_name);
        vm.unread = !c.is_read;
        vm.muted = c.is_muted;
        if let Some(m) = c.last_message.as_ref() {
            vm.last_id = m.id.clone();
            if let Some(content) = m.content.as_deref() {
                let p = Preview::line(content, true);
                vm.preview = p.text;
                vm.preview_icon = p.icon;
                vm.last_time = m.compose_time.clone();
            }
        }
        return vm;
    }
    let last = c.last_message.as_ref();
    let other_mri = if c.is_one_on_one {
        c.members
            .iter()
            .find(|m| m.mri != my_mri && !m.mri.is_empty())
            .map(|m| m.mri.clone())
    } else {
        None
    };
    let user_id = other_mri
        .as_deref()
        .and_then(|m| m.strip_prefix("8:orgid:"))
        .map(|s| s.to_string());

    // Other members' object ids: group chats show them as overlapped
    // avatars, and unnamed ones are also named from them.
    let member_ids: Vec<String> = if c.is_one_on_one {
        Vec::new()
    } else {
        c.members
            .iter()
            .filter(|m| m.mri != my_mri)
            .filter_map(|m| m.mri.strip_prefix("8:orgid:").map(|s| s.to_string()))
            .collect()
    };

    // Group chats with no explicit title are named after their members.
    let group_name = members_label(&member_ids, names);
    let explicit_title = c.title.clone().filter(|t| !t.is_empty());
    let titled = explicit_title.is_some();

    let title = explicit_title
        .or_else(|| {
            // 1:1: prefer a cached resolved name for stability across rebuilds.
            user_id.as_ref().and_then(|uid| names.get(uid).cloned())
        })
        .or_else(|| group_name.clone())
        .or_else(|| {
            last.and_then(|m| {
                if c.is_one_on_one && !c.is_last_message_from_me {
                    m.im_display_name.clone()
                } else {
                    None
                }
            })
        })
        .unwrap_or_else(|| {
            if c.is_one_on_one {
                "Direct chat".into()
            } else {
                "Group chat".into()
            }
        });
    let preview = last
        .and_then(|m| m.content.as_deref())
        .map(|html| Preview::line(html, c.is_last_message_from_me))
        .unwrap_or_default();
    ChatVm {
        id: c.id.clone(),
        title,
        preview: preview.text,
        preview_icon: preview.icon,
        unread: !c.is_read,
        read_until: c.consumption_horizon.as_ref().map(|h| h.original_arrival_time).filter(|t| *t > 0),
        user_id,
        member_ids,
        titled,
        members_label: group_name.unwrap_or_default(),
        last_time: last.and_then(|m| m.compose_time.clone()),
        last_id: last.and_then(|m| m.id.clone()),
        muted: c.is_muted,
        private_channel: false,
        meeting_join_url: c.meeting_information.as_ref().and_then(|m| m.meeting_join_url.clone()),
        meeting_organizer_id: c.meeting_information.as_ref().and_then(|m| m.organizer_id.clone()),
    }
}

/// A standalone-emoji message body: a fixed 40x40 slot showing the animated
/// artwork once transcoded, or the static CDN frame until then — same size
/// either way, so the swap never shifts the transcript layout.
fn standalone_emoji_el(msg_id: &str, key: &str, anim: Option<Arc<gpui::Image>>) -> AnyElement {
    let inner: AnyElement = match anim {
        Some(a) => gpui::img(a)
            .id(SharedString::from(format!("emoji-{msg_id}")))
            .size_full()
            .into_any_element(),
        None => gpui::img(gpui::SharedUri::from(emoticon_art_url(key))).size_full().into_any_element(),
    };
    div().w(px(40.)).h(px(40.)).flex_none().child(inner).into_any_element()
}

/// True for links that should open the embedded meeting window instead of the
/// system browser.
fn is_meeting_link(url: &str) -> bool {
    url.contains("teams.microsoft.com/l/meetup-join")
        || url.contains("teams.microsoft.com/meet/")
        || url.contains("teams.live.com/meet")
}

/// The day a message was sent, as the transcript's separators label it:
/// "Today", "Yesterday", else "Mon, Sep 1" (with the year once it's not
/// this one).
fn day_label(iso: &str) -> Option<String> {
    let sent = chrono::DateTime::parse_from_rfc3339(iso).ok()?.with_timezone(&chrono::Local).date_naive();
    let today = chrono::Local::now().date_naive();
    Some(if sent == today {
        "Today".to_string()
    } else if sent == today.pred_opt().unwrap_or(today) {
        "Yesterday".to_string()
    } else if sent.format("%Y").to_string() == today.format("%Y").to_string() {
        sent.format("%a, %b %-d").to_string()
    } else {
        sent.format("%b %-d, %Y").to_string()
    })
}

/// Compact relative age like Waku's sidebar: "now", "5m", "2h", "3d", "4w".
pub(super) fn rel_time(iso: &str) -> Option<String> {
    let then = chrono::DateTime::parse_from_rfc3339(iso).ok()?;
    let secs = (chrono::Utc::now() - then.with_timezone(&chrono::Utc)).num_seconds();
    Some(match secs {
        i64::MIN..=59 => "now".into(),
        60..=3_599 => format!("{}m", secs / 60),
        3_600..=86_399 => format!("{}h", secs / 3_600),
        86_400..=604_799 => format!("{}d", secs / 86_400),
        _ => format!("{}w", secs / 604_800),
    })
}

/// A channel's posts as the threads view shows them: the feed holds only
/// the roots, in the order they were posted (ids are timestamps; replies
/// bump the pill's time, not the post); replies live in a map for the
/// thread panel. Every message carries its root.
fn build_thread_view(
    my_id: &str,
    mut posts: Vec<crate::api::models::ChannelPost>,
) -> (Vec<MessageVm>, HashMap<String, Vec<MessageVm>>) {
    posts.sort_by_key(|p| p.id.parse::<i64>().unwrap_or(i64::MAX));
    let mut roots = Vec::new();
    let mut threads = HashMap::new();
    for post in posts {
        let root_id = post.id.clone();
        let tag = |mut vms: Vec<MessageVm>| {
            for vm in &mut vms {
                vm.thread_root = Some(root_id.clone());
            }
            vms
        };
        let mut root = tag(build_message_list(my_id, post.message.into_iter().collect()));
        let replies = tag(build_message_list(my_id, post.replies.into_iter().flat_map(|r| r.messages).collect()));
        if let Some(root) = root.pop() {
            roots.push(root);
            threads.insert(root_id, replies);
        }
    }
    (roots, threads)
}

fn build_message_list(my_id: &str, msgs: Vec<Message>) -> Vec<MessageVm> {
    let mut vms: Vec<MessageVm> = msgs.into_iter()
        .filter(|m| {
            matches!(m.messagetype.as_deref(), Some("Event/Call"))
                || (matches!(m.kind.as_deref(), Some("Message"))
                    && matches!(
                        m.messagetype.as_deref(),
                        Some("RichText/Html") | Some("Text") | Some("RichText/Media_CallRecording")
                    ))
        })
        .filter_map(|m| {
            let content = m.content.clone().unwrap_or_default();
            let call_event = matches!(m.messagetype.as_deref(), Some("Event/Call")).then(|| parse_call_event(&content));
            let content = if call_event.is_some() { String::new() } else { content };
            let is_recording = matches!(m.messagetype.as_deref(), Some("RichText/Media_CallRecording"));
            let recording = is_recording.then(|| crate::util::parse_recording_card(&content)).flatten();
            if is_recording && recording.is_none() {
                // An interim chunk with nothing to play yet.
                return None;
            }
            let (html, images) = process_message_html(&content);
            let (html, reply) = split_reply(&html);
            // Skip messages with neither visible text nor images (control
            // markup). Emoji-only messages have no text but keep their inline
            // `<img>` emoji, so they must survive this filter.
            let files = crate::util::parse_file_cards(m.properties.as_ref());
            if recording.is_none() && call_event.is_none() && html_to_text(&html).trim().is_empty() && images.is_empty() && !html.contains("<img") && files.is_empty()
            {
                return None;
            }
            let from_me = m.from_user_id().as_deref() == Some(my_id);
            let reactions = m
                .reactions(&format!("8:orgid:{my_id}"))
                .into_iter()
                .map(|(key, count, mine)| (reaction_key(&key), count, mine))
                .collect();
            let standalone_emoji = if images.is_empty() && html_to_text(&html).trim().is_empty() {
                let mut hits = html.match_indices("/emoticons/");
                match (hits.next(), hits.next()) {
                    (Some((i, pat)), None) => {
                        html[i + pat.len()..].split('/').next().map(|k| k.to_string())
                    }
                    _ => None,
                }
            } else {
                None
            };
            Some(MessageVm {
                id: m.id.clone(),
                sender: m.imdisplayname.clone().unwrap_or_else(|| "Unknown".into()),
                sender_id: m.from_user_id(),
                html,
                time: m.composetime.as_deref().map(short_time).unwrap_or_default(),
                iso: m.composetime.clone().unwrap_or_default(),
                from_me,
                reactions,
                reaction_users: m.reaction_users().into_iter().collect(),
                call_event,
                subject: m
                    .properties
                    .as_ref()
                    .and_then(|p| p.get("subject"))
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                    .map(String::from),
                pending: false,
                images,
                files,
                forwarded: m.forward_context(),
                recording,
                thread_root: None,
                standalone_emoji,
                reply,
            })
        })
        .collect();
    // One order everywhere (ids are arrival timestamps): the service lists
    // near-simultaneous messages in a slightly different order than
    // `merge_message_delta` does, and a reorder between a cached page and a
    // fresh one would otherwise read as a block of messages replaced.
    vms.sort_by_key(|m| m.id.parse::<i64>().unwrap_or(i64::MAX));
    vms
}

/// Normalize a Teams reaction key to one we have a bundled image for.
fn reaction_key(key: &str) -> String {
    match key {
        "love" | "smile" => "heart",
        "yes" => "like",
        other => other,
    }
    .to_string()
}

/// Reaction keys the picker offers (Teams emoticon keys) with the glyphs we
/// draw them as (the six classic ones have bundled artwork that wins in
/// badges). The service accepts any key; official clients render the ones
/// from their emoticon catalog.
const REACTION_SET: &[(&str, &str)] = &[
    ("like", "👍"),
    ("heart", "❤️"),
    ("laugh", "😆"),
    ("surprised", "😮"),
    ("sad", "😢"),
    ("angry", "😠"),
    ("party", "🎉"),
    ("cool", "😎"),
    ("wink", "😉"),
    ("cry", "😭"),
    ("clap", "👏"),
    ("fire", "🔥"),
    ("smile", "🙂"),
    ("kiss", "😘"),
    ("tongueout", "😛"),
    ("smirk", "😏"),
    ("speechless", "😶"),
    ("shocked", "😱"),
    ("facepalm", "🤦"),
    ("eyeroll", "🙄"),
    ("praying", "🙏"),
    ("muscle", "💪"),
    ("dance", "💃"),
    ("hearteyes", "😍"),
];

/// Unicode fallback for a reaction key (used if the bundled image is missing).
/// An invisible layer that notes its (its parent's) painted bounds.
/// Escape text embedded into message HTML (a reply quote's author/preview).
fn escape_text(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn reaction_fallback(key: &str) -> &'static str {
    REACTION_SET.iter().find(|(k, _)| *k == key).map(|(_, g)| *g).unwrap_or("👍")
}

/// A reaction key drawn at `size`: its artwork, else (custom emoji, whose
/// art is still on its way) an empty slot, else the catalog's Unicode.
fn reaction_face(
    images: &HashMap<String, Arc<gpui::Image>>,
    unicode: &HashMap<String, String>,
    key: &str,
    size: f32,
) -> AnyElement {
    match images.get(key) {
        Some(img) => gpui::img(img.clone()).size(px(size)).into_any_element(),
        None if key.contains(';') => div().size(px(size)).into_any_element(),
        None => {
            let glyph = unicode.get(key).cloned().unwrap_or_else(|| reaction_fallback(key).to_string());
            div().text_size(px(size - 2.)).child(glyph).into_any_element()
        }
    }
}

/// The CDN's static 40 px frame of a Fluent emoji.
fn emoticon_art_url(key: &str) -> String {
    format!("https://statics.teams.cdn.office.net/evergreen-assets/personal-expressions/v2/assets/emoticons/{key}/default/40_f.png")
}

/// A decoded image from PNG or GIF bytes (custom emoji come as either).
fn image_from_bytes(bytes: Vec<u8>) -> Arc<gpui::Image> {
    let format = if bytes.starts_with(b"GIF8") { gpui::ImageFormat::Gif } else { gpui::ImageFormat::Png };
    Arc::new(gpui::Image::from_bytes(format, bytes))
}

const PICKER_COLS: usize = 9;
const PICKER_ROW: f32 = 34.;

#[derive(Clone)]
enum PickerArt {
    Image(Arc<gpui::Image>),
    Cdn(String),
    Pending,
}

#[derive(Clone)]
struct PickerCell {
    key: String,
    on: bool,
    art: PickerArt,
}

enum PickerRow {
    Header(String),
    Cells(Vec<PickerCell>),
}

/// Load the bundled Teams/Fluent reaction emoji images.
fn load_reaction_images() -> HashMap<String, Arc<gpui::Image>> {
    let mut m = HashMap::new();
    macro_rules! add {
        ($k:literal, $path:literal) => {
            m.insert(
                $k.to_string(),
                Arc::new(gpui::Image::from_bytes(
                    gpui::ImageFormat::Png,
                    include_bytes!($path).to_vec(),
                )),
            );
        };
    }
    add!("like", "../../assets/emoji/like.png");
    add!("heart", "../../assets/emoji/heart.png");
    add!("laugh", "../../assets/emoji/laugh.png");
    add!("surprised", "../../assets/emoji/surprised.png");
    add!("sad", "../../assets/emoji/sad.png");
    add!("angry", "../../assets/emoji/angry.png");
    m
}

fn build_event(e: CalendarEvent) -> EventVm {
    let fmt = |iso: &Option<String>| {
        iso.as_deref()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
            .map(|dt| dt.with_timezone(&chrono::Local))
    };
    let start = fmt(&e.start_time);
    let end = fmt(&e.end_time);
    // Treat multi-hour spans covering (almost) a whole day as all-day.
    let all_day = match (start, end) {
        (Some(s), Some(en)) => (en - s) >= chrono::Duration::hours(22),
        _ => false,
    };
    EventVm {
        id: e.object_id.clone().unwrap_or_else(|| format!("{:?}-{:?}", e.subject, e.start_time)),
        subject: e.subject.unwrap_or_else(|| "(no subject)".into()),
        location: e.location.unwrap_or_default(),
        organizer: e.organizer_name.unwrap_or_default(),
        online: e.is_online_meeting,
        start,
        end,
        all_day,
        join_url: e.short_online_meeting_join_url.or(e.skype_teams_meeting_url),
        series: e.series_master_id.is_some() || matches!(e.event_type.as_deref(), Some("Occurrence" | "Exception" | "SeriesMaster")),
        response: e.my_response_type,
        chat_id: e.skype_teams_data_object.and_then(|d| d.cid),
        body_preview: e.body_preview.unwrap_or_default(),
        calendar: None,
    }
}

/// A Graph event (from a shared calendar) in the calendar's terms.
fn build_event_from_graph(e: crate::api::models::GraphEvent, calendar: &str) -> EventVm {
    let parse = |dt: &Option<crate::api::models::GraphDateTime>| {
        let dt = dt.as_ref()?;
        // Graph gives "2026-09-01T14:00:00.0000000" in the zone we asked for
        // (UTC via the Prefer header).
        let naive = chrono::NaiveDateTime::parse_from_str(&dt.date_time, "%Y-%m-%dT%H:%M:%S%.f").ok()?;
        Some(naive.and_utc().with_timezone(&chrono::Local))
    };
    let start = parse(&e.start);
    let end = parse(&e.end);
    let join_url = e.online_meeting.as_ref().and_then(|m| m.join_url.clone());
    let chat_id = join_url.as_deref().and_then(thread_from_meetup_link);
    EventVm {
        id: e.id.clone(),
        subject: if e.subject.is_empty() { "(no subject)".into() } else { e.subject.clone() },
        location: e.location.as_ref().map(|l| l.display_name.clone()).unwrap_or_default(),
        organizer: e.organizer.as_ref().map(|o| o.email_address.name.clone()).unwrap_or_default(),
        online: e.is_online_meeting,
        start,
        end,
        all_day: e.is_all_day || matches!((start, end), (Some(s), Some(en)) if (en - s) >= chrono::Duration::hours(22)),
        join_url,
        series: e.series_master_id.is_some(),
        response: Some(match e.response_status.response.as_str() {
            "accepted" => "Accepted",
            "tentativelyAccepted" => "TentativelyAccepted",
            "declined" => "Declined",
            "organizer" => "Organizer",
            _ => "NotResponded",
        }
        .to_string()),
        chat_id,
        body_preview: e.body_preview.clone(),
        calendar: Some(calendar.to_string()),
    }
}

/// The meeting thread id inside a classic `/l/meetup-join/<thread>/…` link.
fn thread_from_meetup_link(url: &str) -> Option<String> {
    let rest = url.split("/l/meetup-join/").nth(1)?;
    let segment = rest.split(['/', '?']).next()?;
    let decoded = segment.replace("%3a", ":").replace("%3A", ":").replace("%40", "@");
    decoded.starts_with("19:").then_some(decoded)
}

/// How Graph words an RSVP, for grouping attendees.
fn response_group(response: &str) -> &'static str {
    match response {
        "accepted" | "organizer" => "Accepted",
        "tentativelyAccepted" => "Tentative",
        "declined" => "Declined",
        _ => "Didn't respond",
    }
}

/// How an RSVP reads in the UI.
fn response_label(response: Option<&str>) -> (&'static str, bool) {
    match response {
        Some("Accepted") => ("Accepted", true),
        Some("TentativelyAccepted") => ("Tentative", true),
        Some("Declined") => ("Declined", false),
        Some("Organizer") => ("Organizer", true),
        _ => ("Not responded", false),
    }
}


pub(super) fn initials(title: &str) -> String {
    let mut out = String::new();
    for word in title.split_whitespace().take(2) {
        if let Some(c) = word.chars().next() {
            out.push(c.to_ascii_uppercase());
        }
    }
    if out.is_empty() {
        out.push('#');
    }
    out
}

/// A stable (background, foreground) color pair derived from a key (a user id
/// where available, so two people with the same initials still differ).
pub(super) fn avatar_colors(seed: &str) -> (Hsla, Hsla) {
    // FNV-1a for a good spread across the hue circle.
    let hash = seed
        .bytes()
        .fold(0x811c_9dc5u32, |h, b| (h ^ b as u32).wrapping_mul(0x0100_0193));
    let hue = (hash % 360) as f32 / 360.0;
    (hsla(hue, 0.5, 0.45, 1.0), hsla(0.0, 0.0, 1.0, 1.0))
}

/// The deterministic 1:1 thread id for two users (their org ids, sorted).
fn one_on_one_thread_id(a: &str, b: &str) -> String {
    let (x, y) = if a <= b { (a, b) } else { (b, a) };
    format!("19:{x}_{y}@unq.gbl.spaces")
}

fn overlay_section_label(label: &'static str, t: Theme) -> impl IntoElement {
    div()
        .px(px(8.))
        .pt(px(8.))
        .pb(px(2.))
        .text_size(px(11.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(t.text_tertiary)
        .child(label)
}

/// gpui's frame profiler numbers (cumulative since launch), when built with
/// `--features frame-profiler`: `Window::draw` time and the interval between
/// presented frames while animating, p50 / p95 / max in ms.
#[cfg(feature = "frame-profiler")]
fn frame_profile_summary(window: &Window, prev: &mut Option<gpui::FrameDurationSnapshot>) -> String {
    let now = window.frame_duration_snapshot();
    // Report the last second: gpui's histograms are cumulative.
    let mut snap = now.clone();
    if let Some(prev) = prev.as_ref() {
        let _ = snap.draw_duration_histogram.subtract(&prev.draw_duration_histogram);
        let _ = snap.present_interval_histogram.subtract(&prev.present_interval_histogram);
        let _ = snap.dirty_to_present_histogram.subtract(&prev.dirty_to_present_histogram);
    }
    *prev = Some(now);
    let ms = |h: &hdrhistogram::Histogram<u64>| {
        if h.is_empty() {
            "-".to_string()
        } else {
            format!(
                "{:.1}/{:.1}/{:.1}",
                h.value_at_quantile(0.5) as f64 / 1e6,
                h.value_at_quantile(0.95) as f64 / 1e6,
                h.max() as f64 / 1e6
            )
        }
    };
    format!(
        ", draw {} ms, present interval {} ms, dirty→present {} ms",
        ms(&snap.draw_duration_histogram),
        ms(&snap.present_interval_histogram),
        ms(&snap.dirty_to_present_histogram)
    )
}

#[cfg(not(feature = "frame-profiler"))]
fn frame_profile_summary(_window: &Window, _prev: &mut ()) -> String {
    String::new()
}

/// The longest single polls of any task on the main thread in the last
/// second (gpui's task profiler), to name whatever stalls a frame from
/// outside `draw`.
#[cfg(feature = "frame-profiler")]
fn longest_polls_summary() -> String {
    let stats = gpui::profiler::take_all_stats(gpui::TasksIncluded::OnlyCompleted);
    let mut out = String::new();
    for thread in stats {
        if thread.thread_name.as_deref() != Some("main") {
            continue;
        }
        let mut polls: Vec<_> = thread.stats.longest_poll_times.iter().map(|t| (t.poll_duration(), t.location)).collect();
        polls.sort_by(|a, b| b.0.cmp(&a.0));
        for (dur, loc) in polls.into_iter().take(2) {
            let ms = dur.as_secs_f64() * 1000.;
            if ms >= 8. {
                out.push_str(&format!(", poll {ms:.0} ms at {}:{}", loc.file(), loc.line()));
            }
        }
    }
    out
}

#[cfg(not(feature = "frame-profiler"))]
fn longest_polls_summary() -> String {
    String::new()
}

/// See `AppRoot::name_clip`.
pub(super) fn clip_name<E: Styled>(e: E, streamer: bool) -> E {
    if streamer {
        e.whitespace_nowrap()
    } else {
        e.truncate()
    }
}

/// A title (group, team, meeting) as shown: smudged in streamer mode.
fn title_el(title: &str, streamer: bool) -> AnyElement {
    if streamer {
        super::streamer::redacted(title.to_string())
    } else {
        title.to_string().into_any_element()
    }
}

fn overlay_row(
    id: SharedString,
    avatar: AnyElement,
    title: AnyElement,
    subtitle: Option<&str>,
    t: Theme,
    streamer: bool,
) -> gpui::Stateful<gpui::Div> {
    h_flex()
        .id(id)
        .h(px(40.))
        .px(px(8.))
        .gap(px(10.))
        .rounded(px(7.))
        .items_center()
        .cursor_pointer()
        .hover(|d| d.bg(t.sidebar_item_background))
        .child(avatar)
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .map(|d| clip_name(d, streamer))
                        .text_size(px(13.5))
                        .text_color(t.text)
                        .child(title),
                )
                .when_some(subtitle, |d, s| {
                    d.child(
                        div()
                            .truncate()
                            .text_size(px(11.5))
                            .text_color(t.text_tertiary)
                            .child(s.to_string()),
                    )
                }),
        )
}

/// Window controls (minimize / maximize-or-restore / close), right-aligned like
/// GNOME. Styled after Waku's: transparent at rest, subtle circular hover, soft
/// red hover on close.
/// What the close button of a window-controls strip does.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum CloseAction {
    /// Close the window.
    Window,
    /// Leave the call (and close its window).
    EndCall,
    /// Cancel the pre-join (and close its window).
    CancelPrejoin,
}

fn window_controls(window: &Window, cx: &mut Context<AppRoot>) -> impl IntoElement {
    window_controls_with(window, CloseAction::Window, cx)
}

pub(super) fn window_controls_with(window: &Window, close: CloseAction, cx: &mut Context<AppRoot>) -> impl IntoElement {
    let t = Theme::current(cx);
    let button = |id: &'static str, icon: IconName| {
        div()
            .id(id)
            .size(px(26.))
            .rounded_full()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .child(Icon::new(icon).size(px(14.)).text_color(t.text_secondary))
    };
    let max_icon = if window.is_maximized() {
        IconName::WindowRestore
    } else {
        IconName::WindowMaximize
    };
    h_flex()
        .gap(px(8.))
        .items_center()
        .child(
            button("wc-min", IconName::WindowMinimize)
                .hover(|d| d.bg(t.overlay))
                .on_click(cx.listener(|_, _, window, _| window.minimize_window())),
        )
        .child(
            button("wc-max", max_icon)
                .hover(|d| d.bg(t.overlay))
                .on_click(cx.listener(|_, _, window, cx| {
                    window.zoom_window();
                    cx.notify();
                })),
        )
        .child(
            button("wc-close", IconName::WindowClose)
                .hover(move |d| d.bg(t.danger_soft))
                .on_click(cx.listener(move |this, _, window, cx| match close {
                    CloseAction::Window => window.remove_window(),
                    CloseAction::EndCall => this.end_call(cx),
                    CloseAction::CancelPrejoin => this.cancel_prejoin(cx),
                })),
        )
}

/// Transcode a Teams emoticon sprite strip (a tall PNG of stacked square
/// frames, stepped by CSS in the web client) into an animated GIF that gpui's
/// image element plays natively. Frames are matted onto `matte` (the canvas
/// color) because GIF alpha is 1-bit and would fringe the soft edges.
fn emoji_strip_to_gif(strip: &[u8], matte: [u8; 3]) -> Result<Vec<u8>> {
    use image::codecs::gif::{GifEncoder, Repeat};
    let img = image::load_from_memory(strip)?.to_rgba8();
    let (w, h) = img.dimensions();
    if w == 0 || h < w {
        anyhow::bail!("emoji strip has unexpected dimensions {w}x{h}");
    }
    let frames = h / w;
    let mut out = Vec::new();
    {
        let mut enc = GifEncoder::new_with_speed(&mut out, 10);
        enc.set_repeat(Repeat::Infinite)?;
        for i in 0..frames {
            let sub = image::imageops::crop_imm(&img, 0, i * w, w, w).to_image();
            let mut frame = image::RgbaImage::from_pixel(
                w,
                w,
                image::Rgba([matte[0], matte[1], matte[2], 255]),
            );
            image::imageops::overlay(&mut frame, &sub, 0, 0);
            enc.encode_frame(image::Frame::from_parts(
                frame,
                0,
                0,
                image::Delay::from_numer_denom_ms(40, 1),
            ))?;
        }
    }
    Ok(out)
}

/// Append a timestamped line to `~/.cache/teams-client/reflow.log` for every
/// event that can legally change transcript layout or scroll position. When a
/// user reports a scroll jump, the log names the culprit instead of guesswork.
fn reflow_log(event: &str) {
    let line = format!(
        "{} {}\n",
        chrono::Local::now().format("%H:%M:%S%.3f"),
        event
    );
    if let Some(home) = std::env::var_os("HOME") {
        let path = std::path::PathBuf::from(home).join(".cache/teams-client/reflow.log");
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            use std::io::Write as _;
            let _ = f.write_all(line.as_bytes());
        }
    }
}

/// Read an image's intrinsic pixel dimensions from its header bytes.
fn image_dimensions(bytes: &[u8]) -> Option<(f32, f32)> {
    image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()
        .map(|(w, h)| (w as f32, h as f32))
}

/// Guess an image format from magic bytes; defaults to JPEG.
fn guess_image_format(bytes: &[u8]) -> gpui::ImageFormat {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        gpui::ImageFormat::Png
    } else if bytes.starts_with(&[b'G', b'I', b'F']) {
        gpui::ImageFormat::Gif
    } else if bytes.starts_with(&[0x52, 0x49, 0x46, 0x46]) {
        gpui::ImageFormat::Webp
    } else {
        gpui::ImageFormat::Jpeg
    }
}

#[cfg(test)]
mod message_html_tests {
    use super::*;

    #[test]
    fn a_typed_blank_line_survives_the_space_conversion() {
        let (html, images) = process_message_html("<p>one&nbsp;two</p>\n<p>&nbsp;</p>\n<p>three</p>");
        assert!(images.is_empty());
        assert_eq!(html, "<p>one two</p>\n<p>&nbsp;</p>\n<p>three</p>");
    }

    #[test]
    fn mentions_become_inert_links_with_their_spacing_kept() {
        let (html, _) = process_message_html(
            "<p><span itemtype=\"http://schema.skype.com/Mention\" itemscope=\"\" itemid=\"0\">Adrian</span><span style=\"font-size:inherit\">&nbsp;</span><span itemtype=\"http://schema.skype.com/Mention\" itemscope=\"\" itemid=\"1\">Pierce</span><span style=\"font-size:inherit\">&nbsp;/&nbsp;</span>hi</p>",
        );
        assert_eq!(html, "<p><a href=\"mention:0\">Adrian</a> <a href=\"mention:1\">Pierce</a> / hi</p>");
    }

    #[test]
    fn trailing_blank_lines_are_trimmed() {
        let (html, _) = process_message_html("<p>done</p>\n<p>&nbsp;</p>\n<p><span style=\"font-size:inherit\">&nbsp;</span></p>\n");
        assert_eq!(html, "<p>done</p>");
    }

    #[test]
    fn only_the_blank_lines_around_a_picture_go() {
        let (html, images) = process_message_html(
            "<p>look:</p>\n<p>&nbsp;</p>\n<img src=\"https://x/a.gif\" width=\"1\" height=\"1\">\n<p>&nbsp;</p>\n<p>&nbsp;</p>\n<p>after</p>",
        );
        assert_eq!(images.len(), 1);
        assert_eq!(html, "<p>look:</p>\n<p>after</p>");
    }
}

#[cfg(test)]
mod delta_tests {
    use super::*;

    fn chat(id: &str, preview: &str, time: Option<&str>) -> ChatVm {
        ChatVm {
            id: id.into(),
            title: "T".into(),
            preview: preview.into(),
            preview_icon: None,
            unread: false,
            read_until: None,
            user_id: None,
            member_ids: Vec::new(),
            titled: false,
            members_label: String::new(),
            last_time: time.map(String::from),
            last_id: None,
            muted: false,
            private_channel: false,
            meeting_join_url: None,
            meeting_organizer_id: None,
        }
    }

    #[test]
    fn delta_updates_parse_and_fold_into_the_sidebar() {
        // A real delta `/updates` response: two changed chats, no folder tree.
        let updates: UpdatesResponse =
            serde_json::from_str(include_str!("../../tests/fixtures/updates_delta.json")).expect("parse");
        assert!(updates.conversation_folders.conversation_folders.is_empty());
        assert_eq!(updates.chats.len(), 2);
        assert!(updates.metadata.sync_token.is_some());

        let my_mri = "8:orgid:4f49b3d7-33bf-411d-b945-3c521eb05b76";
        let names = HashMap::new();
        let mut folders = vec![FolderVm {
            id: "f".into(),
            name: "Larkspur".into(),
            chats: vec![chat(&updates.chats[1].id, "old preview", Some("2026-01-01T00:00:00Z"))],
        }];
        let mut recent = vec![chat("19:other@thread.v2", "x", Some("2026-08-01T00:00:00Z"))];
        for c in &updates.chats {
            let fresh = build_chat_vm(my_mri, "Me", c, &names);
            merge_chat_delta(&mut folders, &mut recent, fresh, !c.listed());
        }
        // The foldered chat was updated in place (not duplicated into Recent).
        assert_eq!(folders[0].chats.len(), 1);
        assert_eq!(folders[0].chats[0].id, updates.chats[1].id);
        assert_eq!(folders[0].chats[0].title, "Larkspur Design Review");
        assert!(recent.iter().all(|c| c.id != updates.chats[1].id));
        // The other changed chat has no timed message (its `hidden` flag
        // means nothing: active chats carry it too), so it isn't surfaced in
        // Recent; an unknown chat with one is, newest-first.
        assert!(updates.chats[0].hidden && !updates.chats[0].hidden_by_user());
        assert!(!updates.chats[0].listed());
        assert!(recent.iter().all(|c| c.id != updates.chats[0].id));
        merge_chat_delta(&mut folders, &mut recent, chat("19:new@thread.v2", "hello", Some("2026-08-28T00:00:00Z")), false);
        assert_eq!(recent[0].id, "19:new@thread.v2");
        assert!(recent.windows(2).all(|w| w[0].last_time >= w[1].last_time));
    }

    #[test]
    fn a_named_group_keeps_its_name_once_its_members_are_known() {
        let updates: UpdatesResponse =
            serde_json::from_str(include_str!("../../tests/fixtures/updates_delta.json")).expect("parse");
        let c = &updates.chats[1];
        let my_mri = "8:orgid:4f49b3d7-33bf-411d-b945-3c521eb05b76";
        let names: HashMap<String, String> = c
            .members
            .iter()
            .filter(|m| m.mri != my_mri)
            .enumerate()
            .map(|(i, m)| (m.mri.trim_start_matches("8:orgid:").to_string(), format!("Member {i}")))
            .collect();
        let vm = build_chat_vm(my_mri, "Me", c, &names);
        assert_eq!(vm.title, "Larkspur Design Review");
        assert!(vm.titled);
        assert!(vm.member_ids.len() >= 2, "{:?}", vm.member_ids);
        // The overlapped avatars still get the members' own initials.
        assert!(vm.members_label.starts_with("Member 0, Member 1"), "{}", vm.members_label);
    }

    #[test]
    fn delta_with_empty_preview_keeps_the_existing_one() {
        let mut folders = vec![FolderVm { id: "f".into(), name: "F".into(), chats: vec![chat("48:notes", "You: hi", Some("2026-08-01T00:00:00Z"))] }];
        let mut recent = Vec::new();
        merge_chat_delta(&mut folders, &mut recent, chat("48:notes", "", None), false);
        assert_eq!(folders[0].chats[0].preview, "You: hi");
        assert_eq!(folders[0].chats[0].last_time.as_deref(), Some("2026-08-01T00:00:00Z"));
    }

    #[test]
    fn message_delta_replaces_edits_and_appends_new_in_order() {
        let mk = |id: &str, html: &str| {
            build_message_list(
                "me",
                vec![Message {
                    id: id.into(),
                    kind: Some("Message".into()),
                    content: Some(html.into()),
                    messagetype: Some("RichText/Html".into()),
                    ..Default::default()
                }],
            )
            .remove(0)
        };
        let existing = vec![mk("100", "a"), mk("200", "b")];
        // "50" is older than anything loaded: a delta page reaching past our
        // window must not grow content above the viewport.
        let delta = vec![mk("300", "c"), mk("100", "a-edited"), mk("50", "ancient")];
        let merged = merge_message_delta(existing, delta);
        assert_eq!(merged.iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["100", "200", "300"]);
        assert_eq!(merged[0].html, "a-edited");
    }
}

#[cfg(test)]
mod lane_tests {
    use super::lay_out_lanes;

    #[test]
    fn overlapping_events_share_lanes_and_clusters_reset() {
        // A 9-10, B 9:30-10:30, C 10-11 (touches A's end, overlaps B), D 13-14 alone.
        let items = [(9.0, 10.0, "A"), (9.5, 10.5, "B"), (10.0, 11.0, "C"), (13.0, 14.0, "D")];
        let out = lay_out_lanes(&items);
        let get = |name: &str| out.iter().find(|(_, _, (_, _, n))| *n == name).map(|(l, n, _)| (*l, *n)).unwrap();
        assert_eq!(get("A"), (0, 2));
        assert_eq!(get("B"), (1, 2));
        assert_eq!(get("C"), (0, 2), "reuses A's lane, still in the 2-lane cluster with B");
        assert_eq!(get("D"), (0, 1), "its own cluster, full width");
    }
}

