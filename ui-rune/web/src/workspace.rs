//! Complete the sparse screenshot fixtures for browsing and searching.
//! Seed once at boot, then keep local changes when navigating between examples.
use crate::{Cache, History, Pane, Sidebar, Teams, media::Pic, panel_scenes};
use std::collections::HashMap;
use teams_core::api::models::{MessageHit, Person};
use chrono::{DateTime, Duration, Utc};
use super::conversations;
use teams_core::util::{compose_html, html_to_text};
use teams_model::{ChatVm, MessageVm};

pub const STANDUP: &str = "19:fx-ops-standup@thread.v2";

/// The same fixture ID follows a person from the chat list into a call.
pub(crate) fn avatar(id: &str) -> Option<&'static [u8]> {
    macro_rules! faces {
        ($($id:literal),* $(,)?) => {
            match id {
                $($id => Some(include_bytes!(concat!("../avatars/", $id, ".png")).as_slice()),)*
                _ => None,
            }
        };
    }
    faces!(
        "fx-me", "fx-lena", "fx-sam", "fx-mira", "fx-tomas", "fx-priya", "fx-jonah", "fx-kenji", "fx-ada", "fx-ruth", "fx-oskar", "fx-yara",
        "fx-felix", "fx-nina", "fx-theo",
    )
}

fn conversations(sidebar: &Sidebar) -> impl Iterator<Item = &ChatVm> {
    sidebar.folders.iter().flat_map(|f| &f.chats).chain(&sidebar.recent).chain(sidebar.teams.iter().flat_map(|t| &t.channels))
}

/// Serve the bundled reaction PNGs on demand under their reaction, emoji,
/// and CDN frame keys without decoding every image during startup.
pub(crate) fn bundled_emoji(pic: &Pic) -> Option<&'static [u8]> {
    let key = match pic {
        Pic::Reaction(key) | Pic::Emoji(key) => key.as_str(),
        Pic::EmojiFrame(url) => url.strip_prefix(crate::media::EMOJI_CDN)?.strip_prefix("v2/assets/emoticons/")?.split_once("/default/")?.0,
        _ => return None,
    };
    crate::reactions::bundled(key).or_else(|| {
        crate::reactions::bundled_art().find_map(|(pic, bytes)| match pic {
            Pic::Reaction(k) if teams_model::emoji::reaction_art_key(&k) == key => Some(bytes),
            _ => None,
        })
    })
}

/// Register the catalog in the process-global HTML emoji table once at boot.
pub(crate) fn init_emoji_table(s: &Teams) {
    let model = s.m.read();
    teams_model::html::set_emoji_table(
        model
            .emoji
            .catalog
            .iter()
            .flat_map(|c| &c.emoticons)
            .filter_map(|e| Some((e.unicode.clone()?, e.id.clone(), e.description.clone())))
            .collect(),
    );
}

pub(super) fn email(name: &str) -> String {
    format!("{}@larkspur.example", name.to_lowercase().replace(' ', "."))
}

type Replies = HashMap<String, Vec<MessageVm>>;

fn move_history(rows: &mut [MessageVm], replies: &mut Replies, names: &HashMap<String, String>, latest: DateTime<Utc>) {
    // Keep IDs stable for references from drafts, Activity and reply cards.
    let Some(last) = rows.last().and_then(|row| DateTime::parse_from_rfc3339(&row.iso).ok()) else { return };
    let shift = latest - last.to_utc();
    for row in rows.iter_mut().chain(replies.values_mut().flatten()) {
        if let Some(name) = row.sender_id.as_ref().and_then(|id| names.get(id)) {
            row.sender.clone_from(name);
        }
        if let Ok(time) = DateTime::parse_from_rfc3339(&row.iso) {
            row.iso = (time.to_utc() + shift).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
            row.time = teams_core::util::short_time(&row.iso);
        }
    }
}

fn sample_history(
    chat: &mut ChatVm, names: &HashMap<String, String>, recordings: &crate::recordings::RecordingsUi,
    latest: DateTime<Utc>, replies: &mut Replies,
) -> Vec<MessageVm> {
    let line = |author: &str, body: &str, time: DateTime<Utc>| {
        let id = format!("fx-{author}");
        let name = names.get(&id).map_or(author, String::as_str);
        let card = recordings.sample_card(body);
        let html = if body.starts_with('<') { body.to_owned() } else { compose_html(card.as_ref().map_or(body, |c| &c.title)) };
        let mut row = teams_model::send::pending_message(&time.timestamp_millis().to_string(), (&id, name), time, &html, &[], &[]);
        row.pending = false;
        row.from_me = author == "me";
        row.recording = card;
        row
    };
    if teams_model::is_channel(&chat.id) {
        let posts = conversations::posts(&chat.id);
        return posts.iter().enumerate().map(|(n, &(subject, lines))| {
            let time = latest - Duration::hours(24 * (posts.len() - n - 1) as i64);
            let (author, body) = lines[0];
            let mut post = line(author, body, time);
            if chat.id == conversations::BUILDS && n == 1 {
                post.files.push(super::drive::nightly_report());
            }
            post.subject = Some(subject.into());
            post.thread_root = Some(post.id.clone());
            replies.insert(post.id.clone(), lines.iter().enumerate().skip(1).map(|(i, &(who, text))| {
                let mut reply = line(who, text, time + Duration::minutes(i as i64 * 4));
                reply.thread_root = Some(post.id.clone());
                reply
            }).collect());
            post
        }).collect();
    }
    let lines = conversations::history(&chat.id);
    let when = |left: usize| latest - Duration::minutes(3 * left as i64 + if left >= 4 { 1440 } else { 0 });
    if lines.is_empty() && let Some(id) = chat.user_id.as_deref().and_then(|s| s.strip_prefix("fx-")) {
        let texts = conversations::direct(id);
        return texts.iter().enumerate().map(|(i, text)| line(if i % 2 == 0 { id } else { "me" }, text, when(texts.len() - i - 1))).collect();
    }
    if chat.user_id.is_none() {
        chat.member_ids.clear();
        for &(author, _) in lines {
            let id = format!("fx-{author}");
            if author != "me" && !chat.member_ids.contains(&id) {
                chat.member_ids.push(id);
            }
        }
        chat.members_label = teams_model::vm::members_label(&chat.member_ids, names).unwrap_or_default();
    }
    let mut rows: Vec<_> = lines.iter().enumerate().map(|(i, &(who, text))| line(who, text, when(lines.len() - i - 1))).collect();
    if chat.user_id.is_none() && let Some(row) = rows.get_mut(1) {
        let others: Vec<_> = chat.member_ids.iter().filter(|id| row.sender_id.as_ref() != Some(id)).take(2).cloned().collect();
        if !others.is_empty() {
            let key = if chat.title == "Lunch crew" { "heart" } else { "like" };
            row.reactions.push((key.into(), others.len(), false));
            row.reaction_users.insert(key.into(), others);
        }
    }
    rows
}

pub fn seed(s: &mut Teams) -> Result<(), String> {
    super::directory::seed(s);
    let mut model = s.m.write();
    let m = &mut *model;
    let sidebar = &mut m.sidebar;
    let mut clara = teams_model::vm::synthesize_chat(conversations::CLARA, &m.me.id, &m.me.name);
    clara.user_id = Some("fx-lena".into());
    clara.title = "Clara Whitmore".into();
    sidebar.recent.insert(2, clara);
    sidebar.recent.insert(3, teams_model::vm::synthesize_chat(conversations::NOTES, &m.me.id, &m.me.name));
    for team in &mut sidebar.teams {
        for channel in &mut team.channels {
            channel.group_id = Some(team.id.clone());
        }
    }
    let now = Utc::now();
    let chats = sidebar.folders.iter_mut().flat_map(|f| &mut f.chats).chain(&mut sidebar.recent)
        .chain(sidebar.teams.iter_mut().flat_map(|t| &mut t.channels));
    for (i, chat) in chats.enumerate() {
        let latest = now - Duration::minutes(3 + 7 * i as i64);
        let path = Cache::messages_file(&chat.id);
        let threads = Cache::threads_file(&chat.id);
        let mut replies = s.svc.cache.load::<Replies>(&threads).unwrap_or_default();
        let rows = if let Some(mut rows) = s.svc.cache.load::<Vec<MessageVm>>(&path).filter(|_| chat.id != conversations::NOTES) {
            move_history(&mut rows, &mut replies, &sidebar.names, latest);
            rows
        } else {
            sample_history(chat, &sidebar.names, &s.ui.recordings, latest, &mut replies)
        };
        if chat.id == panel_scenes::INCIDENTS {
            // Start at the incoming reply in Activity, before Theo's scripted answer.
            // The visitor gets to write that answer or send the waiting draft.
            let root = panel_scenes::INCIDENT_POST;
            let Some(post) = rows.iter().find(|row| row.id == root) else { return Err("Missing Incidents post".into()) };
            let Some(thread) = replies.get_mut(root) else { return Err("Missing Incidents thread".into()) };
            thread.pop_if(|row| row.from_me);
            let Some(reply) = thread.last() else { return Err("Missing Incidents reply".into()) };
            let mut followed = super::messages::sample_thread(&chat.id, &chat.title, post, reply);
            followed.unread = !reply.from_me;
            m.follows.insert(root.into(), teams_model::vm::ThreadFollow { state: "explicitFollow".into(), read_until: 0 });
            m.activity.followed.push(followed);
        }
        let Some(last) = rows.last() else { return Err(format!("Missing demo history for {}", chat.id)) };
        let preview = crate::sync::preview_of_message(last);
        chat.preview = preview.text;
        chat.preview_icon = preview.icon;
        chat.last_id = Some(last.id.clone());
        chat.last_time = Some(last.iso.clone());
        if chat.id == STANDUP {
            let meeting = Cache::messages_file(crate::call::scenes::MEETING_THREAD);
            s.svc.cache.save(&meeting, &rows).map_err(|e| format!("Could not save stand-up messages: {e}"))?;
        }
        s.svc.cache.save(&path, &rows).map_err(|e| format!("Could not save sample messages: {e}"))?;
        if !replies.is_empty() {
            s.svc.cache.save(&threads, &replies).map_err(|e| format!("Could not save channel replies: {e}"))?;
        }
    }
    drop(model);
    let mut feed = panel_scenes::fixture_feed();
    let ages = [3, 175, 190, 470, 1500];
    for (message, age) in feed.iter_mut().zip(ages) {
        if let Some(activity) = message.properties.as_mut().and_then(|p| p.get_mut("activity")) {
            activity["activityTimestamp"] = (now - Duration::minutes(age)).to_rfc3339().into();
            if activity["sourceUserId"] == "8:orgid:fx-tomas" {
                activity["sourceUserImDisplayName"] = "Tobias Lindgren".into();
            }
        }
    }
    s.on_activity(Ok((feed, Vec::new())));
    s.refresh_sidebar();
    Ok(())
}

impl Teams {
    pub(crate) fn want_directory_avatars(&mut self) {
        let ids: Vec<_> = self.m.read().cards.cards.keys().cloned().collect();
        for id in ids {
            self.want_picture(&Pic::Avatar(id));
        }
    }

    pub(crate) fn sample_chat_for(&self, id: &str) -> Option<String> {
        let m = self.m.read();
        conversations(&m.sidebar).chain(&self.ui.web.hidden).find(|c| c.user_id.as_deref() == Some(id)).map(|c| c.id.clone())
    }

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
            row.thread_root = (other == Pane::Main).then(|| root.clone());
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
        if self.thread_followed() && let Some(channel) = self.open_id(Pane::Main) {
            self.follow_sample_thread(&channel, &root, true);
        }
    }

    pub(crate) fn sample_people(&self, query: &str) -> Vec<Person> {
        let q = query.to_lowercase();
        let m = self.m.read();
        let mut people: Vec<_> = m
            .sidebar
            .names
            .iter()
            .filter(|(id, name)| **id != m.me.id && (name.to_lowercase().contains(&q) || m.cards.cards.get(*id).is_some_and(|card| {
                card.email.contains(&q) || card.title.to_lowercase().contains(&q) || card.department.to_lowercase().contains(&q)
            })))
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
        for chat in conversations(&m.sidebar).chain(&self.ui.web.hidden) {
            let Some(rows) = self.svc.cache.load::<Vec<MessageVm>>(&Cache::messages_file(&chat.id)) else { continue };
            let replies = self.svc.cache.load::<Replies>(&Cache::threads_file(&chat.id)).unwrap_or_default();
            let replies = replies.into_iter().flat_map(|(root, rows)| rows.into_iter().map(move |row| (Some(root.clone()), row)));
            for (parent_id, row) in rows.into_iter().map(|row| (None, row)).chain(replies) {
                let mut preview = html_to_text(&row.html);
                if let Some(subject) = row.subject {
                    preview = format!("{subject} · {preview}");
                }
                if !preview.to_lowercase().contains(&q) && !row.sender.to_lowercase().contains(&q) {
                    continue;
                }
                self.ui.palette.hits.push(MessageHit {
                    conversation_id: chat.id.clone(),
                    message_id: row.id,
                    parent_id,
                    sender: row.sender,
                    sender_id: row.sender_id,
                    to: chat.title.clone(),
                    preview,
                    time: Some(row.iso),
                });
            }
        }
        self.ui.palette.hits.sort_by(|a, b| b.time.cmp(&a.time));
    }
}
