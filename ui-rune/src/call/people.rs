//! The people in the call, as the GPUI app's participants pane
//! (`render_call_people_panel`, `open_add_to_call`, `add_to_call`): Add
//! people for a direct call (it moves onto a group chat), then "In this
//! meeting (N)" and everyone in it, us first, each with their face, name
//! and whether their microphone is off. Bringing someone in is a change
//! on the service (a group chat made, or the person added to the one
//! carrying the call), through the write gate, then the add on the call.

use rune::{El, col, icon, row, text};
use teams_core::api::{Change, Refused};
use teams_core::api::models::Person;

use crate::call::ActiveCall;
use crate::icons;
use crate::look::{self, Look};
use crate::media::Pic;
use crate::state::Teams;

/// The list.
pub fn view(s: &Teams, call: &ActiveCall, t: &Look) -> El {
    let mut people: Vec<_> = call.roster.iter().filter(|p| p.active).collect();
    people.sort_by_key(|p| (!call.is_me(p), p.name.to_lowercase()));
    let in_roster = people.iter().any(|p| call.is_me(p));
    let count = people.len() + usize::from(!in_roster);
    let person = |id: &str, name: &str, is_me: bool, muted: bool| {
        let user = id.strip_prefix("8:orgid:").unwrap_or(id).to_owned();
        let picture = s.m.read().media.picture(&Pic::Avatar(user.clone()));
        let mut label = row().grow(1.0).min_w(0.0).gap(4.0).items_center().child(t.name(name).font(look::LABEL).color(t.text).truncate().shrink());
        if is_me {
            label = label.child(text("(You)").font(look::LABEL).color(t.secondary));
        }
        row()
            .key(format!("call-person-{id}"))
            .px(14.0)
            .py(6.0)
            .gap(10.0)
            .items_center()
            .child(crate::avatar::person(name, &user, picture.as_ref(), 32.0))
            .child(label)
            .child(icon(if muted { &icons::MIC_OFF } else { &icons::MIC }, 14.0).color(if muted { t.kit.c.danger.icon } else { t.kit.c.icon_faint }))
    };
    let mut list = col().key("call-people").w_full().py(6.0);
    // Bring someone in (a direct call: it moves onto a group chat).
    if !call.is_meeting {
        let k = &t.kit;
        // A row as the kit lights its rows under the pointer and pressed.
        let add = row().key("call-add-people").role("button").label("Add people").mx(8.0).px(6.0).py(6.0).gap(10.0).items_center().radius(k.radius.md);
        list = list.child(
            k.interactive(add)
                .child(col().size(32.0, 32.0).radius(16.0).fill(k.c.layer_02).center().child(icon(&icons::CIRCLE_PLUS, 16.0).color(k.c.icon_muted)))
                .child(text("Add people").font(look::LABEL).color(t.text))
                .on_press(|s: &mut Teams| s.open_palette(crate::palette::SearchMode::AddToCall)),
        );
    }
    list = list.child(col().px(14.0).py(6.0).child(text(format!("In this meeting ({count})")).key("call-people-count-line").font(look::SECTION).color(t.tertiary)));
    if !in_roster {
        list = list.child(person(&s.m.read().me.mri(), &s.m.read().me.name, true, call.muted));
    }
    for p in people {
        let is_me = call.is_me(p);
        list = list.child(person(&p.id, &p.name, is_me, if is_me { call.muted } else { p.muted }));
    }
    let list = col().key("call-people-scroll").w_full().h_full().scroll(rune::ScrollSpec { stick_bottom: false }).child(list);
    crate::scrollbar::watch(s, crate::scrollbar::Surface::Plain(crate::scrollbar::Plain::CallPeople), list)
}

impl Teams {
    /// Bring `person` into the call, as the web client does: a group chat
    /// for everyone in it (made now for a 1:1 call, or the one the call
    /// already moved onto) and the add on the call itself.
    pub fn add_to_call(&mut self, person: Person) {
        // A 1:1 call's chat is the pair's; a group thread carries the call
        // once it has more people.
        let group = self.call_chat_conv().filter(|c| c.ends_with("@thread.v2"));
        let m = self.m.read();
        let Some(call) = m.call.call.as_ref() else { return };
        let me = m.me.mri();
        let mut members: Vec<String> = call.roster.iter().filter(|p| p.active && p.id != me).map(|p| p.id.trim_start_matches("8:orgid:").to_owned()).collect();
        if members.is_empty()
            && let Some(other) = call.chat_direct.as_deref().and_then(|c| c.strip_prefix("19:")).and_then(|c| c.split('@').next())
        {
            members.extend(teams_model::call::pair_ids(other).into_iter().filter(|id| *id != m.me.id));
        }
        let mut all = vec![m.me.id.clone()];
        drop(m);
        all.extend(members);
        all.push(person.object_id.clone());
        let added = person.object_id.clone();
        // The GPUI app's words: "Adding …" while it goes, gone once it has,
        // "Couldn't add …" when it didn't (the name as streamer mode shows it).
        let name = Look::current().shown(&person.display_name).into_owned();
        let adding = format!("Adding {name} to the call…");
        let (said, mri) = (adding.clone(), format!("8:orgid:{}", person.object_id));
        let went = self.write(
            "Adding someone to the call",
            Change::Other,
            move |client| async move {
                match group {
                    Some(thread) => {
                        client.add_members(&thread, std::slice::from_ref(&added), 0).await?;
                        Ok(thread)
                    }
                    None => client.create_group_chat(&all).await,
                }
            },
            move |s: &mut Teams, result: anyhow::Result<String>, _| {
                s.added_to_call(mri, &name, &said, result);
                true
            },
        );
        if went {
            self.notify(adding);
        }
    }

    /// What came of bringing `name` (`mri`) into the call, `adding` the
    /// notice that said it was on its way: on the group chat `Ok` gives,
    /// the add goes on the call and the notice goes; a failure says so in
    /// place of the write's own words (a refusal keeps its).
    pub fn added_to_call(&mut self, mri: String, name: &str, adding: &str, result: anyhow::Result<String>) {
        match result {
            Ok(thread) => {
                if let Some(call) = self.m.write().call.call.as_mut() {
                    call.link.add_participant(mri, thread.clone());
                    call.chat_direct = Some(thread);
                }
                if self.notice_text() == Some(adding) {
                    self.ui.menus.notice = None;
                }
            }
            Err(e) if e.downcast_ref::<Refused>().is_none() => {
                self.notify(format!("Couldn't add {name}: {}", crate::status::short(&e)));
            }
            Err(_) => {}
        }
    }
}
