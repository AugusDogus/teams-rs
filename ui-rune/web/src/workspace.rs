//! Complete the sparse screenshot fixtures for browsing and searching.
//! The existing full histories always win, including edits in this session.
use crate::{Cache, History, Pane, Sidebar, Teams, media::Pic, panel_scenes};
use std::collections::HashMap;
use teams_core::api::{
    PeopleCard,
    models::{MessageHit, Person},
};
use teams_core::util::{compose_html, html_to_text};
use teams_model::{ChatVm, MessageVm};

pub const STANDUP: &str = "19:fx-ops-standup@thread.v2";

/// The same fixture ID follows a person from the chat list into a call.
pub fn avatars() -> impl Iterator<Item = (Pic, &'static [u8])> {
    macro_rules! faces {
        ($($id:literal),* $(,)?) => {
            [$(($id, include_bytes!(concat!("../avatars/", $id, ".png")).as_slice())),*]
        };
    }
    faces!(
        "fx-me", "fx-lena", "fx-sam", "fx-mira", "fx-tomas", "fx-priya", "fx-jonah", "fx-kenji", "fx-ada", "fx-ruth", "fx-oskar", "fx-yara",
        "fx-felix", "fx-nina", "fx-theo",
    )
    .into_iter()
    .map(|(id, png)| (Pic::Avatar(id.to_owned()), png))
}

fn conversations(sidebar: &Sidebar) -> impl Iterator<Item = &ChatVm> {
    sidebar.folders.iter().flat_map(|f| &f.chats).chain(&sidebar.recent).chain(sidebar.teams.iter().flat_map(|t| &t.channels))
}

// The standalone channel scene uses a different name for one of the chat
// users. Match the directory in both the thread and its inline reply list.
fn channel_names(cache: &mut Cache, names: &HashMap<String, String>) -> Result<(), String> {
    let rename = |row: &mut MessageVm| {
        if let Some(name) = row.sender_id.as_ref().and_then(|id| names.get(id)) {
            row.sender.clone_from(name);
        }
    };
    let channel = panel_scenes::INCIDENTS;
    let path = Cache::messages_file(channel);
    let mut rows = cache.load::<Vec<MessageVm>>(&path).ok_or("Missing channel fixture")?;
    rows.iter_mut().for_each(rename);
    cache.save(&path, &rows).map_err(|e| format!("Could not save channel messages: {e}"))?;
    let path = Cache::threads_file(channel);
    let mut replies = cache.load::<HashMap<String, Vec<MessageVm>>>(&path).ok_or("Missing channel replies fixture")?;
    replies.values_mut().flatten().for_each(rename);
    cache.save(&path, &replies).map_err(|e| format!("Could not save channel replies: {e}"))?;
    Ok(())
}

fn prompt(title: &str) -> &'static str {
    match title {
        "Ops standup" => "The rollback is ready. Anything we should cover before the deploy?",
        "Weekly planning" => "I’ll bring the estimates for the calendar work. Where are we collecting questions?",
        "Tobias Lindgren" => "Can I borrow staging for the new build?",
        "Camille Durand" => "Try clearing the local index and opening search again.",
        "Rhys Whitfield" => "I’m finishing up the release notes. What time do you want to switch?",
        "Felix Calder" => "Did you catch the last part of the design review?",
        "Lunch crew" => "The courtyard is open again. Lunch outside this week?",
        "Platform on-call" => "How was the night shift after the migration?",
        "Eloise Hart" => "Booked the early train. I’ll save you a seat.",
        "Celeste Monroe" => "One more approval and the patch can go out.",
        "Data guild" => "Could someone share today’s deck with the rest of Engineering?",
        "Vivian Rhodes" => "I’ve got a little more time after lunch if you need it.",
        "Hiring loop" => "When should I have the interview notes in?",
        "Silas Thorne" => "The release checklist is in the planning folder.",
        "Office move" => "When should we start packing the lab?",
        "Imogen Blake" => "Could you take one more look at the focus rings?",
        "Book club" => "Halfway through the last chapter. What are we reading next?",
        "Remy Moreau" => "I left two comments on the sidebar changes. The rest looks good.",
        "Security champions" => "Where can I find the changes for this release?",
        "Elise Fairfax" => "That’s the last build for the week!",
        "Accessibility review" => "The timestamps are a bit faint on the light theme.",
        "August Grant" => "Let’s give the team a day to try it before we ship.",
        "Quarterly offsite" => "Can we leave an hour for the prototype demos?",
        _ => "Anything new today?",
    }
}

/// The offline picker has no CDN. Offer the icons we can also draw in the
/// composer and in a sent message, under their message and reaction keys.
pub fn seed_emoji(s: &mut Teams) {
    use teams_core::api::models::EmojiCatalog;
    use teams_model::html::emoticon_asset_url;

    let mut keys = std::collections::HashSet::new();
    for (pic, bytes) in crate::reactions::bundled_art() {
        let Pic::Reaction(key) = &pic else { continue };
        let id = teams_model::emoji::reaction_art_key(key);
        if *key != id {
            s.on_picture(&Pic::Reaction(id.clone()), Ok(Some(bytes.to_vec())));
        }
        for target in [
            pic,
            Pic::Emoji(id.clone()),
            Pic::EmojiFrame(emoticon_asset_url(&id, "20_f")),
            Pic::EmojiFrame(emoticon_asset_url(&id, "40_f")),
        ] {
            s.on_picture(&target, Ok(Some(bytes.to_vec())));
        }
        keys.insert(id);
    }
    let mut categories = std::mem::take(&mut s.m.write().emoji.catalog);
    for category in &mut categories {
        category.emoticons.retain(|e| keys.contains(&e.id));
    }
    s.m.write().emoji.set_catalog(EmojiCatalog { categories }, crate::reactions::CatalogFrom::Table);
}

pub(super) fn email(name: &str) -> String {
    format!("{}@larkspur.example", name.to_lowercase().replace(' ', "."))
}

pub fn seed(s: &mut Teams) -> Result<(), String> {
    let mut model = s.m.write();
    let m = &mut *model;
    let names = &mut m.sidebar.names;
    for c in &m.sidebar.recent {
        if let Some(id) = &c.user_id {
            names.insert(id.clone(), c.title.clone());
        }
    }
    names.insert("fx-lena".into(), "Clara Whitmore".into());
    m.people.mine = Some("Available".into());
    channel_names(&mut s.svc.cache, names)?;
    for (id, name) in names.iter() {
        let email = email(name);
        m.cards.cards.insert(id.clone(), PeopleCard { name: name.clone(), email, ..Default::default() });
    }
    for team in &mut m.sidebar.teams {
        for channel in &mut team.channels {
            channel.group_id = Some(crate::panel_scenes::ENGINEERING_GROUP.into());
        }
    }
    for chat in conversations(&m.sidebar) {
        let path = Cache::messages_file(&chat.id);
        if s.svc.cache.load::<Vec<MessageVm>>(&path).is_some() {
            continue;
        }
        let Some(at) = chat.last_time.as_deref().and_then(|iso| chrono::DateTime::parse_from_rfc3339(iso).ok()) else { continue };
        let (author, text) = chat.preview.split_once(": ").unwrap_or((&chat.title, &chat.preview));
        let reply = author == "You";
        let other = if reply { chat.title.as_str() } else { author };
        let person = m.sidebar.names.iter().find(|(_, name)| name.split_whitespace().next() == other.split_whitespace().next());
        let (id, name) = person.map(|(id, name)| (id.as_str(), name.as_str())).unwrap_or(("fx-ops", "Operations"));
        let line = |ago: i64, own: bool, text: &str| {
            let time = at.to_utc() - chrono::Duration::minutes(ago);
            let sender = if own { (m.me.id.as_str(), m.me.name.as_str()) } else { (id, name) };
            let mut row = teams_model::send::pending_message(&time.timestamp_millis().to_string(), sender, time, &compose_html(text), &[], &[]);
            row.pending = false;
            row.from_me = own;
            row
        };
        let rows = if chat.group_id.is_some() {
            let text = if text == "general" { "Welcome! Share team updates and questions here." } else { text };
            let mut post = line(0, false, text);
            post.thread_root = Some(post.id.clone());
            vec![post]
        } else {
            vec![line(4, !reply, prompt(&chat.title)), line(0, reply, text)]
        };
        // Give the dock's stand-up a transcript before anyone joins it.
        if chat.id == STANDUP {
            let meeting = Cache::messages_file(crate::call::scenes::MEETING_THREAD);
            s.svc.cache.save(&meeting, &rows).map_err(|e| format!("Could not save stand-up messages: {e}"))?;
        }
        s.svc.cache.save(&path, &rows).map_err(|e| format!("Could not save sample messages: {e}"))?;
    }
    Ok(())
}

impl Teams {
    // The channel owns the sample history. Mirror a change into the other
    // pane as a service push would, without caching a second, stale thread.
    pub(crate) fn persist_sample(&mut self, pane: Pane, id: &str) {
        let Some(root) = self.thread_root() else { return self.persist_messages(pane) };
        let other = match pane {
            Pane::Thread => Pane::Main,
            Pane::Main if id == root => Pane::Thread,
            _ => return self.persist_messages(pane),
        };
        let mut model = self.m.write();
        let Some(source) = &model.panes[pane.ix()].conv else { return };
        let changed = source.messages().iter().find(|m| m.id == id).cloned();
        let Some(dest) = model.conv_mut(other) else { return };
        let rows = if id == root {
            let History::Known(posts) = &mut dest.history else { return };
            posts
        } else {
            dest.threads.entry(root.clone()).or_default()
        };
        if let Some(mut row) = changed {
            row.thread_root = (other == Pane::Main).then_some(root);
            if let Some(old) = rows.iter_mut().find(|m| m.id == id) {
                *old = row;
            } else {
                rows.push(row);
            }
        } else {
            rows.retain(|m| m.id != id);
        }
        model.panes[other.ix()].rev += 1;
        drop(model);
        self.thread_after_posts();
        self.persist_messages(Pane::Main);
    }

    pub(crate) fn sample_people(&self, query: &str) -> Vec<Person> {
        let q = query.to_lowercase();
        let m = self.m.read();
        let mut people: Vec<_> = m
            .sidebar
            .names
            .iter()
            .filter(|(_, name)| name.to_lowercase().contains(&q))
            .map(|(id, name)| Person {
                object_id: id.clone(),
                display_name: name.clone(),
                email: m.cards.cards.get(id).map(|card| card.email.clone()),
            })
            .collect();
        people.sort_by(|a, b| a.display_name.cmp(&b.display_name));
        people
    }

    pub(crate) fn search_samples(&mut self, query: &str) {
        self.ui.palette.people = self.sample_people(query);
        let q = query.to_lowercase();
        let m = self.m.read();
        self.ui.palette.hits.clear();
        for chat in conversations(&m.sidebar) {
            let Some(rows) = self.svc.cache.load::<Vec<MessageVm>>(&Cache::messages_file(&chat.id)) else { continue };
            for row in rows.into_iter().rev() {
                let preview = html_to_text(&row.html);
                if !preview.to_lowercase().contains(&q) {
                    continue;
                }
                self.ui.palette.hits.push(MessageHit {
                    conversation_id: chat.id.clone(),
                    message_id: row.id,
                    parent_id: None,
                    sender: row.sender,
                    sender_id: row.sender_id,
                    to: chat.title.clone(),
                    preview,
                    time: Some(row.iso),
                });
            }
        }
    }
}
