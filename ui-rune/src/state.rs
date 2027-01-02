//! A window's state: a handle on the model (what Teams holds, as the cache
//! had it and the service tells it since), which the app's windows share
//! (`host.rs`), the window's own UI state, and its services. One state per
//! window.

use std::collections::HashMap;

use rune::Tx;
use teams_model::sidebar::SidebarTree;
use teams_model::{ChatVm, FolderVm, MessageVm, SideRow, TeamVm};

use crate::services::{Backend, Cache, Role, Services, Snapshot};
use crate::status::{Link, Status};
use crate::sync::{ConvNet, SyncState};

/// How many of Recent's chats show at first, and how many more each
/// "Show more" adds (the GPUI app's `RECENT_PAGE`).
pub const RECENT_PAGE: usize = 20;

pub struct Teams {
    pub m: crate::host::Shared,
    pub ui: WinUi,
    pub svc: Services,
}

/// What Teams holds, as far as the app knows it.
pub struct Model {
    /// Who is signed in; empty offline.
    pub me: Me,
    /// What this window reads of the GPUI app's prefs.json.
    pub prefs: crate::prefs::Prefs,
    /// What prefs.json was when the window started (one unreadable is
    /// never written over).
    pub prefs_file: crate::prefs::PrefsFile,
    pub sidebar: Sidebar,
    /// By [`Pane`].
    pub panes: [PaneModel; Pane::COUNT],
    /// Where the window is with the service: tokens, what was seen.
    pub sync: SyncState,
    /// What the status line says.
    pub status: Status,
    /// Who is typing where, from the push channel.
    pub typing: crate::transcript::Typing,
    /// The pictures: people's, messages', emoji art.
    pub media: crate::media::Media,
    /// People's presence.
    pub people: crate::people::People,
    /// How far the others had read each conversation, as the GPUI app
    /// last saved it (`read-horizons.json`, read only) and the service has
    /// told since.
    pub read_horizons: HashMap<String, i64>,
    /// People's cards and org charts, as the service gave them.
    pub cards: crate::profile::Cards,
    /// The signed-in user's tenant (empty offline): a channel's link names
    /// it.
    pub tenant: String,
    /// What the composers keep across chat switches: drafts, what each
    /// chat staged, channels' rosters, the emoji table.
    pub compose: crate::composer::ComposeModel,
    /// The emoji: the catalog, custom emoji, recent reactions.
    pub emoji: crate::reactions::EmojiBook,
    /// The activity feed, the mentions feed's marks, the threads we
    /// follow.
    pub activity: crate::activity::ActivityModel,
    /// Our follow of each channel thread (by its root), from the posts
    /// loaded.
    pub follows: HashMap<String, teams_model::vm::ThreadFollow>,
    /// The sidebar's sections as the folder service holds them, with the
    /// version a change names; `None` until they load.
    pub folders: Option<teams_core::api::models::FoldersResponse>,
    /// The calendar's events, calendars and working hours.
    pub calendar: crate::calendar::CalModel,
    /// The meeting reminders and the stack's meetings.
    pub reminders: crate::reminders::RemindersModel,
    /// What shared files' cards show of them, by link.
    pub previews: crate::viewers::Previews,
    /// The call, its pre-join screen, a call ringing.
    pub call: crate::call::CallModel,
    /// The app's windows: the main one and the meeting's, their focus.
    pub windows: crate::windows::Windows,
    /// All signed-in accounts (shared across slots, never swapped).
    pub accounts: crate::accounts::Accounts,
}

/// The signed-in user, from the session the GPUI app saved.
#[derive(Clone, Debug, Default)]
pub struct Me {
    /// The AAD object id.
    pub id: String,
    pub name: String,
}

impl Me {
    pub fn mri(&self) -> String {
        format!("8:orgid:{}", self.id)
    }
}

/// The UI's own state, which Teams doesn't hold.
pub struct WinUi {
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) resume: Option<crate::resume::Resume>,
    #[cfg(target_arch = "wasm32")]
    pub(crate) web: crate::web::Browser,
    /// How many of Recent's chats the sidebar lists before "Show more".
    pub recent_shown: usize,
    /// Whether the window has the keyboard focus: a message arriving in the
    /// open chat is seen then, and doesn't mark it unread.
    pub focused: bool,
    /// By [`Pane`]: whether its transcript shows its newest message.
    pub at_bottom: [bool; Pane::COUNT],
    /// The view shown, the sidebar's width and fold, its filter.
    pub shell: crate::shell::Shell,
    /// The transcripts' own state: jumps under way, the jump button, what
    /// a copy reads.
    pub transcript: crate::transcript::TranscriptUi,
    /// The poll clock, as of the last poll.
    pub clock: crate::timers::Clock,
    /// Timers on that clock, which the poll fires.
    pub timers: crate::timers::Timers,
    /// The floating layers open over the window (the lightbox, and the
    /// menus, pickers and dialogs as they are drawn).
    pub layers: crate::layers::Layers,
    /// The search palette.
    pub palette: crate::palette::Palette,
    /// The notice, and the fields the dialogs type into.
    pub menus: crate::menus::MenusUi,
    /// By [`Pane`]: its composer.
    pub composer: [crate::composer::Composer; Pane::COUNT],
    pub forward: Option<crate::forward::Forward>,
    pub forward_query: rune::TextEdit,
    /// Reactions' own state: the hover bar, the chips' lists, the picker.
    pub reacts: crate::reactions::ReactUi,
    /// The GIF picker's search.
    pub gifs: crate::gifs::GifUi,
    /// The thread panel's width: prefs.json's, then as dragged here.
    pub thread_w: f32,
    /// The chat area's width as last laid out: whether an open thread
    /// takes it whole, so the channel's transcript under it isn't drawn.
    pub chat_area_w: f32,
    /// A sidebar row being dragged, from its press until it is let go.
    pub side_drag: Option<crate::sidebar_drag::SideDrag>,
    /// The open channel's Files tab, while it shows.
    pub files: Option<crate::files::FilesPanel>,
    /// The Activity view's tab, and the sidebar's stack of its cards.
    pub activity: crate::activity::ActivityUi,
    /// The calendar's view, days, clock and gestures.
    pub cal: crate::calendar::CalUi,
    /// The new event form's fields.
    pub new_event: crate::new_event::NewEventUi,
    /// The settings page, while it shows, and its fields.
    pub settings: crate::settings::SettingsUi,
    /// Where this window stands with a call drawn in it: whether its tick
    /// is armed here, whether it has taken the call up.
    pub call_here: crate::call::window::Here,
    /// The window beside this one: what of its changes this one has drawn,
    /// what of its own that one has been told.
    pub sibling: crate::windows::Sibling,
    /// This window's wake (its `AppSpec::setup`'s; none headless).
    pub wake: Option<rune::Waker>,
    /// The meeting recordings' recaps: their transcripts, the search.
    pub recaps: crate::recap::Recaps,
    /// The Recordings view combines local recordings and Teams recaps.
    pub recordings: crate::recordings::RecordingsUi,
    /// The long lists' overlay scrollbars, and a middle-click autoscroll
    /// while one runs.
    pub scrollbars: crate::scrollbar::Scrollbars,
    pub autoscroll: Option<crate::autoscroll::Session>,
    /// The address to show beside the hovered link.
    pub link_under: Option<crate::html_view::LinkUnder>,
}

/// The meeting window can refresh the main sidebar too. Remember when
/// Activity is open even if only a reaction is unread and we show chats.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SidebarList {
    Normal,
    ActivityFallback,
    UnreadConversations,
}

/// The sidebar's chat tree, and the rows its list draws from it.
pub struct Sidebar {
    pub folders: Vec<FolderVm>,
    pub recent: Vec<ChatVm>,
    pub teams: Vec<TeamVm>,
    /// The folder service's whole order of folders, system ones among
    /// them, as the last whole `/updates` gave it (none from the cache): a
    /// reorder of the user's sections is sent in it.
    pub folder_order: Vec<String>,
    /// Chat titles use object IDs for people and full MRIs for bots.
    pub names: HashMap<String, String>,
    pub(crate) bots: HashMap<String, teams_core::api::client::BotProfile>,
    /// Open or closed, by section key or team id (a key not here is the
    /// row's default).
    pub expanded: HashMap<String, bool>,
    /// The rows, from [`Sidebar::refresh`].
    pub rows: Vec<SideRow>,
    /// Bumped whenever `rows` is rebuilt, so the list knows its keys may
    /// have changed.
    pub rev: u64,
    /// How many of Recent's chats the main window lists, and its filter,
    /// as the rows were last made: the meeting window rebuilds the rows
    /// (a name it learned) as the main window lists them.
    pub listed: (usize, String),
    list: SidebarList,
    pub team_space: Option<String>,
}

/// A chat pane: the main one, a channel post's thread in the panel beside
/// it (the chain's own conversation, `<channel>;messageid=<root>`), and a
/// call's chat in the panel beside its stage.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pane {
    Main,
    Thread,
    Meeting,
    Forward,
}

impl Pane {
    pub const COUNT: usize = 4;
    pub const ALL: [Pane; Pane::COUNT] = [Pane::Main, Pane::Thread, Pane::Meeting, Pane::Forward];

    pub fn ix(self) -> usize {
        self as usize
    }

    /// The key of the pane's column, and so of its transcript's scroll
    /// viewport (`pane-main/transcript-scroll-area/transcript`).
    pub fn key(self) -> &'static str {
        match self {
            Pane::Main => "pane-main",
            Pane::Thread => "pane-thread",
            Pane::Meeting => "pane-meeting",
            Pane::Forward => "pane-forward",
        }
    }

    pub fn transcript_key(self) -> String {
        format!("{}/transcript-scroll-area/transcript", self.key())
    }
}

/// What a pane shows.
#[derive(Default)]
pub struct PaneModel {
    /// The conversation open in it.
    pub conv: Option<OpenConv>,
    /// Bumped on every open and every change to its messages, so the
    /// transcript's rows are keyed afresh even when the count stays.
    pub rev: u64,
}

pub struct OpenConv {
    pub id: String,
    pub title: String,
    pub history: History,
    /// A channel's replies by root id: a channel shows its roots.
    pub threads: HashMap<String, Vec<MessageVm>>,
    /// Its loads from the service.
    pub net: ConvNet,
    /// Where it had been read up to when it was opened unread (a message
    /// id): the "New messages" line goes before the first message from
    /// someone else after it.
    pub unread_after: Option<i64>,
    /// How far the others have read it, for the receipts.
    pub reads: crate::transcript::Reads,
}

impl OpenConv {
    /// Its messages, oldest first (none when nothing is known).
    pub fn messages(&self) -> &[MessageVm] {
        match &self.history {
            History::Known(messages) => messages,
            History::NotCached => &[],
        }
    }
}

/// A conversation's messages, as far as they are known.
pub enum History {
    /// Nothing cached for it (a chat the GPUI app never opened), and
    /// nothing loaded yet.
    NotCached,
    /// Oldest first: what the GPUI app cached, then what the service gave.
    Known(Vec<MessageVm>),
}

impl Teams {
    /// A window over `cache`, offline: its sidebar, and the chat `open`
    /// names (or else the one the cached sidebar had selected) open in the
    /// main pane.
    pub fn from_cache(cache: Cache, open: Option<String>) -> Teams {
        let (sidebar, selected, saved) = Sidebar::from_cache(&cache);
        let (prefs, prefs_file) = crate::prefs::Prefs::read(&cache);
        let ui = WinUi::fresh(&prefs, &cache);
        let media = crate::media::Media::quiet(cache.images_dir(), crate::media::Limits::DEFAULT)
            .with_emoji_dir(cache.emoji_dir())
            .with_bundled(crate::reactions::bundled_art());
        let read_horizons = cache.load(crate::sync::READ_HORIZONS).unwrap_or_default();
        let compose = crate::composer::ComposeModel::from_cache(&cache);
        let emoji = crate::reactions::EmojiBook::from_cache(&cache);
        let mut sync = SyncState::default();
        sync.updates.saved = saved;
        let mut s = Teams {
            m: crate::host::Shared::new(Model {
                me: Me::default(),
                prefs,
                prefs_file,
                sidebar,
                panes: Default::default(),
                sync,
                status: Status::Offline,
                typing: Default::default(),
                media,
                people: Default::default(),
                read_horizons,
                cards: Default::default(),
                tenant: String::new(),
                compose,
                emoji,
                activity: Default::default(),
                follows: HashMap::new(),
                folders: None,
                calendar: Default::default(),
                reminders: Default::default(),
                previews: Default::default(),
                call: Default::default(),
                windows: Default::default(),
                accounts: Default::default(),
            }),
            ui,
            svc: Services {
                backend: Backend::Offline,
                offline_mode: teams_core::api::Mode::Observer,
                cache,
                read_marks_refused: false,
                desktop: Default::default(),
                mcp: Default::default(),
                sign_out: Default::default(),
                accounts: Default::default(),
            },
        };
        s.refresh_sidebar();
        let open = open.map(|id| (id, None)).or(selected.map(|(id, title)| (id, Some(title))));
        if let Some((id, title)) = open {
            s.open(Pane::Main, &id, title);
        }
        s
    }

    /// This window online, as an observer or the live copy (`online.role`):
    /// signed in as `me`, reading the service through `online` once its
    /// network starts (after the first frame).
    pub fn online(mut self, me: Me, online: crate::services::Online) -> Teams {
        self.m.write().me = me;
        self.m.write().status = match &online.role {
            Role::Observer { live_refused } => Status::Observer(Link { live_refused: live_refused.clone(), ..Link::default() }),
            Role::Live => Status::Live(Link::default()),
        };
        self.svc.backend = Backend::Online(online);
        self
    }

    /// This window drawn on screen: its pictures wake it as they decode
    /// (`wake`), and its clock follows the wall between frames.
    pub fn windowed(mut self, wake: rune::Waker) -> Teams {
        self.m.write().media = crate::media::Media::new(wake.clone(), self.svc.cache.images_dir(), crate::media::Limits::DEFAULT)
            .with_emoji_dir(self.svc.cache.emoji_dir())
            .with_bundled(crate::reactions::bundled_art());
        self.ui.clock = crate::timers::Clock::wall();
        // The calendar on the system's clock, and the reminders' dev hook.
        self.ui.cal = crate::calendar::CalUi::system();
        self.ui.recordings.wake_with(wake);
        self.debug_meeting_alert();
        self
    }

    /// Open conversation `id` in `pane` from a tap: as [`Teams::open`], read
    /// here (its badge clears, as the GPUI app's does on open), its newest
    /// page asked for, and the transcript landing at its newest message at
    /// once, with no growth animation, unread or not, as the GPUI app's
    /// (its "New messages" line is drawn wherever it falls). A reused
    /// viewport keeps its offset otherwise (only a new one opens at its
    /// end). The conversation already open is left where the reader is,
    /// as the GPUI app's `select_conversation` leaves it. Either way the
    /// composer takes the keyboard, ready to type into.
    pub fn select(&mut self, pane: Pane, id: &str, tx: &mut Tx) {
        self.select_titled(pane, id, None, tx);
    }

    /// [`Teams::select`], titled `title` when the sidebar doesn't list it
    /// (a person's new 1:1, a found message's chat).
    pub fn select_titled(&mut self, pane: Pane, id: &str, title: Option<String>, tx: &mut Tx) {
        if pane == Pane::Main {
            self.ui.shell.dismiss_drawer();
        }
        self.focus_composer(pane);
        if self.open_id(pane).as_deref() == Some(id) {
            return;
        }
        self.open(pane, id, title);
        if self.m.write().sidebar.set_unread(id, false) {
            self.refresh_sidebar();
        }
        self.load_messages(pane, false);
        // The spinner's timer, should the page be slow to come.
        self.wake_for_timers(tx);
        // The live copy's sidebar.json names the chat open.
        self.persist_sidebar();
        tx.settle();
        self.list_to_end_now(crate::scrollbar::Surface::Transcript(pane), tx);
    }

    /// Open conversation `id` in `pane` with the messages (and a channel's
    /// replies) the cache holds for it. Its title is the sidebar's, else
    /// `title`, else the id. The composer keeps the chat left's draft and
    /// takes this one's.
    pub fn open(&mut self, pane: Pane, id: &str, title: Option<String>) {
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            self.reveal_sample_chat(id);
        }
        if pane == Pane::Main && self.open_id(Pane::Main).as_deref() != Some(id) {
            self.main_conv_left();
        }
        if pane == Pane::Main {
            let team = self.m.read().sidebar.team_of(id).map(str::to_owned);
            self.change_space(team);
        }
        // Opening the chat answers its notification.
        self.dismiss_notification(id);
        // A glide or fling of the chat left goes with it, as the GPUI app
        // starts the list's `SmoothScroll` over for another conversation.
        if self.open_id(pane).as_deref() != Some(id) {
            let left = crate::scrollbar::Surface::Transcript(pane);
            self.ui.scrollbars.stop(left);
            self.ui.autoscroll.take_if(|a| a.surface == left);
        }
        self.stash_composer(pane);
        let sidebar_title = self.m.read().sidebar.title_of(id).map(str::to_owned);
        let title = [sidebar_title, title].into_iter().flatten().find(|t| !t.is_empty()).unwrap_or_else(|| id.to_owned());
        let messages = Cache::messages_file(id);
        let replies = Cache::threads_file(id);
        let recent = self.m.write().sync.take_previous_direct(id);
        let preview_pushes = recent.as_ref().map(|_| Default::default());
        let pending = |name: &str| self.svc.writer().and_then(|writer| writer.pending(name));
        let history = match pending(&messages).as_deref() {
            Some(Snapshot::Messages(page)) => History::Known(page.clone()),
            _ => match recent.or_else(|| self.svc.cache.load(&messages)) {
                Some(page) => History::Known(page),
                None if pane == Pane::Thread && !self.svc.online() => self.offline_thread_history(id),
                #[cfg(target_arch = "wasm32")]
                None if !self.svc.online() => History::Known(Vec::new()),
                None => History::NotCached,
            },
        };
        let threads = match pending(&replies).as_deref() {
            Some(Snapshot::Threads(threads)) => threads.clone(),
            _ if preview_pushes.is_some() => HashMap::new(),
            _ => self.svc.cache.load(&replies).unwrap_or_default(),
        };
        // Opened unread: where it was read to, for the "New messages" line.
        let unread_after = self.m.read().sidebar.find(id).filter(|c| c.unread).and_then(|c| c.read_until);
        let reads = crate::transcript::Reads { until: self.m.read().read_horizons.get(id).copied(), ..Default::default() };
        {
            let mut m = self.m.write();
            let p = &mut m.panes[pane.ix()];
            let net = ConvNet { opened_at: p.rev + 1, preview_pushes, ..Default::default() };
            let old = p.conv.replace(OpenConv { id: id.to_owned(), title, history, threads, net, unread_after, reads });
            let rev = p.rev;
            p.rev += 1;
            if pane == Pane::Main {
                m.keep_previous_direct(old, rev);
            }
        }
        self.ui.at_bottom[pane.ix()] = true;
        // A jump into the conversation left goes with it, and its flash,
        // and its "Seen by" list.
        self.ui.transcript.jumps[pane.ix()] = None;
        self.ui.transcript.flash[pane.ix()] = None;
        self.ui.transcript.seen_by[pane.ix()] = None;
        self.restore_composer(pane);
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() && pane == Pane::Main && self.transcript_drawn(pane) {
            self.mark_open_read(pane);
        }
        // (A meeting's chat tells the time to its meeting.)
        if pane == Pane::Main {
            self.set_calendar_clock();
        }
    }

    /// The conversation open in `pane`, if any.
    pub fn open_id(&self, pane: Pane) -> Option<String> {
        self.m.read().open_id(pane).map(str::to_owned)
    }

    /// The panes showing conversation `id`, the thread pane counting when
    /// its chain is one of `id`'s posts (a reply's push names the
    /// channel), as the GPUI app's `panes_showing`. While a parked account's
    /// slot is temporarily mounted in the background, none of its chats are
    /// visible on screen.
    pub fn panes_showing(&self, id: &str) -> Vec<Pane> {
        if self.in_background_account() {
            return Vec::new();
        }
        let chain = format!("{id};messageid=");
        Pane::ALL.into_iter().filter(|p| self.open_id(*p).is_some_and(|open| open == id || open.starts_with(&chain))).collect()
    }

    /// Open or close a section (`default` open) or team (`default` closed).
    pub fn toggle(&mut self, key: &str, default: bool) {
        let open = self.m.read().sidebar.expanded.get(key).copied().unwrap_or(default);
        self.m.write().sidebar.expanded.insert(key.to_owned(), !open);
        self.refresh_sidebar();
        // Folded or opened, it stays so at the live copy's next start.
        self.persist_sidebar();
    }

    /// List the next page of Recent.
    pub fn show_more_recent(&mut self) {
        self.ui.recent_shown += RECENT_PAGE;
        self.refresh_sidebar();
    }

    /// The sidebar's rows made again, as the main window lists them.
    pub fn refresh_sidebar(&mut self) {
        let win = self.m.win();
        let picked = if win == crate::host::Win::Main { self.filter_highlight() } else { None };
        let listed = match win {
            crate::host::Win::Main => (self.ui.recent_shown, self.ui.shell.filter_text().to_owned()),
            crate::host::Win::Meeting => self.m.read().sidebar.listed.clone(),
        };
        let mut m = self.m.write();
        let m = &mut *m;
        let activity = match win {
            crate::host::Win::Main => self.ui.shell.view == teams_model::AppView::Activity && listed.1.trim().is_empty(),
            crate::host::Win::Meeting => m.sidebar.in_activity(),
        };
        let now = chrono::Utc::now().timestamp_millis();
        let unread = activity.then(|| m.activity_sidebar_rows(listed.0, now)).filter(|rows| !rows.is_empty());
        let was_unread = m.sidebar.unread_only();
        let open = m.open_id(Pane::Thread).map(str::to_owned);
        let follows = &m.activity.followed;
        if let Some(mut rows) = unread {
            m.sidebar.list = SidebarList::UnreadConversations;
            rows.insert(0, SideRow::Section { key: "__unread".into(), label: "Unread conversations".into(), expanded: true });
            m.sidebar.rows = crate::threads::with_unread_thread_rows(rows, follows, open.as_deref());
            m.sidebar.rev += 1;
        } else {
            m.sidebar.list = if activity { SidebarList::ActivityFallback } else { SidebarList::Normal };
            m.sidebar.refresh(listed.0, &listed.1, &m.prefs);
            m.sidebar.rows = crate::threads::with_followed_rows(std::mem::take(&mut m.sidebar.rows), follows, open.as_deref(), now);
        }
        if win == crate::host::Win::Main {
            self.ui.shell.reset_sidebar_scroll |= was_unread != m.sidebar.unread_only();
        }
        // A message sorts its chat to the top: the filter's highlight stays
        // on its chat, not on its place.
        if let Some(at) = picked.and_then(|id| crate::shell::conversations(&m.sidebar.rows).position(|row| row == id)) {
            self.ui.shell.filter_ix = at;
        }
        // A filter lists matching conversations without a second row for their drafts.
        if listed.1.is_empty() {
            let drafts = m.compose.suggested.sidebar_rows(m);
            m.sidebar.rows.splice(0..0, drafts);
        }
        m.sidebar.listed = listed;
    }

    pub(crate) fn refresh_team_drafts(&mut self) {
        let visible = {
            let m = self.m.read();
            m.sidebar.listed.1.is_empty() && m.sidebar.shown_team(&m.prefs).is_some()
        };
        if visible {
            self.refresh_sidebar();
        }
    }

    /// The window gained or lost the keyboard focus: the live copy tells
    /// the push channel whether the user is here, and coming back to the
    /// window with a chat open answers that chat's notification, as
    /// clicking it would have.
    pub fn on_focus(&mut self, focused: bool) {
        let win = self.m.win();
        let was = std::mem::replace(&mut self.ui.focused, focused);
        self.m.write().windows.focused[win.ix()] = focused;
        // The meeting window's focus counts as the user's being here, as
        // the GPUI app's `CallWindow` has it; the main window tells.
        if win != crate::host::Win::Main {
            return self.in_main(|s, _| s.report_activity(false));
        }
        if !focused {
            self.release_shortcut_keys();
        }
        // A click that brings this window back must never approve a request.
        #[cfg(not(target_arch = "wasm32"))]
        if !focused {
            self.svc.mcp.keyboard_review = false;
            self.svc.mcp.guard.reset();
        }
        self.report_activity(false);
        if focused && !was && let Some(open) = self.open_id(Pane::Main) {
            self.dismiss_notification(&open);
        }
    }

    /// Whether one of the app's windows has the keyboard focus: this one,
    /// or the other (the GPUI app's `any_window_active`).
    pub fn any_window_focused(&self) -> bool {
        self.ui.focused || self.m.read().windows.focused[self.m.win().other().ix()]
    }
}

impl WinUi {
    /// A window's own state as it opens, under `prefs`, over `cache`.
    pub fn fresh(prefs: &crate::prefs::Prefs, cache: &Cache) -> WinUi {
        WinUi {
            #[cfg(not(target_arch = "wasm32"))]
            resume: None,
            recent_shown: RECENT_PAGE,
            focused: false,
            at_bottom: [true; Pane::COUNT],
            shell: crate::shell::Shell::new(prefs),
            transcript: Default::default(),
            #[cfg(target_arch = "wasm32")]
            web: Default::default(),
            clock: crate::timers::Clock::frames(),
            timers: Default::default(),
            layers: Default::default(),
            palette: Default::default(),
            menus: Default::default(),
            composer: Default::default(),
            forward: None,
            forward_query: Default::default(),
            reacts: Default::default(),
            gifs: Default::default(),
            thread_w: crate::threads::resting_width(prefs.thread_panel_w),
            chat_area_w: 0.0,
            side_drag: None,
            files: None,
            activity: Default::default(),
            cal: Default::default(),
            new_event: Default::default(),
            settings: Default::default(),
            call_here: Default::default(),
            sibling: Default::default(),
            wake: None,
            recaps: Default::default(),
            recordings: crate::recordings::RecordingsUi::of(cache),
            scrollbars: Default::default(),
            autoscroll: None,
            link_under: None,
        }
    }
}

impl Model {
    /// The id of the person called `name`, when the window knows just one:
    /// a namesake would lend them the wrong face.
    pub fn person_named(&self, name: &str) -> Option<&str> {
        let mut ids = self.sidebar.names.iter().filter(|(_, known)| *known == name).map(|(id, _)| id.as_str());
        ids.next().filter(|_| ids.next().is_none())
    }

    /// The conversation open in `pane`, if any.
    pub fn open_id(&self, pane: Pane) -> Option<&str> {
        self.panes[pane.ix()].conv.as_ref().map(|c| c.id.as_str())
    }

    /// What `pane` has open, to change.
    pub fn conv_mut(&mut self, pane: Pane) -> Option<&mut OpenConv> {
        self.panes[pane.ix()].conv.as_mut()
    }
}

impl Sidebar {
    /// The cached sidebar, the chat it had selected with its title, and
    /// where `/updates` stood; empty when nothing is cached. Mirrors the
    /// GPUI app's `hydrate_from_cache`.
    pub(crate) fn from_cache(cache: &Cache) -> (Sidebar, Option<(String, String)>, Option<teams_model::SidebarSync>) {
        let snap = cache.load::<teams_model::SidebarSnapshot>("sidebar.json").unwrap_or_default();
        let mut recent = snap.recent;
        let mut folders = snap.folders;
        // A row saved twice (a payload listing a chat twice) comes back once.
        teams_model::vm::dedup_chats(&mut recent);
        // Earlier builds saved a bare "You:" for a chat whose last message
        // was deleted, or raw escaped JSON for meeting transcript events.
        for c in folders.iter_mut().flat_map(|f| f.chats.iter_mut()).chain(recent.iter_mut()) {
            if c.preview.trim() == "You:" {
                c.preview.clear();
                c.preview_icon = None;
            } else if let Some(clean) = teams_core::util::Preview::system_preview(
                c.preview.strip_prefix("You: ").unwrap_or(&c.preview),
            ) {
                c.preview = clean.text;
                c.preview_icon = clean.icon;
            }
        }
        let selected = snap.selected.map(|id| (id, snap.selected_title));
        let sidebar = Sidebar {
            folders,
            recent,
            teams: snap.teams,
            folder_order: Vec::new(),
            names: snap.names,
            bots: HashMap::new(),
            expanded: snap.expanded,
            rows: Vec::new(),
            rev: 0,
            listed: (RECENT_PAGE, String::new()),
            list: SidebarList::Normal,
            team_space: None,
        };
        let sync = snap.sync.filter(|_| !sidebar.is_empty());
        (sidebar, selected, sync)
    }

    /// Rebuild the rows from the tree: only the chats and channels whose
    /// titles have `filter` while it isn't empty. A channel muted on this
    /// computer (itself or its team, in the GPUI app's prefs) is drawn
    /// muted as one the service mutes, and a team muted here as muted, as
    /// the GPUI app's `locally_muted` and `team_muted` have them now.
    pub fn refresh(&mut self, recent_shown: usize, filter: &str, prefs: &crate::prefs::Prefs) {
        let now = chrono::Utc::now().timestamp();
        let team_muted = |team: &str| !prefs.mutes.is_empty() && prefs.muted_at(&crate::prefs::Prefs::team_key(team), now);
        let muted = |id: &str| !prefs.mutes.is_empty() && (prefs.muted_at(id, now) || self.team_of(id).is_some_and(team_muted));
        let tree = SidebarTree {
            folders: &self.folders,
            recent: &self.recent,
            teams: &self.teams,
            expanded: &self.expanded,
            recent_shown,
            filter,
        };
        let rows = if prefs.teams_in_sidebar.unwrap_or(false) || !filter.trim().is_empty() {
            tree.rows(&muted, &team_muted)
        } else if let Some(team) = self.team_space.as_ref().and_then(|id| self.teams.iter().find(|team| team.id == *id)) {
            team.channels.iter().cloned().map(|mut channel| {
                channel.muted |= muted(&channel.id);
                SideRow::Channel(channel)
            }).collect()
        } else {
            SidebarTree { teams: &[], ..tree }.rows(&muted, &team_muted)
        };
        self.rows = rows;
        self.rev += 1;
    }

    pub(crate) fn in_activity(&self) -> bool {
        self.list != SidebarList::Normal
    }

    pub(crate) fn unread_only(&self) -> bool {
        self.list == SidebarList::UnreadConversations
    }

    /// The current team is hidden when the list spans multiple spaces.
    pub fn shown_team(&self, prefs: &crate::prefs::Prefs) -> Option<&TeamVm> {
        if self.unread_only() || prefs.teams_in_sidebar.unwrap_or(false) {
            return None;
        }
        self.team_space.as_ref().and_then(|id| self.teams.iter().find(|team| team.id == *id))
    }

    /// Whether nothing is listed: no cache, or an empty one.
    pub fn is_empty(&self) -> bool {
        self.folders.iter().all(|f| f.chats.is_empty()) && self.recent.is_empty() && self.teams.is_empty()
    }

    /// The chat or channel `id`, wherever it is listed.
    pub fn find(&self, id: &str) -> Option<&ChatVm> {
        let chats = self.folders.iter().flat_map(|f| &f.chats).chain(&self.recent);
        let channels = self.teams.iter().flat_map(|t| &t.channels);
        chats.chain(channels).find(|c| c.id == id)
    }

    /// Every row of `id`: a chat can be in a folder and in Recent.
    pub fn rows_of_mut<'a>(&'a mut self, id: &'a str) -> impl Iterator<Item = &'a mut ChatVm> + 'a {
        let chats = self.folders.iter_mut().flat_map(|f| f.chats.iter_mut()).chain(self.recent.iter_mut());
        let channels = self.teams.iter_mut().flat_map(|t| t.channels.iter_mut());
        chats.chain(channels).filter(move |c| c.id == id)
    }

    /// The title of the chat or channel `id`.
    pub fn title_of(&self, id: &str) -> Option<&str> {
        self.find(id).map(|c| c.title.as_str())
    }

    /// The team a channel is in, when `id` is one of the sidebar's channels.
    pub fn team_of(&self, id: &str) -> Option<&str> {
        self.teams.iter().find(|t| t.channels.iter().any(|c| c.id == id)).map(|t| t.id.as_str())
    }

    /// Mark every row of `id` read or unread; whether any changed.
    pub fn set_unread(&mut self, id: &str, unread: bool) -> bool {
        let mut changed = false;
        for c in self.rows_of_mut(id) {
            changed |= c.unread != unread;
            c.unread = unread;
        }
        changed
    }
}
