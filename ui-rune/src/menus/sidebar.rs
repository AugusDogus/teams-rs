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

use rune::{El, Tx, col, icon, text};
use teams_core::api::Change;
use teams_model::vm::channel_link;

use crate::chrome;
use crate::layers::Layer;
use crate::look::Look;
use crate::menus::{Place, Reach};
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
    /// How it came out: from the keyboard, it has the keyboard.
    pub reach: Reach,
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
        self.ui.layers.sidebar_menu = Some(SidebarMenu { id: id.to_owned(), target, unread, section, muted, open: None, reach: Reach::Pointer, at });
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

    fn close_submenu(&mut self) {
        if let Some(m) = self.ui.layers.sidebar_menu.as_mut() {
            m.open = None;
            m.reach = Reach::Pointer;
        }
    }

    /// The pointer over `which`'s row brings it out (`toggle`: a press on
    /// the row puts it away again).
    fn show_submenu(&mut self, which: SubMenu, toggle: bool) {
        if let Some(m) = self.ui.layers.sidebar_menu.as_mut() {
            m.open = if toggle && m.open == Some(which) { None } else { Some(which) };
            m.reach = Reach::Pointer;
        }
    }

    /// Right, Enter or Space on `which`'s row: out, with the keyboard.
    fn show_submenu_keys(&mut self, which: SubMenu) {
        if let Some(m) = self.ui.layers.sidebar_menu.as_mut() {
            m.open = Some(which);
            m.reach = Reach::Keys;
        }
    }

    /// "Mark as read": the badge clears and our read mark moves to the
    /// chat's last message, as reading it in any client does, unless read
    /// receipts are off, when the badge clears here only (the GPUI app's
    /// `mark_chat_read`).
    pub fn mark_chat_read(&mut self, id: &str) {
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
        if !self.write("Marking a chat unread", Change::Other, move |client| async move { client.mark_unread(&conv).await }, |_, _, _| false) {
            return;
        }
        if self.m.write().sidebar.set_unread(id, true) {
            self.refresh_sidebar();
        }
        // Reading it where it is open would flip it straight back.
        for pane in self.panes_showing(id) {
            if let Some(conv) = self.m.write().conv_mut(pane) {
                conv.net.read_sent = None;
            }
        }
    }

    /// A chat's Mute or Unmute (the GPUI app's `toggle_chat_mute`): at
    /// once here, put back when the service refuses it.
    pub fn toggle_chat_mute(&mut self, id: &str) {
        let muted = !self.is_muted(id);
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
        let conv = id.to_owned();
        self.write(
            "Hiding a chat",
            Change::Other,
            move |client| async move { client.hide_chat(&conv).await },
            |s: &mut Teams, result, _| {
                if result.is_ok() {
                    s.m.write().sync.updates.token = None;
                    s.load_updates(true);
                }
                true
            },
        );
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
    let mut panel = chrome::menu(&t).min_w(170.0);
    let sections = s.sections();
    if m.target == MenuTarget::Chat && !sections.is_empty() {
        panel = panel.child(sub_row(&t, m, SubMenu::Sections, "sidebar-menu-sections", "Move to section", label(&t, "Move to section")));
    }
    if m.target != MenuTarget::Team {
        let (id, unread) = (m.id.clone(), m.unread);
        let label = if unread { "Mark as read" } else { "Mark as unread" };
        panel = panel.child(plain(chrome::menu_item(&t, "sidebar-menu-read", None, label)).on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
            tx.instant();
            s.close_layer(Layer::SidebarMenu);
            if unread { s.mark_chat_read(&id) } else { s.mark_chat_unread(&id) }
        }));
    }
    match m.target {
        MenuTarget::Chat => {
            let id = m.id.clone();
            panel = panel.child(plain(chrome::menu_item(&t, "sidebar-menu-mute", None, if m.muted { "Unmute" } else { "Mute" })).on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
                tx.instant();
                s.close_layer(Layer::SidebarMenu);
                s.toggle_chat_mute(&id);
            }));
            if s.m.read().sidebar.find(&m.id).is_some_and(|c| c.is_group()) {
                let id = m.id.clone();
                panel = panel.child(plain(chrome::menu_item(&t, "sidebar-menu-rename", None, "Rename")).on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
                    tx.instant();
                    s.close_layer(Layer::SidebarMenu);
                    s.open_rename_dialog(&id);
                }));
            }
            let id = m.id.clone();
            panel = panel.child(chrome::menu_separator(&t)).child(plain(chrome::menu_item(&t, "sidebar-menu-hide", None, "Hide")).on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
                tx.instant();
                s.close_layer(Layer::SidebarMenu);
                s.hide_chat(&id);
            }));
        }
        MenuTarget::Channel | MenuTarget::Team => {
            let what = if m.target == MenuTarget::Team { "team" } else { "channel" };
            if m.muted {
                let (id, target) = (m.id.clone(), m.target);
                panel = panel.child(plain(chrome::menu_item(&t, "sidebar-menu-unmute", None, format!("Unmute {what}"))).on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
                    tx.instant();
                    s.close_layer(Layer::SidebarMenu);
                    s.unmute(&id, target);
                }));
            } else {
                let name = format!("Mute {what}");
                panel = panel.child(sub_row(&t, m, SubMenu::Mute, "sidebar-menu-mute", &name, label(&t, name.clone())));
            }
            let lines = col().shrink().min_w(0.0).child(label(&t, "Notification settings")).child(note(&t, s.notify_summary(&m.id, m.target)));
            panel = panel.child(sub_row(&t, m, SubMenu::Notify, "sidebar-menu-notify", "Notification settings", lines).h(40.0));
            if let Some(link) = s.channel_link_of(&m.id).filter(|_| m.target == MenuTarget::Channel) {
                panel = panel.child(chrome::menu_separator(&t)).child(plain(chrome::menu_item(&t, "sidebar-menu-copy-link", None, "Copy link")).on_press_tx(
                    move |s: &mut Teams, tx: &mut Tx| {
                        s.close_layer(Layer::SidebarMenu);
                        tx.copy(link.clone());
                    },
                ));
            }
        }
    }
    let sub = m.open.map(|which| {
        let (row, panel) = match which {
            SubMenu::Sections => ("sidebar-menu-sections", sections_submenu(&t, m, &sections)),
            SubMenu::Mute => ("sidebar-menu-mute", mute_submenu(&t, m)),
            SubMenu::Notify => ("sidebar-menu-notify", notify_submenu(s, &t, m)),
        };
        super::submenu("sidebar-submenu", row, panel, m.reach, Teams::close_submenu, Teams::dismiss_top_layer)
    });
    super::popover("sidebar-menu", Place::At(m.at.0, m.at.1), panel, sub, Teams::dismiss_top_layer)
}

/// A plain row: hovering it puts any submenu away.
fn plain(row: El) -> El {
    row.on_hover_change(|s: &mut Teams, hovered, _| {
        if hovered {
            s.close_submenu();
        }
    })
}

/// A menu row's label, in the kit's compact type.
fn label(t: &Look, words: impl Into<String>) -> El {
    text(words.into()).font(t.kit.ty.ui_compact).color(t.kit.c.text_base).truncate().shrink()
}

/// A second line under a row's label: what is in force.
fn note(t: &Look, words: impl Into<String>) -> El {
    text(words.into()).font(t.kit.ty.small).color(t.kit.c.text_faint).truncate().shrink()
}

/// The kit's mark for a row a submenu hangs off.
fn caret(t: &Look) -> El {
    icon(t.kit.glyph.caret_right, 16.0).color(t.kit.c.text_faint)
}

/// A row a submenu hangs off: lit while it is out, opened by a hover or a
/// press, or with the keyboard in it by Right, Enter or Space.
fn sub_row(t: &Look, m: &SidebarMenu, which: SubMenu, key: &str, name: &str, label: El) -> El {
    let row = chrome::menu_row(t, key)
        .label(name.to_owned())
        .expanded(m.open == Some(which))
        .child(label.grow(1.0))
        .child(caret(t))
        .on_hover_change(move |s: &mut Teams, hovered, _| {
            if hovered {
                s.show_submenu(which, false);
            }
        })
        .on_key(move |s: &mut Teams, ev, tx| super::submenu_row_key(ev, tx, || s.show_submenu_keys(which)))
        .on_press(move |s: &mut Teams| s.show_submenu(which, true));
    if m.open == Some(which) { chrome::menu_row_held(t, row) } else { row }
}

/// "Move to section": the sections, the chat's ticked, a new one, and out
/// of its section.
fn sections_submenu(t: &Look, m: &SidebarMenu, sections: &[(String, String)]) -> El {
    let mut sub = chrome::menu(t).min_w(160.0);
    for (sid, name) in sections {
        let on = m.section.as_deref() == Some(sid.as_str());
        let (id, sid) = (m.id.clone(), sid.clone());
        let row = chrome::menu_choice(t, chrome::menu_item(t, format!("sidebar-section-{sid}"), None, name.clone()), on);
        sub = sub.child(row.on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
            tx.instant();
            s.close_layer(Layer::SidebarMenu);
            s.move_to_section(&id, Some(sid.clone()));
        }));
    }
    let id = m.id.clone();
    sub = sub.child(chrome::menu_separator(t)).child(chrome::menu_item(t, "sidebar-section-new", None, "New section…").on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
        tx.instant();
        s.close_layer(Layer::SidebarMenu);
        s.open_new_section_dialog(&id);
    }));
    if m.section.is_some() {
        let id = m.id.clone();
        sub = sub.child(chrome::menu_item(t, "sidebar-section-remove", None, "Remove from section").on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
            tx.instant();
            s.close_layer(Layer::SidebarMenu);
            s.move_to_section(&id, None);
        }));
    }
    sub
}

/// The mute submenu: Discord's spans.
fn mute_submenu(t: &Look, m: &SidebarMenu) -> El {
    let mut sub = chrome::menu(t).min_w(190.0);
    for (ix, (label, span)) in MUTE_SPANS.iter().enumerate() {
        let (id, target, span) = (m.id.clone(), m.target, *span);
        sub = sub.child(chrome::menu_item(t, format!("sidebar-mute-{ix}"), None, *label).on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
            tx.instant();
            s.close_layer(Layer::SidebarMenu);
            s.mute_for(&id, target, span);
        }));
    }
    sub
}

/// The notification level submenu: the default (a channel's team's
/// level, else the service's settings), then the three levels, the one in
/// force ticked.
fn notify_submenu(s: &Teams, t: &Look, m: &SidebarMenu) -> El {
    let levels = &s.m.read().prefs.notify_levels;
    let own = levels.get(&settings_key(&m.id, m.target)).copied();
    let (default_label, default_sub) = match m.target {
        MenuTarget::Team => ("Default", "Teams' channel settings".to_owned()),
        _ => {
            let team = s.m.read().sidebar.team_of(&m.id).and_then(|team| levels.get(&Prefs::team_key(team)).copied());
            ("Use team default", team.map(|l| l.label()).unwrap_or("Teams' channel settings").to_owned())
        }
    };
    let choice = |key: String, words: &str, sub: Option<String>, on: bool| {
        let two = sub.is_some();
        let lines = col().grow(1.0).shrink().min_w(0.0).child(label(t, words)).children(sub.map(|sub| note(t, sub)));
        let row = chrome::menu_choice(t, chrome::menu_row(t, key).label(words.to_owned()).child(lines), on);
        if two { row.h(40.0) } else { row }
    };
    let (id, target) = (m.id.clone(), m.target);
    let default_id = id.clone();
    let mut sub = chrome::menu(t).min_w(200.0).child(choice("sidebar-notify-default".to_owned(), default_label, Some(default_sub), own.is_none()).on_press_tx(
        move |s: &mut Teams, tx: &mut Tx| {
            tx.instant();
            s.close_layer(Layer::SidebarMenu);
            s.set_notify_level(&default_id, target, None);
        },
    ));
    sub = sub.child(chrome::menu_separator(t));
    for (ix, level) in NotifyLevel::EVERY.into_iter().enumerate() {
        let id = id.clone();
        sub = sub.child(choice(format!("sidebar-notify-{ix}"), level.label(), None, own == Some(level)).on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
            tx.instant();
            s.close_layer(Layer::SidebarMenu);
            s.set_notify_level(&id, target, Some(level));
        }));
    }
    sub
}
