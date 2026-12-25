//! The sidebar from `/updates`: a cold refresh rebuilds it whole (at a
//! start with nothing cached, else a minute after one, and every 30
//! minutes), deltas fold the chats that changed into it, and a partial
//! payload never replaces it. A start with a cached list asks for what
//! changed since it was saved: the whole list of 934 chats took 2.5 s to
//! come, over 36 starts, and the cached one was stale until then. The GPUI
//! app's `load_updates`, `merge_sidebar_delta`, `learn_names*`,
//! `retitle_chats` and `resolve_profiles`.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use teams_core::api::models::{Chat, Profile, UpdatesResponse};
use teams_core::util::PreviewIcon;
use teams_model::ChatVm;
use teams_model::vm::{build_chat_vm, build_sidebar, members_label, merge_chat_delta};

use crate::state::{Pane, Teams};

/// A cold refresh is due this long after the last.
const COLD_EVERY: Duration = Duration::from_secs(30 * 60);
/// And this long after a start that resumed the cached list, once the
/// start's own requests are out of the way.
const COLD_AFTER_RESUME: Duration = Duration::from_secs(60);

/// Whether `/updates` failed over the cursor it was asked from, as far as its
/// status says: not for being asked too often, or by whom.
fn cursor_refused(e: &anyhow::Error) -> bool {
    e.downcast_ref::<teams_core::api::client::HttpStatusError>().is_some_and(|e| matches!(e.status.as_u16(), 400 | 404 | 410 | 412))
}

/// How old a message a poll turns up may be and still count as one no push
/// announced: past this it was seen elsewhere long since.
const MISSED_WINDOW_MS: i64 = 10 * 60 * 1000;

impl Teams {
    /// Ask for `/updates`: cold as `UpdatesSync::next_is_cold` says, else
    /// a delta. One at a time: asked for while one is on its way, another
    /// follows it (cold if one was asked for meanwhile).
    pub fn load_updates(&mut self, silent: bool) {
        let (cold, token) = {
            let mut g = self.m.write();
            let m = &mut *g;
            let u = &mut m.sync.updates;
            if !u.fetch.ask() {
                return;
            }
            u.saved.take_if(|saved| saved.user.is_empty() || saved.user != m.me.id);
            let cold = u.next_is_cold();
            (cold, if cold { None } else { u.cursor().cloned() })
        };
        log::debug!("updates: {}", if cold { "cold refresh" } else { "delta" });
        let sent = self.svc.spawn(
            move |client| async move { client.list_updates(token.as_deref()).await },
            move |s: &mut Teams, result, _| s.on_updates(cold, result),
        );
        if sent {
            {
                let u = &mut self.m.write().sync.updates;
                u.fetch = super::Fetch::Busy;
                u.cold_sent = cold;
                if cold {
                    u.cold_wanted = false;
                }
            }
            if !silent {
                self.begin_loading_updates();
            }
        }
    }

    /// An `/updates` response (`cold`: asked for without a sync token).
    pub fn on_updates(&mut self, cold: bool, result: anyhow::Result<UpdatesResponse>) -> bool {
        let again = self.m.write_here().sync.updates.fetch.landed();
        self.m.write_here().sync.updates.cold_sent = false;
        let waited = self.m.write_here().sync.updates.loading_since.take().is_some();
        let resumed = !cold && self.m.read().sync.updates.saved.is_some();
        if resumed && let Err(e) = &result && !teams_core::api::client::transient_chat_read(e) {
            // Too old for the service, say: the whole list, as a start
            // without a cursor asks for.
            log::warn!("sidebar not resumed from the last run's list, asking for all of it: {e:#}");
            self.m.write_here().sync.updates.saved = None;
            self.load_updates(false);
            return waited;
        }
        let changed = match result {
            Ok(mut updates) => {
                let cleared = self.clear_updates_failed_notice();
                {
                    let u = &mut self.m.write_here().sync.updates;
                    u.saved = None;
                    if resumed {
                        u.cold_due = Some(Instant::now() + COLD_AFTER_RESUME);
                        // Sections changed while the app was closed: this
                        // names only the chats that did, so the tree waits
                        // for the whole list.
                        u.cold_wanted |= !updates.conversation_folders.conversation_folders.is_empty();
                        updates.conversation_folders = Default::default();
                    }
                }
                // A start's first list has its follow-ups (profiles, faces,
                // pages fetched ahead) even when nothing changed.
                let empty_delta = !cold && !resumed
                    && !updates.metadata.is_partial_data
                    && updates.chats.is_empty()
                    && updates.teams.is_empty()
                    && updates.channels.is_empty()
                    && updates.conversation_folders.conversation_folders.is_empty();
                if empty_delta && self.m.read().status.is_steady_online() {
                    if let Some(token) = updates.metadata.sync_token {
                        self.m.write_here().sync.updates.token = Some(token);
                    }
                    waited || cleared
                } else {
                    if resumed {
                        log::info!("sidebar resumed from the last run's list: {} chats, {} teams changed since", updates.chats.len(), updates.teams.len());
                    }
                    let kept = self.apply_updates(cold, updates);
                    if resumed {
                        self.note_listed();
                    }
                    self.m.write().status.refreshed(kept);
                    true
                }
            }
            Err(e) => {
                log::warn!("sidebar not refreshed ({}): {e:#}", if cold { "cold" } else { "delta" });
                self.m.write().status.failed(&e);
                {
                    let u = &mut self.m.write_here().sync.updates;
                    // What it was wanted for (a chat hidden, say) no delta
                    // tells; nor will a cursor refused be taken later.
                    u.cold_wanted |= cold || cursor_refused(&e);
                    // A service that answers, and not to the last run's
                    // cursor, may never.
                    if resumed && !teams_core::api::client::interrupted_chat_read(&e) {
                        u.cold_due.get_or_insert_with(|| Instant::now() + COLD_AFTER_RESUME);
                    }
                }
                // The live copy has no status bar: the notice says it, a
                // silent poll's failure too, as the GPUI app's toast does.
                if self.live_copy() {
                    if teams_core::api::client::interrupted_chat_read(&e) {
                        self.notify_updates_failed(
                            "Connection interrupted. The chat list may be out of date. Retrying automatically.".to_owned(),
                            "Connection interrupted. The chat list may be out of date. Retrying automatically.",
                        );
                    } else {
                        self.notify_updates_failed(
                            format!("Failed to load chats: {}", crate::status::whole(&e)),
                            "Could not load chats.",
                        );
                    }
                }
                true
            }
        };
        if again {
            self.load_updates(true);
        }
        changed
    }

    /// Apply a response; whether it was a partial one, kept out of a
    /// populated sidebar.
    fn apply_updates(&mut self, cold: bool, updates: UpdatesResponse) -> bool {
        {
            let mut model = self.m.write();
            model.invalidate_direct(|id| cold || updates.chats.iter().any(|chat| chat.id == id));
            let u = &mut model.sync.updates;
            if let Some(token) = updates.metadata.sync_token.clone() {
                u.token = Some(token);
            }
            if cold {
                u.cold_due = Some(Instant::now() + COLD_EVERY);
            }
        }
        self.note_missed(&updates.chats);
        // A partial payload (the service says so, or a cold one plainly
        // lacks the chats and teams) never replaces a sidebar we have:
        // folder items would point at chats it didn't send. What came in is
        // folded in, and a cold refresh is tried again later. An empty
        // delta is only nothing changed: the GPUI app folds it in the same
        // way, and warns of it as partial every 30 s.
        let have_sidebar = {
            let sidebar = &self.m.read().sidebar;
            !sidebar.folders.is_empty() || !sidebar.recent.is_empty()
        };
        let partial = updates.metadata.is_partial_data || (cold && updates.chats.is_empty() && updates.teams.is_empty());
        let kept = partial && have_sidebar;
        if kept {
            log::warn!(
                "partial /updates payload ({} chats, {} teams, isPartialData={}, hasMoreChats={}): keeping the sidebar as is",
                updates.chats.len(),
                updates.teams.len(),
                updates.metadata.is_partial_data,
                updates.metadata.has_more_chats
            );
            if cold {
                let u = &mut self.m.write().sync.updates;
                u.cold_due = None;
                u.token = None;
            } else {
                self.m.write().sync.updates.cold_wanted = true;
            }
            self.merge_sidebar_delta(&updates);
        } else if !cold && updates.conversation_folders.conversation_folders.is_empty() {
            // A delta carries no folder tree, only the chats that changed.
            log::debug!("sidebar delta: {} chats, {} teams", updates.chats.len(), updates.teams.len());
            self.merge_sidebar_delta(&updates);
        } else {
            log::info!("sidebar rebuilt from {} /updates: {} chats, {} teams", if cold { "a cold" } else { "a" }, updates.chats.len(), updates.teams.len());
            self.rebuild_sidebar(updates);
        }
        self.retitle_panes();
        self.refresh_sidebar();
        self.resolve_profiles();
        self.resolve_bots(cold);
        self.want_sidebar_faces();
        // Previews `/updates` left empty, read from history; the live
        // copy's caches fetched ahead and the sidebar saved (a partial
        // payload kept out is no refresh to keep).
        if !kept {
            self.backfill_previews();
            self.prefetch_stale_chats();
            self.persist_sidebar();
        }
        kept
    }

    /// A cold refresh: the sidebar built afresh from the whole payload.
    fn rebuild_sidebar(&mut self, updates: UpdatesResponse) {
        self.learn_names_from_updates(&updates);
        if !updates.conversation_folders.conversation_folder_order.is_empty() {
            self.m.write().sidebar.folder_order = updates.conversation_folders.conversation_folder_order.clone();
        }
        let me = self.m.read().me.clone();
        let (mut folders, mut recent, mut teams) = build_sidebar(&me.id, &me.name, &self.m.read().sidebar.names, updates);
        // The service never hears this copy's read marks (the gate refuses
        // them), so a cold payload says unread of what was read here: it
        // stays read, as a delta's does.
        let rows = folders.iter_mut().flat_map(|f| f.chats.iter_mut()).chain(recent.iter_mut()).chain(teams.iter_mut().flat_map(|t| t.channels.iter_mut()));
        for c in rows.filter(|c| c.unread) {
            c.unread = !self.marked_read_through(&c.id, c.last_id.as_deref());
        }
        // `/updates` never fills some chats' last message (the notes chat):
        // keep the preview and time the cache (or the last build) had, or
        // they blank on every refresh.
        let previous: HashMap<String, (String, Option<PreviewIcon>, Option<String>)> = self
            .m.read()
            .sidebar
            .folders
            .iter()
            .flat_map(|f| f.chats.iter())
            .filter(|c| !c.preview.is_empty())
            .map(|c| (c.id.clone(), (c.preview.clone(), c.preview_icon, c.last_time.clone())))
            .collect();
        for c in folders.iter_mut().flat_map(|f| f.chats.iter_mut()).filter(|c| c.preview.is_empty()) {
            if let Some((preview, icon, last_time)) = previous.get(&c.id) {
                c.preview = preview.clone();
                c.preview_icon = *icon;
                c.last_time = last_time.clone();
            }
        }
        // The open chat's row survives a list that lacks it (a group just
        // made: the service lists it a while after).
        let kept = self.open_id(Pane::Main).and_then(|id| self.m.read().sidebar.find(&id).cloned());
        let sidebar = &mut self.m.write().sidebar;
        sidebar.folders = folders;
        sidebar.recent = recent;
        sidebar.teams = teams;
        if let Some(row) = kept.filter(|row| sidebar.find(&row.id).is_none()) {
            sidebar.recent.insert(0, row);
        }
    }

    /// A delta: the chats it names updated in place (or new ones at the top
    /// of Recent until the next cold refresh places them), and the read
    /// state and last post of the channels it names.
    fn merge_sidebar_delta(&mut self, updates: &UpdatesResponse) {
        self.learn_names_from_updates(updates);
        let me = self.m.read().me.clone();
        let my_mri = me.mri();
        for c in &updates.chats {
            let mut fresh = build_chat_vm(&my_mri, &me.name, c, &self.m.read().sidebar.names);
            // A delta made before our read mark reached the service says
            // unread of a chat read here: what was read here stays read.
            if fresh.unread && self.marked_read_through(&c.id, fresh.last_id.as_deref()) {
                fresh.unread = false;
            }
            // Read elsewhere between polls: its notification goes with the
            // badge.
            let unread_here = self.m.read().sidebar.find(&c.id).is_some_and(|c| c.unread);
            if c.is_read && unread_here {
                self.dismiss_notification(&c.id);
            }
            let sidebar = &mut self.m.write().sidebar;
            merge_chat_delta(&mut sidebar.folders, &mut sidebar.recent, fresh, !c.listed());
        }
        let channels = updates.teams.iter().flat_map(|t| t.channels.iter().chain(t.available_channels.iter())).chain(updates.channels.iter());
        for fresh in channels {
            let last_id = fresh.last_message.as_ref().and_then(|m| m.id.clone());
            let read_here = self.marked_read_through(&fresh.id, last_id.as_deref());
            for c in self.m.write().sidebar.teams.iter_mut().flat_map(|t| t.channels.iter_mut()).filter(|c| c.id == fresh.id) {
                c.unread = !fresh.is_message_read && !read_here;
                c.muted = fresh.is_muted;
                if let Some(m) = fresh.last_message.as_ref().filter(|m| m.id.is_some()) {
                    c.last_id = m.id.clone();
                    c.last_time = m.compose_time.clone().or_else(|| c.last_time.clone());
                }
            }
        }
    }

    /// Whether `conv` was read here up to `last_id` (its last message) or
    /// beyond.
    pub fn marked_read_through(&self, conv: &str, last_id: Option<&str>) -> bool {
        let Some(marked) = self.m.read().sync.read_marked.get(conv).copied() else { return false };
        last_id.and_then(|id| id.parse::<i64>().ok()).is_none_or(|last| last <= marked)
    }

    /// Each open conversation takes its title from the sidebar.
    pub(super) fn retitle_panes(&mut self) {
        for pane in Pane::ALL {
            let Some(id) = self.open_id(pane) else { continue };
            let Some(title) = self.m.read().sidebar.title_of(&id).filter(|t| !t.is_empty()).map(str::to_owned) else { continue };
            if let Some(conv) = self.m.write().panes[pane.ix()].conv.as_mut() {
                conv.title = title;
            }
        }
    }

    /// Record each chat's newest message; one newer than what was known,
    /// recent and from someone else is a message no push announced, which
    /// the live copy notifies of as its push would have (`desktop.rs`).
    fn note_missed(&mut self, chats: &[Chat]) {
        let now = chrono::Utc::now().timestamp_millis();
        let arrived = {
            let m = self.m.read();
            newly_arrived(&m.sync.newest_seen, chats, &m.me.mri(), now)
        };
        for (conv, id) in &arrived {
            log::info!("poll found a message no push announced in {conv} (sent {} s ago)", (now - id) / 1000);
        }
        self.notify_missed(chats, &arrived);
        for c in chats {
            if let Some(last) = &c.last_message
                && last.message_type.as_deref() == Some("Event/Call")
                && let Some(body) = &last.content
            {
                self.m.write().call.note_chat_call(&c.id, &teams_model::parse_call_event(body));
            }
            if let Some(id) = c.last_message.as_ref().and_then(|m| m.id.as_deref()).and_then(|i| i.parse::<i64>().ok()) {
                let mut m = self.m.write();
                let seen = m.sync.newest_seen.entry(c.id.clone()).or_default();
                *seen = (*seen).max(id);
            }
        }
    }

    /// The newest message of every chat listed, as a cold list records it: a
    /// resumed one names only the chats that changed, and a poll tells a
    /// missed message by what was known before it.
    fn note_listed(&mut self) {
        let mut g = self.m.write_here();
        let m = &mut *g;
        for c in m.sidebar.folders.iter().flat_map(|f| &f.chats).chain(&m.sidebar.recent) {
            if let Some(id) = c.last_id.as_deref().and_then(|id| id.parse::<i64>().ok()) {
                m.sync.newest_seen.entry(c.id.clone()).or_insert(id);
            }
        }
    }

    /// Names that come with each chat's last message: the only source for
    /// people the directory no longer resolves. Fills gaps only.
    fn learn_names_from_updates(&mut self, updates: &UpdatesResponse) {
        let pairs: Vec<(String, String)> = updates
            .chats
            .iter()
            .filter_map(|c| c.last_message.as_ref())
            .filter_map(|m| {
                let mri = m.from.as_deref()?.rsplit('/').next()?;
                let id = mri.strip_prefix("8:orgid:").or_else(|| mri.starts_with("28:").then_some(mri))?;
                Some((id.to_owned(), m.im_display_name.clone()?))
            })
            .collect();
        self.learn_names(pairs);
    }

    /// See [`Teams::learn_names_from_updates`]: names, by object id, that
    /// came with messages.
    pub fn learn_names(&mut self, pairs: impl IntoIterator<Item = (String, String)>) {
        let new: Vec<(String, String)> = {
            let m = self.m.read();
            let mut seen = HashSet::new();
            pairs
                .into_iter()
                .filter_map(|(id, name)| {
                    let trimmed = name.trim();
                    if id.is_empty() || trimmed.is_empty() || id == m.me.id || m.sidebar.names.contains_key(&id) || !seen.insert(id.clone()) {
                        return None;
                    }
                    Some((id, trimmed.to_owned()))
                })
                .collect()
        };
        if new.is_empty() {
            return;
        }
        self.m.write().sidebar.names.extend(new);
        self.retitle_chats();
    }

    /// The names known applied to chat titles: a 1:1 partner's, a group's
    /// members' (unless the group is named).
    pub(super) fn retitle_chats(&mut self) {
        let mut g = self.m.write();
        let m = &mut *g;
        let sidebar = &mut m.sidebar;
        let (names, my_id) = (&sidebar.names, &m.me.id);
        let apply = |c: &mut ChatVm| {
            // The notes chat keeps "<name> (You)".
            if c.user_id.as_deref() == Some(my_id.as_str()) {
                return;
            }
            if let Some(name) = c.user_id.as_ref().or(c.bot_mri.as_ref()).and_then(|u| names.get(u)) {
                c.title = name.clone();
            } else if let Some(label) = members_label(&c.member_ids, names) {
                if !c.titled {
                    c.title = label.clone();
                }
                c.members_label = label;
            }
        };
        sidebar.folders.iter_mut().flat_map(|f| f.chats.iter_mut()).for_each(apply);
        sidebar.recent.iter_mut().for_each(apply);
    }

    /// Ask for the profiles of the people the chats name whose name or
    /// directory profile isn't known, once a session each (a lookup: it
    /// changes nothing), as the official client asks for each contact's
    /// profile at start: their names title the chats, their title and
    /// department stand in on their card until its own answer comes.
    pub fn resolve_profiles(&mut self) {
        let ids: Vec<String> = {
            let m = self.m.read();
            let (sidebar, directory, asked) = (&m.sidebar, &m.cards.directory, &m.sync.names_asked);
            sidebar
                .folders
                .iter()
                .flat_map(|f| &f.chats)
                .chain(&sidebar.recent)
                .flat_map(|c| c.user_id.iter().chain(&c.member_ids))
                .filter(|id| !asked.contains(*id) && (!sidebar.names.contains_key(*id) || !directory.contains_key(*id)))
                .cloned()
                .collect()
        };
        self.ask_profiles(ids);
    }

    /// Every folder and Recent 1:1 person's picture, and mine, as the
    /// GPUI app's `fetch_avatars` asks after each `/updates`: the palette
    /// and the members menu draw the faces of people the sidebar hasn't
    /// scrolled to (from the GPUI app's image cache when it has them).
    fn want_sidebar_faces(&mut self) {
        let mut ids: Vec<String> = {
            let m = self.m.read();
            let sidebar = &m.sidebar;
            let mut ids: Vec<String> = sidebar.folders.iter().flat_map(|f| &f.chats).chain(&sidebar.recent).filter_map(|c| c.user_id.clone()).collect();
            ids.push(m.me.id.clone());
            ids
        };
        ids.sort();
        ids.dedup();
        for id in ids.into_iter().filter(|id| !id.is_empty()) {
            self.want_picture(&crate::media::Pic::Avatar(id));
        }
    }

    /// Ask for the names of `ids` that aren't known.
    pub(crate) fn ask_names(&mut self, ids: Vec<String>) {
        if ids.is_empty() {
            return;
        }
        let ids: Vec<String> = {
            let m = self.m.read();
            ids.into_iter().filter(|id| !m.sidebar.names.contains_key(id) && !m.sync.names_asked.contains(id)).collect()
        };
        self.ask_profiles(ids);
    }

    /// Ask for the profiles of `ids` that aren't mine nor asked for
    /// already this session, in one lookup.
    fn ask_profiles(&mut self, ids: Vec<String>) {
        if ids.is_empty() {
            return;
        }
        let ids: Vec<String> = {
            let mut g = self.m.write();
            let m = &mut *g;
            let me = &m.me.id;
            let asked = &mut m.sync.names_asked;
            ids.into_iter().filter(|id| !id.is_empty() && id != me && asked.insert(id.clone())).collect()
        };
        if ids.is_empty() {
            return;
        }
        let mris: Vec<String> = ids.iter().map(|id| format!("8:orgid:{id}")).collect();
        self.svc.spawn(move |client| async move { client.fetch_profile_details(&mris).await }, move |s: &mut Teams, result, _| s.on_profiles_asked(&ids, result));
    }

    /// The answer to a lookup of `ids`.
    pub fn on_profiles_asked(&mut self, ids: &[String], result: anyhow::Result<HashMap<String, Profile>>) -> bool {
        if result.is_err() {
            self.m.write_here().sync.names_asked.retain(|asked| !ids.contains(asked));
        }
        self.on_profiles(result)
    }

    /// Profiles, by MRI: each one's name, its directory profile, and for
    /// someone from another organisation their address and organisation,
    /// which their card reuses.
    pub fn on_profiles(&mut self, result: anyhow::Result<HashMap<String, Profile>>) -> bool {
        let profiles = match result {
            Ok(profiles) => profiles,
            Err(e) => {
                log::warn!("profiles not resolved: {e:#}");
                return false;
            }
        };
        let mut resolved = HashSet::new();
        for (mri, profile) in profiles {
            if let Some(id) = mri.strip_prefix("8:orgid:") {
                let mut m = self.m.write();
                resolved.insert(id.to_owned());
                m.sidebar.names.insert(id.to_owned(), profile.name.clone());
                m.cards.note_profile(id, profile);
            }
        }
        self.refresh_channel_mentions(&resolved);
        self.retitle_chats();
        self.retitle_panes();
        self.refresh_sidebar();
        true
    }
}

/// The chats whose last message is newer than the newest known for them,
/// from someone else and within the window: `(conversation, message id)`.
/// A chat with no record yet is only being learned.
pub(crate) fn newly_arrived(seen: &HashMap<String, i64>, chats: &[Chat], my_mri: &str, now_ms: i64) -> Vec<(String, i64)> {
    chats
        .iter()
        .filter_map(|c| {
            let last = c.last_message.as_ref()?;
            let id: i64 = last.id.as_deref()?.parse().ok()?;
            let known = *seen.get(&c.id)?;
            if id <= known || now_ms - id > MISSED_WINDOW_MS {
                return None;
            }
            // The sender's MRI ends the contacts URL a last message names;
            // without one it can't be told from our own.
            let from = last.from.as_deref().filter(|f| !f.is_empty())?;
            let sender = from.rsplit('/').next().unwrap_or(from);
            (sender != my_mri).then(|| (c.id.clone(), id))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(id: &str, msg_id: i64, from: &str) -> Chat {
        let json = serde_json::json!({
            "id": id,
            "lastMessage": {"id": msg_id.to_string(), "content": "hi", "imDisplayName": "Lila", "from": from, "messageType": "Text"}
        });
        serde_json::from_value(json).unwrap_or_else(|e| panic!("a chat: {e}"))
    }

    #[test]
    fn a_poll_finds_only_what_is_newer_recent_and_from_someone_else() {
        let now = 1_000_000_000_000i64;
        let mut seen = HashMap::new();
        for id in ["19:a", "19:b", "19:c"] {
            seen.insert(id.to_owned(), now - 60_000);
        }
        seen.insert("19:old".to_owned(), now - 60 * 60_000);
        let chats = vec![
            chat("19:a", now - 30_000, "https://x/users/ME/contacts/8:orgid:ana"),
            chat("19:b", now - 90_000, "https://x/users/ME/contacts/8:orgid:ana"),
            chat("19:c", now - 30_000, "8:orgid:me"),
            chat("19:new", now - 30_000, "8:orgid:ana"),
            chat("19:old", now - 30 * 60_000, "8:orgid:ana"),
        ];
        assert_eq!(newly_arrived(&seen, &chats, "8:orgid:me", now), vec![("19:a".to_owned(), now - 30_000)]);
    }

    #[test]
    fn learn_names_preserves_first_wins_skips_me_and_avoids_writes_when_known() {
        let mut s = Teams::from_cache(crate::services::Cache::Fixtures(HashMap::new()), None);
        s.m.write().me = crate::state::Me { id: "fx-me".into(), name: "Theo Hartley".into() };
        s.learn_names(vec![
            ("fx-me".into(), "Wrong Self".into()),
            ("".into(), "Blank Id".into()),
            ("fx-clara".into(), "  ".into()),
            ("fx-clara".into(), " Clara Whitmore ".into()),
            ("fx-clara".into(), "Second Name".into()),
        ]);
        assert_eq!(s.m.read().sidebar.names.get("fx-clara").map(String::as_str), Some("Clara Whitmore"));
        assert!(!s.m.read().sidebar.names.contains_key("fx-me"));

        // Repeating already-known pairs performs zero model writes.
        let writes_before = s.m.writes_by(crate::host::Win::Main);
        s.learn_names(vec![("fx-clara".into(), "Another".into()), ("fx-me".into(), "Self".into())]);
        assert_eq!(s.m.writes_by(crate::host::Win::Main), writes_before);
    }
}
