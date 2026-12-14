//! The search palette (the GPUI app's `search.rs`): Ctrl+K opens it on
//! the actions and the recent chats; typing finds actions, chats and
//! channels by title, people (`search_users`) and messages
//! (`search_messages`, a read sent as a POST), and a leading `>` keeps to
//! the actions. Its submenus narrow it: New chat (Ctrl+N) to people, New
//! group to several people, Set status, Forward to chats, Add people to
//! people for a group. Up and Down move the highlight, Return runs it,
//! Backspace in an empty field steps a submenu back, Escape closes it. It
//! isn't a layer: Escape reaches it after the layers, as in the GPUI app.

mod view;

use rune::{Icon, Key, KeyEvent, TextEdit, Tx};
use std::collections::HashMap;

use teams_core::api::models::{MessageHit, Person, Profile};
use teams_model::{AppView, ChatVm};

use crate::icons;
use crate::state::{Pane, Teams};

pub use view::view;

type PeopleAnswer = (Vec<Person>, Vec<(String, Profile)>);

/// What the palette is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchMode {
    /// Actions, chats, people and messages.
    All,
    /// People, to start a chat with (New chat).
    People,
    /// The statuses, as a submenu.
    Status,
    /// People to add to this group chat.
    AddMember(String),
    /// People to make a new group of, several picked before it is made.
    NewGroup,
    /// People to bring into the call.
    AddToCall,
}

/// The palette's state (the GPUI app's `search_*` fields).
pub struct Palette {
    pub open: bool,
    pub mode: SearchMode,
    /// What is typed.
    pub field: TextEdit,
    /// The highlighted row, among all the groups' rows.
    pub ix: usize,
    /// The people found for the query.
    pub people: Vec<Person>,
    /// The messages found for it.
    pub hits: Vec<MessageHit>,
    /// The searches on their way for it.
    pub in_flight: u8,
    /// The people picked for a new group.
    pub group_draft: Vec<Person>,
}

impl Default for Palette {
    fn default() -> Palette {
        Palette {
            open: false,
            mode: SearchMode::All,
            field: TextEdit::new(""),
            ix: 0,
            people: Vec::new(),
            hits: Vec::new(),
            in_flight: 0,
            group_draft: Vec::new(),
        }
    }
}

/// One row of the palette, as data: the view draws it.
#[derive(Clone, Debug)]
pub struct Item {
    pub key: String,
    pub leading: Leading,
    pub title: String,
    /// Whether the title is a name (a chat's, a person's, a sender's),
    /// which streamer mode draws as one.
    pub named: bool,
    /// After the title, quieter: where a found message was ("in Design
    /// review", the chat's title a name).
    pub title_rest: Option<String>,
    pub subtitle: Option<String>,
    /// A shortcut or a time, at the right.
    pub trailing: Option<String>,
    pub action: Action,
}

/// What stands before a row's title.
#[derive(Clone, Debug)]
pub enum Leading {
    /// A chat's or channel's avatar.
    Chat(String),
    /// A person's avatar: their id and name.
    Person { id: String, name: String },
    /// An action's glyph.
    Glyph(&'static Icon),
    /// A glyph on an accent disc (a new group's rows).
    Badge(&'static Icon),
    /// A presence dot.
    Dot(&'static str),
}

pub struct Group {
    pub label: &'static str,
    pub items: Vec<Item>,
}

/// What choosing a row does.
#[derive(Clone, Debug)]
pub enum Action {
    OpenChat { id: String, title: String },
    /// A found message: its chat, landed on it; a channel reply's post.
    OpenMessage { conv: String, msg_id: String, root: Option<String>, title: String },
    OpenPerson(Person),
    AddMember(Person),
    AddToCall(Person),
    /// Into the new group's draft (the palette stays open).
    PickForGroup(Person),
    /// The group of the draft and me.
    CreateGroup,
    NewMeeting,
    Submenu(SearchMode),
    Calendar,
    Activity,
    Settings,
    ToggleTheme,
    SetStatus(&'static str),
}

impl Action {
    fn shortcut(&self) -> Option<teams_model::keymap::Command> {
        use teams_model::keymap::Command;
        match self {
            Self::Submenu(SearchMode::People) => Some(Command::ChatNew),
            Self::Calendar => Some(Command::ViewCalendar),
            Self::Activity => Some(Command::ViewActivity),
            Self::Settings => Some(Command::SettingsOpen),
            _ => None,
        }
    }
}

impl Teams {
    /// Ctrl+K: the palette at its root.
    pub fn open_search(&mut self) {
        self.open_palette(SearchMode::All);
    }

    /// Ctrl+N, and the sidebar's New chat: the palette narrowed to people.
    pub fn open_new_chat(&mut self) {
        self.open_palette(SearchMode::People);
    }

    /// The palette open in `mode`, its field empty and focused; a box's
    /// mention list closes, the palette taking the keyboard over it.
    pub fn open_palette(&mut self, mode: SearchMode) {
        for pane in Pane::ALL {
            self.composer_mut(pane).picker = None;
        }
        self.ui.palette.open = true;
        self.enter_search_mode(mode);
    }

    /// Whether the palette is open (Escape's second step).
    pub fn search_open(&self) -> bool {
        self.ui.palette.open
    }

    /// Close the palette, as it was before it opened, the keyboard handed
    /// back (its field had it).
    pub fn close_search(&mut self) {
        self.ui.palette = Palette::default();
        self.return_keyboard();
    }

    /// Change what the palette is for, from the root or back to it, with
    /// an empty field.
    pub fn enter_search_mode(&mut self, mode: SearchMode) {
        let p = &mut self.ui.palette;
        p.mode = mode;
        p.group_draft.clear();
        p.field = TextEdit::new("");
        p.field.focused = true;
        p.people.clear();
        p.hits.clear();
        p.in_flight = 0;
        p.ix = 0;
    }

    /// The field's text changed: the highlight back on the first row, and
    /// people and messages looked up for it.
    pub fn palette_changed(&mut self, tx: &mut Tx) {
        self.ui.palette.ix = 0;
        self.ui.scrollbars.stop(crate::scrollbar::Surface::Plain(crate::scrollbar::Plain::Palette));
        tx.scroll_to_y("palette-results", 0.0);
        if matches!(self.ui.palette.mode, SearchMode::All | SearchMode::People | SearchMode::AddMember(_) | SearchMode::AddToCall | SearchMode::NewGroup) {
            self.run_people_search();
        }
    }

    /// Look up people and messages for the query (two letters at least).
    /// An answer to an earlier query is dropped when it lands late.
    pub fn run_people_search(&mut self) {
        let q = self.ui.palette.field.text.trim().to_owned();
        self.ui.palette.in_flight = 0;
        if q.chars().count() < 2 {
            return;
        }
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            self.search_samples(&q);
            return;
        }
        let (asked, query) = (q.clone(), q.clone());
        // The picker's own search, whose results are accounts a chat can
        // take; an address it doesn't know is looked up as one.
        // An address is also asked of the organisation it belongs to:
        // where the tenant has a guest for it, the search knows the guest
        // alone, and the person is at their own account.
        let people = self.svc.spawn(
            move |client| async move {
                let mut people = client.search_users(&query).await?;
                if !query.contains('@') {
                    return Ok((people, Vec::new()));
                }
                if people.is_empty() {
                    people = client.accounts_by_email(std::slice::from_ref(&query)).await?;
                }
                let outside = client.federated_by_email(std::slice::from_ref(&query)).await.unwrap_or_else(|e| {
                    log::warn!("palette: looking an address up at its own organisation failed: {e:#}");
                    Vec::new()
                });
                Ok((people, outside))
            },
            move |s: &mut Teams, result, _| s.on_people_answer(&asked, result),
        );
        let (asked, query) = (q.clone(), q);
        let messages = self.svc.spawn(move |client| async move { client.search_messages(&query).await }, move |s: &mut Teams, result, _| {
            s.on_messages_found(&asked, result)
        });
        self.ui.palette.in_flight = u8::from(people) + u8::from(messages);
    }

    /// People found for `asked`. Whether the view changed.
    pub fn on_people_found(&mut self, asked: &str, result: anyhow::Result<Vec<Person>>) -> bool {
        self.on_people_answer(asked, result.map(|people| (people, Vec::new())))
    }

    /// The search's answer for `asked`: the people found, and for an
    /// address whoever its own organisation says has it (`outside`, by
    /// object id). Their own account heads the list, said to be whose it
    /// is by the directory's record of it, in place of a guest of the
    /// same id. Whether the view changed.
    pub fn on_people_answer(&mut self, asked: &str, result: anyhow::Result<PeopleAnswer>) -> bool {
        let p = &mut self.ui.palette;
        if !p.open || p.field.text.trim() != asked {
            return false;
        }
        p.in_flight = p.in_flight.saturating_sub(1);
        match result {
            Ok((mut people, outside)) => {
                for (id, profile) in outside.into_iter().rev() {
                    people.retain(|person| person.object_id != id);
                    people.insert(0, Person { object_id: id.clone(), display_name: profile.name.clone(), email: profile.email.clone() });
                    let mut m = self.m.write();
                    m.sidebar.names.entry(id.clone()).or_insert_with(|| profile.name.clone());
                    m.cards.note_profile(&id, profile);
                }
                self.ui.palette.people = people;
            }
            Err(e) => log::warn!("palette: people search: {e:#}"),
        }
        true
    }

    /// What the palette lists as people for `q` (lowercased): the search's
    /// answers, then the people of other organisations already in a chat
    /// here whose name or address has every word of it. The search knows
    /// the tenant's own accounts alone, so someone outside it could not be
    /// found by name, only by the chats they were in. Only accounts the
    /// directory has answered for this session are listed: a chat's
    /// partner whose account is gone is not offered again.
    fn people_found(&self, q: &str) -> Vec<Person> {
        let mut people = self.ui.palette.people.clone();
        let m = self.m.read();
        let known = outside_people_matching(&m.cards.directory, q, |id| id == m.me.id || people.iter().any(|person| person.object_id == id));
        people.extend(known);
        people
    }

    /// A found person's row: under their name their address (scrambled in
    /// streamer mode), and for someone of another organisation its name,
    /// which is what tells their own account from a guest of the same
    /// name here.
    fn person_item(&self, person: &Person, action: Action) -> Item {
        let m = self.m.read();
        let streamer = m.prefs.streamer_mode;
        let known = m.cards.directory.get(&person.object_id);
        let email = person.email.clone().or_else(|| known.and_then(|k| k.email.clone())).map(|e| shown(streamer, &e));
        let organisation = known.and_then(|k| k.organisation.clone());
        let parts: Vec<String> = email.into_iter().chain(organisation).collect();
        Item {
            key: format!("sr-p-{}", person.object_id),
            leading: Leading::Person { id: person.object_id.clone(), name: person.display_name.clone() },
            title: person.display_name.clone(),
            named: true,
            title_rest: None,
            subtitle: (!parts.is_empty()).then(|| parts.join(" · ")),
            trailing: None,
            action,
        }
    }

    /// Messages found for `asked`. Whether the view changed.
    pub fn on_messages_found(&mut self, asked: &str, result: anyhow::Result<Vec<MessageHit>>) -> bool {
        let p = &mut self.ui.palette;
        if !p.open || p.field.text.trim() != asked {
            return false;
        }
        p.in_flight = p.in_flight.saturating_sub(1);
        match result {
            Ok(hits) => p.hits = hits,
            Err(e) => log::warn!("palette: message search: {e:#}"),
        }
        true
    }

    /// A key in the palette's field, before its editor: Up and Down move
    /// the highlight, Return runs it, Backspace in an empty field takes
    /// back the last person picked for a group or steps back to the root,
    /// Escape goes up the window's chain.
    pub fn palette_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        if crate::menus::field::sent_paste(ev, tx) {
            return true;
        }
        let n = self.palette_groups().iter().map(|g| g.items.len()).sum::<usize>();
        let p = &mut self.ui.palette;
        match ev.key {
            Key::Up => {
                p.ix = p.ix.saturating_sub(1);
                self.follow_palette_selection(true, tx);
            }
            Key::Down => {
                p.ix = (p.ix + 1).min(n.saturating_sub(1));
                self.follow_palette_selection(false, tx);
            }
            Key::Enter => self.run_highlighted_palette_item(tx),
            Key::Backspace if p.field.text.is_empty() && p.mode == SearchMode::NewGroup && !p.group_draft.is_empty() => {
                p.group_draft.pop();
            }
            Key::Backspace if p.field.text.is_empty() && p.mode != SearchMode::All => self.enter_search_mode(SearchMode::All),
            Key::Escape => return self.escape(tx),
            _ => return false,
        }
        tx.instant();
        true
    }

    /// Keep the highlighted row in view after the arrow keys move it, and,
    /// stepping up onto a group's first row, the group's label over it.
    fn follow_palette_selection(&mut self, up: bool, tx: &mut Tx) {
        let mut flat = 0;
        let mut reveal = None;
        for (g, group) in self.palette_groups().iter().enumerate() {
            let ix = self.ui.palette.ix;
            if ix < flat + group.items.len() {
                let within = ix - flat;
                reveal = match (within == 0 && up, group.items.get(within)) {
                    (true, _) => Some(format!("palette-group-{g}")),
                    (false, item) => item.map(|item| item.key.clone()),
                };
                break;
            }
            flat += group.items.len();
        }
        if let Some(key) = reveal {
            self.reveal_in(crate::scrollbar::Surface::Plain(crate::scrollbar::Plain::Palette), None, key, tx);
        }
    }

    /// Return: run the highlighted row.
    pub fn run_highlighted_palette_item(&mut self, tx: &mut Tx) {
        let ix = self.ui.palette.ix;
        let action = self.palette_groups().into_iter().flat_map(|g| g.items).nth(ix).map(|item| item.action);
        if let Some(action) = action {
            self.run_palette_action(action, tx);
        }
    }

    /// Choose a row: what it opens opens in the main pane.
    pub fn run_palette_action(&mut self, action: Action, tx: &mut Tx) {
        tx.instant();
        match action {
            Action::OpenChat { id, title } => {
                self.close_search();
                self.show_chat_titled(&id, Some(title), tx);
            }
            Action::OpenMessage { conv, msg_id, root, title } => {
                self.close_search();
                // A channel shows its posts: a reply lands on its post.
                let in_channel = conv.ends_with("@thread.tacv2") || conv.ends_with("@thread.skype");
                let thread = root.clone().filter(|_| in_channel);
                let target = if in_channel { root.unwrap_or(msg_id) } else { msg_id };
                self.show_chat_titled(&conv, Some(title), tx);
                self.jump_to_message(Pane::Main, &target);
                self.advance_jumps(tx);
                // A reply found in a channel: its thread opens beside the
                // post too, as the GPUI app's `set_open_thread(root)`.
                if let Some(root) = thread {
                    let was_open = self.thread_open();
                    self.open_thread(&root);
                    self.thread_slides_open(was_open, tx);
                }
            }
            Action::OpenPerson(person) => {
                self.close_search();
                self.open_person_chat(&person, tx);
            }
            Action::AddMember(person) => {
                if let SearchMode::AddMember(conv) = self.ui.palette.mode.clone() {
                    self.close_search();
                    self.open_add_member_dialog(conv, person);
                }
            }
            Action::AddToCall(person) => {
                self.close_search();
                self.add_to_call(person);
            }
            Action::PickForGroup(person) => {
                let p = &mut self.ui.palette;
                if !p.group_draft.iter().any(|q| q.object_id == person.object_id) {
                    p.group_draft.push(person);
                }
                // Back to an empty field for the next name, the mode kept;
                // a search on its way for the name typed is let go.
                p.field = TextEdit::new("");
                p.field.focused = true;
                p.people.clear();
                p.hits.clear();
                p.in_flight = 0;
                p.ix = 0;
            }
            Action::CreateGroup => {
                let picked = std::mem::take(&mut self.ui.palette.group_draft);
                self.close_search();
                self.start_group_draft(picked, tx);
            }
            Action::NewMeeting => {
                self.close_search();
                self.show_view(AppView::Calendar);
                self.open_new_event();
            }
            Action::Submenu(mode) => self.enter_search_mode(mode),
            Action::Calendar => {
                self.close_search();
                self.show_view(AppView::Calendar);
            }
            Action::Activity => {
                self.close_search();
                self.show_view(AppView::Activity);
            }
            Action::Settings => {
                self.close_search();
                self.open_settings();
            }
            Action::ToggleTheme => {
                self.close_search();
                self.toggle_theme();
            }
            Action::SetStatus(key) => {
                self.close_search();
                self.set_my_availability(key, crate::menus::PresenceDuration::UntilReset);
            }
        }
    }

    /// Switch the theme between light and dark, from the appearance drawn
    /// now (the GPUI app's `PaletteAction::ToggleTheme`): kept as every
    /// setting is (`Teams::prefs_keep`).
    pub fn toggle_theme(&mut self) {
        let pref = if crate::look::Look::current().dark { teams_model::theme::ThemePreference::Light } else { teams_model::theme::ThemePreference::Dark };
        self.set_theme_preference(pref);
    }

    /// What the palette lists for its mode and query: the groups in order,
    /// as T3 Code's command palette. Empty at the root: actions and the
    /// recent chats; typing searches actions, chats, people and messages,
    /// and a leading `>` keeps to actions.
    pub fn palette_groups(&self) -> Vec<Group> {
        let model = self.m.read();
        let p = &self.ui.palette;
        let raw = p.field.text.trim();
        let actions_only = raw.starts_with('>');
        let q = raw.trim_start_matches('>').trim().to_lowercase();
        let limit = if q.is_empty() { 12 } else { 8 };
        let chats_label = if q.is_empty() { "Recent chats" } else { "Chats" };
        let mut groups = Vec::new();
        match &p.mode {
            SearchMode::People | SearchMode::AddMember(_) | SearchMode::AddToCall | SearchMode::NewGroup => self.people_groups(&q, &mut groups),
            SearchMode::Status => {
                let current = model.people.mine.as_deref();
                let items = crate::menus::AVAILABILITIES
                    .iter()
                    .filter(|(_, label)| q.is_empty() || label.to_lowercase().contains(&q))
                    .map(|(key, label)| Item {
                        key: format!("sr-s-{key}"),
                        leading: Leading::Dot(key),
                        title: (*label).to_owned(),
                        named: false,
                        title_rest: None,
                        subtitle: (current == Some(*key)).then(|| "Current status".to_owned()),
                        trailing: None,
                        action: Action::SetStatus(key),
                    })
                    .collect();
                groups.push(Group { label: "Set status", items });
            }
            SearchMode::All => {
                let items: Vec<Item> = actions(self).into_iter().filter(|item| q.is_empty() || item.title.to_lowercase().contains(&q)).collect();
                if !items.is_empty() {
                    groups.push(Group { label: "Actions", items });
                }
                if actions_only {
                    return groups;
                }
                let chats: Vec<Item> = self
                    .chats_matching(&q, limit)
                    .iter()
                    .map(|c| self.chat_item(c, Action::OpenChat { id: c.id.clone(), title: c.title.clone() }))
                    .collect();
                if !chats.is_empty() {
                    groups.push(Group { label: chats_label, items: chats });
                }
                let people = if q.is_empty() { Vec::new() } else { self.people_found(&q) };
                if !people.is_empty() {
                    groups.push(Group { label: "People", items: people.iter().map(|person| self.person_item(person, Action::OpenPerson(person.clone()))).collect() });
                }
                if !q.is_empty() && !p.hits.is_empty() {
                    groups.push(Group { label: "Messages", items: p.hits.iter().map(|hit| self.hit_item(hit)).collect() });
                }
            }
        }
        groups
    }

    /// People modes: a new group's making once two are picked (one would
    /// be a 1:1), then the recent 1:1 chats' people with an empty query,
    /// else the people found, the picked left out.
    fn people_groups(&self, q: &str, groups: &mut Vec<Group>) {
        let model = self.m.read();
        let p = &self.ui.palette;
        let mode = p.mode.clone();
        let action_for = move |person: Person| match &mode {
            SearchMode::AddMember(_) => Action::AddMember(person),
            SearchMode::AddToCall => Action::AddToCall(person),
            SearchMode::NewGroup => Action::PickForGroup(person),
            _ => Action::OpenPerson(person),
        };
        let mut picked: Vec<&str> = Vec::new();
        if p.mode == SearchMode::NewGroup {
            if p.group_draft.len() >= 2 {
                let streamer = model.prefs.streamer_mode;
                let names = p.group_draft.iter().map(|person| shown(streamer, &person.display_name)).collect::<Vec<_>>().join(", ");
                let mut items = Vec::new();
                // The group these people already share comes first; a new
                // one anyway is the next row down.
                let existing = self.existing_group_of(&p.group_draft);
                if let Some((id, title)) = existing.clone() {
                    items.push(Item {
                        key: "new-group-open".to_owned(),
                        leading: Leading::Badge(&icons::MESSAGE_SQUARE),
                        title: format!("Open the group with {names}"),
                        named: false,
                        title_rest: None,
                        subtitle: Some("You already share a group with them".to_owned()),
                        trailing: None,
                        action: Action::OpenChat { id, title },
                    });
                }
                items.push(Item {
                    key: "new-group-create".to_owned(),
                    leading: Leading::Badge(&icons::USERS),
                    title: if existing.is_some() { format!("Start a new group with {names} anyway") } else { format!("New group with {names}") },
                    named: false,
                    title_rest: None,
                    subtitle: Some(format!("{} people and you; made when you send the first message", p.group_draft.len())),
                    trailing: None,
                    action: Action::CreateGroup,
                });
                groups.push(Group { label: "New group", items });
            }
            picked = p.group_draft.iter().map(|person| person.object_id.as_str()).chain(std::iter::once(model.me.id.as_str())).collect();
        }
        if q.is_empty() {
            // The people of the recent 1:1 chats, newest first.
            let mut seen: Vec<&str> = Vec::new();
            let items = self
                .m.read()
                .sidebar
                .recent
                .iter()
                .filter_map(|c| c.user_id.as_deref().map(|uid| (uid, c)))
                .filter(|(uid, _)| {
                    let new = !picked.contains(uid) && !seen.contains(uid);
                    seen.push(*uid);
                    new
                })
                .take(12)
                .map(|(uid, c)| Item {
                    key: format!("sr-p-{uid}"),
                    leading: Leading::Person { id: uid.to_owned(), name: c.title.clone() },
                    title: c.title.clone(),
                    named: true,
                    title_rest: None,
                    subtitle: Some(crate::people::label(model.people.of(uid)).to_owned()),
                    trailing: c.last_time.as_deref().and_then(teams_model::vm::rel_time),
                    action: action_for(Person { object_id: uid.to_owned(), display_name: c.title.clone(), email: None }),
                })
                .collect();
            groups.push(Group { label: "Recent people", items });
        } else {
            let items = self.people_found(q).iter().filter(|person| !picked.contains(&person.object_id.as_str())).map(|person| self.person_item(person, action_for(person.clone()))).collect();
            groups.push(Group { label: "People", items });
        }
    }

    /// Chats and channels whose title has `q` (all of the recent ones when
    /// it is empty), newest first, without repeats.
    pub(crate) fn chats_matching(&self, q: &str, limit: usize) -> Vec<ChatVm> {
        let m = self.m.read();
        let sidebar = &m.sidebar;
        let mut seen: Vec<&str> = Vec::new();
        sidebar
            .folders
            .iter()
            .flat_map(|f| f.chats.iter())
            .chain(sidebar.recent.iter())
            .chain(sidebar.teams.iter().flat_map(|t| t.channels.iter()))
            .filter(|c| q.is_empty() || c.title.to_lowercase().contains(q))
            .filter(|c| {
                let new = !seen.contains(&c.id.as_str());
                seen.push(&c.id);
                new
            })
            .take(limit)
            .cloned()
            .collect()
    }

    fn chat_item(&self, c: &ChatVm, action: Action) -> Item {
        Item {
            key: format!("sr-c-{}", c.id),
            leading: Leading::Chat(c.id.clone()),
            title: c.title.clone(),
            named: true,
            title_rest: None,
            subtitle: self.chat_description(c),
            trailing: c.last_time.as_deref().and_then(teams_model::vm::rel_time),
            action,
        }
    }

    /// A chat's second line: what kind of place it is, its team's and its
    /// members' names scrambled in streamer mode.
    pub(crate) fn chat_description(&self, c: &ChatVm) -> Option<String> {
        let streamer = self.m.read().prefs.streamer_mode;
        let mut parts: Vec<String> = Vec::new();
        if let Some(team) = self.m.read().sidebar.teams.iter().find(|t| t.channels.iter().any(|ch| ch.id == c.id)) {
            parts.push(format!("Channel in {}", shown(streamer, &team.name)));
        } else if c.is_meeting() {
            parts.push("Meeting chat".to_owned());
        } else if let Some(uid) = &c.user_id {
            if let Some(availability) = self.m.read().people.of(uid) {
                parts.push(crate::people::label(Some(availability)).to_owned());
            }
        } else if !c.members_label.is_empty() && c.titled {
            parts.push(c.members_label.split(", ").map(|n| shown(streamer, n)).collect::<Vec<_>>().join(", "));
        } else {
            parts.push(format!("Group · {} members", c.member_ids.len() + 1));
        }
        if self.open_id(Pane::Main).as_deref() == Some(c.id.as_str()) {
            parts.push("Current chat".to_owned());
        }
        (!parts.is_empty()).then(|| parts.join(" · "))
    }

    fn hit_item(&self, hit: &MessageHit) -> Item {
        let preview = teams_core::util::html_to_text(&hit.preview).replace('\n', " ");
        let chat_title = self.m.read().sidebar.title_of(&hit.conversation_id).map(str::to_owned).unwrap_or_else(|| hit.to.clone());
        let sender = if hit.sender.is_empty() { "Message".to_owned() } else { hit.sender.clone() };
        let to = if hit.conversation_id.ends_with("@unq.gbl.spaces") { "to" } else { "in" };
        Item {
            key: format!("sr-m-{}-{}", hit.conversation_id, hit.message_id),
            leading: Leading::Person { id: hit.sender_id.clone().unwrap_or_else(|| sender.clone()), name: sender.clone() },
            title_rest: (!chat_title.is_empty() && chat_title != sender).then(|| format!("{to} {chat_title}")),
            title: sender,
            named: true,
            subtitle: Some(preview.chars().take(120).collect()),
            trailing: hit.time.as_deref().and_then(teams_model::vm::rel_time),
            action: Action::OpenMessage { conv: hit.conversation_id.clone(), msg_id: hit.message_id.clone(), root: hit.parent_id.clone(), title: chat_title },
        }
    }

    /// The unnamed group of exactly `people` and me, if one is listed.
    pub fn existing_group_of(&self, people: &[Person]) -> Option<(String, String)> {
        let sidebar = &self.m.read().sidebar;
        sidebar
            .folders
            .iter()
            .flat_map(|f| f.chats.iter())
            .chain(sidebar.recent.iter())
            .find(|c| {
                c.user_id.is_none()
                    && !c.titled
                    && !c.is_meeting()
                    && c.member_ids.len() == people.len()
                    && c.member_ids.iter().all(|id| people.iter().any(|p| p.object_id == *id))
            })
            .map(|c| (c.id.clone(), c.title.clone()))
    }
}

/// The people of other organisations in `directory` whose name or address
/// has every word of `q` (lowercased), by name, eight at most; `skip`
/// leaves out by object id (the GPUI app's `outside_people_matching`).
pub fn outside_people_matching(directory: &HashMap<String, Profile>, q: &str, skip: impl Fn(&str) -> bool) -> Vec<Person> {
    let words: Vec<&str> = q.split_whitespace().collect();
    if q.len() < 2 || words.is_empty() {
        return Vec::new();
    }
    let mut known: Vec<Person> = directory
        .iter()
        .filter(|(id, profile)| profile.organisation.is_some() && !skip(id))
        .filter(|(_, profile)| {
            let text = format!("{} {}", profile.name, profile.email.as_deref().unwrap_or("")).to_lowercase();
            words.iter().all(|w| text.contains(w))
        })
        .map(|(id, profile)| Person { object_id: id.clone(), display_name: profile.name.clone(), email: profile.email.clone() })
        .collect();
    known.sort_by(|a, b| a.display_name.cmp(&b.display_name).then_with(|| a.object_id.cmp(&b.object_id)));
    known.truncate(8);
    known
}

/// `name` as a line of plain text may hold it: scrambled in streamer
/// mode.
fn shown(streamer: bool, name: &str) -> String {
    if streamer { teams_model::streamer::scramble(name) } else { name.to_owned() }
}

/// The root's actions, with their shortcuts.
fn actions(s: &Teams) -> Vec<Item> {
    let theme = if crate::look::Look::current().dark { "Switch to the light theme" } else { "Switch to the dark theme" };
    let list: [(&str, &str, &'static Icon, Action); 8] = [
        ("pal-act-new", "New chat", &icons::SQUARE_PEN, Action::Submenu(SearchMode::People)),
        ("pal-act-new-group", "New group", &icons::USERS, Action::Submenu(SearchMode::NewGroup)),
        ("pal-act-calendar", "Calendar", &icons::component::CALENDAR, Action::Calendar),
        ("pal-act-activity", "Activity", &icons::component::BELL, Action::Activity),
        ("pal-act-meeting", "New meeting", &icons::MEETING, Action::NewMeeting),
        ("pal-act-status", "Set status…", &icons::CLOCK, Action::Submenu(SearchMode::Status)),
        ("pal-act-theme", theme, &icons::APPEARANCE, Action::ToggleTheme),
        ("pal-act-settings", "Open settings", &icons::component::SETTINGS, Action::Settings),
    ];
    list.into_iter()
        .map(|(key, title, glyph, action)| Item {
            key: key.to_owned(),
            leading: Leading::Glyph(glyph),
            title: title.to_owned(),
            named: false,
            title_rest: None,
            subtitle: None,
            trailing: action.shortcut().and_then(|command| s.shortcut_label(command)),
            action,
        })
        .collect()
}
