//! An open group's members (the GPUI app's `render_members_menu` in
//! `shell.rs` and the actions in `members.rs`), from the member count
//! beside its title: me and the others by name with their presence, a
//! group's members removable from their row, and Add people, Name the
//! group and Leave (pressed twice). A 1:1 has Add people, which makes a
//! group of the pair and whoever is picked.
//!
//! Removing, leaving, naming and adding are writes, through the gate,
//! each confirmed in the notice. A new group starts as a draft chat that
//! its first message makes (`start_group_draft`).

use rune::{El, ScrollSpec, Tx, col};
use rune_kit::{ControlSize, IconButton, IconButtonVariant, MenuItem};
use teams_core::api::Change;
use teams_core::api::models::Person;
use teams_model::send::DRAFT_PREFIX;

use crate::chrome;
use crate::layers::Layer;
use crate::look::Look;
use crate::menus::Place;
use crate::state::{Pane, Teams};

/// The list while open.
#[derive(Clone, Debug, PartialEq)]
pub struct MembersMenu {
    pub pane: Pane,
    /// The conversation whose members these are.
    pub conv: String,
    /// The member row under the pointer, which shows its remove button.
    pub hovered: Option<String>,
    /// Leave was pressed once: the next press leaves.
    pub leave_armed: bool,
}

impl Teams {
    /// The member count beside `pane`'s title was pressed: its members,
    /// their presence read now (the GPUI app's `refresh_presence` on
    /// open, which asks for the open chat's first 40).
    pub fn open_members_menu(&mut self, pane: Pane) {
        let Some(conv) = self.open_id(pane) else { return };
        let members: Vec<String> = self.m.read().sidebar.find(&conv).map(|c| c.member_ids.iter().take(40).cloned().collect()).unwrap_or_default();
        let fresh = members.iter().any(|id| !self.m.read().people.asked.contains(id));
        {
            let visible = &mut self.m.write().people.visible;
            visible.extend(members);
            visible.sort();
            visible.dedup();
        }
        if fresh {
            self.refresh_presence();
        }
        // Their faces, whether or not the sidebar has drawn them.
        let faces: Vec<String> = {
            let m = self.m.read();
            let mut faces: Vec<String> = m.sidebar.find(&conv).map(|c| c.member_ids.clone()).unwrap_or_default();
            faces.push(m.me.id.clone());
            faces
        };
        for id in faces.into_iter().filter(|id| !id.is_empty()) {
            self.want_picture(&crate::media::Pic::Avatar(id));
        }
        self.ui.layers.members_menu = Some(MembersMenu { pane, conv, hovered: None, leave_armed: false });
    }

    /// Take `object_id` out of group `conv`, or with my own id leave it
    /// (the GPUI app's `remove_member`).
    pub fn remove_member(&mut self, conv: &str, object_id: &str) {
        let leaving = object_id == self.m.read().me.id;
        self.ui.layers.members_menu = None;
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            if leaving {
                return self.hide_sample_chat(conv);
            }
            return self.update_sample_group(conv, |chat| chat.member_ids.retain(|id| id != object_id));
        }
        let name = self.shown_person(object_id).unwrap_or_else(|| "them".to_owned());
        let (c, who) = (conv.to_owned(), object_id.to_owned());
        let (c_done, who_done) = (c.clone(), who.clone());
        let what = if leaving { "Leaving a chat" } else { "Removing someone from a chat" };
        let went = self.write(what, Change::Other, move |client| async move { client.remove_member(&c, &who).await }, move |s: &mut Teams, result, _| {
            if !leaving && result.is_err() {
                s.update_local_group(&c_done, |chat| {
                    if !chat.member_ids.contains(&who_done) {
                        chat.member_ids.push(who_done);
                    }
                });
            }
            s.membership_changed(
                result,
                if leaving { "You left the chat".to_owned() } else { format!("Removed {name}") },
                || if leaving { "Couldn't leave the chat".to_owned() } else { format!("Couldn't remove {name}") },
            );
            true
        });
        if went {
            if leaving {
                self.take_off_sidebar(conv);
            } else {
                let id = object_id.to_owned();
                self.update_local_group(conv, |chat| chat.member_ids.retain(|member| member != &id));
            }
        }
    }

    /// A membership change answered: the notice confirms it (`done`) or
    /// says it failed (`failed`, the error after it), as the GPUI app's
    /// status line; a refusal was said already. The group is read again
    /// either way: its roster, its line about the change, its presence.
    pub fn membership_changed(&mut self, result: anyhow::Result<()>, done: String, failed: impl FnOnce() -> String) {
        match result {
            Ok(()) => self.notify_private(done, "Chat membership updated."),
            Err(e) if e.downcast_ref::<teams_core::api::Refused>().is_some() => return,
            Err(e) => self.notify_private(format!("{}: {}", failed(), crate::status::whole(&e)), "Could not update chat membership. Try again."),
        }
        self.after_membership_change();
    }

    /// `id`'s name as the window shows it (scrambled in streamer mode).
    pub fn shown_person(&self, id: &str) -> Option<String> {
        let m = self.m.read();
        let name = m.sidebar.names.get(id)?;
        Some(if m.prefs.streamer_mode { teams_model::streamer::scramble(name) } else { name.clone() })
    }

    /// A new group of `people` and me, as the web client starts one (the
    /// GPUI app's `start_group_draft`): a `draft:<ids>` chat titled with
    /// their names at the top of Recent, open to write in now, the thread
    /// itself made when the first message is sent (`send::deliver`'s
    /// `create_group_chat`, through the write gate like any send), so a
    /// pick never written to leaves nothing behind and adds no one to
    /// anything. Local until that send, so an observer opens it too.
    pub fn start_group_draft(&mut self, people: Vec<Person>, tx: &mut Tx) {
        if people.len() < 2 {
            return;
        }
        let mut ids: Vec<String> = people.iter().map(|p| p.object_id.clone()).collect();
        ids.sort();
        let id = format!("{DRAFT_PREFIX}{}", ids.join(","));
        let title = people.iter().map(|p| p.display_name.as_str()).collect::<Vec<_>>().join(", ");
        {
            let mut g = self.m.write();
            let m = &mut *g;
            for p in &people {
                m.sidebar.names.entry(p.object_id.clone()).or_insert_with(|| p.display_name.clone());
            }
            let mut row = teams_model::vm::synthesize_chat(&id, &m.me.id, &m.me.name);
            row.title = title.clone();
            row.titled = false;
            // Its face's names, in its members' order.
            row.members_label = teams_model::vm::members_label(&ids, &m.sidebar.names).unwrap_or_default();
            row.member_ids = ids;
            row.last_time = Some(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
            let recent = &mut m.sidebar.recent;
            recent.retain(|c| c.id != id);
            recent.insert(0, row);
        }
        self.refresh_sidebar();
        self.show_chat_titled(&id, Some(title), tx);
        // Nothing to load or cache yet: an empty chat to write in.
        if let Some(conv) = self.m.write().conv_mut(Pane::Main).filter(|c| c.id == id) {
            conv.history = crate::state::History::Known(Vec::new());
        }
    }

    /// The thread made for draft group `draft`'s first message takes the
    /// draft's place (the GPUI app's `draft_became`): its row, the pane
    /// showing it, and its draft, with its files, people and reply; then
    /// the group is read as after any membership change.
    pub fn draft_became(&mut self, draft: &str, thread: &str) {
        {
            let sidebar = &mut self.m.write().sidebar;
            for c in sidebar.recent.iter_mut().chain(sidebar.folders.iter_mut().flat_map(|f| f.chats.iter_mut())).filter(|c| c.id == draft) {
                c.id = thread.to_owned();
            }
        }
        self.refresh_sidebar();
        {
            let mut m = self.m.write();
            for pane in Pane::ALL {
                if let Some(conv) = m.conv_mut(pane).filter(|c| c.id == draft) {
                    conv.id = thread.to_owned();
                    m.panes[pane.ix()].rev += 1;
                }
            }
            m.compose.rename(draft, thread);
        }
        self.after_membership_change();
    }

    /// Add people to `conv` (the GPUI app's `open_add_people`): a 1:1
    /// can't take a third, so as the official client does a new group of
    /// the pair and whoever is picked is made instead, the palette opening
    /// on the new group's pick with the other person in it.
    pub fn open_add_people(&mut self, conv: &str) {
        self.ui.layers.members_menu = None;
        let other = self.m.read().sidebar.find(conv).and_then(|c| c.user_id.clone().map(|uid| (uid, c.title.clone())));
        match other {
            Some((uid, name)) => {
                self.open_palette(crate::palette::SearchMode::NewGroup);
                self.ui.palette.group_draft.push(Person { object_id: uid, display_name: name, email: None });
            }
            None => self.open_palette(crate::palette::SearchMode::AddMember(conv.to_owned())),
        }
    }
}

/// The members, under the panel's menu button or the header count.
pub fn view(s: &Teams, m: &MembersMenu) -> El {
    let model = s.m.read();
    let t = Look::current();
    let me = &model.me;
    let chat = model.sidebar.find(&m.conv);
    let mut people: Vec<(String, String)> = vec![(me.id.clone(), format!("{} (you)", me.name))];
    if let Some(chat) = chat {
        for id in &chat.member_ids {
            people.push((id.clone(), model.sidebar.names.get(id).cloned().unwrap_or_else(|| "Unknown".to_owned())));
        }
    }
    people[1..].sort_by_key(|(_, name)| name.to_lowercase());
    let group = chat.filter(|c| c.is_group()).map(|c| c.id.clone());
    let direct = chat.filter(|c| c.user_id.as_deref().is_some_and(|u| u != me.id)).map(|c| c.id.clone());
    let mut rows = col().key("members-list").gap(1.0);
    for (id, name) in &people {
        let availability = if *id == me.id { model.people.mine.as_deref() } else { model.people.of(id) };
        let removable = group.is_some() && *id != me.id;
        let hovered = m.hovered.as_deref() == Some(id.as_str());
        let picture = model.media.picture(&crate::media::Pic::Avatar(id.clone()));
        // Only a member who can be removed is a row of the menu's: the
        // others do nothing, so they don't light (parity M21).
        let member = if removable { chrome::menu_row(&t, format!("member-{id}")) } else { chrome::menu_row_still(format!("member-{id}")) };
        let mut member = member
            .h(32.0)
            .label(t.shown(name))
            .child(crate::avatar::person(name, id, picture.as_ref(), 22.0))
            .child(t.name(name).font(t.kit.ty.ui_compact).color(t.kit.c.text_base).truncate().shrink().grow(1.0))
            .child(crate::people::dot(availability, 8.0, &t));
        if removable {
            let (hover_id, press_id) = (id.clone(), id.clone());
            member = member
                .on_hover_change(move |s: &mut Teams, h, _| {
                    if let Some(m) = s.ui.layers.members_menu.as_mut() {
                        if h {
                            m.hovered = Some(hover_id.clone());
                        } else if m.hovered.as_deref() == Some(hover_id.as_str()) {
                            m.hovered = None;
                        }
                    }
                })
                // From the keyboard (Enter or Space on the row), its
                // remove button shows as under the pointer, the next stop
                // down. The press is the row's own, so the arrow stays.
                .cursor(rune::Cursor::Default)
                .on_press(move |s: &mut Teams| {
                    if let Some(m) = s.ui.layers.members_menu.as_mut() {
                        m.hovered = Some(press_id.clone());
                    }
                });
        }
        if removable && hovered {
            let (conv, who) = (m.conv.clone(), id.clone());
            let remove_key = format!("member-remove-{id}");
            let remove = IconButton::new(t.kit.glyph.close)
                .variant(IconButtonVariant::GhostMuted)
                .control_size(ControlSize::Small)
                .label("Remove from the chat")
                .help("Remove from the chat")
                .on_press(move |s: &mut Teams| s.remove_member(&conv, &who))
                .build(&t.kit);
            // An item of the menu's group draws no focus ring of its own
            // (rune leaves a menu's to its highlight): the Kit's, inside
            // its edge, while the keyboard is on it.
            let next = remove_key.clone();
            member = member.child(remove.key(remove_key).press_on_return().focus_ring(1.0, -1.0, t.kit.c.border_focus))
                .on_key(move |_: &mut Teams, ev: &rune::KeyEvent, tx: &mut Tx| {
                    if ev.key != rune::Key::Down || tx.focused().is_some_and(|key| key.ends_with(&next)) {
                        return false;
                    }
                    tx.focus(next.clone(), true);
                    true
                });
        }
        rows = rows.child(member);
    }
    // Keep the actions reachable even for a long roster.
    let actions = if group.is_some() { 3 } else { usize::from(direct.is_some()) };
    let list_height = 370.0 - actions as f32 * 32.0;
    let list = col().key("members-scroll").w_full().max_h(list_height).shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(rows);
    let list = crate::scrollbar::watch(s, crate::scrollbar::Surface::Plain(crate::scrollbar::Plain::Members), list);
    let place = if m.pane == Pane::Main && s.members_panel_shown() {
        Place::By { key: "members-panel-menu".to_owned(), placement: rune_kit::Placement::BottomEnd, gap: 4.0 }
    } else {
        Place::By { key: "members-count".to_owned(), placement: rune_kit::Placement::BottomStart, gap: 16.0 }
    };
    super::kit_menu("members", place, Teams::dismiss_top_layer, |menu| {
        let menu = menu.min_width(240.0).group_label(format!("{} members", people.len())).custom(list);
        let Some(add) = direct.or_else(|| group.clone()) else { return menu };
        let menu = menu.separator().item(MenuItem::new("Add people").key("members-add").icon(&crate::icons::USERS)
            .on_select(move |s: &mut Teams| s.open_add_people(&add)));
        let Some(rename) = group else { return menu };
        let leave_conv = rename.clone();
        let leave = if m.leave_armed { "Leave the chat? Click again" } else { "Leave" };
        menu.item(MenuItem::new("Name the group").key("members-rename").icon(&crate::icons::PENCIL).on_select(move |s: &mut Teams| {
            s.close_layer(Layer::MembersMenu);
            s.open_rename_dialog(&rename);
        })).item(MenuItem::new(leave).key("members-leave").icon(&crate::icons::X).danger(true).wrap(true).on_select(move |s: &mut Teams| {
            let Some(menu) = s.ui.layers.members_menu.as_mut() else { return };
            if !menu.leave_armed {
                menu.leave_armed = true;
                return;
            }
            let me = s.m.read().me.id.clone();
            s.remove_member(&leave_conv, &me);
        }))
    })
}
