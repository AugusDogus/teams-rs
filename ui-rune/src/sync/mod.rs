//! Keeping the window in step with the service, as the GPUI app does
//! (`src/ui/app/sync.rs`, `threads.rs`): the sidebar from `/updates` (a
//! cold refresh, then deltas), the open chat's pages, a channel's posts,
//! the push channel's events, and the poll that backs them up. Every
//! result arrives through a named method (`on_updates`, `on_page`,
//! `on_pushes`, ...), which tests call with fixtures.

mod bots;
mod live;
mod messages;
#[cfg(not(target_arch = "wasm32"))]
mod net;
mod persist;
mod presence;
mod push;
mod updates;
mod warm;

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use live::HEARTBEAT_TICKS;
pub use messages::OLDER_WITHIN;
pub(crate) use messages::{preview_of_message, settle_pending_rows};
#[cfg(not(target_arch = "wasm32"))]
pub use net::start;
pub(crate) use persist::READ_HORIZONS;

use crate::state::{Pane, Teams};

/// Where the window is with the service.
#[derive(Default)]
pub struct SyncState {
    /// The sidebar's `/updates`.
    pub updates: UpdatesSync,
    /// The newest message id known per conversation, from pushes and
    /// polls: a poll's newer one is a message no push announced.
    pub newest_seen: HashMap<String, i64>,
    /// How far each conversation was read here (a message id): a delta
    /// that lags the read still says unread, and what was read here stays
    /// read.
    pub read_marked: HashMap<String, i64>,
    /// The people whose profiles were asked for this session.
    pub names_asked: HashSet<String>,
    bots_asked: HashSet<String>,
    bot_fetch: Fetch,
    /// The poll's count of 3 s ticks.
    pub ticks: u64,
    /// Serialize presence writes so a late Busy cannot undo a hang-up.
    pub(crate) presence_endpoint: Fetch,
    /// The last message each chat's empty preview was backfilled at
    /// (`warm.rs`).
    pub backfilled: HashMap<String, Option<String>>,
    /// The time of each chat's cached newest message, as its cache file
    /// holds it, for the live copy's prefetch; and the chats whose cache
    /// file has been read for it this session.
    pub cache_last: HashMap<String, String>,
    pub cache_checked: HashSet<String>,
    pub cache_indexing: bool,
    /// At most one background page per chat. The sidebar may name a
    /// control event newer than the last visible message in the file.
    prefetching: HashSet<String>,
    prefetched: HashMap<String, String>,
    /// Main transcript revision at the last successful page load.
    main_page_rev: Option<u64>,
    /// One settled page for an immediate return to the last direct chat.
    previous_direct: Option<(String, Vec<teams_model::MessageVm>)>,
}

#[derive(Default)]
pub struct UpdatesSync {
    /// The last response's `metadata.syncToken`: the next one is a delta.
    pub token: Option<String>,
    /// When the next cold refresh is due: 30 minutes after the last landed,
    /// sooner when this start resumed the last run's list. `None` until
    /// there is a list to refresh.
    pub cold_due: Option<Instant>,
    /// The cached list's cursor, which the next one is a delta from until
    /// the service has answered it or refused it.
    pub saved: Option<teams_model::SidebarSync>,
    /// A cold refresh was asked for (a push named a conversation the
    /// sidebar lacks) and hasn't gone yet: kept apart from the token,
    /// which a response landing meanwhile puts back.
    pub cold_wanted: bool,
    /// A cold one is on its way: until it lands the whole list is owed.
    cold_sent: bool,
    pub fetch: Fetch,
    /// When a load the user waits on (not a silent refresh) went, on the
    /// poll clock: the sidebar's header shows a spinner once it has taken
    /// longer than the GPUI app's `LOADING_DELAY`.
    pub loading_since: Option<f64>,
}

impl UpdatesSync {
    /// Whether the next `/updates` is cold: when one was asked for, or there
    /// is no cursor to ask from, or the time for one has come.
    pub fn next_is_cold(&self) -> bool {
        self.cold_wanted || self.cursor().is_none() || self.cold_due.map_or(self.saved.is_none(), |due| Instant::now() >= due)
    }

    /// Whether the list held may lack what only a whole one tells.
    pub(crate) fn owes_whole_list(&self) -> bool {
        self.cold_wanted || self.cold_sent
    }

    /// The cursor of the list held.
    pub fn cursor(&self) -> Option<&String> {
        self.saved.as_ref().map(|saved| &saved.token).or(self.token.as_ref())
    }
}

/// A request that is asked for again rather than twice at once.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Fetch {
    #[default]
    Idle,
    /// On its way.
    Busy,
    /// On its way, and asked for again meanwhile: once it lands, another
    /// goes (silently).
    BusyThenAgain,
}

impl Fetch {
    /// Ask for it: whether to send now (otherwise it goes again once the
    /// one on its way lands).
    pub fn ask(&mut self) -> bool {
        match self {
            Fetch::Idle => true,
            Fetch::Busy | Fetch::BusyThenAgain => {
                *self = Fetch::BusyThenAgain;
                false
            }
        }
    }

    /// It landed: whether it was asked for again meanwhile.
    pub fn landed(&mut self) -> bool {
        std::mem::take(self) == Fetch::BusyThenAgain
    }
}

/// An open conversation's loads from the service.
#[derive(Default)]
pub struct ConvNet {
    /// Opening revision of this visit. A reply to an earlier visit to
    /// the same chat must not settle the current request.
    pub(crate) opened_at: u64,
    /// While showing a temporary direct-chat page, keep track of pushes
    /// that landed after it opened. They may be newer than the refresh.
    pub(crate) preview_pushes: Option<HashSet<String>>,
    /// The newest page, a delta, or a channel's posts.
    pub fetch: Fetch,
    /// The last page's `syncState`: a silent refresh asks only for what
    /// changed since.
    pub sync: Option<String>,
    /// The history before what is loaded.
    pub older: Older,
    /// Disconnected ranges fetched by timestamp, local to this visit.
    pub(crate) gaps: messages::Gaps,
    /// The message it was last marked read up to.
    pub read_sent: Option<i64>,
    /// Why its first page didn't load, when it didn't.
    pub failed: Option<String>,
    /// When a load the reader waits on (opening it, not a silent refresh)
    /// went, on the poll clock, until its page lands: the top bar shows a
    /// spinner once it has taken longer than the GPUI app's
    /// `LOADING_DELAY`, and a failure of it is said in the notice.
    pub loading_since: Option<f64>,
    /// Whether `history` has been normalized (sorted by message id key and
    /// deduplicated) on entry.
    pub(crate) history_normalized: bool,
    /// Whether `history` contains a pending row with a numeric id `< i64::MAX`
    /// (outside the `i64::MAX` tail).
    pub(crate) early_pending: bool,
    /// Channel thread reply lists already normalized on entry.
    pub(crate) normalized_threads: HashSet<String>,
    /// Pane revision last successfully queued or written to the message cache.
    pub(crate) persisted_rev: Option<u64>,
}

/// The page of history before what is loaded.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Older {
    /// None known: no page has landed yet, or the history ends there.
    #[default]
    None,
    /// The service's link to it.
    Next(String),
    /// On its way.
    Loading,
}

/// How often the poll ticks, and so the GPUI app's schedule: the open chat
/// every 5 ticks (15 s), the sidebar every 10 (30 s), presence every 20
/// (60 s).
#[cfg(not(target_arch = "wasm32"))]
pub const TICK: std::time::Duration = std::time::Duration::from_secs(3);

/// How often the poll reads an open channel, in ticks (a minute): its posts
/// come whole, two pages of 40 with their replies, where a chat's poll asks
/// only for what changed. A push reads it at once either way.
const CHANNEL_TICKS: u64 = 20;

/// How long a load may take before anything shows for it, in seconds.
const LOADING_DELAY: f64 = teams_model::motion::LOADING_DELAY.as_secs_f64();

impl Teams {
    /// A sidebar load the user waits on went: its spinner shows if it is
    /// still on its way after [`LOADING_DELAY`] (a timer redraws then).
    pub fn begin_loading_updates(&mut self) {
        let now = self.ui.clock.now();
        self.m.write().sync.updates.loading_since = Some(now);
        self.ui.timers.arm(now + LOADING_DELAY + 0.01, crate::timers::Timer::LoadingShown);
    }

    /// Whether the sidebar shows its spinner: a load it waits on has taken
    /// longer than the delay.
    pub fn updates_loading(&self) -> bool {
        self.m.read().sync.updates.loading_since.is_some_and(|at| self.ui.clock.now() - at >= LOADING_DELAY)
    }

    /// A load of `pane`'s conversation the reader waits on went (or waits
    /// behind the one on its way): the top bar's spinner shows if its page
    /// is still to come after [`LOADING_DELAY`].
    pub(crate) fn begin_loading_conv(&mut self, pane: Pane) {
        let now = self.ui.clock.now();
        {
            let mut m = self.m.write();
            let Some(conv) = m.conv_mut(pane) else { return };
            conv.net.loading_since = Some(now);
        }
        self.ui.timers.arm(now + LOADING_DELAY + 0.01, crate::timers::Timer::LoadingShown);
    }

    /// Whether `pane`'s conversation shows its spinner: a load the reader
    /// waits on has taken longer than the delay.
    pub fn conv_loading(&self, pane: Pane) -> bool {
        let since = self.m.read().panes[pane.ix()].conv.as_ref().and_then(|c| c.net.loading_since);
        since.is_some_and(|at| self.ui.clock.now() - at >= LOADING_DELAY)
    }

    /// Whether any load still waits to show its spinner (the timer's
    /// redraw).
    pub(crate) fn any_loading(&self) -> bool {
        let m = self.m.read();
        m.sync.updates.loading_since.is_some() || m.panes.iter().any(|p| p.conv.as_ref().is_some_and(|c| c.net.loading_since.is_some()))
    }

    /// Whether `pane` shows a channel's posts, its last read of them good.
    fn channel_shown(&self, pane: Pane) -> bool {
        let m = self.m.read();
        m.panes[pane.ix()].conv.as_ref().is_some_and(|c| c.net.failed.is_none() && m.sidebar.team_of(&c.id).is_some())
    }

    /// The poll that backs the push channel up, every [`TICK`] as the GPUI
    /// app's: the open chats every 15 s, a channel every minute, the sidebar every 30 s,
    /// the presence of the people in view every 60 s, with a subscription
    /// for whoever is new, and the live copy's heartbeat every five
    /// minutes. Typists time out on the window's own timers.
    pub fn on_tick(&mut self) -> bool {
        let n = self.m.read().sync.ticks;
        self.m.write_here().sync.ticks += 1;
        if n.is_multiple_of(5) {
            for pane in Pane::ALL {
                if !self.channel_shown(pane) || n.is_multiple_of(CHANNEL_TICKS) {
                    self.load_messages(pane, true);
                }
            }
        }
        if n.is_multiple_of(10) {
            self.load_updates(true);
        }
        if n.is_multiple_of(20) {
            self.refresh_presence();
            self.subscribe_presence(false);
        }
        // The activity feed, in case a push for it was missed.
        if n.is_multiple_of(crate::activity::FEED_TICKS) && n > 0 {
            self.load_activity();
        }
        // Whether anyone is at this computer (the live copy's).
        if n.is_multiple_of(crate::desktop::IDLE_TICKS) {
            self.poll_machine_idle();
        }
        if n.is_multiple_of(HEARTBEAT_TICKS) && n > 0 {
            self.register_presence_endpoint();
            self.report_activity(true);
        }
        // The live copy's drafts, when any changed (an observer's never).
        self.persist_drafts();
        false
    }
}
