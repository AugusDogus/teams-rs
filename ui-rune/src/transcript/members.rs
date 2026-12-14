//! The open group's members down the chat area's far edge, beside its
//! messages (the GPUI app's `render_members_panel`), as a chat server
//! lists them: who is around first, then who is not, each with their face
//! and presence, and a person's card under the pointer. It only shows;
//! changing the group is in the members menu, behind the button at its
//! head. The header's members button opens and closes it where the window
//! has room for the list and a usable transcript, and opens the members
//! menu where it hasn't. Whether it is open is the GPUI app's own setting
//! (`members_panel` in the prefs.json the two share).

use rune::{El, ScrollSpec, TextStyle, col, el, row, text};

use crate::look::Look;
use crate::media::Pic;
use crate::state::{Pane, Teams};
use crate::threads::MAIN_BESIDE_THREAD_MIN_W;

/// The panel's width.
pub const PANEL_W: f32 = 240.0;
/// The setting's name in prefs.json.
const PREF: &str = "members_panel";
/// A section's name over its people, as the sidebar's sections are named.
const SECTION: TextStyle = TextStyle::new(11.0, 600.0).tracking(0.7);
const NAME: TextStyle = crate::look::ROW_TITLE;
const STATUS: TextStyle = crate::look::CAPTION;

/// Whether someone with this `availability` is around.
fn around(availability: Option<&str>) -> bool {
    !matches!(availability, None | Some("Offline") | Some("PresenceUnknown"))
}

/// The people of a panel in its two sections, `(here, away)`: `me` first
/// among whoever is with them, the others by name.
pub fn sections(me: (String, String, Option<String>), mut others: Vec<(String, String, Option<String>)>) -> (Vec<(String, String, Option<String>)>, Vec<(String, String, Option<String>)>) {
    others.sort_by_key(|p| p.1.to_lowercase());
    others.insert(0, me);
    others.into_iter().partition(|p| around(p.2.as_deref()))
}

impl Teams {
    /// The setting: a group's members are listed beside its messages.
    pub fn members_panel_on(&self) -> bool {
        self.m.read().prefs.extra.get(PREF).and_then(serde_json::Value::as_bool).unwrap_or(false)
    }

    /// Whether the main chat is one whose members can be listed beside it
    /// (a group or a meeting's chat, in the chat view, with no thread open
    /// in that place) in a window with room for the list and a usable
    /// transcript.
    fn members_panel_fits(&self, width: f32) -> bool {
        let listed = {
            let model = self.m.read();
            model.panes[Pane::Main.ix()].conv.as_ref().and_then(|c| model.sidebar.find(&c.id)).is_some_and(|c| c.member_ids.len() >= 2)
        };
        listed && self.thread_root().is_none() && width - PANEL_W >= MAIN_BESIDE_THREAD_MIN_W
    }

    /// The members panel is drawn: asked for, and there is room for it.
    pub fn members_panel_shown(&self) -> bool {
        self.members_panel_shown_at(self.ui.chat_area_w)
    }

    /// Render against this frame's width, before the layout callback records it.
    pub(crate) fn members_panel_shown_at(&self, width: f32) -> bool {
        self.members_panel_on() && self.members_panel_fits(width)
    }

    /// The header's members button. Where the list has room beside the
    /// messages the button opens and closes it there; its menu (adding,
    /// naming, leaving) is behind the list's own button. Elsewhere it
    /// opens the menu.
    pub fn press_members_button(&mut self) {
        if !self.members_panel_fits(self.ui.chat_area_w) {
            return self.open_members_menu(Pane::Main);
        }
        let on = !self.members_panel_on();
        self.m.write().prefs.extra.insert(PREF.to_owned(), serde_json::Value::Bool(on));
        self.prefs_changed();
        if on {
            self.members_panel_opened();
        }
    }

    /// The main chat's rows are drawn: where its members are listed beside
    /// it, they are asked for once for that chat.
    pub(super) fn ask_for_panel_members(&mut self) {
        if !self.members_panel_shown() || self.ui.transcript.members_asked == self.open_id(Pane::Main) {
            return;
        }
        self.members_panel_opened();
    }

    /// The panel shows: its people's presence and faces are asked for, as
    /// the members menu asks for them.
    fn members_panel_opened(&mut self) {
        let Some(conv) = self.open_id(Pane::Main) else { return };
        self.ui.transcript.members_asked = Some(conv.clone());
        let members: Vec<String> = self.m.read().sidebar.find(&conv).map(|c| c.member_ids.iter().take(40).cloned().collect()).unwrap_or_default();
        let fresh = members.iter().any(|id| !self.m.read().people.asked.contains(id));
        {
            let visible = &mut self.m.write().people.visible;
            visible.extend(members.iter().cloned());
            visible.sort();
            visible.dedup();
        }
        if fresh {
            self.refresh_presence();
        }
        for id in members {
            self.want_picture(&Pic::Avatar(id));
        }
    }
}

/// The panel, while it shows.
pub fn panel(s: &Teams, width: f32, t: &Look) -> Option<El> {
    if !s.members_panel_shown_at(width) {
        return None;
    }
    let model = s.m.read();
    let chat = model.panes[Pane::Main.ix()].conv.as_ref().and_then(|c| model.sidebar.find(&c.id))?;
    let others = chat.member_ids.iter().map(|id| (id.clone(), model.sidebar.names.get(id).cloned().unwrap_or_else(|| "Unknown".to_owned()), model.people.of(id).map(str::to_owned))).collect();
    let me = (model.me.id.clone(), model.me.name.clone(), model.people.mine.clone());
    let (here, away) = sections(me, others);
    let heading = |label: &str, n: usize| {
        // (As far over its first row as a sidebar's section name.)
        row().h(36.0).px(16.0).pt(8.0).pb(4.0).items_center().child(text(format!("{}  \u{b7}  {n}", label.to_uppercase())).key(format!("members-{}", label.to_lowercase())).font(SECTION).color(t.sidebar_muted))
    };
    let person = |(id, name, availability): &(String, String, Option<String>)| {
        let present = around(availability.as_deref());
        let status = Some(crate::people::label(availability.as_deref())).filter(|l| present && *l != "Available" && *l != "Unknown");
        let ours = *id == model.me.id;
        let picture = model.media.picture(&Pic::Avatar(id.clone()));
        let mut face = el().size(32.0, 32.0).shrink_by(0.0).child(crate::avatar::person(name, id, picture.as_ref(), 32.0).opacity(if present { 1.0 } else { 0.55 }));
        // Their presence, ringed in the panel's ground at the face's foot,
        // where the service has said.
        if availability.is_some() {
            face = face.child(crate::people::badge(availability.as_deref(), 11.0, t.sidebar, t).pin(None, None, Some(-1.0), Some(-1.0)));
        }
        let mut name_line = row().min_w(0.0).gap(6.0).items_center().child(t.name(name).font(NAME).color(if present { t.sidebar_text } else { t.tertiary }).truncate().min_w(0.0).shrink());
        if ours {
            name_line = name_line.child(text("you").font(STATUS).color(t.tertiary).shrink_by(0.0));
        }
        let words = col().grow(1.0).min_w(0.0).gap(1.0).child(name_line).children(status.map(|label| text(label).font(STATUS).color(t.tertiary).truncate()));
        // A person's card under the pointer, as their avatar gives it in
        // the transcript. A cut name is whole in the row's tooltip.
        let anchor = format!("person-anchor-panel-{id}");
        let (who, card_name, under) = (id.clone(), name.clone(), anchor.clone());
        let line = row()
            .key(anchor)
            .role("listitem")
            .label(t.shown(name).into_owned())
            .help(t.shown(name).into_owned())
            .h(42.0)
            .px(8.0)
            .gap(10.0)
            .items_center()
            .radius(t.kit.radius.md)
            .hover(t.kit.c.hover)
            .on_hover_change(move |s: &mut Teams, inside, tx| {
                if inside && who != s.m.read().me.id {
                    s.ensure_people_card(&who, &card_name);
                }
                s.note_avatar_hover(&who, &card_name, &under, inside);
                s.wake_for_timers(tx);
            })
            .child(face)
            .child(words);
        col().px(8.0).py(1.0).child(line)
    };
    let surface = crate::scrollbar::Surface::MembersPanel;
    let mut list = col().key(surface.key()).role("list").label("Members").w_full().grow(1.0).min_h(0.0).pb(16.0).scroll(ScrollSpec { stick_bottom: false });
    if !here.is_empty() {
        list = list.child(heading("Online", here.len())).children(here.iter().map(&person));
    }
    if !away.is_empty() {
        list = list.child(heading("Offline", away.len())).children(away.iter().map(&person));
    }
    // The way to the members menu: add people, name the group, leave.
    let manage = crate::sidebar::icon_button(&crate::icons::MORE_HORIZONTAL, "Manage members", None, s.ui.layers.members_menu.is_some())
        .on_press(|s: &mut Teams| s.open_members_menu(Pane::Main))
        .build(&t.kit)
        .key("members-panel-menu")
        .pin(None, Some(8.0), Some(12.0), None);
    let frame = col().grow(1.0).min_w(0.0).h_full().fill(t.sidebar);
    let panel = crate::scrollbar::framed(s, surface, frame, crate::autoscroll::on_middle(s, surface, list));
    Some(
        row()
            .key("members-panel")
            .w(PANEL_W)
            .shrink_by(0.0)
            .h_full()
            .child(el().w(1.0).h_full().fill(t.border))
            .child(panel.child(crate::chrome::keeps_focus(manage))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_is_around_comes_first_with_us_at_their_head() {
        let p = |id: &str, name: &str, a: Option<&str>| (id.to_owned(), name.to_owned(), a.map(str::to_owned));
        let (here, away) = sections(p("me", "Zed", Some("Available")), vec![p("b", "bea", Some("Offline")), p("a", "Ann", Some("Busy")), p("c", "Cy", None), p("d", "Dee", Some("PresenceUnknown")), p("e", "eve", Some("Away"))]);
        assert_eq!(here.iter().map(|p| p.0.as_str()).collect::<Vec<_>>(), ["me", "a", "e"]);
        assert_eq!(away.iter().map(|p| p.0.as_str()).collect::<Vec<_>>(), ["b", "c", "d"]);
        // Away ourselves, we still head our own section.
        let (here, away) = sections(p("me", "Zed", None), vec![p("a", "Ann", Some("Busy"))]);
        assert_eq!((here.len(), away[0].0.as_str()), (1, "me"));
    }
}
