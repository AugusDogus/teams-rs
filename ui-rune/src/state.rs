//! The window's state: the model (what Teams holds, as the cache had it),
//! the UI's own state, and the services. One state per window.

use std::collections::HashMap;

use rune::Tx;
use teams_model::sidebar::SidebarTree;
use teams_model::{ChatVm, FolderVm, MessageVm, SideRow, TeamVm};

use crate::services::{Backend, Cache, Services};

/// How many of Recent's chats show at first, and how many more each
/// "Show more" adds (the GPUI app's `RECENT_PAGE`).
pub const RECENT_PAGE: usize = 20;

pub struct Teams {
    pub m: Model,
    pub ui: WinUi,
    pub svc: Services,
}

/// What Teams holds, as far as this window knows it.
pub struct Model {
    pub sidebar: Sidebar,
    /// By [`Pane`].
    pub panes: [PaneModel; Pane::COUNT],
}

/// The UI's own state, which Teams doesn't hold.
pub struct WinUi {
    /// How many of Recent's chats the sidebar lists before "Show more".
    pub recent_shown: usize,
}

/// The sidebar's chat tree, and the rows its list draws from it.
pub struct Sidebar {
    pub folders: Vec<FolderVm>,
    pub recent: Vec<ChatVm>,
    pub teams: Vec<TeamVm>,
    /// Open or closed, by section key or team id (a key not here is the
    /// row's default).
    pub expanded: HashMap<String, bool>,
    /// The rows, from [`Sidebar::refresh`].
    pub rows: Vec<SideRow>,
    /// Bumped whenever `rows` is rebuilt, so the list knows its keys may
    /// have changed.
    pub rev: u64,
}

/// A chat pane. The meeting's and a thread's panes join the main one with
/// the network.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pane {
    Main,
}

impl Pane {
    pub const COUNT: usize = 1;

    pub fn ix(self) -> usize {
        self as usize
    }

    /// The key of the pane's column, and so of its transcript's scroll
    /// viewport (`pane-main/transcript`).
    pub fn key(self) -> &'static str {
        match self {
            Pane::Main => "pane-main",
        }
    }

    pub fn transcript_key(self) -> String {
        format!("{}/transcript", self.key())
    }
}

/// What a pane shows.
#[derive(Default)]
pub struct PaneModel {
    /// The conversation open in it.
    pub conv: Option<OpenConv>,
    /// Bumped on every open, so the transcript's rows are keyed afresh
    /// even when two chats hold as many messages.
    pub rev: u64,
}

pub struct OpenConv {
    pub id: String,
    pub title: String,
    pub history: History,
}

/// A conversation's messages, as far as they are known.
pub enum History {
    /// Nothing cached for it (a chat the GPUI app never opened).
    NotCached,
    /// Oldest first, as the GPUI app cached them.
    Cached(Vec<MessageVm>),
}

impl Teams {
    /// A window over `cache`: its sidebar, and the chat `open` names (or
    /// else the one the cached sidebar had selected) open in the main pane.
    pub fn from_cache(cache: Cache, open: Option<String>) -> Teams {
        let (sidebar, selected) = Sidebar::from_cache(&cache);
        let mut s = Teams {
            m: Model { sidebar, panes: Default::default() },
            ui: WinUi { recent_shown: RECENT_PAGE },
            svc: Services { backend: Backend::Offline, cache },
        };
        s.refresh_sidebar();
        let open = open.map(|id| (id, None)).or(selected.map(|(id, title)| (id, Some(title))));
        if let Some((id, title)) = open {
            s.open(Pane::Main, &id, title);
        }
        s
    }

    /// Open conversation `id` in `pane` from a tap: as [`Teams::open`], with
    /// the transcript landing at its newest message at once, with no growth
    /// animation. A reused viewport keeps its offset otherwise (only a new
    /// one opens at its end).
    pub fn select(&mut self, pane: Pane, id: &str, tx: &mut Tx) {
        self.open(pane, id, None);
        tx.settle();
        tx.scroll_to_bottom_instant(pane.transcript_key());
    }

    /// Open conversation `id` in `pane` with the messages the cache holds
    /// for it. Its title is the sidebar's, else `title`, else the id.
    pub fn open(&mut self, pane: Pane, id: &str, title: Option<String>) {
        let sidebar_title = self.m.sidebar.title_of(id).map(str::to_owned);
        let title = [sidebar_title, title].into_iter().flatten().find(|t| !t.is_empty()).unwrap_or_else(|| id.to_owned());
        let history = match self.svc.cache.load::<Vec<MessageVm>>(&Cache::messages_file(id)) {
            Some(messages) => History::Cached(messages),
            None => History::NotCached,
        };
        let p = &mut self.m.panes[pane.ix()];
        p.conv = Some(OpenConv { id: id.to_owned(), title, history });
        p.rev += 1;
    }

    /// The conversation open in `pane`, if any.
    pub fn open_id(&self, pane: Pane) -> Option<&str> {
        self.m.panes[pane.ix()].conv.as_ref().map(|c| c.id.as_str())
    }

    /// Open or close a section (`default` open) or team (`default` closed).
    pub fn toggle(&mut self, key: &str, default: bool) {
        let open = self.m.sidebar.expanded.get(key).copied().unwrap_or(default);
        self.m.sidebar.expanded.insert(key.to_owned(), !open);
        self.refresh_sidebar();
    }

    /// List the next page of Recent.
    pub fn show_more_recent(&mut self) {
        self.ui.recent_shown += RECENT_PAGE;
        self.refresh_sidebar();
    }

    pub fn refresh_sidebar(&mut self) {
        self.m.sidebar.refresh(self.ui.recent_shown);
    }
}

impl Sidebar {
    /// The cached sidebar, and the chat it had selected with its title;
    /// empty when nothing is cached. Mirrors the GPUI app's
    /// `hydrate_from_cache`.
    fn from_cache(cache: &Cache) -> (Sidebar, Option<(String, String)>) {
        let snap = cache.load::<teams_model::SidebarSnapshot>("sidebar.json").unwrap_or_default();
        let mut recent = snap.recent;
        let mut folders = snap.folders;
        // A row saved twice (a payload listing a chat twice) comes back once.
        teams_model::vm::dedup_chats(&mut recent);
        // Earlier builds saved a bare "You:" for a chat whose last message
        // was deleted.
        for c in folders.iter_mut().flat_map(|f| f.chats.iter_mut()).chain(recent.iter_mut()) {
            if c.preview.trim() == "You:" {
                c.preview.clear();
            }
        }
        let selected = snap.selected.map(|id| (id, snap.selected_title));
        let sidebar = Sidebar { folders, recent, teams: snap.teams, expanded: snap.expanded, rows: Vec::new(), rev: 0 };
        (sidebar, selected)
    }

    /// Rebuild the rows from the tree. Mutes set on this computer live in
    /// the GPUI app's prefs, which aren't read yet: only the service's
    /// mutes show.
    pub fn refresh(&mut self, recent_shown: usize) {
        let tree = SidebarTree {
            folders: &self.folders,
            recent: &self.recent,
            teams: &self.teams,
            expanded: &self.expanded,
            recent_shown,
            filter: "",
        };
        self.rows = tree.rows(&|_| false, &|_| false);
        self.rev += 1;
    }

    /// Whether nothing is listed: no cache, or an empty one.
    pub fn is_empty(&self) -> bool {
        self.folders.iter().all(|f| f.chats.is_empty()) && self.recent.is_empty() && self.teams.is_empty()
    }

    /// The title of the chat or channel `id`.
    pub fn title_of(&self, id: &str) -> Option<&str> {
        let chats = self.folders.iter().flat_map(|f| &f.chats).chain(&self.recent);
        let channels = self.teams.iter().flat_map(|t| &t.channels);
        chats.chain(channels).find(|c| c.id == id).map(|c| c.title.as_str())
    }
}
