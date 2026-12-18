//! A recipient list is a local sidebar row until the reader opens it.
//! Resolve every address before opening a composer. Only Send makes a group.
use std::collections::HashMap;
use std::sync::Arc;

use rune::Tx;
use teams_core::api::models::Person;
use teams_model::suggested::{Feed, NewChat, SuggestedDraft};

use super::Suggested;
use crate::{Model, Pane, Teams};

pub(super) const TARGETS: &str = "suggested-targets.json";

/// Only for the sidebar. Opening a draft always verifies its recipients afresh.
#[derive(Default)]
pub(super) struct Directory {
    account: String,
    addresses: Arc<[String]>,
    refresh_at: f64,
    people: Vec<Person>,
}

impl Suggested {
    pub(super) fn recipient_preview(&self, model: &Model, row: &str) -> Option<teams_model::ChatVm> {
        if self.directory.account != model.me.id {
            return None;
        }
        let target = self.recipient_chat(row)?;
        let people = resolve(target, &model.me.id, &self.directory.people)?;
        let mut chat = teams_model::vm::synthesize_chat(row, &model.me.id, &model.me.name);
        if let [person] = people.as_slice() {
            chat.title.clone_from(&person.display_name);
            chat.user_id = Some(person.object_id.clone());
        } else {
            chat.members_label = people.iter().map(|p| p.display_name.as_str()).collect::<Vec<_>>().join(", ");
            chat.title = target.topic.clone().unwrap_or_else(|| chat.members_label.clone());
            chat.member_ids = people.into_iter().map(|p| p.object_id).collect();
        }
        Some(chat)
    }

    pub(crate) fn finding(&self, row: &str) -> bool {
        self.lookup.as_deref() == Some(row)
    }

    pub(crate) fn recipient_chat(&self, row: &str) -> Option<&NewChat> {
        self.feed.as_ref()?.drafts.iter().find(|draft| draft.conversation == row)?.new_chat.as_ref()
    }

    fn target_key(&self, me: &str, conversation: &str, draft: &SuggestedDraft) -> Option<[u8; 32]> {
        let chat = draft.new_chat.as_ref()?;
        let target = format!("{}\n{}", chat.users.join(","), chat.topic.as_deref().unwrap_or_default());
        Some(self.source.as_ref()?.binding_key(me, conversation, &target))
    }

    pub(super) fn placed_targets(&self, me: &str) -> HashMap<String, [u8; 32]> {
        self.in_box.iter().filter_map(|(conversation, id)| {
            let draft = self.find(id).filter(|draft| draft.is_for(conversation))?;
            Some((id.clone(), self.target_key(me, conversation, draft)?))
        }).collect()
    }

    /// Restore a placement only for the same account, feed and recipient list.
    /// A retargeted draft is withdrawn from its old composer as usual.
    pub(super) fn restore_targets(&self, me: &str, feed: &mut Feed) {
        for draft in &mut feed.drafts {
            let Some(chat) = &draft.new_chat else { continue };
            if let Some(previous) = self.find(&draft.id).filter(|d| d.new_chat.as_ref() == Some(chat)) {
                draft.conversation.clone_from(&previous.conversation);
            } else if self.feed.is_none()
                && let Some(key) = self.restored.get(&draft.id)
                && let Some((conversation, _)) = self.in_box.iter().find(|(_, id)| *id == &draft.id)
                && self.target_key(me, conversation, draft).as_ref() == Some(key)
            {
                draft.conversation.clone_from(conversation);
            }
        }
    }
}

impl Teams {
    pub(super) fn refresh_draft_recipients(&mut self, now: f64) {
        let mut model = self.m.write();
        let me = model.me.id.clone();
        let inbox = &mut model.compose.suggested;
        let mut users: Vec<_> = inbox.feed.iter().flat_map(|feed| &feed.drafts)
            .filter(|draft| inbox.available(&draft.id))
            .filter_map(|draft| draft.new_chat.as_ref())
            .flat_map(|chat| chat.users.iter().cloned()).collect();
        users.sort_unstable();
        users.dedup();
        let directory = &mut inbox.directory;
        if users.is_empty() || me.is_empty() {
            *directory = Directory::default();
            return;
        }
        if directory.account != me {
            directory.people.clear();
        } else if directory.addresses.as_ref() == users.as_slice() && now < directory.refresh_at {
            return;
        } else {
            directory.people.retain(|p| p.email.as_ref().is_some_and(|email| users.binary_search(&email.to_ascii_lowercase()).is_ok()));
        }
        let request: Arc<[String]> = users.into();
        directory.account.clone_from(&me);
        directory.addresses = request.clone();
        directory.refresh_at = now + 300.0;
        drop(model);
        let addresses = request.clone();
        self.svc.spawn(
            move |client| async move {
                let mut people = Vec::new();
                for batch in addresses.chunks(20) {
                    people.extend(client.accounts_by_email(batch).await?);
                }
                Ok::<_, anyhow::Error>(people)
            },
            move |s, result, _| {
                let Ok(people) = result else { return false };
                let model = s.m.read();
                if model.me.id != me || !Arc::ptr_eq(&model.compose.suggested.directory.addresses, &request) {
                    return false;
                }
                drop(model);
                s.show_draft_recipients(people);
                true
            },
        );
    }

    pub(crate) fn show_draft_recipients(&mut self, people: Vec<Person>) {
        let mut model = self.m.write();
        model.compose.suggested.directory.account = model.me.id.clone();
        model.compose.suggested.directory.people = people;
        drop(model);
        self.refresh_sidebar();
        // Resolving a name leaves the row key and visible range unchanged.
        // Ask for the newly known faces without waiting for a scroll.
        let rows = self.ui.shell.sidebar_rows.clone();
        if !rows.is_empty() {
            self.on_sidebar_rows(rows);
        }
    }

    pub(super) fn open_new_chat_draft(&mut self, row: &str) -> bool {
        let model = self.m.read();
        let inbox = &model.compose.suggested;
        let Some((id, target)) = inbox.feed.as_ref().and_then(|feed| feed.drafts.iter()
            .find(|draft| draft.conversation == row && inbox.available(&draft.id))
            .and_then(|draft| Some((draft.id.clone(), draft.new_chat.clone()?))))
        else { return false };
        if inbox.finding(row) {
            return true;
        }
        let me = model.me.id.clone();
        let visit = model.panes[Pane::Main.ix()].conv.as_ref().map(|c| c.net.opened_at);
        let view = self.ui.shell.view;
        drop(model);
        let request: Arc<str> = row.into();
        self.m.write().compose.suggested.lookup = Some(request.clone());
        self.refresh_sidebar();
        let users = target.users.clone();
        let started = self.svc.spawn(
            move |client| async move { client.accounts_by_email(&users).await },
            move |s, result, tx| {
                let mut model = s.m.write();
                let inbox = &mut model.compose.suggested;
                if !inbox.lookup.as_ref().is_some_and(|pending| Arc::ptr_eq(pending, &request)) {
                    return false;
                }
                inbox.lookup = None;
                let current = inbox.available(&id) && inbox.find(&id).is_some_and(|d|
                    d.conversation == request.as_ref() && d.new_chat.as_ref() == Some(&target));
                let same_visit = model.me.id == me && model.panes[Pane::Main.ix()].conv.as_ref().map(|c| c.net.opened_at) == visit;
                drop(model);
                s.refresh_sidebar();
                if !current || !same_visit || s.ui.shell.view != view {
                    return true;
                }
                match result {
                    Ok(people) => match resolve(&target, &me, &people) {
                        Some(people) => s.open_recipients(&id, people, tx),
                        None => s.notify("Couldn’t verify every recipient. Check the addresses in the draft feed. Nothing was sent."),
                    },
                    Err(_) => s.notify("Couldn’t reach the Teams directory. Open the draft again to retry."),
                }
                true
            },
        );
        if !started {
            self.m.write().compose.suggested.lookup = None;
            self.refresh_sidebar();
            self.notify("Connect to Teams to look up this draft’s recipients.");
        }
        true
    }

    fn open_recipients(&mut self, id: &str, people: Vec<Person>, tx: &mut Tx) {
        self.ui.files = None;
        self.close_thread();
        if let [person] = people.as_slice() {
            let model = self.m.read();
            let sidebar = &model.sidebar;
            let chat = sidebar.recent.iter().chain(sidebar.folders.iter().flat_map(|f| &f.chats))
                .find(|c| c.user_id.as_deref() == Some(&person.object_id))
                .map(|c| c.id.clone())
                .unwrap_or_else(|| teams_model::vm::one_on_one_thread_id(&model.me.id, &person.object_id));
            drop(model);
            self.show_chat_titled(&chat, Some(person.display_name.clone()), tx);
        } else {
            self.start_group_draft(people, tx);
        }
        let Some(chat) = self.open_id(Pane::Main) else { return };
        if let Some(draft) = self.m.write().compose.suggested.feed.as_mut()
            .and_then(|feed| feed.drafts.iter_mut().find(|draft| draft.id == id))
        {
            draft.conversation = chat;
        }
        self.refresh_sidebar();
    }
}

fn resolve(target: &NewChat, me: &str, accounts: &[Person]) -> Option<Vec<Person>> {
    let mut people: Vec<Person> = Vec::new();
    for email in &target.users {
        let mut matches = accounts.iter().filter(|p| p.email.as_deref().is_some_and(|address| address.eq_ignore_ascii_case(email)));
        let account = matches.next()?;
        let id = &account.object_id;
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            || matches.any(|p| !p.object_id.eq_ignore_ascii_case(id))
        {
            return None;
        }
        if id.eq_ignore_ascii_case(me) || people.iter().any(|p| p.object_id.eq_ignore_ascii_case(id)) {
            continue;
        }
        let mut person = account.clone();
        if person.display_name.trim().is_empty() {
            person.display_name.clone_from(email);
        }
        people.push(person);
    }
    (!people.is_empty()).then_some(people)
}
