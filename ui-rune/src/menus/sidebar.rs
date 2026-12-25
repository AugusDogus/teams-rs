//! A sidebar row's menu (the GPUI app's `render_sidebar_menu` in
//! `folders.rs`, its submenus in `mutes.rs`), opened by a secondary press
//! on the row. A chat's: its section, its read state, its mute, a group's
//! name, hiding it. A channel's and a team's: a mute for a while or for
//! good, a notification level, a channel's link. Each submenu comes out
//! beside its row when the row is hovered or pressed, and goes when
//! another row is hovered.
//!
//! The service's changes (read, unread, mute, hide, a chat's section,
//! `crate::folders`) go through the write gate. A channel's or team's
//! quiet is a preference (prefs.json), changed in the window and kept as
//! Settings keeps one. Every row closes the menu at once.

use rune::{El, Tx, col};
use rune_kit::{Menu, MenuEntry, MenuItem};
use teams_core::api::Change;
use teams_model::vm::channel_link;

use crate::layers::Layer;
use crate::look::Look;
use crate::prefs::Prefs;
use crate::state::Teams;

/// What a right-clicked sidebar row is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuTarget {
    Chat,
    Channel,
    Team,
}

/// Which submenu is out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubMenu {
    Sections,
    Mute,
    Notify,
}

/// What a channel or a team announces (the GPUI app's, as prefs.json
/// keeps it).
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum NotifyLevel {
    /// Every post and reply.
    All,
    /// A mention of me, the channel or the team.
    Mentions,
    /// Not even a mention.
    Nothing,
}

impl NotifyLevel {
    pub const EVERY: [NotifyLevel; 3] = [NotifyLevel::All, NotifyLevel::Mentions, NotifyLevel::Nothing];

    pub fn label(self) -> &'static str {
        match self {
            NotifyLevel::All => "All messages",
            NotifyLevel::Mentions => "Only @mentions",
            NotifyLevel::Nothing => "Nothing",
        }
    }
}

/// The mute submenu's spans, in seconds (`None`: for good): Discord's.
pub const MUTE_SPANS: [(&str, Option<i64>); 6] = [
    ("For 15 minutes", Some(15 * 60)),
    ("For 1 hour", Some(60 * 60)),
    ("For 3 hours", Some(3 * 60 * 60)),
    ("For 8 hours", Some(8 * 60 * 60)),
    ("For 24 hours", Some(24 * 60 * 60)),
    ("Until I turn it back on", None),
];

/// The menu while open: whose, and the state its rows reflect.
#[derive(Clone, Debug, PartialEq)]
pub struct SidebarMenu {
    pub id: String,
    pub target: MenuTarget,
    pub unread: bool,
    /// The section the chat is filed under, if any.
    pub section: Option<String>,
    pub muted: bool,
    /// The submenu out, if one is.
    pub open: Option<SubMenu>,
    /// Where the press landed, in window points.
    pub at: (f32, f32),
}

impl Teams {
    /// A secondary press on the sidebar row of `id` at `at`: its menu.
    pub fn open_sidebar_menu(&mut self, id: &str, target: MenuTarget, unread: bool, at: (f32, f32)) {
        let section = self.section_of(id);
        let muted = match target {
            MenuTarget::Team => self.team_muted_here(id),
            MenuTarget::Chat | MenuTarget::Channel => self.is_muted(id),
        };
        self.ui.layers.sidebar_menu = Some(SidebarMenu { id: id.to_owned(), target, unread, section, muted, open: None, at });
    }

    /// Muted by the service, or here (a channel's own mute or its team's).
    pub fn is_muted(&self, id: &str) -> bool {
        self.m.read().sidebar.find(id).is_some_and(|c| c.muted) || self.muted_here(id)
    }

    pub(crate) fn muted_here(&self, id: &str) -> bool {
        let now = chrono::Utc::now().timestamp();
        let prefs = &self.m.read().prefs;
        prefs.muted_at(id, now) || self.m.read().sidebar.team_of(id).is_some_and(|team| prefs.muted_at(&Prefs::team_key(team), now))
    }

    fn team_muted_here(&self, team: &str) -> bool {
        self.m.read().prefs.muted_at(&Prefs::team_key(team), chrono::Utc::now().timestamp())
    }

    fn set_sidebar_submenu(&mut self, which: SubMenu, open: bool) {
        if let Some(menu) = self.ui.layers.sidebar_menu.as_mut() {
            if open {
                menu.open = Some(which);
            } else if menu.open == Some(which) {
                menu.open = None;
            }
        }
    }

    /// "Mark as read": the badge clears and our read mark moves to the
    /// chat's last message, as reading it in any client does, unless read
    /// receipts are off, when the badge clears here only (the GPUI app's
    /// `mark_chat_read`).
    pub fn mark_chat_read(&mut self, id: &str) {
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            self.m.write().sidebar.set_unread(id, false);
            return self.refresh_sidebar();
        }
        const WHAT: &str = "Marking a chat read";
        if let Some(why) = self.held(Change::Other) {
            return self.hold(WHAT, why);
        }
        if self.m.write().sidebar.set_unread(id, false) {
            self.refresh_sidebar();
        }
        if !self.m.read().prefs.read_receipts {
            return;
        }
        let Some(last) = self.m.read().sidebar.find(id).and_then(|c| c.last_id.as_deref()).and_then(|l| l.parse::<i64>().ok()) else { return };
        let conv = id.to_owned();
        self.write(WHAT, Change::Other, move |client| async move { client.set_consumption_horizon(&conv, last).await }, |_, _, _| false);
    }

    /// "Mark as unread" (the GPUI app's `mark_chat_unread`).
    pub fn mark_chat_unread(&mut self, id: &str) {
        let conv = id.to_owned();
        if !(cfg!(target_arch = "wasm32") && !self.svc.online())
            && !self.write("Marking a chat unread", Change::Other, move |client| async move { client.mark_unread(&conv).await }, |_, _, _| false) {
            return;
        }
        if self.m.write().sidebar.set_unread(id, true) {
            self.refresh_sidebar();
        }
        // What was read here no longer counts, or the next refresh would
        // read it again. (Where it is open, its newest message was marked
        // and is not marked twice.)
        self.m.write().sync.read_marked.remove(id);
    }

    /// A chat's Mute or Unmute (the GPUI app's `toggle_chat_mute`): at
    /// once here, put back when the service refuses it.
    pub fn toggle_chat_mute(&mut self, id: &str) {
        let muted = !self.is_muted(id);
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            return self.set_chat_muted(id, muted);
        }
        let (conv, back) = (id.to_owned(), id.to_owned());
        let what = if muted { "Muting a chat" } else { "Unmuting a chat" };
        let went = self.write(
            what,
            Change::Other,
            move |client| async move { client.set_muted(&conv, muted).await },
            move |s: &mut Teams, result, _| match result {
                Ok(()) => {
                    s.load_updates(true);
                    true
                }
                Err(_) => {
                    s.set_chat_muted(&back, !muted);
                    true
                }
            },
        );
        if went {
            self.set_chat_muted(id, muted);
        }
    }

    fn set_chat_muted(&mut self, id: &str, muted: bool) {
        for c in self.m.write().sidebar.rows_of_mut(id) {
            c.muted = muted;
        }
        self.refresh_sidebar();
    }

    /// Hide a chat; the sidebar comes back from a cold `/updates`.
    pub fn hide_chat(&mut self, id: &str) {
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            return self.hide_sample_chat(id);
        }
        let conv = id.to_owned();
        let went = self.write(
            "Hiding a chat",
            Change::Other,
            move |client| async move { client.hide_chat(&conv).await },
            |s: &mut Teams, _, _| {
                // (One that couldn't be hidden comes back with it.)
                s.m.write().sync.updates.cold_wanted = true;
                s.load_updates(true);
                true
            },
        );
        if went {
            self.take_off_sidebar(id);
        }
    }

    /// A chat hidden or left goes from the list at once. The open chat's
    /// row is kept through a refresh that lacks it (a group just made).
    pub(super) fn take_off_sidebar(&mut self, id: &str) {
        {
            let sidebar = &mut self.m.write().sidebar;
            sidebar.recent.retain(|c| c.id != id);
            for folder in &mut sidebar.folders {
                folder.chats.retain(|c| c.id != id);
            }
        }
        self.refresh_sidebar();
    }

    /// The team whose mute alone mutes `channel`.
    fn muting_team(&self, channel: &str) -> Option<String> {
        let model = self.m.read();
        let own = model.prefs.muted_at(channel, chrono::Utc::now().timestamp()) || model.sidebar.find(channel).is_some_and(|c| c.muted);
        let team = model.sidebar.team_of(channel).filter(|_| !own)?;
        self.team_muted_here(team).then(|| team.to_owned())
    }

    /// Unmute a channel or a team muted here, and a channel the service
    /// muted (the GPUI app's `unmute`): a mute set here is the
    /// preferences', changed in the window and kept as every setting is
    /// (`Teams::prefs_keep`: the live copy saves it, an observer keeps it
    /// for the window's life); the service's goes through the write gate.
    pub fn unmute(&mut self, id: &str, target: MenuTarget) {
        if self.m.write().prefs.mutes.remove(&settings_key(id, target)).is_some() {
            self.prefs_changed();
            self.refresh_sidebar();
        }
        if target == MenuTarget::Channel && self.m.read().sidebar.find(id).is_some_and(|c| c.muted) {
            self.toggle_chat_mute(id);
        }
    }

    /// Mute a channel or a team for `span` seconds or for good (the GPUI
    /// app's `mute_for`), kept as a setting is; one for a while comes off
    /// by itself when it runs out (`Timer::MuteOver`), the rows and the
    /// badge following.
    pub fn mute_for(&mut self, id: &str, target: MenuTarget, span: Option<i64>) {
        let now = chrono::Utc::now().timestamp();
        self.m.write().prefs.mutes.insert(settings_key(id, target), span.map(|span| now + span));
        self.prefs_changed();
        self.refresh_sidebar();
        if let Some(span) = span {
            let at = self.ui.clock.now() + span.max(0) as f64 + 1.0;
            self.ui.timers.arm(at, crate::timers::Timer::MuteOver);
        }
    }

    /// A mute set for a while may have run out: those that have go, and
    /// the rows follow. Whether any went.
    pub(crate) fn prune_mutes(&mut self) -> bool {
        let now = chrono::Utc::now().timestamp();
        let pruned = {
            let mutes = &mut self.m.write().prefs.mutes;
            let before = mutes.len();
            mutes.retain(|_, until| until.is_none_or(|until| until > now));
            mutes.len() != before
        };
        if pruned {
            self.prefs_changed();
            self.refresh_sidebar();
        }
        pruned
    }

    /// Set, or with `None` unset, a channel's or a team's notification
    /// level (the GPUI app's `set_notify_level`), kept as a setting is.
    pub fn set_notify_level(&mut self, id: &str, target: MenuTarget, level: Option<NotifyLevel>) {
        let key = settings_key(id, target);
        match level {
            Some(level) => self.m.write().prefs.notify_levels.insert(key, level),
            None => self.m.write().prefs.notify_levels.remove(&key),
        };
        self.prefs_changed();
    }

    /// What the notification row says under its label: the level in
    /// force, and for a channel where it comes from.
    fn notify_summary(&self, id: &str, target: MenuTarget) -> String {
        let levels = &self.m.read().prefs.notify_levels;
        let team = self.m.read().sidebar.team_of(id).and_then(|team| levels.get(&Prefs::team_key(team)).copied());
        match target {
            MenuTarget::Team => levels.get(&Prefs::team_key(id)).map(|l| l.label()).unwrap_or("Teams' channel settings").to_owned(),
            _ => match (levels.get(id), team) {
                (Some(own), _) => own.label().to_owned(),
                (None, Some(team)) => format!("{} (team default)", team.label()),
                (None, None) => "Teams' channel settings".to_owned(),
            },
        }
    }

    /// A channel's link, to copy (it needs the team's group and the
    /// tenant).
    fn channel_link_of(&self, id: &str) -> Option<String> {
        let model = self.m.read();
        let chat = model.sidebar.find(id)?;
        let group = chat.group_id.as_deref()?;
        (!model.tenant.is_empty()).then(|| channel_link(&chat.id, &chat.title, group, &model.tenant))
    }
}

/// A chat's id among the mutes and levels, or a team's `team:<id>`.
fn settings_key(id: &str, target: MenuTarget) -> String {
    match target {
        MenuTarget::Team => Prefs::team_key(id),
        MenuTarget::Chat | MenuTarget::Channel => id.to_owned(),
    }
}

/// The menu, at the press that opened it.
pub fn view(s: &Teams, m: &SidebarMenu) -> El {
    let t = Look::current();
    let mut menu = Menu::new("sidebar")
        .label("Chat and channel actions")
        .min_width(170.0)
        .at(m.at.0, m.at.1)
        .open(true)
        .on_close(|s: &mut Teams| s.close_layer(Layer::SidebarMenu))
        .modal_secondary_repost(false);
    let sections = s.sections();
    if m.target == MenuTarget::Chat && !sections.is_empty() {
        menu = menu.item(submenu(m, SubMenu::Sections, "sidebar-menu-sections", "Move to section", sections_submenu(m, &sections), 160.0));
    }
    if m.target != MenuTarget::Team {
        let (id, unread) = (m.id.clone(), m.unread);
        let label = if unread { "Mark as read" } else { "Mark as unread" };
        menu = menu.item(action("sidebar-menu-read", label, move |s, _| {
            if unread { s.mark_chat_read(&id) } else { s.mark_chat_unread(&id) }
        }));
    }
    match m.target {
        MenuTarget::Chat => {
            let id = m.id.clone();
            menu = menu.item(action("sidebar-menu-mute", if m.muted { "Unmute" } else { "Mute" }, move |s, _| s.toggle_chat_mute(&id)));
            if s.m.read().sidebar.find(&m.id).is_some_and(|c| c.is_group()) {
                let id = m.id.clone();
                menu = menu.item(action("sidebar-menu-rename", "Rename", move |s, tx| {
                    s.begin_rename(&id, true);
                    tx.focus("rename", true);
                    s.ui.menus.rename.anchor = 0;
                    tx.scroll_into_view("rename-save");
                }));
            }
            let id = m.id.clone();
            menu = menu.separator().item(action("sidebar-menu-hide", "Hide", move |s, _| s.hide_chat(&id)));
        }
        MenuTarget::Channel | MenuTarget::Team => {
            let what = if m.target == MenuTarget::Team { "team" } else { "channel" };
            if m.muted {
                let team = (m.target == MenuTarget::Channel).then(|| s.muting_team(&m.id)).flatten();
                let (id, target, what) = team.map_or((m.id.clone(), m.target, what), |team| (team, MenuTarget::Team, "team"));
                menu = menu.item(action("sidebar-menu-unmute", format!("Unmute {what}"), move |s, _| s.unmute(&id, target)));
            } else {
                menu = menu.item(submenu(m, SubMenu::Mute, "sidebar-menu-mute", format!("Mute {what}"), mute_submenu(m), 190.0));
            }
            menu = menu.item(submenu(m, SubMenu::Notify, "sidebar-menu-notify", "Notification settings", notify_submenu(s, m), 200.0)
                .description(s.notify_summary(&m.id, m.target)));
            if let Some(link) = s.channel_link_of(&m.id).filter(|_| m.target == MenuTarget::Channel) {
                menu = menu.separator().item(action("sidebar-menu-copy-link", "Copy link", move |_, tx| tx.copy(link.clone())));
            }
        }
    }

    let mut layer = Vec::new();
    super::menu_surface(menu, &t).build(&t.kit, &mut layer);
    col().key("sidebar-menu-layer").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .transition(super::menu_fade())
        .children(layer.into_iter().map(|element| element.modal_scope("interaction-scope")))
}

fn action(key: impl Into<String>, label: impl Into<String>, run: impl Fn(&mut Teams, &mut Tx) + 'static) -> MenuItem {
    MenuItem::new(label).key(key).on_select_tx(move |s: &mut Teams, tx| {
        tx.instant();
        s.close_layer(Layer::SidebarMenu);
        run(s, tx);
    })
}

fn submenu(m: &SidebarMenu, which: SubMenu, key: &str, label: impl Into<String>, entries: Vec<MenuEntry>, width: f32) -> MenuItem {
    let open = m.open == Some(which);
    MenuItem::new(label)
        .key(key)
        .submenu(entries, open)
        .submenu_min_width(width)
        .on_submenu(move |s: &mut Teams, open| s.set_sidebar_submenu(which, open))
        .on_select(move |s: &mut Teams| s.set_sidebar_submenu(which, !open))
}

fn sections_submenu(m: &SidebarMenu, sections: &[(String, String)]) -> Vec<MenuEntry> {
    let mut entries: Vec<_> = sections.iter().map(|(sid, name)| {
        let on = m.section.as_ref() == Some(sid);
        let (id, sid) = (m.id.clone(), sid.clone());
        MenuEntry::item(action(format!("sidebar-section-{sid}"), name, move |s, _| s.move_to_section(&id, Some(sid.clone()))).checked(on))
    }).collect();
    let id = m.id.clone();
    entries.push(MenuEntry::Separator);
    entries.push(MenuEntry::item(action("sidebar-section-new", "New section…", move |s, tx| {
        tx.animated();
        s.open_new_section_dialog(&id);
    })));
    if m.section.is_some() {
        let id = m.id.clone();
        entries.push(MenuEntry::item(action("sidebar-section-remove", "Remove from section", move |s, _| s.move_to_section(&id, None))));
    }
    entries
}

fn mute_submenu(m: &SidebarMenu) -> Vec<MenuEntry> {
    MUTE_SPANS.iter().enumerate().map(|(ix, &(label, span))| {
        let (id, target) = (m.id.clone(), m.target);
        MenuEntry::item(action(format!("sidebar-mute-{ix}"), label, move |s, _| s.mute_for(&id, target, span)))
    }).collect()
}

fn notify_submenu(s: &Teams, m: &SidebarMenu) -> Vec<MenuEntry> {
    let model = s.m.read();
    let levels = &model.prefs.notify_levels;
    let own = levels.get(&settings_key(&m.id, m.target)).copied();
    let (label, description) = match m.target {
        MenuTarget::Team => ("Default", "Teams' channel settings"),
        _ => {
            let team = model.sidebar.team_of(&m.id).and_then(|team| levels.get(&Prefs::team_key(team)).copied());
            ("Use team default", team.map(|l| l.label()).unwrap_or("Teams' channel settings"))
        }
    };
    let (id, target) = (m.id.clone(), m.target);
    let default = action("sidebar-notify-default", label, move |s, _| s.set_notify_level(&id, target, None))
        .description(description)
        .checked(own.is_none());
    let options = NotifyLevel::EVERY.into_iter().enumerate().map(|(ix, level)| {
        let id = m.id.clone();
        MenuEntry::item(action(format!("sidebar-notify-{ix}"), level.label(), move |s, _| s.set_notify_level(&id, target, Some(level))).checked(own == Some(level)))
    });
    [MenuEntry::item(default), MenuEntry::Separator].into_iter().chain(options).collect()
}
