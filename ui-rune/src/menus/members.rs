//! An open group's members (the GPUI app's `render_members_menu` in
//! `shell.rs` and the actions in `members.rs`), from the member count
//! beside its title: me and the others by name with their presence, a
//! group's members removable from their row, and Add people, Name the
//! group and Leave (pressed twice). A 1:1 has Add people, which makes a
//! group of the pair and whoever is picked.
//!
//! Removing, leaving, naming and adding are writes, through the gate.

use rune::{Cursor, El, ScrollSpec, col, icon, row};
use teams_core::api::Change;

use crate::layers::Layer;
use crate::look::Look;
use crate::menu::{self, Place};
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
        let mut faces: Vec<String> = self.m.sidebar.find(&conv).map(|c| c.member_ids.clone()).unwrap_or_default();
        faces.push(self.m.me.id.clone());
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
        let (c, who) = (conv.to_owned(), object_id.to_owned());
        let what = if leaving { "Leaving a chat" } else { "Removing someone from a chat" };
        self.write(what, Change::Other, move |client| async move { client.remove_member(&c, &who).await }, |s: &mut Teams, result, _| {
            if result.is_ok() {
                s.after_membership_change();
            }
            true
        });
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
                self.ui.palette.group_draft.push(teams_core::api::models::Person { object_id: uid, display_name: name, email: None });
            }
            None => self.open_palette(crate::palette::SearchMode::AddMember(conv.to_owned())),
        }
    }
}

/// The members, under the member count.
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
        let mut member = row()
            .key(format!("member-{id}"))
            .gap(8.0)
            .items_center()
            .px(10.0)
            .py(4.0)
            .radius(6.0)
            .child(crate::avatar::person(name, id, picture.as_ref(), 22.0))
            .child(t.name(name).font(menu::ROW).color(t.text).truncate().shrink().grow(1.0))
            .child(menu::dot(crate::people::color(availability, &t), 8.0));
        if removable {
            let hover_id = id.clone();
            member = member.on_hover_change(move |s: &mut Teams, h, _| {
                if let Some(m) = s.ui.layers.members_menu.as_mut() {
                    if h {
                        m.hovered = Some(hover_id.clone());
                    } else if m.hovered.as_deref() == Some(hover_id.as_str()) {
                        m.hovered = None;
                    }
                }
            });
        }
        if removable && hovered {
            let (conv, who) = (m.conv.clone(), id.clone());
            member = member.child(
                col()
                    .key(format!("member-remove-{id}"))
                    .size(20.0, 20.0)
                    .radius(5.0)
                    .center()
                    .hover(t.overlay)
                    .cursor(Cursor::Pointer)
                    .child(icon(&crate::icons::X, 11.0).color(t.secondary))
                    .on_press(move |s: &mut Teams| s.remove_member(&conv, &who)),
            );
        }
        rows = rows.child(member);
    }
    let list = col().w_full().max_h(370.0).shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(rows);
    let mut panel = menu::panel(&t).min_w(240.0).max_h(420.0).child(menu::heading(&t, format!("{} members", people.len()))).child(list);
    if let Some(conv) = direct {
        panel = panel.child(menu::separator(&t)).child(menu::icon_row(&t, "members-add", &crate::icons::USERS, "Add people").on_press(move |s: &mut Teams| s.open_add_people(&conv)));
    }
    if let Some(conv) = group {
        let leave = if m.leave_armed { "Leave the chat? Click again" } else { "Leave" };
        let (add, rename, leave_conv) = (conv.clone(), conv.clone(), conv);
        panel = panel
            .child(menu::separator(&t))
            .child(menu::icon_row(&t, "members-add", &crate::icons::USERS, "Add people").on_press(move |s: &mut Teams| s.open_add_people(&add)))
            .child(menu::icon_row(&t, "members-rename", &crate::icons::PENCIL, "Name the group").on_press(move |s: &mut Teams| {
                s.close_layer(Layer::MembersMenu);
                s.open_rename_dialog(&rename);
            }))
            .child(menu::icon_row(&t, "members-leave", &crate::icons::X, leave).on_press(move |s: &mut Teams| {
                let armed = s.ui.layers.members_menu.as_ref().is_some_and(|m| m.leave_armed);
                if armed {
                    let me = s.m.read().me.id.clone();
                    s.remove_member(&leave_conv, &me);
                } else if let Some(m) = s.ui.layers.members_menu.as_mut() {
                    m.leave_armed = true;
                }
            }));
    }
    let place = Place::By { key: "members-count".to_owned(), side: rune::Side::Bottom, align: rune::Align::Start, gap: 16.0 };
    menu::popover("members-menu", place, panel, None)
}
