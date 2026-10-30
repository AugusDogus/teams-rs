//! The window's state: the model (what Teams holds, as the cache had it),
//! the UI's own state, and the services. One state per window.

use std::collections::HashMap;

use teams_model::sidebar::SidebarTree;
use teams_model::{ChatVm, FolderVm, SideRow, TeamVm};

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

impl Teams {
    /// A window over `cache`: its sidebar.
    pub fn from_cache(cache: Cache) -> Teams {
        let sidebar = Sidebar::from_cache(&cache);
        let mut s = Teams {
            m: Model { sidebar },
            ui: WinUi { recent_shown: RECENT_PAGE },
            svc: Services { backend: Backend::Offline, cache },
        };
        s.refresh_sidebar();
        s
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
    /// The cached sidebar, empty when nothing is cached. Mirrors the GPUI
    /// app's `hydrate_from_cache`.
    fn from_cache(cache: &Cache) -> Sidebar {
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
        Sidebar { folders, recent, teams: snap.teams, expanded: snap.expanded, rows: Vec::new(), rev: 0 }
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
}
