//! The people in the call, as the GPUI app's participants pane
//! (`render_call_people_panel`, `open_add_to_call`, `add_to_call`): Add
//! people for a direct call (it moves onto a group chat), then "In this
//! meeting (N)" and everyone in it, us first, each with their face, name
//! and whether their microphone is off. Bringing someone in is a change
//! on the service (a group chat made, or the person added to the one
//! carrying the call), through the write gate, then the add on the call.

use std::sync::{Arc, Weak};

use rune::{El, col, icon, row, text};
use anomaly_rune_ui::{Button, ButtonTone};
use rune_kit::ListRow;
use teams_core::api::{Change, Refused};
use teams_core::api::models::Person;

use crate::call::ActiveCall;
use crate::call::link::CallLink;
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
        let label = format!("{}{}, {}", t.shown(name), if is_me { " (You)" } else { "" }, if muted { "muted" } else { "unmuted" });
        let title = t.name(name);
        let secondary = t.secondary;
        ListRow::new(label)
            .key(format!("call-person-{id}"))
            .leading(crate::avatar::person(name, &user, picture.as_ref(), 32.0))
            .title_with(move |font, color| {
                row().w_full().gap(4.0).items_center()
                    .child(title.font(font).color(color).truncate().shrink().min_w(0.0))
                    .children(is_me.then(|| text("(You)").font(font).color(secondary)))
            })
            .trailing_accessory(icon(if muted { &icons::MIC_OFF } else { &icons::MIC }, 14.0).color(if muted { t.kit.c.danger.icon } else { t.kit.c.icon_faint }))
            .build(&t.kit)
    };
    let mut list = col().key("call-people").role("list").label("Participants").w_full().py(6.0);
    // Bring someone in (a direct call: it moves onto a group chat).
    if call.chat_direct.is_some() {
        let add = Button::new("Add people").icon(&icons::CIRCLE_PLUS)
            .tone(ButtonTone::Ghost)
            .on_press(|s: &mut Teams| s.open_palette(crate::palette::SearchMode::AddToCall))
            .build(t.paint()).key("call-add-people");
        list = list.child(col().px(8.0).child(add.w_full()));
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
        // The picker can outlive the original call. Only a call that
        // started as a 1:1 can create or extend its own group.
        let m = self.m.read();
        let Some(call) = m.call.call.as_ref() else { return };
        let Some(chat) = call.chat_direct.as_deref() else { return };
        let to = Arc::downgrade(&call.link);
        let group = chat.ends_with("@thread.v2").then(|| chat.to_owned());
        let me = m.me.mri();
        let mut members: Vec<String> = call.roster.iter().filter(|p| p.active && p.id != me).map(|p| p.id.trim_start_matches("8:orgid:").to_owned()).collect();
        if members.is_empty()
            && let Some(other) = chat.strip_prefix("19:").and_then(|c| c.split('@').next())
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
                s.added_to_call(&to, mri, &name, &said, result);
                true
            },
        );
        if went {
            self.notify_private(adding, "Adding someone to the call…");
        }
    }

    /// What came of bringing `name` (`mri`) into the call on `to`, `adding`
    /// the notice that said it was on its way: on the group chat `Ok` gives,
    /// the add goes on the call (unless another has taken its place) and the
    /// notice goes; a failure says so in place of the write's own words (a
    /// refusal keeps its).
    pub fn added_to_call(&mut self, to: &Weak<dyn CallLink>, mri: String, name: &str, adding: &str, result: anyhow::Result<String>) {
        match result {
            Ok(thread) => {
                let to = to.upgrade();
                let moved = match self.m.write().call.call.as_mut() {
                    Some(call) if call.chat_direct.is_some() && to.is_some_and(|to| Arc::ptr_eq(&to, &call.link)) => {
                        call.link.add_participant(mri, thread.clone());
                        call.chat_direct = Some(thread);
                        true
                    }
                    _ => false,
                };
                // The chat beside the call goes with it onto the group.
                if moved && self.call_chat_shown() {
                    self.open_call_chat();
                }
                if self.notice_text() == Some(adding) {
                    self.ui.menus.notice = None;
                }
            }
            Err(e) if e.downcast_ref::<Refused>().is_none() => {
                self.notify_private(format!("Couldn't add {name}: {}", crate::status::whole(&e)), "Could not add this person to the call. Try again.");
            }
            Err(_) => {}
        }
    }
}
