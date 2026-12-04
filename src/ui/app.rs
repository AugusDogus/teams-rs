#[macro_use]
mod pane;
pub(in crate::ui) use pane::{ChatPane, Pane};
pub(in crate::ui) mod overlay;
use super::a11y::Named;
use teams_model::vm;
pub(super) use teams_model::vm::*;
use teams_model::html;
use teams_model::html::*;
pub(in crate::ui) use teams_model::AppView;
pub(super) use teams_model::{initials, ChatDrop, ChatVm, DraftRowVm, MemberEvent, SideRow, ThreadRowVm};
use teams_model::{pending_created_ms, CallEvent, EventVm, FolderVm, MessageVm, MsgImage, SidebarSnapshot, TeamVm, PENDING_ID};
mod shell;
mod sync;
mod messages;
mod threads;
mod recorded;
pub(in crate::ui) use recorded::megabytes;
mod composer;
mod rich_composer;
pub(super) use rich_composer::{picture_button, picture_buttons, picture_frame, picture_name_tip, StrayPicture, Wrap};
mod reactions;
use reactions::*;
mod media;
mod sheet_viewer;
use media::*;
mod search;
mod recordings;
mod folders;
mod presence;
mod calendar;
mod new_event;
mod reminders;
mod calls;
mod backgrounds;
mod keep;
mod call_chat;
mod call_notes;
pub(in crate::ui) mod resize;
mod link_menu;
mod stash;
mod suggested;
mod suggested_edit;
mod suggested_note;
mod links;
mod delete_confirm;
mod emoji_complete;
pub(in crate::ui) use emoji_complete::EmojiCompletion;
mod spelling;
mod typing;
mod activity;
mod profile;
mod org;
use profile::*;
mod gifs;
mod members;
mod forward;
mod follow;
mod mutes;
mod mcp;
pub(in crate::ui) use mutes::{MenuTarget, NotifyLevel};
use mutes::SubMenu;
use follow::*;
mod files;
use files::*;
use activity::*;
pub(in crate::ui) use activity::{ActivityCard, CardKind};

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
use super::menu;
use super::scrollbar::ScrollbarState;
use super::sidebar::{SidebarData, SidebarView};
use gpui_component::select::{SelectEvent, SelectState};
use gpui_component::slider::{SliderEvent, SliderState, SliderValue};
use gpui_component::text::{TextView, TextViewState};
use gpui_component::{
    h_flex, v_flex, Icon, IconName, InteractiveElementExt as _,
    Theme as CpntTheme, ThemeMode, VirtualListScrollHandle,
};

use crate::api::models::{
    EmojiCatalog, EmojiCategory, Emoticon, ForwardContext, Message, MessageHit, Person, UpdatesResponse,
};
use crate::api::TeamsClient;
use crate::call::media::{list_devices, AudioDevice, MediaOptions, MicPreview, MicSource, VideoFrame, LOCAL_PREVIEW, LOCAL_SHARE, REMOTE_SHARE};
use crate::call::{CallHandle, CallState, CallingSession};
use crate::ui::icons::icon;
use gpui::StyledImage as _;
use crate::realtime::{run_trouter, PushKind, TrouterEvent};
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
        let progress = self.started.elapsed().as_secs_f32() / super::motion::panel().as_secs_f32();
        (progress < 1.0)
            .then(|| self.from + (target - self.from) * super::motion::ease_out()(progress.max(0.0)))
    }
}

#[derive(Clone, PartialEq, Eq)]
enum SearchMode {
    /// Chats, people, and messages.
    All,
    /// People only, for starting a new chat.
    People,
    /// The presence choices, as a submenu of the palette.
    Status,
    /// People to add to this group chat.
    AddMember(String),
    /// People to bring into the call.
    AddToCall,
    /// People to make a new group chat of, several picked before it is made.
    NewGroup,
}

/// The official client's choice when adding people: none of the chat's
/// history, the last so many days of it, or all of it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum HistoryShare {
    None,
    Days(u32),
    All,
}

impl HistoryShare {
    /// The `shareHistoryTime` the request carries: 0, a time in epoch ms
    /// to share from, or -1 for all.
    fn share_history_time(self) -> i64 {
        match self {
            HistoryShare::None => 0,
            HistoryShare::All => -1,
            HistoryShare::Days(n) => chrono::Utc::now().timestamp_millis() - i64::from(n) * 24 * 60 * 60 * 1000,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CalView {
    Day,
    /// Three days from the one picked.
    ThreeDays,
    WorkWeek,
    Week,
    Month,
}

/// Height of one hour row in the calendar time grid: a half-hour
/// meeting has room for its title and its time.
const HOUR_H: f32 = 76.0;
/// The heights an hour can be zoomed to (Ctrl+Shift+, and Ctrl+Shift+.),
/// and the one in use: read wherever the grid is laid out or measured.
const HOUR_H_STEPS: [f32; 5] = [52., 64., HOUR_H, 92., 112.];
static HOUR_H_NOW: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(HOUR_H as u32);
fn hour_h() -> f32 {
    HOUR_H_NOW.load(std::sync::atomic::Ordering::Relaxed) as f32
}
/// The calendar's pane of its month and agenda, beside the grid.
/// The rail of the app's places, down the window's leading edge.
const STRIP_W: f32 = 56.;
/// Width of the left-hand hour-label gutter.
const GUTTER_W: f32 = 56.0;

/// Where a message lives: in the transcript, or among a thread's replies
/// in the thread panel. The hover bar, its menu and their actions work on
/// either.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) enum MsgLoc {
    /// The message at this index of the current pane's transcript (a
    /// thread's replies are the thread pane's transcript).
    Feed(usize),
}

impl MsgLoc {
    /// A short stable string for element ids.
    fn key(&self) -> String {
        match self {
            MsgLoc::Feed(ix) => format!("f{ix}"),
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
    phase: JumpPhase,
}

/// Where a jump to a message has got to.
#[derive(Clone, Copy, PartialEq, Eq)]
enum JumpPhase {
    /// Waiting for the message to be loaded.
    Seek,
    /// Cut to the message at the top of the view, so that this frame lays
    /// out and measures it and the screen below; the next frame steps a
    /// screen away and glides back onto it, from below when the message
    /// was above the view (`from_below`), from above when it was below.
    Cut { from_below: bool },
    /// Frames left in which the message is checked to be in view, a glide
    /// under way steered onto it, and a shortfall glided away.
    Settle(u8),
}

/// Frames a jumped-to message is held in view after the first scroll.
const JUMP_SETTLE_FRAMES: u8 = 12;
/// Room left above a jumped-to message when the view glides to it.
const JUMP_CONTEXT: Pixels = px(48.);

/// How long a jumped-to message stays highlighted.
const FLASH: Duration = Duration::from_millis(1600);

/// The open chat's call that has started and not ended.
struct LiveMeeting {
    call_id: String,
    /// The "call started" event's time.
    started_ms: i64,
    conversation_url: Option<String>,
}

/// "24 min", "1 h 2 min", "45 sec": as a running call's time is written.
fn short_duration(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    if h > 0 {
        format!("{h} h {m} min")
    } else if m > 0 {
        // To the minute, as an hour's is: a meeting's length isn't timed
        // to the second.
        format!("{} min", m + u64::from(s >= 30))
    } else {
        format!("{s} sec")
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
        // The official client's busy red, not the palette's: a theme's
        // danger or accent can be the unread badge's hue. On a dark
        // ground it is the truer red the official client has there
        // (#D13438, read off its window on 2026-11-30; #C4314B on a
        // light one), which stands further from the out-of-office mark.
        Some("Busy") | Some("DoNotDisturb") if t.is_dark => gpui::rgb(0xD13438).into(),
        Some("Busy") | Some("DoNotDisturb") => hsla(0.972, 0.6, 0.48, 1.),
        Some("BeRightBack") | Some("Away") => hsla(0.12, 0.9, 0.5, 1.),
        // The official client's out-of-office purple: #D161C4 on a dark
        // ground (read off its window the same day), #B4009E on a light.
        Some("OutOfOffice") if t.is_dark => gpui::rgb(0xD161C4).into(),
        Some("OutOfOffice") => hsla(0.84, 1.0, 0.353, 1.),
        _ => t.text_ghost,
    }
}

/// The presence mark for an availability, `across` wide: a dot of its
/// colour, and for out of office the official client's ring, what is
/// under it showing through, with its arrow where there is room for one.
/// (As a dot it was told from busy by its hue alone.)
pub(super) fn presence_dot(availability: Option<&str>, across: f32, t: &Theme) -> gpui::Div {
    let color = presence_color(availability, t);
    let dot = div().flex_none().size(px(across)).rounded_full();
    if availability != Some("OutOfOffice") {
        return dot.bg(color);
    }
    dot.border_2()
        .border_color(color)
        .flex()
        .items_center()
        .justify_center()
        .when(across >= 11., |d| d.child(icon("arrow-left", across - 5., color)))
}

/// [`presence_dot`] on a disc of the `ground` it sits on, two pixels of
/// it showing around the dot: the mark at an avatar's corner. `across` is
/// the disc's width.
pub(super) fn presence_badge(availability: Option<&str>, across: f32, ground: Hsla, t: &Theme) -> gpui::Div {
    div()
        .size(px(across))
        .rounded_full()
        .bg(ground)
        .flex()
        .items_center()
        .justify_center()
        .child(presence_dot(availability, across - 4., t))
}

/// A uniform list's scrolling as a `ScrollTarget`: the plain handle it
/// keeps underneath.
fn uniform_target(handle: &gpui::UniformListScrollHandle) -> ScrollTarget {
    ScrollTarget::from(&handle.0.borrow().base_handle)
}

pub(super) fn availability_label(availability: Option<&str>) -> &'static str {
    match availability {
        Some("Available") => "Available",
        Some("Busy") => "Busy",
        Some("DoNotDisturb") => "Do not disturb",
        Some("BeRightBack") => "Be right back",
        Some("Away") => "Away",
        Some("Offline") => "Offline",
        Some("OutOfOffice") => "Out of office",
        _ => "Unknown",
    }
}

/// An image as it goes out: `(bytes, file name, dimensions)`.
type OutgoingImage = (Vec<u8>, String, Option<(f32, f32)>);

/// A message going out, whole: what [`AppRoot::send_payload`] sends, and
/// what the toast's Retry resends when it failed.
#[derive(Clone)]
struct Outgoing {
    conv_id: String,
    html: String,
    images: Vec<OutgoingImage>,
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

/// What a conversation's draft holds besides its text (see
/// `AppRoot::stash_staged`).
#[derive(Default)]
struct StagedDraft {
    images: Vec<PendingImage>,
    files: Vec<PendingFile>,
    mentions: Vec<crate::util::Mention>,
}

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
    /// A spreadsheet: its sheets' cells, for the card's grid and the viewer.
    Sheet(Arc<crate::sheet::Workbook>),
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
        const SHEET: &[&str] = &["xlsx", "xlsm", "xlsb", "xls", "ods"];
        if TEXT.contains(&ext) {
            Some(PreviewKind::Text)
        } else if IMAGE.contains(&ext) {
            Some(PreviewKind::Image)
        } else if VIDEO.contains(&ext) {
            Some(PreviewKind::Video)
        } else if SHEET.contains(&ext) {
            Some(PreviewKind::Sheet)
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
    Sheet,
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

/// A spreadsheet open over the chat: its sheets, the one showing.
#[derive(Clone)]
struct SheetViewer {
    title: String,
    ext: String,
    url: String,
    workbook: Arc<crate::sheet::Workbook>,
    sheet_ix: usize,
}

/// Any other file staged to send: it goes to OneDrive, then into the
/// message as a file card.
struct PendingFile {
    bytes: Vec<u8>,
    name: String,
    anon_name: String,
    anonymise: bool,
}

/// A picture the message being edited already had: the tag it goes back
/// out as, and what the box shows for it.
struct KeptPicture {
    tag: String,
    preview: Option<Arc<gpui::Image>>,
    dims: Option<(f32, f32)>,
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
    /// A chat's row, a channel's or a team's: each has its own rows.
    target: MenuTarget,
    unread: bool,
    /// The section (folder) the chat is filed under, if any.
    section: Option<String>,
    /// The submenu out, if one is.
    open: Option<SubMenu>,
    muted: bool,
    pos: gpui::Point<Pixels>,
}

/// What a composed reply quotes, for the chip over the composer and the
/// blockquote the message is sent with.
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
struct ReplyTo {
    id: String,
    author: String,
    mri: String,
    preview: String,
}

pub struct AppRoot {
    /// Unsent composer text by conversation: a draft stays with its chat
    /// across switches and restarts (`drafts.json`).
    drafts: HashMap<String, String>,
    /// What this instance changed in the drafts since they were last
    /// written: the text kept for a conversation, or `None` for one dropped.
    draft_changes: HashMap<String, Option<String>>,
    /// The message a conversation's draft answers, where it is a reply:
    /// part of the draft, so kept with it across switches and restarts
    /// (`draft_replies.json`), its changes written as the drafts' are.
    draft_replies: HashMap<String, ReplyTo>,
    reply_changes: HashMap<String, Option<ReplyTo>>,
    /// The rest of a conversation's draft, kept in memory while another
    /// chat is open: its staged pictures and files, and the people picked
    /// into its text.
    staged_drafts: HashMap<String, StagedDraft>,
    /// The chat panes (see `pane.rs`): the main window's, the meeting's and the thread's.
    panes: [ChatPane; 4],
    /// The pane the chat code acts on (`chat!`), set at every way in.
    pane: Pane,
    /// The thread panel's edge being dragged: where the press was and the
    /// width then. The window's, not a pane's: the handle straddles the
    /// panel's edge, so the press and the drag can land in either pane.
    /// A panel edge being dragged (see `resize.rs`).
    panel_resize: Option<resize::PanelResize>,
    /// The pane that opened the layers not bound to one (the profile card,
    /// the GIF picker, the lightbox, the image menu): they draw in its window.
    overlays_pane: Pane,
    client: Arc<TeamsClient>,
    rt: tokio::runtime::Handle,
    my_id: String,
    my_name: String,
    /// The signed-in directory, for the links the app makes.
    tenant_id: String,
    pub(super) focus_handle: FocusHandle,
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
    /// The week's all-day band shows every lane, not just the first six.
    cal_allday_expanded: bool,
    /// The working week from Outlook's settings, for the time grid to
    /// hatch the hours outside it; asked for once, with the first load.
    cal_work: Option<crate::api::models::WorkingHours>,
    cal_work_asked: bool,
    cal_anchor: chrono::NaiveDate,
    /// A gesture on the time grid: blocking out a window, or stretching
    /// one of our events by an edge.
    cal_drag: Option<calendar::CalDrag>,
    /// Where the pointer last was during a calendar gesture, and whether
    /// Alt was held (the finer step): for scrolling the grid at its edges.
    cal_drag_pointer: Option<(gpui::Point<Pixels>, bool)>,
    /// A drag just moved an event: the release's click must not open it.
    cal_just_dragged: bool,
    /// The right-click menu on one of our events, and where it opened.
    event_menu: Option<(EventVm, gpui::Point<Pixels>)>,
    /// A right-clicked link's menu: the link and where it was clicked.
    link_menu: Option<(String, gpui::Point<Pixels>)>,
    /// The chats found with a call running when their newest messages
    /// were last fetched (the open chat's is read from its transcript).
    live_chats: std::collections::HashSet<String>,
    /// The link the pointer is over in a transcript, and whose: its whole
    /// address is shown by it, at this point from the transcript's corner.
    hovered_link: Option<(Pane, String, gpui::Point<Pixels>)>,
    /// The newest message id known per conversation, from pushes and
    /// polls: a poll that finds a newer one found a message the push
    /// channel missed (see `notify_missed`).
    newest_seen: HashMap<String, i64>,
    /// Each channel's notification settings as last fetched, with when:
    /// a channel post is only announced as they say (see `maybe_notify`).
    channel_notify: HashMap<String, (std::time::Instant, crate::api::models::ChannelNotifySettings)>,
    channel_notify_pending: HashSet<String>,
    /// Where each day column was painted, to turn a pointer into a time.
    cal_col_zones: Vec<Zone>,
    /// The month the sidebar's mini calendar shows when it isn't the one
    /// the grid is on.
    cal_mini_month: Option<chrono::NaiveDate>,
    expanded: HashMap<String, bool>,
    /// Resolved display names, keyed by user object id (cached to avoid title
    /// flicker across sidebar rebuilds, and to name group chats by members).
    names: HashMap<String, String>,
    /// Everyone the directory has answered for, by object id (people from
    /// other organisations by the federated lookup): what heads their
    /// profile card.
    directory: HashMap<String, crate::api::models::Profile>,
    /// Fetched profile pictures, keyed by user object id.
    avatars: Arc<HashMap<String, Arc<gpui::Image>>>,
    avatars_requested: std::collections::HashSet<String>,
    /// Fetched inline message images, keyed by AMS object id.
    msg_images: HashMap<String, Arc<gpui::Image>>,
    msg_images_requested: std::collections::HashSet<String>,
    /// The loaded pictures that read as a page (a screenshot, a table),
    /// each with its ground's colour: shown as wide as the column has, a
    /// short one on a margin of its own ground (`media::page_ground`).
    msg_image_pages: HashMap<String, [u8; 3]>,
    /// Full-resolution renditions, fetched when an image is expanded.
    msg_images_full: HashMap<String, Arc<gpui::Image>>,
    msg_image_full_dims: HashMap<String, (f32, f32)>,
    msg_images_full_requested: std::collections::HashSet<String>,
    /// Bundled Microsoft/Teams reaction emoji images, keyed by reaction key.
    reaction_images: HashMap<String, Arc<gpui::Image>>,
    /// Animated standalone-emoji images (CDN sprite strips transcoded to GIF),
    /// keyed by emoticon key.
    emoji_anim: HashMap<String, Arc<gpui::Image>>,
    /// Teams' emoji artwork for the composers (see `rich_composer::EmojiArt`).
    emoji_art: std::rc::Rc<std::cell::RefCell<rich_composer::EmojiArt>>,
    emoji_anim_requested: std::collections::HashSet<String>,
    /// The still emoji pictures (their addresses) whose animation has been
    /// asked for, for the text renderer to draw in their place.
    inline_emoji_requested: std::collections::HashSet<String>,
    /// Flattened, cached rows for the virtualized sidebar (rebuilt each render).

    /// Sidebar sync token from the last `/updates`; polls send it back for a
    /// delta instead of cold-booting the whole list every time.
    updates_sync_token: Option<String>,
    /// When the last cold-boot `/updates` ran (a periodic full resync guards
    /// against a drifted delta chain).
    updates_cold_at: Option<std::time::Instant>,
    /// Object ids we've already asked the profile service about, resolved or
    /// not, so ids it never returns aren't re-requested on every poll.
    names_attempted: std::collections::HashSet<String>,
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
    /// `TEAMS_DEBUG_FRAMES`: (window start, renders in it, ms spent in
    /// `render()` building the element tree).
    frame_counter: Option<(std::time::Instant, u32, f32)>,
    /// Streamer mode: how to smudge mentions in message bodies (needs the
    /// window, so it's refreshed at the top of each render).
    body_smudge: Option<super::streamer::SmudgeStyle>,
    /// Whether the window's accessibility tree is being read (a screen
    /// reader, an agent driving the desktop): what is worked out only for
    /// it, a message's name from its words, is skipped while it is not.
    /// From the window, so refreshed at the top of each render.
    a11y_on: bool,
    /// Streamer mode: every person's name we know of, longest first, for
    /// finding names in plain text (quoted replies flatten mentions to text).
    known_names: Vec<String>,
    /// Last known "read up to" per conversation, persisted, so "Seen" shows
    /// on the first frame of an opened chat instead of popping in after the
    /// fetch (the web client keeps these in its local store too).
    read_until_by_conv: HashMap<String, i64>,

    sidebar_scroll: VirtualListScrollHandle,
    /// The Ctrl+K palette's results column, for keeping the highlighted
    /// row in view as the arrow keys move it.
    search_scroll: ScrollHandle,
    /// The text viewer's and the emoji picker's lists: eased wheel
    /// scrolling, a scrollbar and middle-click autoscroll like the rest.
    viewer_scroll: gpui::UniformListScrollHandle,
    /// The spreadsheet viewer's sideways scroll.
    sheet_scroll: gpui::ScrollHandle,
    /// Its row-number gutter, kept in step with the rows.
    sheet_gutter_scroll: gpui::UniformListScrollHandle,
    viewer_smooth: SmoothScroll,
    viewer_bar: std::rc::Rc<ScrollbarState>,
    emoji_scroll: gpui::UniformListScrollHandle,
    emoji_smooth: SmoothScroll,
    emoji_bar: std::rc::Rc<ScrollbarState>,
    /// The sidebar, a cached child view fed by [`AppRoot::sidebar_data`].
    sidebar: Entity<SidebarView>,
    /// The sidebar list offset as of the last render, to refresh the view
    /// when a wheel animation or autoscroll moves it.
    sidebar_offset_seen: Pixels,
    /// A conversation whose sidebar row is to be brought into view once
    /// it is listed (opened before the list had it: a channel at startup).
    sidebar_reveal_pending: Option<String>,
    /// The part of the sidebar's list shown (Chats or Teams).
    pub(super) sidebar_space: crate::ui::sidebar::SidebarSpace,
    cal_scroll: ScrollHandle,
    pub(super) settings_bar: std::rc::Rc<ScrollbarState>,
    sidebar_smooth: SmoothScroll,
    cal_smooth: SmoothScroll,
    pub(super) settings_smooth: SmoothScroll,
    search: Entity<InputState>,
    /// The sidebar's own search field: it filters the chat list in place.
    sidebar_search: Entity<InputState>,
    sidebar_filter: String,
    /// The match the keyboard is on while filtering.
    sidebar_filter_ix: usize,
    /// Empty the sidebar field on the next frame (a match was opened).
    sidebar_filter_clear_pending: bool,
    /// The reaction picker's search box and what's typed in it.
    emoji_search: Entity<InputState>,
    /// The name field of the new custom emoji dialog.
    custom_emoji_name: Entity<InputState>,
    /// A custom emoji being made, while its dialog is up.
    pub(in crate::ui) new_custom_emoji: Option<reactions::NewCustomEmoji>,
    /// The GIF picker: where it is open, its search, and what it found.
    gif_picker: Option<gpui::Point<Pixels>>,
    gif_search: Entity<InputState>,
    gif_query: String,
    gifs: Vec<crate::api::models::Gif>,
    gif_focus_pending: bool,
    gif_scroll: gpui::UniformListScrollHandle,
    gif_smooth: SmoothScroll,
    gif_bar: std::rc::Rc<ScrollbarState>,
    /// Which search is current, so a slow older answer is dropped.
    gif_search_seq: u64,
    emoji_query: String,
    emoji_focus_pending: bool,
    /// The Fluent emoji catalog (the official picker's categories, in
    /// order) and the tenant's custom emoji: cached, refreshed at startup.
    emoji_catalog: Vec<EmojiCategory>,
    custom_emoji: Vec<Emoticon>,
    /// A catalog key's Unicode, drawn until its artwork arrives.
    emoji_unicode: HashMap<String, String>,
    search_query: String,
    search_open: bool,
    /// The palette row the keyboard is on.
    search_ix: usize,
    /// What the search overlay is for: everything, or starting a chat
    /// (people only).
    search_mode: SearchMode,
    /// Focus the overlay's input on the next frame (opening code has no
    /// window in hand).
    search_focus_pending: bool,
    /// The palette's field is emptied at the next render (closing has no
    /// window to do it with), so it reopens blank.
    search_clear_pending: bool,
    /// A recording's recap open over the chat: the video and its
    /// transcript side by side, as the official client's Recap tab.
    recap: Option<RecapView>,
    /// The Recordings view (calls recorded on this computer).
    recorded: recorded::Recorded,
    /// The recap's transcript search box.
    recap_search: Entity<InputState>,
    /// Downloads under way: their toast stays up until they end.
    downloads_active: usize,
    /// Transcripts already fetched, by the recording's Play link.
    transcripts: HashMap<String, Vec<crate::util::VttCue>>,
    /// The forward dialog, while it is open, and its To field (its message
    /// box is `Pane::Forward`'s composer).
    forward: Option<forward::Forward>,
    forward_to_input: Entity<InputState>,
    /// When a visible (non-silent) load of the chat list or of the open
    /// conversation began; the header and sidebar show a quiet glyph once
    /// it has run for a moment.
    loading_chats_since: Option<std::time::Instant>,
    /// How many refreshes of the chat list have failed running.
    chat_list_failures: u8,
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
    /// A reminder card's Snooze menu: the meeting's event id, and where.
    snooze_menu: Option<(String, gpui::Point<Pixels>)>,
    /// The conversation folder tree (pinning, custom folders, the system
    /// "MutedChats" folder), with the version writes must echo.
    folders_state: Option<crate::api::models::FoldersResponse>,
    /// The service's `conversationFolderOrder` from the last full `/updates`:
    /// every folder, system ones included, in sidebar order. Echoed, with the
    /// user's sections permuted, when they are dragged.
    folder_order: Vec<String>,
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
    /// The group being renamed, and its dialog's field.
    rename_dialog: Option<String>,
    /// Adding someone to a group: the chat and the person, awaiting the
    /// history choice and the go-ahead.
    add_member_dialog: Option<(String, Person)>,
    /// The newest message id each chat was marked read up to from here,
    /// so a sidebar delta the service made before that mark landed cannot
    /// put the chat's badge back.
    read_marked: HashMap<String, i64>,
    rename_input: Entity<InputState>,
    /// The New meeting page: its draft (open while `Some`), its fields,
    /// the people suggested for the attendee field, and whether the
    /// meeting is on its way.
    new_event: Option<new_event::NewEventDraft>,
    new_event_focus_pending: bool,
    new_event_sending: bool,
    event_title_input: Entity<InputState>,
    event_attendee_input: Entity<InputState>,
    event_optional_input: Entity<InputState>,
    event_location_input: Entity<InputState>,
    event_body_input: Entity<TextareaState>,
    attendee_results: Vec<Person>,
    /// Which field the suggestions are for.
    attendee_results_for_optional: bool,
    attendee_seq: u64,
    schedule_seq: u64,
    /// Where the attendee fields were painted: the suggestions hang from them.
    attendee_zone: Zone,
    optional_zone: Zone,
    /// A field to clear or focus next frame (`true` for the optional one).
    attendee_clear_pending: Option<bool>,
    attendee_focus_pending: Option<bool>,
    /// Our address, for free/busy beside the people we invite.
    my_email: Option<String>,
    /// Our Outlook categories, once fetched: name and colour preset.
    event_categories: Option<Vec<(String, String)>>,
    event_preview_scroll: ScrollHandle,
    event_preview_smooth: SmoothScroll,
    event_sched_scroll: ScrollHandle,
    rename_focus_pending: bool,
    new_section_dialog: Option<String>,
    new_section_focus_pending: bool,
    section_name_input: Entity<InputState>,
    /// The official client's most-recently-used reaction keys, newest
    /// first, synced through the `recentReactions` user property.
    recent_reactions: Vec<String>,
    /// What shared files' cards show of them, by file url.
    file_previews: HashMap<String, FilePreview>,
    /// Link preview pictures by picture URL; `None` while loading or when
    /// the fetch failed (the card then goes without).
    link_thumbs: HashMap<String, Option<Arc<gpui::Image>>>,
    /// A text file open in full over the chat.
    text_viewer: Option<TextViewer>,
    sheet_viewer: Option<SheetViewer>,
    /// A video playing, in its card or over the chat.
    video_player: Option<VideoPlayerView>,
    /// The player's picture as resolved for the frame being drawn.
    player_frame: Option<Arc<gpui::RenderImage>>,
    /// Others' availability by object id (the people in the sidebar and the
    /// open chat), refreshed with ours.
    presence_by_id: HashMap<String, String>,
    /// When each was last active (ISO-8601), where their presence says.
    last_active_by_id: HashMap<String, String>,
    /// The status toast being shown and since when (it dismisses itself).
    status_shown: Option<(String, std::time::Instant)>,
    /// The toast's words just copied with its button, shown as copied for
    /// a moment.
    status_copied: Option<String>,
    /// Our follow state per thread root, from the channels we have loaded.
    thread_follow: HashMap<String, ThreadFollow>,
    /// Threads we follow with replies we haven't read, across channels.
    followed_threads: Vec<FollowedThread>,
    followed_fetched_at: Option<std::time::Instant>,
    /// The settings toggle flipped most recently and when, for its knob's
    /// slide.
    pub(super) toggle_flipped: Option<(&'static str, std::time::Instant)>,
    /// Our trouter endpoint id, which presence is registered under.
    endpoint_id: String,
    /// The realtime connection's commands: the user's activity, which it
    /// reports for the presence endpoint (see `realtime::Command`).
    trouter_commands: Option<tokio::sync::mpsc::UnboundedSender<crate::realtime::Command>>,
    /// The once-a-second repaint for a live meeting's timer is running.
    meeting_tick_running: bool,
    /// Same for the status-message input in the avatar menu.
    pending_prefill_status: Option<String>,
    /// How often each reaction key has been used here; the hover bar shows
    /// the top three. Persisted.
    reaction_usage: HashMap<String, u32>,
    /// Reaction keys whose Fluent artwork has been asked of the CDN.
    reaction_art_requested: HashSet<String>,
    /// Where the sidebar menu's "Move to section" row was painted, for the
    /// submenu to hang off.
    section_row_zone: std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<Pixels>>>>,
    mute_row_zone: std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<Pixels>>>>,
    notify_row_zone: std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<Pixels>>>>,
    /// Calendar event whose full details dialog is open (double-click).
    event_modal: Option<EventVm>,
    /// The event whose RSVP is on its way, while it is.
    event_response_pending: Option<String>,
    /// Calendar event whose flyout is open (single click), and where.
    /// The calendar's sheet of keys and gestures is open (`?`).
    cal_help: bool,
    /// The event menu's Delete was pressed once: the next press deletes.
    event_delete_armed: bool,
    /// Messages still on their way out, by the conversation they were
    /// sent in, while that conversation is not the one shown: put back in
    /// its transcript when it is opened again.
    pending_by_conv: HashMap<String, Vec<MessageVm>>,
    /// The placeholders of sends still under way (their uploads may take
    /// minutes): never settled as answered until the send returns.
    sends_in_flight: HashSet<String>,
    /// The event Delete was pressed on once, and the toast that asked for
    /// the second press: while it is still shown, that press deletes.
    cal_delete_asked: Option<(String, String)>,
    /// The calendar's field for going to a date or finding a meeting.
    cal_find: bool,
    cal_find_input: Entity<InputState>,
    cal_find_focus_pending: bool,
    /// The find field's search of the whole calendar: counted so only the
    /// latest answer is kept, and the answer (the words asked, and the
    /// meetings found or that it failed).
    cal_find_seq: u64,
    cal_find_remote: Option<(String, Option<Vec<EventVm>>)>,
    /// The series whose occurrences the find field lists out (its key).
    cal_find_open: Option<String>,
    /// An event written in the find field, to open as a small sheet at
    /// the next frame (which has the window its fields need).
    cal_quick_pending: Option<(String, chrono::NaiveDateTime, chrono::NaiveDateTime)>,
    /// The event the keyboard is on in the calendar: the arrows walk from
    /// it, Enter opens it, and its card is ringed.
    cal_focus: Option<String>,
    /// The last move or resize, to take back (Ctrl+Z, or the toast's
    /// Undo), and the last one taken back, to do again.
    cal_undo: Option<calendar::CalChange>,
    cal_redo: Option<calendar::CalChange>,
    /// The window's height, for what a month's cell has room for.
    window_h: f32,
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
    /// Each range's events as last fetched, drawn at once when the grid
    /// comes back to it (see `load_calendar`).
    cal_cache: HashMap<(chrono::NaiveDate, chrono::NaiveDate), calendar::CalRange>,
    /// The range whose events the grid holds.
    cal_shown: Option<(chrono::NaiveDate, chrono::NaiveDate)>,
    cal_load_gen: u32,
    /// Whether our window is the active one (no notification for the open
    /// chat while it is).
    window_active: bool,
    /// Whether the meeting's own window, when there is one, has focus.
    call_window_active: bool,
    /// How long the session has gone without input, when the desktop
    /// answers (`idle::session_idle`); the activity report follows it.
    machine_idle: Option<Duration>,
    /// The last activity state the connection was told, so a change is
    /// reported the moment it is seen and a steady state only on the
    /// five-minute heartbeat.
    activity_reported: Option<bool>,
    /// The activity feed, newest first.
    activity: Vec<ActivityVm>,
    loading_activity: bool,
    /// Which of the Activity view's tabs shows: the feed, or the unread
    /// chats the bell's dot also counts.
    /// The mentions feed's rows (one per mention of me, with its own read
    /// mark) by the mentioning message, `(conversation, message id)`.
    mention_rows: HashMap<(String, String), MentionRow>,
    /// The feed's list: eased wheel scrolling, a scrollbar and
    /// middle-click autoscroll like the other long lists.
    activity_scroll: VirtualListScrollHandle,
    /// The feed row picked in the Activity view (its id): what it is about
    /// shows beside the list.
    activity_peek: Option<String>,
    /// The fills a mention's name sits on (yours, anyone else's), as hex
    /// for the message renderer; set with the theme.
    /// The runs of reactions opened into their rows (each by its first
    /// row's id).
    activity_runs_open: std::collections::HashSet<String>,
    /// The message the picked row is about, marked in the conversation
    /// beside the feed.
    activity_peek_msg: Option<String>,
    /// A conversation is being opened beside the Activity feed.
    peeking: bool,
    activity_smooth: SmoothScroll,
    activity_bar: std::rc::Rc<ScrollbarState>,
    /// The event dialog's two scrolling regions (the invitation's body and
    /// the tracking column) and their scrollbars.
    event_body_scroll: ScrollHandle,
    event_body_bar: std::rc::Rc<ScrollbarState>,
    event_body_smooth: SmoothScroll,
    event_tracking_scroll: ScrollHandle,
    /// The open event's attendee list is shown under its summary line.
    event_tracking_open: bool,
    event_tracking_bar: std::rc::Rc<ScrollbarState>,
    event_tracking_smooth: SmoothScroll,
    /// The unread count last put on the launcher icon.
    badge_shown: Option<u64>,
    /// The profile card over a hovered avatar, and the hover that opens it.
    profile_card: Option<ProfileCardState>,
    /// Whose out-of-office reply the card shows in full (their address).
    reply_open: Option<String>,
    /// The organization view opened from a card.
    org_modal: Option<org::OrgModalState>,
    /// The camera-background setup dialog (weights to fetch), when open.
    matting_setup: Option<backgrounds::MattingSetup>,
    /// Why the picture last offered as a camera background was not taken.
    pub(in crate::ui) background_refused: Option<String>,
    /// The next click on a camera preview names something to keep with
    /// the caller (see `keep.rs`).
    pub(in crate::ui) keep_picking: bool,
    /// The picker's pictures, and the thing in it under the pointer.
    keep_view: Option<keep::KeepView>,
    keep_hover: Option<usize>,
    /// The view holds keyboard focus while open, so Escape reaches the
    /// root instead of a text field beneath it.
    org_focus: FocusHandle,
    org_focus_pending: bool,
    /// An address just copied from a card, while its button shows a check.
    copied_email: Option<String>,
    profile_hover: HoverIntent,
    /// The avatar under the pointer: who, their name, and where.
    profile_pending: Option<(String, String, gpui::Point<Pixels>)>,
    /// Cards and org charts fetched this session, by object id, and when
    /// each card was.
    people_cards: HashMap<String, crate::api::PeopleCard>,
    people_cards_at: HashMap<String, std::time::Instant>,
    org_charts: HashMap<String, crate::api::OrgChart>,
    people_loading: HashSet<String>,
    /// Who is composing, per conversation, from typing pushes.
    typing_by_conv: HashMap<String, Vec<typing::Typist>>,
    /// The loop that keeps the typing tab's dots moving is running
    /// (`keep_typing_dots_moving`).
    typing_dots_moving: bool,
    /// The decoded notification sound, once fetched.
    notify_sound: Option<Arc<crate::notify::Sound>>,
    /// Teams' call sounds by name (see `notify::CALL_SOUNDS`), once fetched.
    call_sounds: HashMap<&'static str, Arc<crate::notify::Sound>>,
    /// The call is a meeting rather than a direct call: it gets the
    /// meeting sounds.
    call_is_meeting: bool,
    /// The day's meeting reminders from Exchange, when fetched, and the
    /// ones already raised.
    reminders: Vec<crate::api::client::GraphReminder>,
    reminders_loaded_at: Option<std::time::Instant>,
    reminders_fired: HashSet<String>,
    /// The meetings the sidebar's stack is reminding about, and the ones
    /// dismissed (not raised again for this run).
    meeting_alerts: Vec<reminders::MeetingAlert>,
    meeting_alerts_dismissed: HashSet<String>,
    /// Our main window, to bring it forward from a notification click.
    window_handle: gpui::AnyWindowHandle,
    /// AMS object id of the message image expanded in the lightbox overlay.
    lightbox: Option<String>,
    /// Lightbox zoom factor: 1.0 = fit-to-window, up to 8x.
    lightbox_view: super::zoom::ZoomPan,
    /// The shared screen on the stage, zoomed and panned by the viewer.
    share_view: super::zoom::ZoomPan,
    /// The stage's painted bounds, which the zoom is about.
    share_zone: Zone,
    /// Display-time of the last cached message per conversation, plus which
    /// conversations we've already checked on disk (for cache prefetching).
    cache_last_time: HashMap<String, String>,
    cache_checked: std::collections::HashSet<String>,
    /// Chats whose empty preview was filled from history, by the last
    /// message the row named at the time: a new one asks again.
    preview_backfilled: HashMap<String, Option<String>>,
    /// Intrinsic pixel dimensions of fetched message images, keyed by object
    /// id (used to size the lightbox precisely for zooming).
    msg_image_dims: HashMap<String, (f32, f32)>,
    people_results: Vec<Person>,
    /// Replies still to come for the palette's current query (people and
    /// messages are asked separately), for its spinner.
    search_in_flight: u8,
    /// The people picked so far for a new group (`SearchMode::NewGroup`).
    group_draft: Vec<Person>,
    /// The push channel's callback root, once registered, and the people
    /// whose presence is subscribed to over it (see `refresh_presence`).
    trouter_surl: Option<String>,
    presence_subscribed: HashSet<String>,
    /// Each channel's roster (by channel id), for an @ in it or its
    /// threads; fetched when the channel opens.
    channel_members: HashMap<String, Vec<Person>>,
    channel_members_loading: HashSet<String>,
    message_hits: Vec<MessageHit>,
    recent_shown: usize,
    sidebar_collapsed: bool,
    /// Live sidebar slide, if the panel is animating open or closed.
    sidebar_slide: Option<WidthTween>,
    /// The width beside the sidebar on the last frame, where the chat and
    /// its thread panel go (0 before the first).
    pub(in crate::ui) chat_area_w: f32,
    sidebar_rendered_width: f32,
    /// Set on titlebar mouse-down; the window move starts on the next
    /// mouse-move, so an in-place double-click still delivers click events.
    pub(super) titlebar_move_armed: bool,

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
    /// The camera preview in the camera menu: a look at yourself before the
    /// camera goes on, or what the call is sending.
    call_video_panel: Option<calls::VideoPanel>,
    /// The camera chevron's menu (preview, background) is open.
    call_camera_menu: bool,
    /// The reactions picker over its button, and the reaction just sent,
    /// floated over the stage for a moment.
    call_reactions_open: bool,
    call_reaction_sent: Option<(String, std::time::Instant)>,
    /// The call reactions' animations by `name@strip`; `None` while one loads.
    call_reaction_anims: HashMap<String, Option<Arc<gpui::RenderImage>>>,
    /// User preferences (theme, meeting window).
    pub(super) prefs: Prefs,
    /// The settings page, when it's showing instead of the app.
    pub(super) settings_page: Option<SettingsPage>,
    pub(super) settings_search: Entity<InputState>,
    /// The draft feed's address and token, as Settings has them typed.
    pub(super) draft_feed_url_input: Entity<InputState>,
    pub(super) draft_feed_token_input: Entity<InputState>,
    /// The note for a draft's writer, over the box of the chat it was
    /// sent or dismissed in (`suggested_note.rs`).
    pub(super) suggested_note_input: Entity<InputState>,
    /// Settings > Appearance > Interface, Motion and Typography controls.
    pub(super) contrast_slider: Entity<SliderState>,
    pub(super) glass_slider: Entity<SliderState>,
    pub(super) motion_slider: Entity<SliderState>,
    pub(super) ui_font_select: Entity<SelectState<Vec<SharedString>>>,
    pub(super) mono_font_select: Entity<SelectState<Vec<SharedString>>>,
    /// The preferred microphone and speaker pickers, over the devices
    /// listed when settings last opened (`device_choices`: the system
    /// default first, then each device, then a preferred one that is away).
    pub(super) mic_select: Entity<SelectState<Vec<SharedString>>>,
    pub(super) speaker_select: Entity<SelectState<Vec<SharedString>>>,
    pub(super) mic_choices: Vec<AudioDevice>,
    pub(super) speaker_choices: Vec<AudioDevice>,
    /// The preferred camera's picker and what it lists (names: the first
    /// camera, then each, then a preferred one that is away).
    pub(super) camera_select: Entity<SelectState<Vec<SharedString>>>,
    pub(super) camera_choices: Vec<String>,
    /// Whether the pickers list the devices of this opening of settings.
    pub(super) settings_devices_fresh: bool,
    /// Settings' camera preview, while it is on (Calls page, no call).
    pub(super) settings_camera: Option<crate::call::media::CameraPreview>,
    /// Settings' test of the microphone and speaker while it runs, and how
    /// the last one ended.
    pub(super) mic_test: Option<crate::call::media::MicTest>,
    pub(super) mic_test_ended: Option<crate::call::media::MicTestPhase>,
    /// The Add theme dialog: open, its Open VSX search, what it is doing.
    pub(super) add_theme_open: bool,
    pub(super) theme_search_input: Entity<InputState>,
    pub(super) theme_search: crate::ui::settings::ThemeSearch,
    pub(super) theme_installing: Option<String>,
    pub(super) theme_importing: bool,
    /// What the dialog last said: a success or a failure.
    pub(super) theme_message: Option<Result<String, String>>,
    /// Themes an Open VSX install produced, kept for the next frame (which has the window).
    pub(super) theme_install_pending: Option<Vec<crate::theme::ImportedTheme>>,
    pub(super) settings_scroll: ScrollHandle,
    /// The shortcut being changed in Settings, Keybindings.
    pub(super) key_edit: Option<crate::ui::settings::KeyEdit>,
    /// What has the keyboard while a shortcut is recorded.
    pub(super) key_capture: FocusHandle,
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
    /// Frames replaced in `video_images`, to take out of the windows'
    /// texture atlases at the next render: gpui keeps every image it has
    /// drawn until told to drop it, so a call's frames otherwise pile up
    /// on the GPU (13 MiB a second for a played recording's share).
    retired_images: Vec<Arc<gpui::RenderImage>>,
    /// When media came up, for the call timer.
    call_connected_at: Option<std::time::Instant>,
    /// The meeting chat beside the call: whether its panel is open, its
    /// messages, how many arrived while it was closed, and its box.
    call_chat_open: bool,
    /// The participants pane, in the chat's place beside the stage.
    call_people_open: bool,
    /// The meeting's notes, in the same place; what was read and whether
    /// the panel's refresh loop is running.
    call_notes_open: bool,
    call_notes: Option<call_notes::CallNotes>,
    /// The 1:1 conversation of a direct call; a meeting's thread comes from
    /// the call itself (see `call_chat_conv`).
    call_chat_direct: Option<String>,
    call_chat_unseen: usize,
    /// Meeting title shown in the call surface (from the link).
    call_title: String,
    /// Pre-join screen (devices, mute) shown before actually joining.
    prejoin: Option<PreJoin>,
    /// A call placed to us, ringing until answered or declined.
    incoming: Option<calls::IncomingRing>,
    /// The MCP server's sign-in store, while it serves: the agents let in.
    /// The MCP server, while it runs (Settings > Agents turns it off).
    mcp: Option<crate::mcp::McpServer>,
    /// A Teams link from outside the app, waiting for the sidebar to load.
    pending_link: Option<teams_model::link::TeamsLink>,
    /// The messages set aside from a composer (`stash.rs`), its list
    /// while that is open, and a count that keeps its entries' ids apart.
    stash: teams_model::stash::Stash,
    stash_menu: Option<stash::StashMenu>,
    stash_serial: u64,
    /// The draft feed and what it suggests (`suggested.rs`).
    pub(in crate::ui) suggested: suggested::Suggested,
    /// Agents asking to be let in, the front one on a card.
    mcp_approvals: std::collections::VecDeque<crate::mcp::ApprovalRequest>,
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
    /// The camera's background effect (not a device, but picked the same way).
    Background,
}

/// TEAMS_DEBUG_MESSAGES=<file>: a test copy shows that file's messages (a
/// JSON list, as a conversation's cache holds them) in whatever chat is
/// opened, and fetches none: every kind of message on one screen, for a
/// look at how each is drawn.
pub(super) fn debug_messages() -> Option<Vec<MessageVm>> {
    if crate::store::persists() {
        return None;
    }
    let path = std::env::var_os("TEAMS_DEBUG_MESSAGES")?;
    match std::fs::read(&path).map_err(|e| e.to_string()).and_then(|bytes| serde_json::from_slice(&bytes).map_err(|e| e.to_string())) {
        Ok(messages) => Some(messages),
        Err(e) => {
            log::warn!("TEAMS_DEBUG_MESSAGES: {} could not be read as a list of messages: {e}", std::path::Path::new(&path).display());
            None
        }
    }
}

/// The recordings page's layouts: rows under when they were made, or the
/// cards of their pictures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RecordingsLayout {
    List,
    Grid,
}

/// User preferences, persisted as `prefs.json`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub theme: ThemePreference,
    /// The palette for each appearance, by id (`builtin:<palette>:<mode>`);
    /// `None` is the app's own.
    #[serde(default)]
    pub light_theme: Option<String>,
    #[serde(default)]
    pub dark_theme: Option<String>,
    /// Themes brought in from VS Code, kept with the choices.
    #[serde(default)]
    pub imported_themes: Vec<crate::theme::ImportedTheme>,
    /// Open meetings/calls in their own window instead of over the main one.
    pub meeting_window: bool,
    /// Tell the service what we've read (others then see "Seen"); off means
    /// chats we read here stay unread elsewhere.
    pub read_receipts: bool,
    /// Messages in bubbles, your own on the right, as the official client
    /// sets them; off (the default) every message reads down the one
    /// column under its sender's name, yours under "You".
    pub own_bubbles: bool,
    /// Your teams and their channels listed in the sidebar under your
    /// chats, as the official client lists them; off (the default) each
    /// team is a tile of the strip down the window's edge, the sidebar
    /// listing the picked one's channels.
    pub teams_in_sidebar: bool,
    /// A group's members are listed in a panel beside its messages (the
    /// members button opens and closes it); off, the button opens the
    /// members menu.
    pub members_panel: bool,
    /// The shortcuts given to commands in place of their defaults
    /// (Settings, Keybindings).
    pub keybindings: crate::ui::keymap::Keymap,
    /// The month is open over the agenda in the calendar's pane (folded,
    /// the agenda has the pane).
    pub calendar_month_open: bool,
    /// The agenda pane is open beside the calendar's grid (closed, the
    /// week has the window's width).
    pub calendar_agenda_open: bool,
    /// The height of an hour on the calendar's grid, in pixels.
    pub calendar_hour_h: f32,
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
    /// A desktop notification when a meeting's reminder comes due.
    #[serde(default = "default_true")]
    pub meeting_reminders: bool,
    /// Play Teams' notification sound with them.
    #[serde(default = "default_true")]
    pub notification_sound: bool,
    /// Tell the service this computer is in use even when it has sat idle,
    /// so notifications keep coming here rather than to the phone.
    #[serde(default)]
    pub always_active: bool,
    /// The panels' widths, dragged at their edges: the thread panel, the
    /// sidebar, the panel beside a call (chat, people, notes).
    #[serde(default = "default_thread_w")]
    pub thread_panel_w: f32,
    #[serde(default = "default_sidebar_w")]
    pub sidebar_w: f32,
    #[serde(default = "default_call_panel_w")]
    pub call_panel_w: f32,
    /// Attachments go out under a made-up name (extension kept) unless a
    /// staged one is switched back by its mask button.
    #[serde(default = "default_true")]
    pub anonymise_file_names: bool,
    /// The composer shows markdown styled as it is typed (T3 Code's rich
    /// text composer); off, markers stay literal characters.
    #[serde(default = "default_true")]
    pub composer_rich_text: bool,
    /// Deleting a message asks first (Shift held skips the question).
    #[serde(default = "default_true")]
    pub confirm_delete: bool,
    /// Misspelled words in the composer are underlined, with what they
    /// may have been meant to be on a right-click.
    #[serde(default = "default_true")]
    pub spellcheck: bool,
    /// The app serves MCP to agents on this machine while it runs.
    #[serde(default = "default_true")]
    pub mcp_server: bool,
    /// Calls are recorded to disk (see `call::record`); off by default,
    /// and nobody in the call is told.
    #[serde(default)]
    pub record_calls: bool,
    /// How the recordings page lays the recordings out.
    pub recordings_layout: RecordingsLayout,
    /// The video player's loudness, 0 to 1.
    #[serde(default = "default_volume")]
    pub video_volume: f32,
    /// Settings > Appearance > Interface, as T3 Code has them.
    #[serde(default = "default_contrast")]
    pub contrast: u16,
    #[serde(default = "default_glass_opacity")]
    pub glass_opacity: u16,
    /// How long panels take to slide open or closed, in ms (0: instant).
    #[serde(default = "default_panel_animation_ms")]
    pub panel_animation_ms: u16,
    /// Font families for the interface and for code; `None` is the
    /// system's.
    #[serde(default)]
    pub ui_font: Option<String>,
    #[serde(default)]
    pub mono_font: Option<String>,
    /// What the camera does with the room behind you (none, blur, a picture).
    #[serde(default)]
    pub camera_background: crate::call::background::Background,
    /// The pictures added as camera backgrounds, oldest first: they stay
    /// to be picked again while the background is none, a blur or another
    /// of them (see `backgrounds.rs`).
    #[serde(default)]
    pub camera_pictures: Vec<std::path::PathBuf>,
    /// The one picture a build of 2026-11-24 kept: read into
    /// `camera_pictures`, never written.
    #[serde(default, skip_serializing)]
    camera_picture: Option<std::path::PathBuf>,
    /// The microphone and speaker a call starts on, when they are present
    /// (else the system default); `None` is the system default.
    #[serde(default)]
    pub mic_device: Option<PreferredDevice>,
    /// Channels and teams (`team:<id>`) muted here (see `mutes.rs`): until
    /// when, in unix seconds, or `None` for good.
    #[serde(default)]
    pub mutes: HashMap<String, Option<i64>>,
    /// The notification level set here for a channel or a team (`team:<id>`).
    #[serde(default)]
    pub notify_levels: HashMap<String, NotifyLevel>,
    #[serde(default)]
    pub speaker_device: Option<PreferredDevice>,
    /// The camera a call starts on, by its name, when it is present (else
    /// the first camera); `None` is the first camera.
    #[serde(default)]
    pub camera_device: Option<String>,
}

/// An audio device chosen in settings: its backend id, and its name for
/// showing the choice while the device is away.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreferredDevice {
    pub id: String,
    pub name: String,
}

/// The device pickers' first entry.
pub(in crate::ui) const DEVICE_DEFAULT: &str = "System default";

/// The font pickers' first entry: the system's own.
pub(super) const FONT_DEFAULT: &str = "System default";

fn default_contrast() -> u16 {
    100
}

fn default_glass_opacity() -> u16 {
    80
}

fn default_panel_animation_ms() -> u16 {
    200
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

fn default_sidebar_w() -> f32 {
    super::sidebar::SIDEBAR_W
}

fn default_call_panel_w() -> f32 {
    call_chat::CALL_CHAT_W
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            theme: ThemePreference::System,
            light_theme: None,
            dark_theme: None,
            imported_themes: Vec::new(),
            meeting_window: true,
            read_receipts: true,
            own_bubbles: false,
            teams_in_sidebar: false,
            members_panel: false,
            keybindings: crate::ui::keymap::Keymap::default(),
            calendar_month_open: false,
            calendar_agenda_open: false,
            calendar_hour_h: HOUR_H,
            always_active: false,
            streamer_mode: false,
            anonymise_file_names: true,
            composer_rich_text: true,
            spellcheck: true,
            confirm_delete: true,
            mcp_server: true,
            record_calls: false,
            recordings_layout: RecordingsLayout::List,
            video_volume: 1.0,
            shown_calendars: Vec::new(),
            notifications: true,
            meeting_reminders: true,
            notification_sound: true,
            thread_panel_w: THREAD_PANEL_W,
            sidebar_w: super::sidebar::SIDEBAR_W,
            call_panel_w: call_chat::CALL_CHAT_W,
            contrast: default_contrast(),
            glass_opacity: default_glass_opacity(),
            panel_animation_ms: default_panel_animation_ms(),
            ui_font: None,
            mono_font: None,
            camera_background: Default::default(),
            camera_pictures: Vec::new(),
            camera_picture: None,
            mic_device: None,
            speaker_device: None,
            camera_device: None,
            mutes: HashMap::new(),
            notify_levels: HashMap::new(),
        }
    }
}

impl Prefs {
    /// The palette-shaping settings.
    pub fn look(&self) -> crate::theme::Look {
        crate::theme::Look { contrast: self.contrast, glass_opacity: self.glass_opacity }
    }
}

impl Prefs {
    fn load() -> Self {
        let mut prefs = store::load::<Prefs>("prefs.json").unwrap_or_default();
        // The picture in use, and the one an earlier build kept, are
        // among the pictures to pick from.
        let in_use = match &prefs.camera_background {
            crate::call::background::Background::Image(path) => Some(path.clone()),
            _ => None,
        };
        for path in prefs.camera_picture.take().into_iter().chain(in_use) {
            if !prefs.camera_pictures.contains(&path) {
                prefs.camera_pictures.push(path);
            }
        }
        prefs
    }

    pub(in crate::ui) fn save(&self) {
        store::save("prefs.json", self);
    }
}

/// The window a meeting lives in when [`Prefs::meeting_window`] is on: a thin
/// view that renders the app's pre-join/call surface and repaints with it.
pub struct CallWindow {
    app: Entity<AppRoot>,
}

impl CallWindow {
    fn new(app: Entity<AppRoot>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        cx.observe(&app, |_, _, cx| cx.notify()).detach();
        // This window's focus counts as the user's being here (a message
        // seen in the meeting's chat is not unread, no notification for it).
        cx.observe_window_activation(window, |this, window, cx| {
            let active = window.is_window_active();
            this.app.update(cx, |app, _| {
                app.call_window_active = active;
                app.report_activity(false);
            });
        })
        .detach();
        Self { app }
    }
}

impl AppRoot {
    /// One of our windows has focus: the main one, or the meeting's.
    pub(super) fn any_window_active(&self) -> bool {
        self.window_active || (self.call_window.is_some() && self.call_window_active)
    }
}

impl Render for CallWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let app = self.app.clone();
        let content = app.update(cx, |app, cx| {
            let content = if app.prejoin.is_some() {
                let prejoin = app.render_prejoin(window, cx);
                div().size_full().relative().child(prejoin).when_some(app.matting_setup.clone(), |d, s| d.child(app.render_matting_setup(&s, cx))).into_any_element()
            } else if app.call.is_some() {
                // This window is the meeting pane's.
                app.enter(Pane::Meeting);
                let surface = app.render_call_overlay(window, cx);
                let mut overlays = app.render_chat_overlays(Pane::Meeting, window, cx);
                overlays.extend(app.render_global_overlays(Pane::Meeting, window, cx));
                div()
                    .size_full()
                    .relative()
                    .child(app.pane_scope(Pane::Meeting, cx))
                    .capture_key_down(cx.listener(|this, _: &gpui::KeyDownEvent, _, _| this.enter(Pane::Meeting)))
                    // A picture pasted into the meeting's composer is staged there.
                    .capture_action(cx.listener(|this, _: &gpui_component::input::Paste, window, cx| {
                        if this.paste_into_composer(window, cx) {
                            cx.stop_propagation();
                        }
                    }))
                    // Files dropped on the meeting window go to its chat.
                    .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, window, cx| {
                        this.enter(Pane::Meeting);
                        this.drop_files(paths, window, cx);
                    }))
                    .on_drag_move(cx.listener(|this, _: &gpui::DragMoveEvent<gpui::ExternalPaths>, _, cx| {
                        this.enter(Pane::Meeting);
                        this.light_drop_zone(Pane::Meeting, cx);
                    }))
                    .child(surface)
                    .children(overlays)
                    .when_some(app.matting_setup.clone(), |d, s| d.child(app.render_matting_setup(&s, cx)))
                    .into_any_element()
            } else {
                div().into_any_element()
            };
            app.drop_retired_images(window, cx);
            content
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
    /// What Join will connect to, parsed (or chosen) when the screen opened.
    target: crate::call::Target,
    title: String,
    mic_on: bool,
    camera_on: bool,
    mic_device: Option<String>,
    speaker_device: Option<String>,
    /// Chosen camera (V4L2 index); `None` = the first one.
    camera_device: Option<u32>,
    /// The camera's background effect, from the preference.
    background: crate::call::background::Background,
    /// A hold on the matting engine, warmed as the screen opened.
    matting: Option<crate::call::background::MattingLease>,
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
    fn new(url: &str, target: crate::call::Target, cx: &mut Context<AppRoot>) -> Self {
        let (inputs, outputs) = list_devices();
        let cameras = crate::call::media::list_cameras()
            .into_iter()
            .map(|c| AudioDevice { id: c.index.to_string(), name: c.name })
            .collect();
        Self {
            target,
            title: meeting_title(url),
            mic_on: false,
            camera_on: false,
            mic_device: None,
            speaker_device: None,
            camera_device: None,
            background: Default::default(),
            matting: None,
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
            self.camera_preview = Some(crate::call::media::CameraPreview::start(self.camera_source(), self.background.clone()));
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
        camera_source_for(self.camera_device)
    }
}

/// The camera a preview or call opens: `device`, else the first one.
/// `TEAMS_DEBUG_CAMERA=test` puts the moving test pattern in its place,
/// and `TEAMS_DEBUG_CAMERA=<a picture's path>` that picture.
fn camera_source_for(device: Option<u32>) -> crate::call::media::CameraSource {
    match std::env::var("TEAMS_DEBUG_CAMERA") {
        Ok(test) if test == "test" => return crate::call::media::CameraSource::TestPattern,
        Ok(path) if !path.is_empty() => return crate::call::media::CameraSource::Picture(path.into()),
        _ => {}
    }
    crate::call::media::CameraSource::Device(device.unwrap_or(0))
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
        tenant_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut prefs = Prefs::load();
        // (The calendar's hour height, as last zoomed.)
        HOUR_H_NOW.store(prefs.calendar_hour_h.clamp(HOUR_H_STEPS[0], HOUR_H_STEPS[HOUR_H_STEPS.len() - 1]) as u32, std::sync::atomic::Ordering::Relaxed);
        // A test copy can be shown in another palette than the user's
        // ("default" for the app's own, or a palette's id such as
        // "builtin:grove:dark"); it saves nothing, so theirs stays.
        if let (false, Ok(theme)) = (crate::store::persists(), std::env::var("TEAMS_DEBUG_THEME")) {
            let id = (theme != "default").then_some(theme);
            (prefs.light_theme, prefs.dark_theme) = (id.clone(), id);
        }
        // TEAMS_DEBUG_BUBBLES=<1|0>: a test copy with message bubbles on or off.
        if let (false, Ok(on)) = (crate::store::persists(), std::env::var("TEAMS_DEBUG_BUBBLES")) {
            prefs.own_bubbles = on == "1";
        }
        // TEAMS_DEBUG_TEAM_LIST=<1|0>: a test copy with the teams listed in
        // the sidebar, or on the strip.
        if let (false, Ok(on)) = (crate::store::persists(), std::env::var("TEAMS_DEBUG_TEAM_LIST")) {
            prefs.teams_in_sidebar = on == "1";
        }
        // TEAMS_DEBUG_MEMBERS=<1|0>: a test copy with the members panel open
        // beside a group's messages, or closed.
        if let (false, Ok(on)) = (crate::store::persists(), std::env::var("TEAMS_DEBUG_MEMBERS")) {
            prefs.members_panel = on == "1";
        }
        // And in the other appearance than the desktop's.
        if !crate::store::persists() {
            match std::env::var("TEAMS_DEBUG_APPEARANCE").as_deref() {
                Ok("light") => prefs.theme = crate::theme::ThemePreference::Light,
                Ok("dark") => prefs.theme = crate::theme::ThemePreference::Dark,
                _ => {}
            }
        }
        // A copy that doesn't persist leaves the recordings to the user's own.
        let recording_here = prefs.record_calls && std::env::var_os("TEAMS_NO_PERSIST").is_none();
        if recording_here {
            cx.background_spawn(async { crate::transcribe::catch_up() }).detach();
        }
        let dark = prefers_dark(prefs.theme, cx);
        CpntTheme::change(if dark { ThemeMode::Dark } else { ThemeMode::Light }, Some(window), cx);
        crate::theme::set_imported_themes(prefs.imported_themes.clone());
        // (Before the palette is first set: glass is solid where the
        // window can't blur what is behind it.)
        crate::theme::set_solid_glass(window.gpu_specs().is_some_and(|specs| specs.is_software_emulated));
        set_preference(prefs.theme, prefs.light_theme.as_deref(), prefs.dark_theme.as_deref(), prefs.look(), cx);
        // After the palette is in place: links take its text colour, and
        // tinted from the one before they kept the other appearance's
        // (dark links on a dark page after the desktop turned dark).
        Self::tint_links(cx);
        crate::theme::set_ui_font(prefs.ui_font.as_deref(), cx);
        crate::theme::set_mono_font(prefs.mono_font.as_deref(), cx);
        super::motion::set_panel_ms(prefs.panel_animation_ms);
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
        // Whether the window is active is read when a message arrives, to
        // decide whether the open chat needs a notification. Track it on
        // the focus event itself: the render pass also refreshes it, but a
        // minimized or covered window draws no frames on Wayland, so the
        // render's copy would still say "active" while the user is away.
        cx.observe_window_activation(window, |app, window, cx| {
            let active = window.is_window_active();
            let was_active = std::mem::replace(&mut app.window_active, active);
            log::debug!("window active: {active}");
            if active != was_active {
                app.report_activity(false);
            }
            // Coming back to the window with a chat open answers that
            // chat's notification, as clicking it would have.
            if active && !was_active {
                if let Some(open) = chat!(app).selected.clone() {
                    cx.dismiss_system_notification(&open);
                }
            }
        })
        .detach();
        let sidebar_scroll = VirtualListScrollHandle::new();
        let sidebar_bar = ScrollbarState::new();
        let sidebar_search = cx.new(|cx| InputState::new(window, cx).placeholder("Search"));
        let sidebar = {
            let app = cx.entity().downgrade();
            let empty = SidebarData {
                rows: Vec::new(),
                unread_only: false,
                selected: None,
                chat_view: true,
                calendar_active: false,
                mini_month: None,
                activity_active: false,
                activity_badge: false,
                activity_count: 0,
                agenda_upcoming: false,
                space: Default::default(),
                team_name: None,
                waiting: Vec::new(),
                waiting_more: 0,
                waiting_in: HashMap::new(),
                agenda: None,
                agenda_span: String::new(),
                recordings_active: false,
                activity_cards: Vec::new(),
                search: sidebar_search.clone(),
                search_keys: prefs.keybindings.hint(crate::ui::keymap::Command::SidebarSearch),
                highlight: None,
                look: Look { streamer: prefs.streamer_mode, avatars: Arc::new(HashMap::new()) },
                my_id: my_id.clone(),
                my_name: my_name.clone(),
                my_availability: None,
                presence: HashMap::new(),
                live: std::collections::HashSet::new(),
                loading: false,
            };
            let scroll = sidebar_scroll.clone();
            cx.new(move |_| SidebarView::new(app, empty, scroll, sidebar_bar))
        };
        let settings_search = cx.new(|cx| InputState::new(window, cx).placeholder("Search settings"));
        let (draft_feed_url_input, draft_feed_token_input) = {
            let source = teams_core::draft_feed::Source::load();
            let (url, token) = source.map(|source| (source.url, source.token)).unwrap_or_default();
            (
                cx.new(|cx| InputState::new(window, cx).placeholder("https://example.com/drafts").default_value(url)),
                cx.new(|cx| InputState::new(window, cx).placeholder("Token").masked(true).default_value(token)),
            )
        };
        for input in [&draft_feed_url_input, &draft_feed_token_input] {
            cx.subscribe(input, |this, _, event: &InputEvent, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    this.save_draft_feed_settings(cx);
                }
            })
            .detach();
        }
        let suggested_note_input = cx.new(|cx| InputState::new(window, cx));
        cx.subscribe_in(&suggested_note_input, window, |this, _, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.send_suggested_note(window, cx);
            }
        })
        .detach();
        let theme_search_input = cx.new(|cx| InputState::new(window, cx).placeholder("Search Open VSX themes"));
        // The appearance sliders and font pickers: each change is kept and
        // applied at once.
        let contrast_slider = cx.new(|_| SliderState::new().min(50.).max(200.).step(1.).default_value(f32::from(prefs.contrast)));
        let glass_slider = cx.new(|_| SliderState::new().min(40.).max(100.).step(1.).default_value(f32::from(prefs.glass_opacity)));
        let motion_slider = cx.new(|_| SliderState::new().min(0.).max(400.).step(5.).default_value(f32::from(prefs.panel_animation_ms)));
        cx.subscribe_in(&contrast_slider, window, |this, _, ev: &SliderEvent, window, cx| {
            if let SliderEvent::Change(SliderValue::Single(v)) = ev {
                this.set_contrast(v.round() as u16, window, cx);
            }
        })
        .detach();
        cx.subscribe_in(&glass_slider, window, |this, _, ev: &SliderEvent, window, cx| {
            if let SliderEvent::Change(SliderValue::Single(v)) = ev {
                this.set_glass_opacity(v.round() as u16, window, cx);
            }
        })
        .detach();
        cx.subscribe(&motion_slider, |this, _, ev: &SliderEvent, cx| {
            if let SliderEvent::Change(SliderValue::Single(v)) = ev {
                this.set_panel_animation_ms(v.round() as u16, cx);
            }
        })
        .detach();
        let font_choices: Vec<SharedString> = std::iter::once(SharedString::from(FONT_DEFAULT))
            .chain(crate::theme::installed_fonts(cx).into_iter().map(SharedString::from))
            .collect();
        let font_index = |chosen: Option<&str>| {
            let ix = chosen.and_then(|c| font_choices.iter().position(|f| f.as_ref() == c)).unwrap_or(0);
            Some(gpui_component::IndexPath::new(ix))
        };
        let ui_font_select = cx.new(|cx| SelectState::new(font_choices.clone(), font_index(prefs.ui_font.as_deref()), window, cx).searchable(true));
        let mono_font_select = cx.new(|cx| SelectState::new(font_choices.clone(), font_index(prefs.mono_font.as_deref()), window, cx).searchable(true));
        cx.subscribe(&ui_font_select, |this, _, ev: &SelectEvent<Vec<SharedString>>, cx| {
            let SelectEvent::Confirm(value) = ev;
            this.set_ui_font(value.as_ref().map(|v| v.to_string()).filter(|v| v != FONT_DEFAULT), cx);
        })
        .detach();
        cx.subscribe(&mono_font_select, |this, _, ev: &SelectEvent<Vec<SharedString>>, cx| {
            let SelectEvent::Confirm(value) = ev;
            this.set_mono_font(value.as_ref().map(|v| v.to_string()).filter(|v| v != FONT_DEFAULT), cx);
        })
        .detach();
        // The device pickers are filled when settings open (enumerating
        // devices takes a moment, and what is plugged in changes).
        let mic_select = cx.new(|cx| SelectState::new(vec![SharedString::from(DEVICE_DEFAULT)], Some(gpui_component::IndexPath::new(0)), window, cx));
        let speaker_select = cx.new(|cx| SelectState::new(vec![SharedString::from(DEVICE_DEFAULT)], Some(gpui_component::IndexPath::new(0)), window, cx));
        cx.subscribe(&mic_select, |this, select, ev: &SelectEvent<Vec<SharedString>>, cx| {
            let SelectEvent::Confirm(_) = ev;
            let ix = select.read(cx).selected_index(cx).map(|i| i.row);
            this.set_preferred_device(true, ix, cx);
        })
        .detach();
        cx.subscribe(&speaker_select, |this, select, ev: &SelectEvent<Vec<SharedString>>, cx| {
            let SelectEvent::Confirm(_) = ev;
            let ix = select.read(cx).selected_index(cx).map(|i| i.row);
            this.set_preferred_device(false, ix, cx);
        })
        .detach();
        let camera_select = cx.new(|cx| SelectState::new(vec![SharedString::from(DEVICE_DEFAULT)], Some(gpui_component::IndexPath::new(0)), window, cx));
        cx.subscribe(&camera_select, |this, select, ev: &SelectEvent<Vec<SharedString>>, cx| {
            let SelectEvent::Confirm(_) = ev;
            let ix = select.read(cx).selected_index(cx).map(|i| i.row);
            this.set_preferred_camera(ix, cx);
        })
        .detach();
        cx.subscribe(&theme_search_input, |this, _, event: &InputEvent, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.search_themes(cx);
            }
        })
        .detach();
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

        let emoji_art = std::rc::Rc::new(std::cell::RefCell::new(rich_composer::EmojiArt::default()));
        let panes = Pane::ALL.map(|pane| ChatPane::new(pane, &emoji_art, window, cx));
        let search =
            cx.new(|cx| InputState::new(window, cx).placeholder("Search people and chats"));
        let forward_to_input = cx.new(|cx| InputState::new(window, cx).placeholder("Search chats and channels"));
        cx.subscribe(&forward_to_input, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.forward_query_changed(input.read(cx).value().to_string(), cx);
            }
        })
        .detach();
        let status_input = cx.new(|cx| InputState::new(window, cx).placeholder("What's your status?"));
        let section_name_input = cx.new(|cx| InputState::new(window, cx).placeholder("Section name"));
        let cal_find_input = cx.new(|cx| InputState::new(window, cx).placeholder("A date (nov 20, friday, 11/20) or a meeting's name"));
        cx.subscribe(&cal_find_input, |this, _, event: &InputEvent, cx| match event {
            InputEvent::Change => this.cal_find_soon(cx),
            InputEvent::PressEnter { .. } => this.cal_find_pick(0, cx),
            _ => {}
        })
        .detach();
        let rename_input = cx.new(|cx| InputState::new(window, cx).placeholder("Group name"));
        cx.subscribe(&rename_input, |this, _, event: &InputEvent, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.rename_group(cx);
            }
        })
        .detach();
        let event_title_input = cx.new(|cx| InputState::new(window, cx).placeholder("Add title"));
        // Enter in the small sheet's title saves it; in the whole dialog,
        // where there is more to fill in, Ctrl+Enter does.
        cx.subscribe(&event_title_input, |this, _, event: &InputEvent, cx| {
            if let InputEvent::PressEnter { secondary, .. } = event {
                let quick = this.new_event.as_ref().is_some_and(|draft| draft.view == new_event::EventView::Quick);
                if quick || *secondary {
                    this.send_new_event(cx);
                }
            }
        })
        .detach();
        let event_attendee_input = cx.new(|cx| InputState::new(window, cx).placeholder("Invite required attendees"));
        cx.subscribe(&event_attendee_input, |this, _, event: &InputEvent, cx| match event {
            InputEvent::Change => this.attendee_query_changed(false, cx),
            InputEvent::PressEnter { .. } => this.pick_first_attendee(cx),
            _ => {}
        })
        .detach();
        let event_optional_input = cx.new(|cx| InputState::new(window, cx).placeholder("Invite optional attendees"));
        cx.subscribe(&event_optional_input, |this, _, event: &InputEvent, cx| match event {
            InputEvent::Change => this.attendee_query_changed(true, cx),
            InputEvent::PressEnter { .. } => this.pick_first_attendee(cx),
            _ => {}
        })
        .detach();
        let event_location_input = cx.new(|cx| InputState::new(window, cx).placeholder("Add a room or location"));
        let event_body_input = cx.new(|cx| TextareaState::new(window, cx).placeholder("Type details for this new meeting").auto_grow(5, 20));
        cx.subscribe(&section_name_input, |this, _, event: &InputEvent, cx| {
            if let InputEvent::PressEnter { .. } = event {
                this.create_section(cx);
            }
        })
        .detach();
        let emoji_search = cx.new(|cx| InputState::new(window, cx).placeholder("Search emoji"));
        let custom_emoji_name = cx.new(|cx| InputState::new(window, cx).placeholder("name"));
        let gif_search = cx.new(|cx| InputState::new(window, cx).placeholder("Search GIFs"));
        cx.subscribe(&gif_search, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                let value = input.read(cx).value().to_string();
                if value != this.gif_query {
                    this.gif_query = value;
                    this.search_gifs_soon(cx);
                }
            }
        })
        .detach();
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

        cx.subscribe(&search, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.search_query = input.read(cx).value().to_string();
                this.search_ix = 0;
                this.search_scroll.set_offset(gpui::Point::default());
                if matches!(this.search_mode, SearchMode::All | SearchMode::People | SearchMode::AddMember(_) | SearchMode::AddToCall | SearchMode::NewGroup) {
                    this.run_people_search(cx);
                }
                cx.notify();
            }
        })
        .detach();
        cx.subscribe(&sidebar_search, |this, input, event: &InputEvent, cx| match event {
            InputEvent::Change => {
                this.sidebar_filter = input.read(cx).value().to_string();
                this.sidebar_filter_ix = 0;
                cx.notify();
            }
            InputEvent::PressEnter { .. } => this.open_sidebar_match(cx),
            _ => {}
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
                    if chat!(this).selected.is_some() && n.is_multiple_of(5) {
                        this.load_messages(true, cx);
                    }
                    if n.is_multiple_of(10) {
                        this.load_updates(true, cx);
                    }
                    if n.is_multiple_of(20) {
                        this.refresh_presence(cx);
                    }
                    // Whether anyone is at this computer, every half minute.
                    if n.is_multiple_of(10) {
                        this.poll_machine_idle(cx);
                    }
                    // Meeting reminders: what has come due, every half minute.
                    if n.is_multiple_of(10) {
                        this.tick_reminders(cx);
                    }
                    // The activity feed, every five minutes, in case a push
                    // for it was missed.
                    if n.is_multiple_of(100) && n > 0 {
                        this.load_activity(cx);
                    }
                    // Keep our presence endpoint fresh (every five minutes);
                    // Busy while a call is up.
                    if n.is_multiple_of(100) && n > 0 {
                        let activity = if this.call.is_some() { "InACall" } else { "Available" };
                        this.register_presence_endpoint(activity, cx);
                        // And the connection's word on whether anyone is here.
                        this.report_activity(true);
                    }
                    this.poll_tick = n;
                    this.persist_drafts();
                });
                if alive.is_err() {
                    break;
                }
                n += 1;
            }
        })
        .detach();

        let drafts: HashMap<String, String> = store::load("drafts.json").unwrap_or_default();
        // A reply whose words are gone is not taken up again by a new
        // run of the app: a chat found answering a message with nothing
        // typed would only puzzle.
        let mut draft_replies: HashMap<String, ReplyTo> = store::load("draft_replies.json").unwrap_or_default();
        let reply_changes: HashMap<String, Option<ReplyTo>> = draft_replies.keys().filter(|conv| !drafts.contains_key(*conv)).map(|conv| (conv.clone(), None)).collect();
        draft_replies.retain(|conv, _| drafts.contains_key(conv));
        let mut this = Self {
            drafts,
            draft_changes: HashMap::new(),
            draft_replies,
            reply_changes,
            staged_drafts: HashMap::new(),
            panes,
            pane: Pane::Main,
            panel_resize: None,
            overlays_pane: Pane::Main,
            client,
            rt,
            my_id,
            my_name,
            tenant_id,
            focus_handle: cx.focus_handle(),
            video_focus: cx.focus_handle(),
            video_focus_pending: false,
            dark,
            view: match std::env::var("TEAMS_VIEW").as_deref() {
                Ok("calendar") => AppView::Calendar,
                Ok("activity") => AppView::Activity,
                Ok("recordings") => AppView::Recordings,
                _ => AppView::Chat,
            },
            folders: Vec::new(),
            recent: Vec::new(),
            teams: Vec::new(),
            events: Vec::new(),
            cal_view: CalView::WorkWeek,
            cal_allday_expanded: false,
            cal_work: None,
            cal_work_asked: false,
            cal_anchor: chrono::Local::now().date_naive(),
            cal_drag: None,
            cal_drag_pointer: None,
            cal_just_dragged: false,
            event_menu: None,
            link_menu: None,
            hovered_link: None,
            live_chats: std::collections::HashSet::new(),
            newest_seen: HashMap::new(),
            channel_notify: HashMap::new(),
            channel_notify_pending: HashSet::new(),
            cal_col_zones: (0..7).map(|_| Zone::default()).collect(),
            cal_mini_month: None,
            expanded: HashMap::new(),
            names: HashMap::new(),
            directory: HashMap::new(),
            avatars: Arc::new(HashMap::new()),
            avatars_requested: std::collections::HashSet::new(),
            updates_sync_token: None,
            updates_cold_at: None,
            names_attempted: std::collections::HashSet::new(),
            frame_gap: None,
            frame_flash: None,
            frame_expected: false,
            frame_profile_prev: Default::default(),
            frame_counter: None,
            body_smudge: None,
            a11y_on: false,
            known_names: Vec::new(),
            msg_images: HashMap::new(),
            msg_images_requested: std::collections::HashSet::new(),
            msg_image_pages: HashMap::new(),
            msg_images_full: HashMap::new(),
            msg_image_full_dims: HashMap::new(),
            msg_images_full_requested: std::collections::HashSet::new(),
            reaction_images: load_reaction_images(),
            emoji_anim: HashMap::new(),
            emoji_art: emoji_art.clone(),
            emoji_anim_requested: std::collections::HashSet::new(),
            inline_emoji_requested: std::collections::HashSet::new(),
            read_until_by_conv: store::load::<HashMap<String, i64>>("read-horizons.json").unwrap_or_default(),
            // The lists touch their anchors, so they need hardly any grace;
            // like tooltips, they open only once the pointer has rested.
            sidebar_scroll: sidebar_scroll.clone(),
            search_scroll: ScrollHandle::new(),
            viewer_scroll: gpui::UniformListScrollHandle::new(),
            sheet_scroll: gpui::ScrollHandle::new(),
            sheet_gutter_scroll: gpui::UniformListScrollHandle::new(),
            viewer_smooth: SmoothScroll::default(),
            viewer_bar: ScrollbarState::new(),
            emoji_scroll: gpui::UniformListScrollHandle::new(),
            emoji_smooth: SmoothScroll::default(),
            emoji_bar: ScrollbarState::new(),
            sidebar,
            sidebar_offset_seen: px(0.),
            sidebar_reveal_pending: None,
            sidebar_space: Default::default(),
            cal_scroll: ScrollHandle::new(),
            settings_bar: ScrollbarState::always_shown(),
            sidebar_smooth: SmoothScroll::default(),
            cal_smooth: SmoothScroll::default(),
            settings_smooth: SmoothScroll::default(),
            search,
            search_query: String::new(),
            search_ix: 0,
            sidebar_search,
            sidebar_filter: String::new(),
            sidebar_filter_ix: 0,
            sidebar_filter_clear_pending: false,
            emoji_search,
            custom_emoji_name,
            new_custom_emoji: None,
            gif_picker: None,
            gif_search,
            gif_query: String::new(),
            gifs: Vec::new(),
            gif_focus_pending: false,
            gif_scroll: gpui::UniformListScrollHandle::new(),
            gif_smooth: SmoothScroll::default(),
            gif_bar: ScrollbarState::new(),
            gif_search_seq: 0,
            emoji_query: String::new(),
            emoji_focus_pending: false,
            emoji_catalog: Vec::new(),
            custom_emoji: Vec::new(),
            emoji_unicode: HashMap::new(),
            search_open: false,
            search_mode: SearchMode::All,
            search_focus_pending: false,
            search_clear_pending: false,
            recap: None,
            recorded: Default::default(),
            recap_search,
            transcripts: HashMap::new(),
            downloads_active: 0,
            forward: None,
            forward_to_input,
            image_menu: None,
            copy_image_pending: None,
            msg_images_no_full: std::collections::HashSet::new(),
            sidebar_menu: None,
            snooze_menu: None,
            folders_state: None,
            folder_order: Vec::new(),
            my_presence: None,
            presence_menu: None,
            presence_submenu: None,
            status_row_zone: Default::default(),
            location_row_zone: Default::default(),
            duration_dialog: None,
            status_editing: false,
            status_input,
            rename_dialog: None,
            add_member_dialog: None,
            read_marked: HashMap::new(),
            rename_input,
            new_event: None,
            new_event_focus_pending: false,
            new_event_sending: false,
            event_title_input,
            event_attendee_input,
            event_optional_input,
            event_location_input,
            event_body_input,
            attendee_results: Vec::new(),
            attendee_results_for_optional: false,
            attendee_seq: 0,
            schedule_seq: 0,
            attendee_zone: Zone::default(),
            optional_zone: Zone::default(),
            attendee_clear_pending: None,
            attendee_focus_pending: None,
            my_email: None,
            event_categories: None,
            event_preview_scroll: ScrollHandle::new(),
            event_preview_smooth: SmoothScroll::default(),
            event_sched_scroll: ScrollHandle::new(),
            rename_focus_pending: false,
            new_section_dialog: None,
            new_section_focus_pending: false,
            section_name_input,
            recent_reactions: Vec::new(),
            file_previews: HashMap::new(),
            link_thumbs: HashMap::new(),
            text_viewer: None,
            sheet_viewer: None,
            video_player: None,
            player_frame: None,
            presence_by_id: HashMap::new(),
            last_active_by_id: HashMap::new(),
            status_shown: None,
            status_copied: None,
            thread_follow: HashMap::new(),
            followed_threads: Vec::new(),
            followed_fetched_at: None,
            toggle_flipped: None,
            endpoint_id: String::new(),
            trouter_commands: None,
            meeting_tick_running: false,
            pending_prefill_status: None,
            reaction_usage: store::load("reaction-usage.json").unwrap_or_default(),
            reaction_art_requested: HashSet::new(),
            section_row_zone: Default::default(),
            mute_row_zone: Default::default(),
            notify_row_zone: Default::default(),
            event_modal: None,
            event_response_pending: None,
            cal_help: false,
            event_delete_armed: false,
            cal_delete_asked: None,
            pending_by_conv: HashMap::new(),
            sends_in_flight: HashSet::new(),
            cal_find: false,
            cal_find_input,
            cal_find_focus_pending: false,
            cal_find_seq: 0,
            cal_find_remote: None,
            cal_find_open: None,
            cal_quick_pending: None,
            cal_focus: None,
            cal_undo: None,
            cal_redo: None,
            window_h: 0.,
            graph_calendars: Vec::new(),
            event_details: HashMap::new(),
            event_details_pending: HashSet::new(),
            calendars_menu: None,
            shared_events: Vec::new(),
            own_events: Vec::new(),
            cal_cache: HashMap::new(),
            cal_shown: None,
            cal_load_gen: 0,
            window_active: true,
            call_window_active: false,
            machine_idle: None,
            activity_reported: None,
            activity: Vec::new(),
            loading_activity: false,
            mention_rows: HashMap::new(),
            activity_scroll: VirtualListScrollHandle::new(),
            activity_peek: None,
            activity_runs_open: std::collections::HashSet::new(),
            activity_peek_msg: None,
            peeking: false,
            activity_smooth: SmoothScroll::default(),
            activity_bar: ScrollbarState::new(),
            event_body_scroll: ScrollHandle::new(),
            event_body_bar: ScrollbarState::new(),
            event_body_smooth: SmoothScroll::default(),
            event_tracking_scroll: ScrollHandle::new(),
            event_tracking_open: false,
            event_tracking_bar: ScrollbarState::new(),
            event_tracking_smooth: SmoothScroll::default(),
            badge_shown: None,
            profile_card: None,
            reply_open: None,
            org_modal: None,
            matting_setup: None,
            background_refused: None,
            keep_picking: false,
            keep_view: None,
            keep_hover: None,
            org_focus: cx.focus_handle(),
            org_focus_pending: false,
            copied_email: None,
            profile_hover: Self::profile_hover_intent(),
            profile_pending: None,
            people_cards: HashMap::new(),
            people_cards_at: HashMap::new(),
            org_charts: HashMap::new(),
            people_loading: HashSet::new(),
            typing_by_conv: HashMap::new(),
            typing_dots_moving: false,
            notify_sound: None,
            call_sounds: HashMap::new(),
            call_is_meeting: false,
            reminders: Vec::new(),
            reminders_loaded_at: None,
            reminders_fired: HashSet::new(),
            meeting_alerts: Vec::new(),
            meeting_alerts_dismissed: HashSet::new(),
            window_handle: window.window_handle(),
            lightbox: None,
            lightbox_view: super::zoom::ZoomPan::new(20.),
            share_view: super::zoom::ZoomPan::new(8.),
            share_zone: Zone::default(),
            cache_last_time: HashMap::new(),
            cache_checked: std::collections::HashSet::new(),
            preview_backfilled: HashMap::new(),
            msg_image_dims: HashMap::new(),
            people_results: Vec::new(),
            search_in_flight: 0,
            group_draft: Vec::new(),
            trouter_surl: None,
            presence_subscribed: HashSet::new(),
            channel_members: HashMap::new(),
            channel_members_loading: HashSet::new(),
            message_hits: Vec::new(),
            recent_shown: RECENT_PAGE,
            sidebar_collapsed: false,
            sidebar_slide: None,
            chat_area_w: 0.,
            sidebar_rendered_width: super::sidebar::SIDEBAR_W,
            titlebar_move_armed: false,
            // Dev hook: `TEAMS_DEBUG_STATUS=<words>` starts a test copy with
            // them as its toast, so the toast can be seen without a failure.
            status: if crate::store::persists() { None } else { std::env::var("TEAMS_DEBUG_STATUS").ok().filter(|s| !s.is_empty()) },
            loading_chats_since: None,
            chat_list_failures: 0,
            poll_tick: 0,
            call: None,
            call_muted: false,
            call_camera: false,
            call_camera_source: crate::call::media::CameraSource::Device(0),
            call_mic_device: None,
            call_speaker_device: None,
            call_devices: None,
            call_video_panel: None,
            call_camera_menu: false,
            call_reactions_open: false,
            call_reaction_sent: None,
            call_reaction_anims: HashMap::new(),
            prefs,
            settings_page: std::env::var("TEAMS_VIEW").ok().and_then(|v| SettingsPage::from_view(&v)),
            settings_search,
            draft_feed_url_input,
            draft_feed_token_input,
            suggested_note_input,
            add_theme_open: false,
            theme_search_input,
            contrast_slider,
            glass_slider,
            motion_slider,
            ui_font_select,
            mono_font_select,
            mic_select,
            speaker_select,
            mic_choices: Vec::new(),
            speaker_choices: Vec::new(),
            camera_select,
            camera_choices: Vec::new(),
            settings_devices_fresh: false,
            settings_camera: None,
            mic_test: None,
            mic_test_ended: None,
            theme_search: crate::ui::settings::ThemeSearch::Idle,
            theme_installing: None,
            theme_importing: false,
            theme_message: None,
            theme_install_pending: None,
            settings_scroll: ScrollHandle::new(),
            key_edit: None,
            key_capture: cx.focus_handle(),
            call_window: None,
            call_window_opening: false,
            call_sharing: false,
            call_share_requested: None,
            video_images: HashMap::new(),
            retired_images: Vec::new(),
            call_connected_at: None,
            call_chat_open: false,
            call_people_open: false,
            call_notes_open: false,
            call_notes: None,
            call_chat_direct: None,
            incoming: None,
            mcp: None,
            pending_link: None,
            stash: Self::load_stash(),
            stash_menu: None,
            stash_serial: 0,
            suggested: Default::default(),
            mcp_approvals: std::collections::VecDeque::new(),
            call_chat_unseen: 0,
            call_title: String::new(),
            prejoin: None,
            call_tick_running: false,
            calling: CallingSession::new(),
        };
        // Marks a session boundary in the log and proves which binary is
        // running — a report with no "app start" line means an old build.
        reflow_log(concat!("app start (built ", env!("BUILD_STAMP"), ")"));
        crate::report_window_renderer(window.gpu_specs());
        this.hydrate_from_cache();
        for pane in Pane::ALL {
            this.install_composer_styler(pane, cx);
        }
        // Kick off avatar loads for the hydrated sidebar immediately — cached
        // photos come off disk before the live refresh returns, so the first
        // frames show real avatars instead of initials.
        this.fetch_avatars(cx);
        if !chat!(this).messages.is_empty() {
            let sender_ids: Vec<String> = chat!(this)
                .messages
                .iter()
                .filter_map(|m| m.sender_id.clone())
                .collect();
            this.fetch_avatars_for(sender_ids, cx);
            let image_ids: Vec<String> = chat!(this)
                .messages
                .iter()
                .flat_map(|m| m.images.iter().map(|i| i.id.clone()))
                .collect();
            this.fetch_message_images(image_ids, cx);
            this.fetch_recording_thumbs(cx);
            this.fetch_emoji_anims(cx);
        }
        this.start_realtime(cx);
        // Warm the calling session in the background so the first join is fast,
        // and take the calls placed to us through it.
        this.calling.prewarm(&this.rt, this.client.tokens().clone());
        this.watch_incoming_calls(cx);
        // An agent's way in, while the app runs.
        this.start_mcp(cx);
        // Teams links clicked outside the app.
        this.start_link_listener(cx);
        // Messages a draft feed suggests, if the app is set to one.
        this.start_suggested_drafts(cx);
        // The speech model, if this start is fetching it (`catch_up`).
        if recording_here {
            this.watch_speech_model(cx);
        }
        // A copy spanning more of the transcript than was painted takes the
        // rest from the messages themselves.
        {
            let app = cx.entity().downgrade();
            gpui_base::TextSelection::set_copy_gap_filler(
                std::rc::Rc::new(move |gap, cx| app.upgrade().map(|app| app.read(cx).fill_copy_gap(gap)).unwrap_or_default()),
                cx,
            );
        }
        // Ctrl+C over a selection with a shortened address in it copies the
        // address whole (see `shortened_links`). Taken ahead of the copy
        // itself, which belongs to whichever of the window and the text
        // under the selection has the keys; a copy in a text box, or of
        // anything with no shortened address in it, is left alone.
        {
            let app = cx.entity().downgrade();
            cx.intercept_keystrokes(move |event, window, cx| {
                let key = &event.keystroke;
                let copies = key.key == "c" && (key.modifiers.control || key.modifiers.platform) && !key.modifiers.shift && !key.modifiers.alt;
                if !copies || event.context_stack.iter().any(|context| context.contains("Input")) {
                    return;
                }
                let text = gpui_base::TextSelection::selected_text(window, cx).trim().to_string();
                let Some(whole) = app.upgrade().map(|app| app.read(cx).expand_short_links(&text)) else { return };
                if whole != text {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(whole));
                    cx.stop_propagation();
                }
            })
            .detach();
        }
        this.debug_meeting_alert();
        this.debug_typing();
        this.keep_typing_dots_moving(cx);
        // Dev hook: TEAMS_DEBUG_PREJOIN=<meeting link> opens the pre-join screen
        // at startup so the call UI can be iterated on without clicking around.
        if let Ok(url) = std::env::var("TEAMS_DEBUG_PREJOIN") {
            this.start_call(&url, None, cx);
            // TEAMS_DEBUG_PREJOIN_PICKER=mic|speaker|camera|background: open a list too.
            if let (Some(p), Ok(which)) = (&mut this.prejoin, std::env::var("TEAMS_DEBUG_PREJOIN_PICKER")) {
                p.picker = match which.as_str() {
                    "mic" => Some(DevicePicker::Mic),
                    "speaker" => Some(DevicePicker::Speaker),
                    "camera" => Some(DevicePicker::Camera),
                    "background" => Some(DevicePicker::Background),
                    _ => None,
                };
            }
        }
        // TEAMS_DEBUG_JOIN=<meeting link>: skip the pre-join and join right away.
        // TEAMS_DEBUG_CAMERA=test additionally sends a synthetic camera pattern
        // once connected (headless video pipeline check).
        // TEAMS_DEBUG_CALL=<chat id>: show the call surface over a stand-in
        // call whose chat is that conversation, without joining anything.
        if let Ok(conv) = std::env::var("TEAMS_DEBUG_CALL") {
            // Stand-ins in the roster for the participants pane: one muted,
            // one dialled in by phone.
            let person = |id: &str, name: &str, muted: bool| crate::call::CallParticipant {
                id: id.into(),
                name: name.into(),
                active: true,
                video_source: None,
                share_source: None,
                video_slot: None,
                audio_source: None,
                dominant: false,
                muted,
            };
            let roster = vec![person("8:orgid:stand-in-1", "Dana Whitfield", true), person("8:orgid:stand-in-2", "Marcus Bell", false), person("4:+18005550123", "+1 800-555-0123", false)];
            // A meeting's thread makes it a meeting (the Notes button shows).
            this.call_is_meeting = conv.starts_with("19:meeting_");
            this.call = Some(crate::call::stub_call(Some(conv), roster));
            // With TEAMS_DEBUG_CAMERA=test the camera panel previews the
            // synthetic pattern instead of opening a real camera.
            if std::env::var("TEAMS_DEBUG_CAMERA").as_deref() == Ok("test") {
                this.call_camera_source = crate::call::media::CameraSource::TestPattern;
            }
            this.call_title = "Call".into();
            this.call_connected_at = Some(std::time::Instant::now());
            // In its own window when the preference says so, as a joined call is.
            this.open_call_window(cx);
            this.start_call_tick(cx);
            cx.notify();
        }
        // TEAMS_DEBUG_ADD_MEMBER=<name>: the add-to-chat dialog for a
        // stand-in person and chat, for a look at it (Add would go to a
        // chat that does not exist).
        if let Ok(name) = std::env::var("TEAMS_DEBUG_ADD_MEMBER") {
            this.open_add_member_dialog("19:debug@thread.v2".into(), Person { object_id: "debug".into(), display_name: name, email: None }, cx);
        }
        // TEAMS_DEBUG_TYPIST=<name>: someone of that name is typing in the
        // open chat, for looking at the typing line.
        if let Ok(name) = std::env::var("TEAMS_DEBUG_TYPIST") {
            cx.spawn(async move |this, cx| loop {
                cx.background_executor().timer(Duration::from_secs(3)).await;
                let name = name.clone();
                if this
                    .update(cx, |this, cx| {
                        if let Some(conv) = chat!(this).selected.clone() {
                            this.note_typing(conv, "8:orgid:debug-typist".into(), name, true, cx);
                        }
                    })
                    .is_err()
                {
                    break;
                }
            })
            .detach();
        }
        if let Ok(url) = std::env::var("TEAMS_DEBUG_JOIN") {
            this.start_call(&url, None, cx);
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
                                call.set_camera(Some((crate::call::media::CameraSource::TestPattern, this.prefs.camera_background.clone())));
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
        this.load_activity(cx);
        this.load_followed_threads(cx);
        this.refresh_folders(cx);
        this.refresh_presence(cx);
        this.load_recent_reactions(cx);
        this.load_emoji_catalog(cx);
        this.load_notification_sound(cx);
        this.load_call_sounds(cx);
        // A click on a notification brings the window forward and opens the
        // chat it was about (the tag is the conversation id).
        let me = cx.entity().downgrade();
        cx.on_system_notification_response(move |response, cx| {
            let conv = response.tag.to_string();
            cx.activate(true);
            let _ = me.update(cx, |this, cx| {
                let handle = this.window_handle;
                let _ = handle.update(cx, |_, window, _| window.activate_window());
                // A meeting reminder: Join or open the event.
                if let Some(event_id) = conv.strip_prefix("reminder:") {
                    this.reminder_response(event_id.to_string(), response.action_id.as_deref(), cx);
                    return;
                }
                let title = this.find_chat(&conv).map(|c| c.title.clone()).unwrap_or_else(|| "Chat".into());
                this.view = AppView::Chat;
                this.settings_page = None;
                // The chat opens in the main pane, whichever pane the
                // keyboard was last in (a thread's composer leaves the
                // cursor on the thread pane, and the chat would open there
                // in the panel's place).
                this.enter(Pane::Main);
                this.select_conversation(conv, title, cx);
            });
        });
        // If we restored an open conversation, refresh it and jump to the end.
        if chat!(this).selected.is_some() {
            this.load_messages(true, cx);
            chat!(this).transcript_reset = true;
        }
        this.load_calendar(cx);
        this.scroll_cal_to_morning(cx);
        this.load_reminders(cx);
        this
    }

    pub(in crate::ui) fn spawn_api<T, Fut, Done>(&self, cx: &mut Context<Self>, fut: Fut, on_done: Done)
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

    /// The current [`Look`] (streamer mode + loaded pictures) for drawing
    /// people and names; cheap to build (an `Arc` clone).
    pub(super) fn look(&self) -> Look {
        Look { streamer: self.prefs.streamer_mode, avatars: self.avatars.clone() }
    }

    /// See [`Look::avatar_el`].
    fn avatar_el(&self, name: &str, color_key: &str, user_id: Option<&str>, size: f32, _cx: &mut Context<Self>) -> AnyElement {
        // Someone who dialled in (`4:` and the number) has no picture, and
        // a number makes no initials: a phone stands in.
        if color_key.starts_with("4:") {
            let (bg, fg) = avatar_colors(color_key);
            return div().size(px(size)).flex_none().rounded_full().bg(bg).flex().items_center().justify_center().child(icon("phone", size * 0.45, fg)).into_any_element();
        }
        self.look().avatar_el(name, color_key, user_id, size)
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
        chat!(self).transcript_following_on_leave = chat!(self).transcript_list.is_following_tail();
    }

    /// The transcript is being rendered again after a spell away.
    pub(super) fn transcript_returned(&mut self, cx: &mut Context<Self>) {
        if self.view != AppView::Chat {
            return;
        }
        if chat!(self).transcript_following_on_leave {
            chat!(self).transcript_list.set_follow_mode(FollowMode::Tail);
            cx.notify();
        }
    }

    /// Run the command a shortcut is bound to. `false` when it does not
    /// apply where the keyboard is, so the key goes on to what does.
    fn run_command(&mut self, command: crate::ui::keymap::Command, window: &mut Window, cx: &mut Context<Self>) -> bool {
        use crate::ui::keymap::Command;
        match command {
            Command::SidebarSearch => {
                let handle = self.sidebar_search.read(cx).focus_handle(cx);
                window.focus(&handle, cx);
            }
            Command::SearchOpen => self.open_search(cx),
            Command::SettingsOpen => self.open_settings(crate::ui::settings::SettingsPage::General, cx),
            Command::ViewActivity => self.show_activity(cx),
            Command::ViewChat => self.show_chat(cx),
            Command::ViewCalendar => self.show_calendar(cx),
            Command::ChatNew => self.open_new_chat(cx),
            Command::ChatPrevious | Command::ChatNext => {
                // (An event in the calendar has the arrows to itself.)
                if self.view == AppView::Calendar && self.cal_focus.is_some() {
                    return false;
                }
                self.select_adjacent_conversation(command == Command::ChatNext, cx);
            }
            Command::ComposerStash => self.stash_shortcut(window, cx),
            Command::CallMute => self.toggle_mute(cx),
            Command::CallCamera => self.toggle_camera(cx),
            Command::CallHangUp => self.end_call(cx),
        }
        true
    }

    /// Back to the chat view, on the conversation that was open.
    pub(in crate::ui) fn show_chat(&mut self, cx: &mut Context<Self>) {
        if let Some((id, title)) = chat!(self).selected.clone().zip(Some(chat!(self).selected_title.clone())) {
            self.select_conversation(id, title, cx);
        } else {
            self.view = AppView::Chat;
            cx.notify();
        }
    }

    /// A view's sidebar button: opens the view (a settings page over it
    /// closes). The views are pages, not switches: the button of the one
    /// shown leaves it shown, and the way back to the chats is a chat or
    /// a space's tile in the strip (see `show_space`). Until 2026-11-30 a
    /// second press went back to the view before, and a tile in the strip
    /// left the calendar where it was.
    pub(in crate::ui) fn view_button(&mut self, view: AppView, cx: &mut Context<Self>) {
        let shown = self.view == view && self.settings_page.is_none();
        self.settings_page = None;
        if shown {
            return;
        }
        match view {
            AppView::Chat => self.show_chat(cx),
            AppView::Activity => self.show_activity(cx),
            AppView::Calendar => self.show_calendar(cx),
            AppView::Recordings => self.show_recordings(cx),
        }
    }

    pub(super) fn select_conversation(&mut self, id: String, title: String, cx: &mut Context<Self>) {
        log::debug!("opened conversation {id}");
        // Selecting a conversation always returns to the chat view, with
        // the composer ready to type into.
        let was_away = self.view != AppView::Chat;
        self.view = AppView::Chat;
        chat!(self).composer_focus_pending = true;
        if chat!(self).selected.as_deref() == Some(id.as_str()) {
            if was_away {
                self.transcript_returned(cx);
            }
            cx.notify();
            return;
        }
        let opened_at = std::time::Instant::now();
        // What is still on its way out stays with the chat it was sent in:
        // its placeholder (and its files' progress) is there on return.
        // (Taken out of the transcript below, where it is emptied.)
        let leaving = chat!(self).selected.clone();
        // The composer's text stays with the chat it was written in, and
        // so do the message it answers, its pictures, files and picked
        // people. An edit is of a message in the chat being left, so it
        // ends there, its text, pictures and people with it: they are
        // the message's, and the chat keeps its draft from before the edit.
        self.note_draft(cx);
        chat!(self).composing_reply = None;
        chat!(self).editing_images.clear();
        if chat!(self).editing_msg.take().is_some() {
            chat!(self).pending_images.clear();
            chat!(self).pending_files.clear();
            chat!(self).composer_mentions.borrow_mut().clear();
        }
        self.stash_staged();
        self.persist_drafts();
        let draft = self.drafts.get(&id).cloned().unwrap_or_default();
        let reply = self.draft_replies.get(&id).cloned();
        // Opening the chat answers its notification.
        cx.dismiss_system_notification(&id);
        // A channel's thread panel closes with the channel (the thread pane
        // itself keeps no panel).
        if self.pane == Pane::Thread {
            chat!(self).open_thread = None;
        } else {
            self.set_open_thread(None, cx);
        }
        chat!(self).channel_files = None;
        chat!(self).channel_threads.clear();
        // Opening a chat reads it: clear the badge now instead of waiting a
        // sidebar refresh round-trip (the receipt itself goes out once the
        // fresh page lands, in `mark_open_conversation_read`).
        // Where to draw the "new messages" line: the read position of a chat
        // opened while unread.
        chat!(self).unread_divider_after = self.find_chat(&id).filter(|c| c.unread).and_then(|c| c.read_until);
        self.set_chat_unread(&id, false);
        // Its row comes into the sidebar's view, so the list says where you
        // are (not for one opened beside the Activity feed: the sidebar
        // stays as it is there).
        if !self.peeking {
            self.reveal_in_sidebar(&id);
        }
        chat!(self).selected = Some(id);
        chat!(self).selected_title = title;
        chat!(self).pending_prefill = Some(draft);
        chat!(self).composing_reply = reply;
        self.ensure_channel_members(cx);
        let pending: Vec<MessageVm> = std::mem::take(&mut chat!(self).messages).into_iter().filter(|m| m.pending).collect();
        if let Some(leaving) = leaving {
            if pending.is_empty() {
                self.pending_by_conv.remove(&leaving);
            } else {
                self.pending_by_conv.insert(leaving, pending);
            }
        }
        chat!(self).body_states.clear();
        chat!(self).copy_handles.clear();
        chat!(self).transcript_order_base = 0;
        chat!(self).mention_picker = None;
        chat!(self).emoji_completion = None;
        self.restore_staged();
        chat!(self).last_message_id = None;
        chat!(self).read_until = chat!(self).selected.as_ref().and_then(|id| self.read_until_by_conv.get(id).copied());
        chat!(self).read_by_member.clear();
        chat!(self).seen_hover.reset();
        chat!(self).reaction_hover.reset();
        chat!(self).reaction_hover_key = None;
        chat!(self).flash_msg = None;
        // Show cached messages immediately, then refresh live. A channel's
        // threads (its replies) are cached alongside, so an open thread
        // panel is full at once too.
        if let Some(sel) = &chat!(self).selected {
            if let Some(msgs) =
                store::load::<Vec<MessageVm>>(&format!("msg-{}.json", store::conv_key(sel)))
            {
                chat!(self).messages = msgs;
            }
            if let Some(msgs) = debug_messages() {
                chat!(self).messages = msgs;
            }
            // (Ours still on their way stay at the end.)
            if let Some(pending) = self.pending_by_conv.remove(sel) {
                chat!(self).messages.extend(pending);
            }
            if let Some(threads) = store::load(&format!("threads-{}.json", store::conv_key(sel))) {
                chat!(self).channel_threads = threads;
            }
        }
        // Replies' pictures too, not just the roots'.
        let reply_image_ids: Vec<String> = chat!(self)
            .channel_threads
            .values()
            .flatten()
            .flat_map(|m| m.images.iter().map(|i| i.id.clone()))
            .collect();
        self.fetch_message_images(reply_image_ids, cx);
        // Size the cached transcript's images from disk now, so the cached
        // frame already has the real layout and the fresh page doesn't grow
        // it (that growth, plus the re-pin, read as a scroll snap on open).
        let image_ids: Vec<String> = chat!(self).messages.iter().flat_map(|m| m.images.iter().map(|i| i.id.clone())).collect();
        self.fetch_message_images(image_ids, cx);
        self.fetch_recording_thumbs(cx);
        // The next render replaces the list's items and lands at the end.
        chat!(self).transcript_reset = true;
        self.fetch_emoji_anims(cx);
        self.load_messages(false, cx);
        self.persist_sidebar();
        reflow_log(&format!("select_conversation took {:.1} ms ({} cached msgs)", opened_at.elapsed().as_secs_f32() * 1000., chat!(self).messages.len()));
        cx.notify();
    }

    /// Apply and persist a theme choice.
    pub(super) fn set_theme_preference(&mut self, pref: ThemePreference, window: &mut Window, cx: &mut Context<Self>) {
        self.prefs.theme = pref;
        self.prefs.save();
        self.apply_theme(window, cx);
    }

    /// Pick the palette an appearance draws with (`None`: the app's own).
    pub(super) fn choose_palette(&mut self, dark: bool, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if dark {
            self.prefs.dark_theme = id;
        } else {
            self.prefs.light_theme = id;
        }
        self.prefs.save();
        self.apply_theme(window, cx);
    }

    /// Draw with the saved appearance and palettes.
    pub(super) fn apply_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let pref = self.prefs.theme;
        self.dark = prefers_dark(pref, cx);
        CpntTheme::change(if self.dark { ThemeMode::Dark } else { ThemeMode::Light }, Some(window), cx);
        set_preference(pref, self.prefs.light_theme.as_deref(), self.prefs.dark_theme.as_deref(), self.prefs.look(), cx);
        // (After the palette: see `new`.)
        Self::tint_links(cx);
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

    pub(super) fn toggle_meeting_reminders_pref(&mut self, cx: &mut Context<Self>) {
        self.prefs.meeting_reminders = !self.prefs.meeting_reminders;
        self.prefs.save();
        if self.prefs.meeting_reminders {
            self.load_reminders(cx);
        }
        cx.notify();
    }

    pub(super) fn toggle_notification_sound_pref(&mut self, cx: &mut Context<Self>) {
        self.prefs.notification_sound = !self.prefs.notification_sound;
        self.prefs.save();
        cx.notify();
    }

    pub(super) fn toggle_always_active_pref(&mut self, cx: &mut Context<Self>) {
        self.prefs.always_active = !self.prefs.always_active;
        self.prefs.save();
        // The service hears the new answer now, not at the next heartbeat.
        self.report_activity(true);
        cx.notify();
    }

    pub(super) fn toggle_record_calls_pref(&mut self, cx: &mut Context<Self>) {
        self.prefs.record_calls = !self.prefs.record_calls;
        self.prefs.save();
        // The speech model is fetched now, not when the first call ends.
        if self.prefs.record_calls && std::env::var_os("TEAMS_NO_PERSIST").is_none() {
            self.fetch_speech_model(cx);
        }
        cx.notify();
    }

    /// Download the speech model if it is not here, saying so: nothing
    /// else on the screen would (Settings' own row is a page away once the
    /// window is on a chat again).
    pub(in crate::ui) fn fetch_speech_model(&mut self, cx: &mut Context<Self>) {
        if crate::transcribe::model_state() == crate::transcribe::ModelState::Here {
            return;
        }
        crate::transcribe::fetch_model();
        self.status = Some(format!("Downloading the speech model for transcripts ({} MB). Settings, Calls shows how far it is.", recorded::megabytes(crate::transcribe::MODEL_BYTES)));
        self.watch_speech_model(cx);
    }

    pub(super) fn toggle_streamer_mode_pref(&mut self, cx: &mut Context<Self>) {
        self.prefs.streamer_mode = !self.prefs.streamer_mode;
        self.prefs.save();
        cx.notify();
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
        chat!(self).autoscroll = Some(AutoScroll::start(handle, at));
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
            if let Some(auto) = &mut chat!(this).autoscroll {
                auto.moved(e.position);
                cx.notify();
            }
        }))
        // A click ends a sticky session, and a middle release settles it
        // into sticky or ends a drag; from here as well, since the root's
        // handlers are behind any overlay this element sits in.
        .capture_any_mouse_down(cx.listener(|this, _: &gpui::MouseDownEvent, _, cx| {
            if chat!(this).autoscroll.as_ref().is_some_and(|a| !a.held()) {
                chat!(this).autoscroll = None;
                cx.stop_propagation();
                cx.notify();
            }
        }))
        .capture_any_mouse_up(cx.listener(|this, e: &gpui::MouseUpEvent, _, cx| {
            if e.button == gpui::MouseButton::Middle {
                if let Some(auto) = &mut chat!(this).autoscroll {
                    if auto.held() && auto.released() {
                        chat!(this).autoscroll = None;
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
                this.panel_resize_ended(cx);
                this.cal_drag = None;
                this.cal_drag_pointer = None;
            }
            this.cal_drag_moved(e.position, e.modifiers.alt, cx);
            this.panel_resize_moved(f32::from(e.position.x), cx);
            if let Some(auto) = &mut chat!(this).autoscroll {
                auto.moved(e.position);
                cx.notify();
            }
        }))
        .capture_any_mouse_down(cx.listener(|this, _: &gpui::MouseDownEvent, _, cx| {
            // Any click while a sticky session runs only ends the session.
            if chat!(this).autoscroll.as_ref().is_some_and(|a| !a.held()) {
                chat!(this).autoscroll = None;
                cx.stop_propagation();
                cx.notify();
            }
        }))
        .capture_any_mouse_up(cx.listener(|this, e: &gpui::MouseUpEvent, window, cx| {
            if e.button == gpui::MouseButton::Left {
                this.panel_resize_ended(cx);
            }
            if e.button == gpui::MouseButton::Left {
                this.cal_drag_released(window, cx);
            }
            if e.button != gpui::MouseButton::Middle {
                return;
            }
            if let Some(auto) = &mut chat!(this).autoscroll {
                if auto.held() && auto.released() {
                    chat!(this).autoscroll = None;
                }
                cx.notify();
            }
        }))
        .when_some(chat!(self).autoscroll.as_ref(), |d, auto| {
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
                            if let Some(auto) = &mut chat!(this).autoscroll {
                                auto.moved(e.position);
                                cx.notify();
                            }
                        }))
                        .capture_any_mouse_down(cx.listener(|this, _: &gpui::MouseDownEvent, _, cx| {
                            if chat!(this).autoscroll.as_ref().is_some_and(|a| !a.held()) {
                                chat!(this).autoscroll = None;
                                cx.notify();
                            }
                        }))
                        .capture_any_mouse_up(cx.listener(|this, e: &gpui::MouseUpEvent, _, cx| {
                            if e.button == gpui::MouseButton::Middle {
                                if let Some(auto) = &mut chat!(this).autoscroll {
                                    if auto.held() && auto.released() {
                                        chat!(this).autoscroll = None;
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

    pub(super) fn toggle_teams_in_sidebar_pref(&mut self, cx: &mut Context<Self>) {
        self.prefs.teams_in_sidebar = !self.prefs.teams_in_sidebar;
        self.prefs.save();
        // The open conversation's row, where it is listed now.
        if let Some(open) = self.panes[Pane::Main as usize].selected.clone() {
            self.reveal_in_sidebar(&open);
        }
        cx.notify();
    }

    pub(super) fn toggle_own_bubbles_pref(&mut self, cx: &mut Context<Self>) {
        self.prefs.own_bubbles = !self.prefs.own_bubbles;
        self.prefs.save();
        cx.notify();
    }

    pub(super) fn toggle_read_receipts_pref(&mut self, cx: &mut Context<Self>) {
        self.prefs.read_receipts = !self.prefs.read_receipts;
        self.prefs.save();
        if self.prefs.read_receipts {
            self.mark_open_conversation_read(cx);
        }
        cx.notify();
    }

    /// Height assumed for a message the list hasn't measured yet.
    const TYPICAL_MESSAGE_H: f32 = 80.;

    // ---- Presence: the avatar menu ----

    // ---- Recent reactions, synced with the official client ----

    // ---- Conversation folders: pinning and the muted-chats folder ----

}

impl Focusable for AppRoot {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for AppRoot {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.enter(Pane::Main);
        self.a11y_on = window.is_a11y_active();
        self.player_frame = self.player_frame_image(window);
        self.drop_retired_images(window, cx);
        self.chat_area_w = f32::from(window.viewport_size().width) - self.strip_w() - self.sidebar_target_w();
        self.window_h = f32::from(window.viewport_size().height);
        self.update_badge();
        // Uploads move on their own thread: keep the bars fresh meanwhile.
        if !chat!(self).upload_progress.is_empty() {
            window.request_animation_frame();
        }
        let player_image = self.player_frame.clone();
        // TEAMS_DEBUG_DROPZONE keeps the drop zone up for a look at it.
        if !cx.has_active_drag() && std::env::var_os("TEAMS_DEBUG_DROPZONE").is_none() {
            for pane in &mut self.panes {
                pane.file_drag_over = false;
            }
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
                    reflow_log(&format!("{label}; autoscroll {}", chat!(self).autoscroll.is_some()));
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
        self.settle_pane_pending(window, cx);
        if let Some(text) = self.pending_prefill_status.take() {
            let handle = self.status_input.read(cx).focus_handle(cx);
            self.status_input
                .update(cx, |state, cx| state.set_value(&text, window, cx));
            window.focus(&handle, cx);
        }

        self.window_active = window.is_window_active();
        // Reactor-bar hover grace: unmount only after the pointer has been
        // off both the bubble and the bar for a beat. While the message's
        // menu or picker is open the bar is pinned; when that closes, the
        // grace starts (a move over the bubble or bar re-arms it).
        let pane_animating = self.tick_pane(window, cx);
        // The thread pane, drawn inside this one's transcript, settles and
        // ticks here too.
        if chat!(self).open_thread.is_some() {
            let prev = self.pane;
            self.enter(Pane::Thread);
            self.settle_pane_pending(window, cx);
            self.tick_pane(window, cx);
            self.enter(prev);
        }
        self.tick_profile_hover(window, cx);
        // Step any eased wheel scroll; keep frames coming while one is live.
        let animating = self.sidebar_smooth.tick(&ScrollTarget::from(self.sidebar_scroll.base_handle()))
            | self.cal_smooth.tick(&ScrollTarget::from(&self.cal_scroll))
            | self.settings_smooth.tick(&ScrollTarget::from(&self.settings_scroll))
            | self.event_body_smooth.tick(&ScrollTarget::from(&self.event_body_scroll))
            | self.event_tracking_smooth.tick(&ScrollTarget::from(&self.event_tracking_scroll))
            | self.event_preview_smooth.tick(&ScrollTarget::from(&self.event_preview_scroll))
            | self.viewer_smooth.tick(&uniform_target(&self.viewer_scroll))
            | self.emoji_smooth.tick(&uniform_target(&self.emoji_scroll))
            | self.activity_smooth.tick(&ScrollTarget::from(self.activity_scroll.base_handle()))
            | self.gif_smooth.tick(&uniform_target(&self.gif_scroll));
        if animating {
            window.request_animation_frame();
        }
        self.frame_expected = animating || pane_animating || self.sidebar_slide.is_some() || self.frame_flash.is_some();
        // A calendar gesture held at the grid's edge scrolls it.
        self.cal_drag_autoscroll(window, cx);
        // Themes an Open VSX install produced arrive without the window; take them here.
        if let Some(themes) = self.theme_install_pending.take() {
            self.install_themes(themes, window, cx);
        }
        let t = Theme::current(cx);
        let body = match self.view {
            // (With the status toast over it: a move's Undo, a refusal.)
            AppView::Calendar => {
                let calendar = self.render_calendar(cx).into_any_element();
                div().relative().size_full().child(calendar).children(self.render_toast(0., cx)).into_any_element()
            }
            AppView::Activity => self.render_activity_view(cx),
            AppView::Recordings => self.render_recordings(cx),
            AppView::Chat if chat!(self).channel_files.is_some() => self.render_files_panel(cx).into_any_element(),
            AppView::Chat => self.render_transcript(cx).into_any_element(),
        };
        let main = v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .relative()
            .bg(t.canvas)
            .child(crate::ui::grain::grain())
            .child(self.render_topbar(window, cx))
            .child(
                div()
                    .id("main-view")
                    // What the window is showing, and of a chat, which.
                    .a11y_group(match self.view {
                        AppView::Calendar => "Calendar".to_string(),
                        AppView::Activity => "Activity".to_string(),
                        AppView::Recordings => "Recordings".to_string(),
                        AppView::Chat => self.shown_name(&self.chat_at(Pane::Main).selected_title),
                    })
                    .flex_1()
                    .min_h_0()
                    .child(body),
            );

        // Waku-style panel slide: ease the sidebar's rendered width toward its
        // target; while a tween is live, keep frames coming.
        let target = self.sidebar_target_w();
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

        if std::mem::take(&mut self.sidebar_filter_clear_pending) {
            self.clear_sidebar_filter(window, cx);
        }
        if std::mem::take(&mut self.search_clear_pending) {
            self.search.update(cx, |state, cx| state.set_value("", window, cx));
        }
        if let Some(forward) = self.forward.as_mut() {
            if std::mem::take(&mut forward.focus_to) {
                let handle = self.forward_to_input.read(cx).focus_handle(cx);
                window.focus(&handle, cx);
            }
            // The dialog's message box, drawn in this window, settles here.
            let prev = self.pane;
            self.enter(Pane::Forward);
            self.settle_pane_pending(window, cx);
            self.enter(prev);
        }
        if self.search_open && std::mem::take(&mut self.search_focus_pending) {
            let handle = self.search.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
        if self.gif_picker.is_some() && std::mem::take(&mut self.gif_focus_pending) {
            let handle = self.gif_search.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
        if self.picker_pane().is_some() && std::mem::take(&mut self.emoji_focus_pending) {
            let handle = self.emoji_search.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
        if self.rename_dialog.is_some() && std::mem::take(&mut self.rename_focus_pending) {
            let handle = self.rename_input.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
        if self.new_event.is_some() && std::mem::take(&mut self.new_event_focus_pending) {
            let handle = self.event_title_input.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
        if let Some(optional) = self.attendee_clear_pending.take() {
            let input = if optional { &self.event_optional_input } else { &self.event_attendee_input };
            input.update(cx, |state, cx| state.set_value("", window, cx));
        }
        if let Some(optional) = self.attendee_focus_pending.take().filter(|_| self.new_event.is_some()) {
            let input = if optional { &self.event_optional_input } else { &self.event_attendee_input };
            let handle = input.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
        if let Some((title, start, end)) = self.cal_quick_pending.take() {
            self.open_quick_event((start, end), Some(title), window, cx);
        }
        if self.cal_find && std::mem::take(&mut self.cal_find_focus_pending) {
            let handle = self.cal_find_input.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
        if self.new_section_dialog.is_some() && std::mem::take(&mut self.new_section_focus_pending) {
            let handle = self.section_name_input.read(cx).focus_handle(cx);
            window.focus(&handle, cx);
        }
        if std::mem::take(&mut self.video_focus_pending) && self.video_player.is_some() {
            window.focus(&self.video_focus, cx);
        }
        if std::mem::take(&mut self.org_focus_pending) && self.org_modal.is_some() {
            window.focus(&self.org_focus, cx);
        }
        self.sync_composer_placeholders(window, cx);
        // Settings float over the app, under the dialogs they open.
        let settings = self.settings_page.is_some().then(|| self.render_settings(window, cx));
        let content = div()
            .size_full()
            .relative()
            .bg(t.canvas)
            // Whatever happens in this window happens to the main pane,
            // unless the meeting's chat panel claims it (drawn in here when
            // the call has no window of its own).
            .child(self.pane_scope(Pane::Main, cx))
            .capture_key_down(cx.listener(|this, _: &gpui::KeyDownEvent, _, _| this.enter(Pane::Main)))
            .child(crate::ui::grain::grain())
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
                this.enter_focused_pane(window, cx);
                if this.move_stash_highlight(false, cx) {
                    cx.stop_propagation();
                    return;
                }
                if chat!(this).mention_picker.is_some() {
                    this.move_mention_selection(-1, cx);
                    cx.stop_propagation();
                    return;
                }
                if this.move_emoji_completion(-1, cx) {
                    cx.stop_propagation();
                    return;
                }
                let composer_empty_and_focused = {
                    let input = chat!(this).input.read(cx);
                    input.value().trim().is_empty() && input.focus_handle(cx).is_focused(window)
                };
                if this.view != AppView::Chat || chat!(this).editing_msg.is_some() || !composer_empty_and_focused {
                    return;
                }
                if let Some(ix) = chat!(this).messages.iter().rposition(|m| m.from_me && m.recording.is_none() && !m.pending) {
                    this.start_edit(MsgLoc::Feed(ix), cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &gpui_component::input::MoveDown, window, cx| {
                this.enter_focused_pane(window, cx);
                if this.forward_to_focused(window, cx) {
                    this.forward_move(true, cx);
                    cx.stop_propagation();
                } else if this.move_stash_highlight(true, cx) {
                    cx.stop_propagation();
                } else if chat!(this).mention_picker.is_some() {
                    this.move_mention_selection(1, cx);
                    cx.stop_propagation();
                } else if this.move_emoji_completion(1, cx) {
                    cx.stop_propagation();
                }
            }))
            // Tab completes the picker's chosen person (the composer binds
            // it to indenting, which a mention in progress outranks).
            .capture_action(cx.listener(|this, _: &gpui_component::input::IndentInline, window, cx| {
                this.enter_focused_pane(window, cx);
                // Tab in the note for a draft's writer does nothing: it
                // is not the box's, and left alone it moved the keyboard
                // to the box, where the rest of a note was typed and
                // Enter sent it to the chat (seen in a test copy, the
                // notes chat, 2026-12-03).
                if this.suggested_note_focused(window, cx) {
                    cx.stop_propagation();
                    return;
                }
                if chat!(this).mention_picker.is_some() {
                    this.pick_selected_mention(cx);
                    cx.stop_propagation();
                } else if this.pick_selected_emoji_completion(cx) {
                    cx.stop_propagation();
                } else if this.accept_suggested_hint(cx) {
                    // (The draft offered in the empty box, as T3 Code's Tab.)
                    cx.stop_propagation();
                }
            }))
            // The stash's list: Mod+Backspace deletes its highlighted
            // message (the box, empty while the list is open, has no word
            // for the key to take).
            .capture_action(cx.listener(|this, _: &gpui_component::input::DeleteToPreviousWordStart, window, cx| {
                this.enter_focused_pane(window, cx);
                if this.delete_highlighted_stash(cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &gpui_component::input::Escape, window, cx| {
                this.enter_focused_pane(window, cx);
                if this.suggested_note_focused(window, cx) {
                    this.close_suggested_note(cx);
                    cx.stop_propagation();
                } else if this.stash_menu_open_here() {
                    this.close_stash_menu(cx);
                    cx.stop_propagation();
                } else if this.suggested_list_open_here() {
                    this.close_suggested_list(cx);
                    cx.stop_propagation();
                } else if chat!(this).mention_picker.is_some() {
                    this.set_mention_picker(None, cx);
                    cx.stop_propagation();
                } else if this.close_emoji_completion(cx) {
                    cx.stop_propagation();
                } else if this.hush_suggested_hint(cx) {
                    cx.stop_propagation();
                } else if this.sidebar_filter_focused(window, cx) {
                    // Escape clears the filter, then leaves the field.
                    if this.sidebar_filter.is_empty() {
                        window.focus(&this.focus_handle, cx);
                    } else {
                        this.clear_sidebar_filter(window, cx);
                    }
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &gpui_component::input::Enter, window, cx| {
                this.enter_focused_pane(window, cx);
                // (With a text box focused under the delete dialog, Enter
                // answers the dialog.)
                if this.confirm_open_delete(cx) {
                    cx.stop_propagation();
                } else if this.search_open {
                    this.run_highlighted_palette_item(window, cx);
                    cx.stop_propagation();
                } else if this.forward_to_focused(window, cx) {
                    this.forward_pick_highlighted(window, cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &gpui_component::input::Backspace, window, cx| {
                this.enter_focused_pane(window, cx);
                // Backspace on an empty field takes back the last person
                // picked for a group, else steps a submenu back to the root.
                // In the composer, right after a chip, it trims a mention's
                // name or takes the chip out.
                if !this.search_open && this.view == AppView::Chat && this.backspace_into_chip(window, cx) {
                    cx.stop_propagation();
                } else if this.search_open && this.search_query.is_empty() && this.search_mode == SearchMode::NewGroup && this.group_draft.pop().is_some() {
                    cx.notify();
                    cx.stop_propagation();
                } else if this.search_open && this.search_query.is_empty() && this.search_mode != SearchMode::All {
                    this.enter_search_mode(SearchMode::All, window, cx);
                    cx.stop_propagation();
                } else if this.forward_to_focused(window, cx) && this.forward_unpick_last(cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &gpui_component::input::MoveUp, window, cx| {
                this.enter_focused_pane(window, cx);
                if this.forward_to_focused(window, cx) {
                    this.forward_move(false, cx);
                    cx.stop_propagation();
                } else if this.search_open {
                    this.search_ix = this.search_ix.saturating_sub(1);
                    this.follow_palette_selection(true, cx);
                    cx.notify();
                    cx.stop_propagation();
                } else if this.sidebar_filter_focused(window, cx) && !this.sidebar_filter.is_empty() {
                    this.sidebar_filter_ix = this.sidebar_filter_ix.saturating_sub(1);
                    cx.notify();
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &gpui_component::input::MoveDown, window, cx| {
                this.enter_focused_pane(window, cx);
                if this.search_open {
                    let n = this.palette_item_count(cx);
                    if n > 0 {
                        this.search_ix = (this.search_ix + 1).min(n - 1);
                    }
                    this.follow_palette_selection(false, cx);
                    cx.notify();
                    cx.stop_propagation();
                } else if this.sidebar_filter_focused(window, cx) && !this.sidebar_filter.is_empty() {
                    let n = this.sidebar_matches().len();
                    if n > 0 {
                        this.sidebar_filter_ix = (this.sidebar_filter_ix + 1).min(n - 1);
                    }
                    cx.notify();
                    cx.stop_propagation();
                }
            }))
            // Files dropped onto the window off the drop zone (its margin,
            // or with no chat open): the same staging.
            .on_drop(cx.listener(|this, paths: &gpui::ExternalPaths, window, cx| {
                let pane = this.drop_pane(window.mouse_position());
                this.enter(pane);
                this.drop_files(paths, window, cx)
            }))
            // Files carried over the window light the drop zone of the
            // chat under them (the main chat, or a call's chat beside the
            // call drawn in this window); the drag leaving the window (or
            // ending) puts it out, see `render`.
            .on_drag_move(cx.listener(|this, ev: &gpui::DragMoveEvent<gpui::ExternalPaths>, _, cx| {
                let pane = this.drop_pane(ev.event.position);
                this.enter(pane);
                this.light_drop_zone(pane, cx);
            }))
            // Pasted images are staged on the composer; text falls through
            // to the input as usual.
            .capture_action(cx.listener(|this, _: &gpui_component::input::Paste, window, cx| {
                if this.paste_into_composer(window, cx) {
                    cx.stop_propagation();
                }
            }))
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                let ks = &ev.keystroke;
                // The commands' shortcuts (Settings, Keybindings; the
                // defaults are mostly the official client's).
                if let Some(command) = this.prefs.keybindings.command_for(&crate::ui::keymap::key_press(ks), this.call.is_some()) {
                    if this.run_command(command, window, cx) {
                        cx.stop_propagation();
                        return;
                    }
                }
                if ks.key == "space" && this.video_player.is_some() && this.video_focus.is_focused(window) {
                    // Space plays and pauses the video that has focus.
                    if let Some(p) = this.video_player.as_mut().and_then(|v| v.player.as_mut()) {
                        p.toggle();
                    }
                    cx.notify();
                    cx.stop_propagation();
                } else if this.view == AppView::Calendar
                    && this.settings_page.is_none()
                    && this.top_layer().is_none()
                    && this.focus_handle.is_focused(window)
                    && this.cal_drag.is_none()
                    && this.cal_key(&ks, window, cx)
                {
                    // The calendar's own keys, with nothing else focused.
                    cx.stop_propagation();
                } else if ks.key == "enter" && this.confirm_open_delete(cx) {
                    // Enter answers the delete dialog.
                    cx.stop_propagation();
                } else if ks.key == "escape" {
                    // Escape peels the topmost layer, then the contexts that
                    // aren't layers: search, an inline player, the composer's
                    // edit/reply/attachments, an open thread.
                    // (First of all it calls off a calendar gesture.)
                    if this.cancel_cal_drag(cx) {
                    } else if let Some(layer) = this.top_layer() {
                        this.close_layer(layer, cx);
                    } else if this.search_open {
                        this.close_search(cx);
                    } else if chat!(this).channel_files.is_some() {
                        chat!(this).channel_files = None;
                        cx.notify();
                    } else if this.video_player.is_some() {
                        this.close_layer(overlay::Layer::VideoPlayer, cx);
                    } else if chat!(this).editing_msg.is_some() || chat!(this).composing_reply.is_some() || !chat!(this).pending_images.is_empty() {
                        this.cancel_compose_context(cx);
                    } else if chat!(this).open_thread.is_some() {
                        this.set_open_thread(None, cx);
                        cx.notify();
                    } else {
                        return;
                    }
                    cx.stop_propagation();
                }
            }))
            .child(
                h_flex()
                    .size_full()
                    .children((!self.prefs.teams_in_sidebar).then(|| self.render_strip(cx)))
                    .when(width > 0.5, |r| r.child(div().w(px(width)).h_full().flex_none().overflow_hidden().child(self.render_sidebar_view(cx))))
                    .child(main),
            )
            .when(self.search_open, |d| d.child(self.render_search_overlay(cx)))
            .when_some(self.event_modal.clone(), |d, e| d.child(self.render_event_modal(&e, window.viewport_size(), cx)))
            .when(self.cal_help, |d| d.child(self.render_cal_help(cx)))
            .when(self.cal_find, |d| d.child(self.render_cal_find(cx)))
            .children(self.render_chat_overlays(Pane::Main, window, cx))
            .children(self.render_chat_overlays(Pane::Thread, window, cx))
            .children(if self.call.is_some() && !self.call_in_own_window() { self.render_chat_overlays(Pane::Meeting, window, cx) } else { Vec::new() })
            .children(self.render_global_overlays(Pane::Main, window, cx))
            .when_some(self.event_menu.clone(), |d, (ev, pos)| d.child(self.render_event_menu(ev, pos, cx)))
            .when_some(self.link_menu.clone(), |d, (url, pos)| d.child(self.render_link_menu(url, pos, cx)))
            .when_some(self.sidebar_menu.clone(), |d, m| d.child(self.render_sidebar_menu(m, cx)))
            .when_some(self.snooze_menu.clone(), |d, (id, pos)| d.child(self.render_snooze_menu(id, pos, cx)))
            .when_some(self.presence_menu, |d, pos| d.child(self.render_presence_menu(pos, cx)))
            .when_some(self.duration_dialog, |d, draft| d.child(self.render_duration_dialog(draft, cx)))
            .when_some(self.new_section_dialog.clone(), |d, conv| d.child(self.render_new_section_dialog(conv, cx)))
            .when_some(self.rename_dialog.clone(), |d, conv| d.child(self.render_rename_dialog(conv, cx)))
            .when_some(self.add_member_dialog.clone(), |d, (conv, person)| d.child(self.render_add_member_dialog(conv, person, cx)))
            .when_some(self.forward.as_ref(), |d, forward| d.child(self.render_forward_dialog(forward, cx)))
            // (Its box's emoji picker, over it.)
            .children(if self.forward.is_some() { self.render_chat_overlays(Pane::Forward, window, cx) } else { Vec::new() })
            .when_some(self.calendars_menu, |d, pos| d.child(self.render_calendars_menu(pos, cx)))
            .when_some(self.org_modal.clone(), |d, state| d.child(self.render_org_modal(state, window, cx)))
            .when(!self.call_in_own_window(), |d| d.when_some(self.matting_setup.clone(), |d, s| d.child(self.render_matting_setup(&s, cx))))
            .children(settings)
            .when(self.add_theme_open, |d| d.child(self.render_add_theme_dialog(cx)))
            .children(self.render_new_custom_emoji_dialog(cx))
            .when_some(self.new_event.clone(), |d, draft| d.child(self.render_new_event(draft, window, cx)))
            .when_some(self.recap.clone(), |d, view| d.child(self.render_recap(&view, cx)))
            .when_some(self.text_viewer.clone(), |d, view| d.child(self.render_text_viewer(&view, cx)))
            .when_some(self.sheet_viewer.clone(), |d, view| d.child(self.render_sheet_viewer(&view, cx)))
            .when(self.video_player.as_ref().is_some_and(|v| !v.inline), |d| d.child(self.render_video_player(player_image.clone(), cx)))
            .when(self.call.is_some() && !self.call_in_own_window(), |d| d.child(self.render_call_overlay(window, cx)))
            .when(self.prejoin.is_some() && !self.call_in_own_window(), |d| d.child(self.render_prejoin(window, cx)));
        let content = self.with_frame_hud(self.with_autoscroll(content, cx), window);
        self.note_render_time(render_started);
        super::chrome::window_frame(content.into_any_element(), window, cx)
    }
}

impl AppRoot {
    /// The layers `pane` can open over its chat (its menus and pickers),
    /// drawn in whichever window the pane is in.
    pub(super) fn render_chat_overlays(&mut self, pane: Pane, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let prev = self.pane;
        self.enter(pane);
        let mut out: Vec<AnyElement> = Vec::new();
        if let Some((id, pos)) = chat!(self).reaction_picker.clone() {
            out.push(self.render_reaction_picker(id, pos, cx).into_any_element());
        }
        if let Some((loc, pos)) = chat!(self).msg_menu.clone() {
            out.push(self.render_msg_menu(loc, pos, window, cx).into_any_element());
        }
        if let Some(pos) = chat!(self).members_menu {
            out.push(self.render_members_menu(pos, cx).into_any_element());
        }
        if let Some(confirm) = chat!(self).delete_confirm.clone() {
            out.push(self.render_delete_confirm(confirm, cx));
        }
        self.enter(prev);
        out
    }

    /// The layers not bound to a pane (the profile card, the GIF picker,
    /// the lightbox and its image menu), drawn in the window of the pane
    /// that opened them: `home` is the window's own pane.
    pub(super) fn render_global_overlays(&mut self, home: Pane, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out: Vec<AnyElement> = Vec::new();
        // A ringing call's card, in the main window, above everything else.
        if home == Pane::Main {
            out.extend(self.render_incoming_call(cx));
            out.extend(self.render_mcp_approval(cx));
        }
        // The thread pane is drawn inside the main window.
        let opened_in = match self.overlays_pane {
            Pane::Thread => Pane::Main,
            p => p,
        };
        if opened_in != home {
            return out;
        }
        let prev = self.pane;
        self.enter(self.overlays_pane);
        if let Some(state) = self.profile_card.clone() {
            out.push(self.render_profile_card(state, cx).into_any_element());
        }
        if let Some(pos) = self.gif_picker {
            out.push(self.render_gif_picker(pos, cx).into_any_element());
        }
        if let Some(oid) = self.lightbox.clone() {
            out.push(self.render_lightbox(&oid, window, cx).into_any_element());
        }
        // Above the lightbox: the image menu opens from there too.
        if let Some((oid, pos)) = self.image_menu.clone() {
            out.push(self.render_image_menu(oid, pos, cx).into_any_element());
        }
        self.enter(prev);
        out
    }

}

// ---- view-model builders ----

/// A stable (background, foreground) color pair derived from a key (a user id
/// where available, so two people with the same initials still differ).
pub(super) fn avatar_colors(seed: &str) -> (Hsla, Hsla) {
    (hsla(teams_model::avatar_hue(seed), 0.5, 0.45, 1.0), hsla(0.0, 0.0, 1.0, 1.0))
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
    subtitle: Option<AnyElement>,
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
                            .child(s),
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
    if cfg!(target_os = "macos") {
        return h_flex(); // AppKit owns the traffic lights in the native titlebar.
    }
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
                .a11y_button("Minimize")
                .hover(|d| d.bg(t.overlay))
                .on_click(cx.listener(|_, _, window, _| window.minimize_window())),
        )
        .child(
            button("wc-max", max_icon)
                .a11y_button(if window.is_maximized() { "Restore" } else { "Maximize" })
                .hover(|d| d.bg(t.overlay))
                .on_click(cx.listener(|_, _, window, cx| {
                    window.zoom_window();
                    cx.notify();
                })),
        )
        .child(
            button("wc-close", IconName::WindowClose)
                .a11y_button(match close {
                    CloseAction::Window => "Close",
                    CloseAction::EndCall => "Leave the call",
                    CloseAction::CancelPrejoin => "Cancel",
                })
                .hover(move |d| d.bg(t.danger_soft))
                .on_click(cx.listener(move |this, _, window, cx| match close {
                    CloseAction::Window => window.remove_window(),
                    CloseAction::EndCall => this.end_call(cx),
                    CloseAction::CancelPrejoin => this.cancel_prejoin(cx),
                })),
        )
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

