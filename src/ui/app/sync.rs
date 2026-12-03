use super::*;

/// How long without input before the user counts as away: the official
/// client's `appIdleTimeoutInMs`.
const IDLE_TIMEOUT: Duration = Duration::from_secs(5 * 60);

/// How long a channel's fetched notification settings are trusted.
const CHANNEL_NOTIFY_TTL: Duration = Duration::from_secs(10 * 60);

pub(super) use teams_model::is_channel;

impl AppRoot {
    /// Tell the realtime connection whether the user is at this client
    /// (someone is at the computer, or the "always active" preference is
    /// on): it reports that for the presence endpoint, and while a desktop
    /// is active the service holds the phone's notifications back, as it
    /// does for the web client. A change goes out at once; `force` sends
    /// the state as it stands, for the heartbeat.
    pub(super) fn report_activity(&mut self, force: bool) {
        let active = self.prefs.always_active || self.user_present();
        if !force && self.activity_reported == Some(active) {
            return;
        }
        self.activity_reported = Some(active);
        if let Some(tx) = &self.trouter_commands {
            let _ = tx.send(crate::realtime::Command::Activity { active });
        }
    }

    /// Whether someone is at this computer: input within the last five
    /// minutes, the official client's idle timeout, when the desktop tells
    /// us the idle time, and else whether one of our windows has focus.
    fn user_present(&self) -> bool {
        match self.machine_idle {
            Some(idle) => idle < IDLE_TIMEOUT,
            None => self.any_window_active(),
        }
    }

    /// Ask the desktop how long the session has been idle, then report the
    /// activity if the answer changes it.
    pub(super) fn poll_machine_idle(&mut self, cx: &mut Context<Self>) {
        let pane = self.pane;
        self.spawn_api(cx, crate::idle::session_idle(), move |this, result, _cx| {
            this.enter(pane);
            this.machine_idle = match result {
                Ok(idle) => Some(idle),
                Err(e) => {
                    if this.machine_idle.is_some() {
                        log::warn!("idle time unavailable, reporting activity by focus: {e:#}");
                    }
                    None
                }
            };
            this.report_activity(false);
        });
    }

    /// Tell the presence service this client is an online endpoint (see
    /// `TeamsClient::register_presence_endpoint`). Re-sent periodically and
    /// when our activity changes; without it the account sits at Away.
    pub(super) fn register_presence_endpoint(&mut self, activity: &'static str, cx: &mut Context<Self>) {
        // A test copy (TEAMS_NO_PERSIST) registers none: each run's endpoint
        // id is new, they outlive the run, and enough of them fill the
        // account's endpoint limit, leaving the real app's refused (403
        // "Endpoint limit exceeded") and the account Away.
        if self.endpoint_id.is_empty() || !crate::store::persists() {
            return;
        }
        let client = self.client.clone();
        let epid = self.endpoint_id.clone();
        let availability = if activity == "InACall" { "Busy" } else { "Available" };
        let pane = self.pane;
        self.spawn_api(
            cx,
            async move { client.register_presence_endpoint(&epid, availability, activity).await },
            move |this, result, cx| match this.entered(pane, result) {
                Ok(()) => this.refresh_presence(cx),
                Err(e) => log::warn!("presence endpoint not registered: {e:#}"),
            },
        );
    }

    /// Start the Trouter push client and drain its events on the UI thread.
    /// Real-time updates augment polling; if the socket fails, polling covers it.
    pub(super) fn start_realtime(&mut self, cx: &mut Context<Self>) {
        use futures::StreamExt as _;
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<TrouterEvent>();
        let tokens = self.client.tokens().clone();
        let epid = uuid::Uuid::new_v4().to_string();
        self.endpoint_id = epid.clone();
        let (cmd_tx, cmd_rx) = tokio::sync::mpsc::unbounded_channel();
        self.trouter_commands = Some(cmd_tx);
        self.rt.spawn(run_trouter(tokens, epid, tx, cmd_rx, crate::realtime::ActivityReporting::Commanded { initial_active: true }));
        self.register_presence_endpoint("Available", cx);
        cx.spawn(async move |this, cx| {
            while let Some(ev) = rx.next().await {
                if this
                    .update(cx, |this, cx| this.on_trouter_event(ev, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn on_trouter_event(&mut self, ev: TrouterEvent, cx: &mut Context<Self>) {
        // The activity feed is a conversation of its own: a push on it is a
        // new activity (or one read elsewhere), which the sidebar's stack
        // and the launcher badge show only once the feed is fetched again.
        if ev.conversation_id == super::activity::FEED_CONV {
            self.load_activity(cx);
            return;
        }
        // So is the stream of followed threads: a push on it is a reply in
        // one of them (or one read elsewhere).
        if ev.conversation_id == super::follow::THREADS_CONV {
            self.load_followed_threads(cx);
            return;
        }
        // A conversation the sidebar doesn't have (a group just made, here
        // or elsewhere): the next delta may not name it for a while, so a
        // full list is asked for now.
        if !matches!(ev.kind, PushKind::Connected { .. } | PushKind::Presence(_)) && self.find_chat(&ev.conversation_id).is_none() && !ev.conversation_id.is_empty() {
            log::info!("push for a chat the sidebar doesn't have ({}): refreshing the list", ev.conversation_id);
            self.updates_sync_token = None;
            self.load_updates(true, cx);
        }
        // Refresh the open conversation immediately when it gets a new message.
        let showing = self.panes_showing(&ev.conversation_id);
        let open = !showing.is_empty();
        match ev.kind {
            PushKind::Message(msg) => {
                log::info!("push for {}: open={open} window_active={}", ev.conversation_id, self.any_window_active());
                if let Ok(id) = msg.id.parse::<i64>() {
                    let seen = self.newest_seen.entry(ev.conversation_id.clone()).or_default();
                    *seen = (*seen).max(id);
                }
                for pane in showing.iter().copied() {
                    self.enter(pane);
                    self.load_messages(true, cx);
                }
                self.note_call_chat_push(&ev.conversation_id, Some(&msg.sender_mri), cx);
                self.typist_sent(&ev.conversation_id, &msg.sender_mri);
                self.note_pushed_message(&ev.conversation_id, &msg, open, cx);
                self.maybe_notify(&ev.conversation_id, msg, open, cx);
            }
            PushKind::Typing { sender_mri, sender_name, active } => {
                self.note_typing(ev.conversation_id, sender_mri, sender_name, active, cx)
            }
            PushKind::Update => {
                for pane in showing.iter().copied() {
                    self.enter(pane);
                    self.load_messages(true, cx);
                }
                self.note_call_chat_push(&ev.conversation_id, None, cx);
            }
            PushKind::Read { last_read_id } => self.note_read_elsewhere(&ev.conversation_id, last_read_id, cx),
            // Whatever was sent while the channel was down is only to be
            // had by asking; the poll's answer notifies for it.
            PushKind::Connected { surl } => {
                // A fresh registration: subscriptions made before it are
                // gone with the old one.
                self.trouter_surl = Some(surl);
                self.presence_subscribed.clear();
                self.load_updates(true, cx);
                self.refresh_presence(cx);
                // (A reply to a followed thread pushed while the channel
                // was down; not again just after the start's own read.)
                self.refresh_followed_threads(std::time::Duration::from_secs(30), cx);
            }
            PushKind::Presence(people) => {
                let me = format!("8:orgid:{}", self.my_id);
                for p in people {
                    if p.mri == me {
                        self.my_presence = Some(p.presence);
                    } else if let Some(id) = p.mri.strip_prefix("8:orgid:") {
                        self.note_presence(id, &p.presence);
                    }
                }
                cx.notify();
            }
        }
    }

    /// Messages a poll turned up that no push announced: each chat's last
    /// message, when newer than the newest we knew of, from someone else,
    /// and recent (an old one was seen elsewhere long since; it only marks
    /// the chat unread, as before). Each gets the notification its push
    /// would have. The first poll only records what there is.
    pub(super) fn notify_missed(&mut self, chats: &[crate::api::models::Chat], cx: &mut Context<Self>) {
        let now = chrono::Utc::now().timestamp_millis();
        let arrivals = newly_arrived(&self.newest_seen, chats, &format!("8:orgid:{}", self.my_id), now);
        for (conv, msg) in arrivals {
            let id = msg.id.parse::<i64>().unwrap_or(0);
            self.newest_seen.insert(conv.clone(), id);
            log::info!("poll found a message no push announced in {conv}: {} (sent {} s ago)", msg.id, (now - id) / 1000);
            let open = !self.panes_showing(&conv).is_empty();
            self.note_pushed_message(&conv, &msg, open, cx);
            self.maybe_notify(&conv, msg, open, cx);
        }
        for c in chats {
            if let Some(id) = c.last_message.as_ref().and_then(|m| m.id.as_deref()).and_then(|i| i.parse::<i64>().ok()) {
                let seen = self.newest_seen.entry(c.id.clone()).or_default();
                *seen = (*seen).max(id);
            }
        }
    }

    /// The chat's read position moved on another device (or our own receipt
    /// came back): once it covers the chat's last message the chat is read
    /// everywhere, so its badge clears here and its desktop notification is
    /// withdrawn, as the official client does.
    pub(super) fn note_read_elsewhere(&mut self, conv_id: &str, last_read_id: i64, cx: &mut Context<Self>) {
        let Some(chat) = self.find_chat(conv_id) else { return };
        let covered = chat.last_id.as_deref().and_then(|id| id.parse::<i64>().ok()).is_none_or(|last| last <= last_read_id);
        if !chat.unread || !covered {
            return;
        }
        log::info!("{conv_id} read elsewhere up to {last_read_id}");
        self.set_chat_unread(conv_id, false);
        cx.dismiss_system_notification(conv_id);
        cx.notify();
    }

    /// A pushed message reaches the sidebar at once: the chat's preview,
    /// time and unread badge come from the push, and it moves to the top of
    /// its list; a delta `/updates` follows for the rest (and for a chat
    /// the sidebar doesn't have yet).
    pub(super) fn note_pushed_message(&mut self, conv_id: &str, msg: &crate::realtime::PushMessage, open: bool, cx: &mut Context<Self>) {
        if !matches!(msg.message_type.as_str(), "RichText/Html" | "Text" | "RichText/Media_Card") {
            return;
        }
        let from_me = msg.sender_mri == format!("8:orgid:{}", self.my_id);
        let preview = Preview::line(&msg.content, from_me);
        // Teams message ids are the send time in epoch milliseconds.
        let time = msg
            .id
            .parse::<i64>()
            .ok()
            .and_then(chrono::DateTime::<chrono::Utc>::from_timestamp_millis)
            .unwrap_or_else(chrono::Utc::now)
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let mut found = false;
        let seen_here = open && self.any_window_active();
        for c in self
            .folders
            .iter_mut()
            .flat_map(|f| f.chats.iter_mut())
            .chain(self.recent.iter_mut())
            .chain(self.teams.iter_mut().flat_map(|t| t.channels.iter_mut()))
        {
            if c.id == conv_id {
                found = true;
                c.preview = preview.text.clone();
                c.preview_icon = preview.icon;
                c.last_time = Some(time.clone());
                c.last_id = Some(msg.id.clone());
                if !from_me && !seen_here {
                    c.unread = true;
                }
            }
        }
        if found {
            self.recent.sort_by(|a, b| b.last_time.cmp(&a.last_time));
            cx.notify();
        }
        self.load_updates(true, cx);
    }

    /// Desktop-notify a new message unless it's ours, the chat is open (in
    /// any pane) with one of our windows focused, the chat is muted, we're
    /// on Do not disturb, or the user turned notifications off. An open
    /// chat in an unfocused window is announced: the window may be covered,
    /// minimized or on another workspace, and nothing tells us which.
    /// `TEAMS_NO_NOTIFY=1` disables them outright (headless runs).
    pub(super) fn maybe_notify(&mut self, conv_id: &str, msg: crate::realtime::PushMessage, open: bool, cx: &mut Context<Self>) {
        let skip = |why: &str| log::info!("notification skipped for {conv_id}: {why}");
        if !self.prefs.notifications || std::env::var_os("TEAMS_NO_NOTIFY").is_some() {
            return skip("notifications are off");
        }
        if msg.sender_mri == format!("8:orgid:{}", self.my_id) {
            return skip("our own message");
        }
        if open && self.any_window_active() {
            return skip("the chat is open in a focused window");
        }
        if !matches!(msg.message_type.as_str(), "RichText/Html" | "Text" | "RichText/Media_Card") {
            return skip(&format!("message type {}", msg.message_type));
        }
        if self.is_muted(conv_id) {
            return skip("the chat is muted");
        }
        if self.my_presence.as_ref().and_then(|p| p.availability.as_deref()) == Some("DoNotDisturb") {
            return skip("do not disturb");
        }
        // A channel post is announced as the channel's notification
        // settings say, as the official client has it: a mention of me
        // always, a mention of the channel or team unless turned off,
        // any other post only when "all new posts" is on (a reply, when
        // thread replies are included too). The settings are fetched
        // when first needed and kept a while; the post waits for them.
        if is_channel(conv_id) {
            let my_mri = format!("8:orgid:{}", self.my_id);
            let mentions_me = msg.mentions.iter().any(|m| *m == my_mri);
            // A level set here (the channel's, else its team's; see
            // `mutes.rs`) decides instead of the service's settings.
            let level = self.channel_level(conv_id);
            if level == Some(NotifyLevel::Nothing) {
                return skip("its level here is nothing");
            }
            if mentions_me {
                log::info!("channel post in {conv_id} mentions me");
            } else if let Some(level) = level {
                let team_id = self.team_id_of(conv_id).map(str::to_string);
                let channel_mentioned = msg.mentions.iter().any(|m| *m == conv_id || Some(m) == team_id.as_ref());
                if level == NotifyLevel::Mentions && !channel_mentioned {
                    return skip("its level here is mentions only");
                }
            } else {
                let Some(team_id) = self.teams.iter().find(|t| t.channels.iter().any(|c| c.id == conv_id)).map(|t| t.id.clone()) else {
                    return skip("a channel of no team the sidebar knows");
                };
                let settings = self
                    .channel_notify
                    .get(conv_id)
                    .filter(|(at, _)| at.elapsed() < CHANNEL_NOTIFY_TTL)
                    .map(|(_, s)| s.clone());
                let Some(settings) = settings else {
                    if self.channel_notify_pending.insert(conv_id.to_string()) {
                        let client = self.client.clone();
                        let conv = conv_id.to_string();
                        let channel = conv.clone();
                        self.spawn_api(
                            cx,
                            async move { client.channel_notify_settings(&team_id, &channel).await },
                            move |this, result, cx| {
                                this.channel_notify_pending.remove(&conv);
                                match result {
                                    Ok(settings) => {
                                        log::info!("notification settings for {conv}: {settings:?}");
                                        this.channel_notify.insert(conv.clone(), (std::time::Instant::now(), settings));
                                        let open = !this.panes_showing(&conv).is_empty();
                                        this.maybe_notify(&conv, msg, open, cx);
                                    }
                                    Err(e) => log::warn!("notification settings for {conv}: {e:#}"),
                                }
                            },
                        );
                        return;
                    }
                    return skip("its notification settings are still being fetched");
                };
                let channel_mentioned = msg.mentions.iter().any(|m| *m == conv_id || *m == team_id);
                if channel_mentioned && settings.banners_channel_mention() {
                    log::info!("channel post in {conv_id} mentions the channel");
                } else if !settings.banners_post(msg.reply_to.is_some()) {
                    return skip("the channel's settings do not announce it");
                }
            }
        }
        let chat = self.find_chat(conv_id);
        let group = chat.is_some_and(|c| c.user_id.is_none() && c.member_ids.len() >= 2);
        let sender = if msg.sender_name.is_empty() { "Someone".to_string() } else { msg.sender_name.clone() };
        let title = match chat {
            Some(c) if group || c.user_id.is_none() => format!("{sender} in {}", c.title),
            _ => sender.clone(),
        };
        let mut body: String = html_to_text(&msg.content).trim().replace('\n', " ");
        if body.is_empty() {
            body = "Sent a message".into();
        }
        if body.chars().count() > 160 {
            body = body.chars().take(157).collect::<String>() + "…";
        }
        // The tag is the conversation id: a newer message replaces the last
        // notification for the same chat, and the click handler knows where
        // to go.
        // The sender's picture when we have it, else the app icon: GNOME
        // draws the desktop entry's icon desaturated in the banner's header,
        // and only a picture given with the notification shows in colour.
        let image = msg
            .sender_mri
            .strip_prefix("8:orgid:")
            .and_then(|uid| store::load_image(&format!("avatar-{uid}")))
            .and_then(|bytes| crate::notify::notification_avatar(&bytes))
            .or_else(|| crate::store::installed_icon_path().filter(|p| p.exists()).map(gpui::SystemNotificationImage::Path));
        log::info!("notification shown for {conv_id}: {title}");
        cx.show_system_notification(gpui::SystemNotification {
            tag: SharedString::from(conv_id.to_string()),
            title: SharedString::from(title),
            body: SharedString::from(body),
            actions: Vec::new(),
            image,
        });
        if self.prefs.notification_sound {
            if let Some(sound) = &self.notify_sound {
                sound.play();
            }
        }
    }

    /// Fetch Teams' notification sound once (disk-cached) and decode it.
    pub(super) fn load_notification_sound(&mut self, cx: &mut Context<Self>) {
        if let Some(bytes) = store::load_image("notification-sound.mp3") {
            match crate::notify::Sound::from_mp3(bytes) {
                Ok(s) => self.notify_sound = Some(Arc::new(s)),
                Err(e) => log::warn!("notification sound: {e:#}"),
            }
            return;
        }
        let client = self.client.clone();
        let pane = self.pane;
        self.spawn_api(
            cx,
            async move { client.fetch_public(crate::notify::SOUND_URL).await },
            move |this, result, _| match this.entered(pane, result) {
                Ok(bytes) => {
                    store::save_image("notification-sound.mp3", &bytes);
                    match crate::notify::Sound::from_mp3(bytes) {
                        Ok(s) => this.notify_sound = Some(Arc::new(s)),
                        Err(e) => log::warn!("notification sound: {e:#}"),
                    }
                }
                Err(e) => log::warn!("notification sound: {e:#}"),
            },
        );
    }

    /// Fetch Teams' call sounds once (disk-cached) and decode them.
    pub(super) fn load_call_sounds(&mut self, cx: &mut Context<Self>) {
        for (name, url) in crate::notify::CALL_SOUNDS {
            let file = format!("sound-{name}.mp3");
            if let Some(bytes) = store::load_image(&file) {
                match crate::notify::Sound::from_mp3(bytes) {
                    Ok(s) => {
                        self.call_sounds.insert(name, Arc::new(s));
                    }
                    Err(e) => log::warn!("call sound {name}: {e:#}"),
                }
                continue;
            }
            let client = self.client.clone();
            let pane = self.pane;
            self.spawn_api(cx, async move { client.fetch_public(url).await }, move |this, result, _| match this.entered(pane, result) {
                Ok(bytes) => {
                    store::save_image(&file, &bytes);
                    match crate::notify::Sound::from_mp3(bytes) {
                        Ok(s) => {
                            this.call_sounds.insert(name, Arc::new(s));
                        }
                        Err(e) => log::warn!("call sound {name}: {e:#}"),
                    }
                }
                Err(e) => log::warn!("call sound {name}: {e:#}"),
            });
        }
    }

    /// Play one of the call sounds, when it has loaded and sounds are on.
    pub(super) fn play_call_sound(&self, name: &str) {
        if !self.prefs.notification_sound {
            return;
        }
        if let Some(sound) = self.call_sounds.get(name) {
            sound.play();
        }
    }

    /// Populate the sidebar and last-open conversation from the local cache so
    /// the first frame shows real content instead of an empty list. Live fetches
    /// run afterward and overwrite this with fresh data.
    pub(super) fn hydrate_from_cache(&mut self) {
        let Some(snap) = store::load::<SidebarSnapshot>("sidebar.json") else {
            return;
        };
        self.folders = snap.folders;
        self.recent = snap.recent;
        self.teams = snap.teams;
        // A row saved twice (a payload listing a chat twice) comes back once.
        super::vm::dedup_chats(&mut self.recent);
        // Earlier builds saved a bare "You:" for a chat whose last message
        // was deleted; an empty line lets the backfill fill it from history.
        for c in self.folders.iter_mut().flat_map(|f| f.chats.iter_mut()).chain(self.recent.iter_mut()) {
            if c.preview.trim() == "You:" {
                c.preview.clear();
            }
        }
        if !snap.names.is_empty() {
            self.names = snap.names;
        }
        if !snap.expanded.is_empty() {
            self.expanded = snap.expanded;
        }
        self.panes[Pane::Main as usize].selected = snap.selected;
        self.panes[Pane::Main as usize].selected_title = snap.selected_title;
        // The sidebar shows the list the restored conversation is in (a
        // channel's with the teams), its row brought into view.
        if let Some(id) = self.panes[Pane::Main as usize].selected.clone() {
            self.reveal_in_sidebar(&id);
        }
        // Its draft back into the composer, as opening it would put it.
        self.panes[Pane::Main as usize].pending_prefill = self.panes[Pane::Main as usize].selected.as_ref().and_then(|id| self.drafts.get(id).cloned());
        self.panes[Pane::Main as usize].composing_reply = self.panes[Pane::Main as usize].selected.as_ref().and_then(|id| self.draft_replies.get(id).cloned());
        if let Some(id) = &self.panes[Pane::Main as usize].selected {
            if let Some(msgs) =
                super::debug_messages().or_else(|| store::load::<Vec<MessageVm>>(&format!("msg-{}.json", store::conv_key(id))))
            {
                self.panes[Pane::Main as usize].messages = msgs;
                self.panes[Pane::Main as usize].last_message_id = self.panes[Pane::Main as usize].messages.last().map(|m| m.time.clone());
                if let Some(threads) = store::load(&format!("threads-{}.json", store::conv_key(id))) {
                    self.panes[Pane::Main as usize].channel_threads = threads;
                }
            }
        }
    }

    /// Persist the current sidebar + session state to the local cache.
    pub(super) fn persist_sidebar(&self) {
        let snap = SidebarSnapshot {
            folders: self.folders.clone(),
            recent: self.recent.clone(),
            teams: self.teams.clone(),
            names: self.names.clone(),
            expanded: self.expanded.clone(),
            selected: self.panes[Pane::Main as usize].selected.clone(),
            selected_title: self.panes[Pane::Main as usize].selected_title.clone(),
        };
        store::save("sidebar.json", &snap);
    }

    /// Persist the currently open conversation's messages to the local cache.
    pub(super) fn persist_messages(&mut self) {
        if let Some(id) = chat!(self).selected.clone() {
            let settled: Vec<&MessageVm> = chat!(self).messages.iter().filter(|m| !m.pending).collect();
            store::save(&format!("msg-{}.json", store::conv_key(&id)), &settled);
            if let Some(last) = chat!(self).messages.last() {
                self.cache_last_time.insert(id, last.time.clone());
            }
        }
    }

    /// Keep message caches warm: whenever the sidebar shows a chat whose last
    /// message is newer than its cached transcript, fetch and cache it in the
    /// background. Opening a chat then renders content that already matches the
    /// live state, so the open never visibly "settles" a stale cache.
    pub(super) fn prefetch_stale_chats(&mut self, cx: &mut Context<Self>) {
        let candidates: Vec<(String, String)> = self
            .folders
            .iter()
            .flat_map(|f| f.chats.iter())
            .chain(self.recent.iter().take(15))
            .filter(|c| Some(c.id.as_str()) != chat!(self).selected.as_deref())
            .filter_map(|c| {
                c.last_time
                    .as_deref()
                    .map(|iso| (c.id.clone(), short_time(iso)))
            })
            .collect();
        let mut spawned = 0;
        for (conv_id, expected) in candidates {
            // Learn each chat's cached state from disk once per session.
            if self.cache_checked.insert(conv_id.clone()) {
                if let Some(msgs) = store::load::<Vec<MessageVm>>(&format!(
                    "msg-{}.json",
                    store::conv_key(&conv_id)
                )) {
                    if let Some(last) = msgs.last() {
                        self.cache_last_time.insert(conv_id.clone(), last.time.clone());
                    }
                }
            }
            if self.cache_last_time.get(&conv_id).map(String::as_str) == Some(expected.as_str()) {
                continue;
            }
            if spawned >= 6 {
                break;
            }
            spawned += 1;
            let client = self.client.clone();
            let my_id = self.my_id.clone();
            let fetch_id = conv_id.clone();
            let pane = self.pane;
            self.spawn_api(
                cx,
                async move { client.get_messages(&fetch_id, 50).await },
                move |this, result, _| {
                    this.enter(pane);
                    let Ok(msgs) = result else { return };
                    // Record the sidebar state this fetch covered — not the
                    // transcript's own last time, which never matches when the
                    // sidebar's lastMessage is a control/event message that the
                    // transcript filters out (that mismatch caused a perpetual
                    // refetch loop for meeting chats).
                    this.cache_last_time.insert(conv_id.clone(), expected);
                    // The user may have opened this chat while we fetched; the
                    // open path owns its cache then.
                    if !this.panes_showing(&conv_id).is_empty() {
                        return;
                    }
                    let vms = build_message_list(&my_id, msgs);
                    store::save(&format!("msg-{}.json", store::conv_key(&conv_id)), &vms);
                    reflow_log(&format!("prefetched cache for {conv_id}"));
                },
            );
        }
    }

    /// Mark a visible load as begun and arrange a redraw once it has run
    /// long enough to show, so the glyph appears without any other event.
    pub(super) fn begin_loading(since: &mut Option<std::time::Instant>, cx: &mut Context<Self>) {
        *since = Some(std::time::Instant::now());
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(crate::ui::motion::LOADING_DELAY + Duration::from_millis(10)).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        })
        .detach();
    }

    pub(super) fn load_updates(&mut self, silent: bool, cx: &mut Context<Self>) {
        if !silent {
            Self::begin_loading(&mut self.loading_chats_since, cx);
            cx.notify();
        }
        let client = self.client.clone();
        let my_id = self.my_id.clone();
        let my_name = self.my_name.clone();
        // Cold boot on the first load and every 30 minutes; deltas otherwise.
        let cold = !silent
            || self.updates_sync_token.is_none()
            || self.updates_cold_at.is_none_or(|t| t.elapsed() > Duration::from_secs(1800));
        let sync_token = if cold { None } else { self.updates_sync_token.clone() };
        log::debug!(target: "teams_client::api", "updates poll: {}", if cold { "cold boot" } else { "delta" });
        let pane = self.pane;
        self.spawn_api(
            cx,
            async move { client.list_updates(sync_token.as_deref()).await },
            move |this, result, cx| {
                this.enter(pane);
                match result {
                    Ok(updates) => {
                        this.chat_list_failures = 0;
                        if let Some(t) = updates.metadata.sync_token.clone() {
                            this.updates_sync_token = Some(t);
                        }
                        this.notify_missed(&updates.chats, cx);
                        if cold {
                            this.updates_cold_at = Some(std::time::Instant::now());
                        }
                        // A partial payload (the service says so, or it plainly
                        // lacks the chats and teams) must never replace a
                        // sidebar we already have: folder items would be left
                        // pointing at chats it didn't send, every one a
                        // placeholder. Fold what came in and try the cold boot
                        // again later.
                        let have_sidebar = !this.folders.is_empty() || !this.recent.is_empty();
                        let partial = updates.metadata.is_partial_data
                            || (updates.chats.is_empty() && updates.teams.is_empty());
                        if partial && have_sidebar {
                            log::warn!(
                                "partial /updates payload ({} chats, {} teams, isPartialData={}, hasMoreChats={}): keeping the sidebar as is",
                                updates.chats.len(),
                                updates.teams.len(),
                                updates.metadata.is_partial_data,
                                updates.metadata.has_more_chats
                            );
                            if cold {
                                // Not a real cold boot: let the next one retry.
                                this.updates_cold_at = None;
                                this.updates_sync_token = None;
                            }
                            this.merge_sidebar_delta(updates, cx);
                            cx.notify();
                            return;
                        }
                        // A delta carries no folder tree, only the chats that
                        // changed: fold them into what we have.
                        if !cold && updates.conversation_folders.conversation_folders.is_empty() {
                            this.merge_sidebar_delta(updates, cx);
                            this.resolve_profiles(cx);
                            this.fetch_avatars(cx);
                            this.backfill_previews(cx);
                            this.prefetch_stale_chats(cx);
                            this.persist_sidebar();
                            cx.notify();
                            return;
                        }
                        this.learn_names_from_updates(&updates);
                        if !updates.conversation_folders.conversation_folder_order.is_empty() {
                            this.folder_order = updates.conversation_folders.conversation_folder_order.clone();
                        }
                        let (mut folders, recent, teams) =
                            build_sidebar(&my_id, &my_name, &this.names, updates);
                        // `/updates` never hydrates some chats' last message
                        // (the "48:notes" self-chat), so a rebuild would blank
                        // their preview and time until the backfill refills
                        // them a second later: a visible flicker every poll.
                        // Keep what the previous build (or backfill) had.
                        let previous: HashMap<String, (String, Option<PreviewIcon>, Option<String>)> = this
                            .folders
                            .iter()
                            .flat_map(|f| f.chats.iter())
                            .filter(|c| !c.preview.is_empty())
                            .map(|c| (c.id.clone(), (c.preview.clone(), c.preview_icon, c.last_time.clone())))
                            .collect();
                        for c in folders.iter_mut().flat_map(|f| f.chats.iter_mut()) {
                            if c.preview.is_empty() {
                                if let Some((preview, icon, last_time)) = previous.get(&c.id) {
                                    c.preview = preview.clone();
                                    c.preview_icon = *icon;
                                    c.last_time = last_time.clone();
                                }
                            }
                        }
                        // The open chat's row survives a list that lacks it
                        // (a group just made: the service lists it a while
                        // after making it).
                        let kept = chat!(this).selected.clone().and_then(|id| this.find_chat(&id).cloned());
                        this.folders = folders;
                        this.recent = recent;
                        this.teams = teams;
                        if let Some(row) = kept.filter(|row| this.find_chat(&row.id).is_none()) {
                            this.recent.insert(0, row);
                        }
                        // Optional: open a conversation on the first load (dev
                        // aid), over the restored selection: a headless run
                        // must land where it was told to.
                        this.enter(Pane::Main);
                        if chat!(this).selected.is_none() || !silent {
                            if let Ok(open) = std::env::var("TEAMS_OPEN") {
                                if let Some(c) = this.find_chat(&open).filter(|_| chat!(this).selected.as_deref() != Some(open.as_str())) {
                                    let title = c.title.clone();
                                    this.select_conversation(open, title, cx);
                                    // For screenshots: files to stage on that
                                    // chat's composer (TEAMS_STAGE_FILES, a
                                    // PATH-style list), as a drop would. Once
                                    // the chat is open: what is staged stays
                                    // with the chat it was staged in.
                                    if let Some(list) = std::env::var_os("TEAMS_STAGE_FILES") {
                                        let paths: Vec<std::path::PathBuf> = std::env::split_paths(&list).collect();
                                        this.stage_files(&paths, None, cx);
                                    }
                                }
                            }
                        }
                        // A link the app was started with, or one that came
                        // before the chats had loaded.
                        this.open_pending_link(cx);
                        if !silent {
                            this.loading_chats_since = None;
                        }
                        this.resolve_profiles(cx);
                        this.fetch_avatars(cx);
                        this.backfill_previews(cx);
                        this.prefetch_stale_chats(cx);
                        this.persist_sidebar();
                    }
                    Err(e) => {
                        if !silent {
                            this.loading_chats_since = None;
                        }
                        // One failed refresh in the background is retried at
                        // the next poll and said nowhere but the log: on
                        // 2026-12-03 a single request that got no answer put
                        // up "Failed to load chats: updates request failed"
                        // (its cause left out), and the list was read again
                        // thirty seconds later. A load that was asked for,
                        // or the third poll running to fail, is said, with
                        // its cause.
                        this.chat_list_failures = this.chat_list_failures.saturating_add(1);
                        log::warn!("chat list: refresh {} failed: {e:#}", this.chat_list_failures);
                        if !silent || this.chat_list_failures == 3 {
                            this.status = Some(format!(
                                "The chat list could not be refreshed: {e:#}. The list shown is the last one read, and the app tries again every 30 seconds; messages still arrive as they are sent."
                            ));
                        }
                    }
                }
                cx.notify();
            },
        );
    }

    /// Resolve display names for 1:1 partners and group members, cache them, and
    /// re-title chats. Cached names also make future rebuilds flicker-free.
    pub(super) fn resolve_profiles(&mut self, cx: &mut Context<Self>) {
        // Every user id referenced by a chat (1:1 partner or group member)
        // whose name or directory profile we don't already have (the
        // names come back with the cached sidebar; the directory's title
        // and department are asked for once a session, as the official
        // client asks for each contact's profile at startup).
        let mut seen = std::collections::HashSet::new();
        let mut ids: Vec<String> = Vec::new();
        for c in self
            .folders
            .iter()
            .flat_map(|f| f.chats.iter())
            .chain(self.recent.iter())
        {
            for uid in c.user_id.iter().chain(c.member_ids.iter()) {
                if (!self.names.contains_key(uid) || !self.directory.contains_key(uid)) && seen.insert(uid.clone()) {
                    ids.push(uid.clone());
                }
            }
        }
        ids.retain(|id| self.names_attempted.insert(id.clone()));
        if ids.is_empty() {
            return;
        }
        let mris: Vec<String> = ids.iter().map(|id| format!("8:orgid:{id}")).collect();
        let client = self.client.clone();
        let pane = self.pane;
        self.spawn_api(
            cx,
            async move { client.fetch_profile_details(&mris).await },
            move |this, result, cx| {
                this.enter(pane);
                if let Ok(map) = result {
                    // fetch_profiles keys by MRI; store by bare object id.
                    for (mri, profile) in map {
                        if let Some(id) = mri.strip_prefix("8:orgid:") {
                            this.names.insert(id.to_string(), profile.name.clone());
                            this.directory.insert(id.to_string(), profile);
                        }
                    }
                    this.retitle_chats();
                    cx.notify();
                }
            },
        );
    }

    /// Names that come along with messages (Teams puts the sender's display
    /// name on each): the only source for people the directory won't
    /// resolve any more, such as members from a tenant that has since
    /// dropped out of federation. Only fills gaps; profile lookups win.
    pub(super) fn learn_names<'a>(&mut self, pairs: impl IntoIterator<Item = (&'a str, &'a str)>) {
        let mut learned = false;
        for (id, name) in pairs {
            let name = name.trim();
            if id.is_empty() || name.is_empty() || id == self.my_id || self.names.contains_key(id) {
                continue;
            }
            self.names.insert(id.to_string(), name.to_string());
            learned = true;
        }
        if learned {
            self.retitle_chats();
        }
    }

    /// See [`Self::learn_names`]: from the loaded transcript.
    pub(super) fn learn_names_from_messages(&mut self) {
        let pairs: Vec<(String, String)> = chat!(self)
            .messages
            .iter()
            .filter_map(|m| m.sender_id.clone().map(|id| (id, m.sender.clone())))
            .collect();
        self.learn_names(pairs.iter().map(|(id, name)| (id.as_str(), name.as_str())));
    }

    /// See [`Self::learn_names`]: from each chat's last message.
    pub(super) fn learn_names_from_updates(&mut self, updates: &UpdatesResponse) {
        let pairs: Vec<(&str, &str)> = updates
            .chats
            .iter()
            .filter_map(|c| c.last_message.as_ref())
            .filter_map(|m| Some((m.from.as_deref()?.strip_prefix("8:orgid:")?, m.im_display_name.as_deref()?)))
            .collect();
        self.learn_names(pairs);
    }

    /// Re-apply cached names to chat titles (1:1 partners and group members).
    pub(super) fn retitle_chats(&mut self) {
        let names = self.names.clone();
        let my_id = self.my_id.clone();
        let apply = |c: &mut ChatVm| {
            // The self chat is titled "<name> (You)" like the official client;
            // don't let the profile name overwrite that.
            if c.user_id.as_deref() == Some(my_id.as_str()) {
                return;
            }
            if let Some(name) = c.user_id.as_ref().and_then(|u| names.get(u)) {
                c.title = name.clone();
            } else if !c.member_ids.is_empty() {
                if let Some(label) = members_label(&c.member_ids, &names) {
                    if !c.titled {
                        c.title = label.clone();
                    }
                    c.members_label = label;
                }
            }
        };
        for f in self.folders.iter_mut() {
            f.chats.iter_mut().for_each(apply);
        }
        self.recent.iter_mut().for_each(apply);
        if let Some(sel) = chat!(self).selected.clone() {
            if let Some(c) = self.find_chat(&sel) {
                chat!(self).selected_title = c.title.clone();
            }
        }
    }

    /// Fetch profile pictures for 1:1 chats (and self) that we haven't tried yet.
    pub(super) fn fetch_avatars(&mut self, cx: &mut Context<Self>) {
        let mut ids: Vec<String> = self
            .folders
            .iter()
            .flat_map(|f| f.chats.iter())
            .chain(self.recent.iter())
            .filter_map(|c| c.user_id.clone())
            .collect();
        ids.push(self.my_id.clone());
        self.fetch_avatars_for(ids, cx);
    }

    /// Fetch avatars for the given user object ids that we haven't tried yet.
    pub(super) fn fetch_avatars_for(&mut self, ids: Vec<String>, cx: &mut Context<Self>) {
        for uid in ids {
            if uid.is_empty() || !self.avatars_requested.insert(uid.clone()) {
                continue;
            }
            // Show the cached copy immediately (no initials flash on startup).
            // The service marks photos cacheable for 60 days, which is what
            // the web client's browser cache honours; refresh ours weekly
            // rather than re-downloading every contact on every launch.
            let key = format!("avatar-{uid}");
            if let Some(bytes) = store::load_image(&key) {
                let fmt = guess_image_format(&bytes);
                Arc::make_mut(&mut self.avatars)
                    .insert(uid.clone(), Arc::new(gpui::Image::from_bytes(fmt, bytes)));
                if store::image_age(&key).is_some_and(|age| age < Duration::from_secs(7 * 24 * 3600)) {
                    continue;
                }
            }
            let client = self.client.clone();
            let fetch_id = uid.clone();
            let pane = self.pane;
            self.spawn_api(
                cx,
                async move { client.fetch_avatar(&fetch_id).await },
                move |this, result, cx| {
                    this.enter(pane);
                    if let Ok(Some(bytes)) = result {
                        store::save_image(&format!("avatar-{uid}"), &bytes);
                        let fmt = guess_image_format(&bytes);
                        let image = Arc::new(gpui::Image::from_bytes(fmt, bytes));
                        Arc::make_mut(&mut this.avatars).insert(uid, image);
                        cx.notify();
                    }
                },
            );
        }
    }

    pub(super) fn set_chat_unread(&mut self, id: &str, unread: bool) {
        for c in self
            .folders
            .iter_mut()
            .flat_map(|f| f.chats.iter_mut())
            .chain(self.recent.iter_mut())
            .chain(self.teams.iter_mut().flat_map(|t| t.channels.iter_mut()))
        {
            if c.id == id {
                c.unread = unread;
            }
        }
    }

    /// Sidebar "Mark as read": clear the badge, and move our consumption
    /// horizon to the chat's last message (that is what makes it read in
    /// every other Teams client) unless read receipts are off, in which case
    /// the badge clears here only, like reading it here does.
    pub(in crate::ui) fn mark_chat_read(&mut self, id: &str, cx: &mut Context<Self>) {
        if super::members::draft_members(id).is_some() {
            return;
        }
        self.set_chat_unread(id, false);
        cx.notify();
        if !self.prefs.read_receipts {
            return;
        }
        let Some(last) = self.find_chat(id).and_then(|c| c.last_id.clone()) else {
            return;
        };
        let Ok(last) = last.parse::<i64>() else { return };
        let conv_id = id.to_string();
        let client = self.client.clone();
        self.spawn_api(
            cx,
            async move { client.set_consumption_horizon(&conv_id, last).await },
            |_, result, _| {
                if let Err(e) = result {
                    log::warn!("mark as read not sent: {e:#}");
                }
            },
        );
    }

    pub(super) fn find_chat(&self, id: &str) -> Option<&ChatVm> {
        self.folders
            .iter()
            .flat_map(|f| f.chats.iter())
            .chain(self.recent.iter())
            .chain(self.teams.iter().flat_map(|t| t.channels.iter()))
            .find(|c| c.id == id)
    }

    pub(super) fn load_messages(&mut self, silent: bool, cx: &mut Context<Self>) {
        let Some(conv_id) = chat!(self).selected.clone() else {
            return;
        };
        // A draft group has no thread yet: nothing to load.
        if super::members::draft_members(&conv_id).is_some() {
            return;
        }
        // (A test copy shown a file's messages keeps them.)
        if super::debug_messages().is_some() {
            return;
        }
        // Channels get the threads view, loaded whole from the posts
        // endpoint instead of the flat message page.
        if let Some(team_id) = self.channel_team(&conv_id) {
            self.load_channel_posts(conv_id, team_id, silent, cx);
            return;
        }
        let conv_for_check = conv_id.clone();
        let my_id = self.my_id.clone();
        let client = self.client.clone();
        if !silent {
            Self::begin_loading(&mut chat!(self).loading_messages_since, cx);
            cx.notify();
        }
        // Silent refreshes of a conversation we've already paged ask only for
        // what changed since (the page's `syncState` URL), like the web client.
        let delta_url = if silent {
            chat!(self).messages_sync
                .as_ref()
                .filter(|(c, _)| *c == conv_id)
                .map(|(_, url)| url.clone())
        } else {
            None
        };
        let is_delta = delta_url.is_some();
        let pane = self.pane;
        self.spawn_api(
            cx,
            async move {
                match delta_url {
                    Some(url) => client.get_messages_delta(&url).await,
                    None => client.get_messages_page(&conv_id, 50).await,
                }
            },
            move |this, result, cx| {
                this.enter(pane);
                this.enter(pane);
                // Ignore results for a conversation the user already navigated away from.
                if chat!(this).selected.as_deref() != Some(conv_for_check.as_str()) {
                    return;
                }
                let handled_at = std::time::Instant::now();
                match result {
                    Ok(page) => {
                        if let Some(s) = page.sync_state.clone() {
                            chat!(this).messages_sync = Some((conv_for_check.clone(), s));
                        }
                        // A full page names the page before it; a delta knows
                        // nothing about history, so it leaves ours alone.
                        if !is_delta {
                            chat!(this).messages_back = page.backward_link.clone().map(|u| (conv_for_check.clone(), u));
                        }
                        let mut fresh = build_message_list(&my_id, page.messages);
                        reflow_log(&format!(
                            "page arrived silent={silent} delta={is_delta}: had {} msgs [{}..{}], fresh {} [{}..{}]",
                            chat!(this).messages.len(),
                            chat!(this).messages.first().map(|m| m.id.as_str()).unwrap_or("-"),
                            chat!(this).messages.last().map(|m| m.id.as_str()).unwrap_or("-"),
                            fresh.len(),
                            fresh.first().map(|m| m.id.as_str()).unwrap_or("-"),
                            fresh.last().map(|m| m.id.as_str()).unwrap_or("-"),
                        ));
                        if is_delta {
                            fresh = merge_message_delta(std::mem::take(&mut chat!(this).messages), std::mem::take(&mut fresh));
                        }
                        // The API returns a sliding newest-50 window. Replacing
                        // wholesale on a silent refresh drops the oldest loaded
                        // message whenever a new one arrives, shrinking content
                        // above the viewport and visibly shifting the scroll
                        // position. Merge instead: keep already-loaded older
                        // history, take the fresh window for the overlap.
                        if !chat!(this).messages.is_empty() {
                            if let Some(first_id) =
                                fresh.first().and_then(|m| m.id.parse::<i64>().ok())
                            {
                                let (pending, older): (Vec<MessageVm>, Vec<MessageVm>) =
                                    std::mem::take(&mut chat!(this).messages).into_iter().partition(|m| m.pending);
                                let mut merged: Vec<MessageVm> = older
                                    .into_iter()
                                    .filter(|m| {
                                        m.id.parse::<i64>().is_ok_and(|v| v < first_id)
                                    })
                                    .collect();
                                merged.extend(fresh);
                                // Ours still on their way stay at the end.
                                merged.extend(pending);
                                chat!(this).messages = merged;
                            } else if !fresh.is_empty() {
                                chat!(this).messages = fresh;
                            }
                        } else {
                            chat!(this).messages = fresh;
                        }
                        this.settle_pending_messages();
                        this.sync_sidebar_row_from_transcript();
                        this.learn_names_from_messages();
                        this.persist_messages();
                        this.fetch_emoji_anims(cx);
                        // Fetch avatars for message senders we don't have yet.
                        let sender_ids: Vec<String> = chat!(this)
                            .messages
                            .iter()
                            .filter_map(|m| m.sender_id.clone())
                            .chain(
                                chat!(this).messages
                                    .iter()
                                    .filter_map(|m| m.forwarded.as_ref().map(|f| f.sender_id.clone())),
                            )
                            .collect();
                        this.fetch_avatars_for(sender_ids.clone(), cx);
                        // Resolve forwarder names too.
                        let missing: Vec<String> = sender_ids
                            .into_iter()
                            .filter(|id| !this.names.contains_key(id))
                            .filter(|id| this.names_attempted.insert(id.clone()))
                            .collect();
                        if !missing.is_empty() {
                            let client = this.client.clone();
                            let mris: Vec<String> =
                                missing.iter().map(|id| format!("8:orgid:{id}")).collect();
                            let pane = this.pane;
                            this.spawn_api(
                                cx,
                                async move { client.fetch_profiles(&mris).await },
                                move |this, result, cx| {
                                    this.enter(pane);
                                    if let Ok(map) = result {
                                        for (mri, name) in map {
                                            if let Some(id) = mri.strip_prefix("8:orgid:") {
                                                this.names.insert(id.to_string(), name);
                                            }
                                        }
                                        cx.notify();
                                    }
                                },
                            );
                        }
                        let image_ids: Vec<String> =
                            chat!(this).messages
                                .iter()
                                .flat_map(|m| m.images.iter().map(|i| i.id.clone()))
                                .collect();
                        this.fetch_message_images(image_ids, cx);
                        this.fetch_recording_thumbs(cx);
                        let new_last = chat!(this).messages.last().map(|m| m.time.clone());
                        let changed = new_last != chat!(this).last_message_id;
                        chat!(this).last_message_id = new_last;
                        // Read receipts: on open, when something arrived, else
                        // once a minute (the web client fetches them on open
                        // and gets the rest pushed).
                        let receipts_due = chat!(this).read_receipts_at.is_none_or(|t| t.elapsed() > Duration::from_secs(60));
                        if !silent || changed || receipts_due {
                            chat!(this).read_receipts_at = Some(std::time::Instant::now());
                            this.load_read_receipts(cx);
                        }
                        // A restored chat's first load counts as an open,
                        // read_sent being empty until the first send.
                        if !silent || changed || chat!(this).read_sent.is_none() {
                            this.mark_open_conversation_read(cx);
                        }
                        // New messages: the list follows its tail on its own
                        // while the user is at the bottom, and never yanks a
                        // user out of history who scrolled up.
                        let near_bottom = chat!(this).transcript_list.is_following_tail();
                        reflow_log(&format!(
                            "messages refreshed silent={silent} changed={changed} near_bottom={near_bottom} count={}",
                            chat!(this).messages.len()
                        ));
                        if !silent {
                            chat!(this).loading_messages_since = None;
                        }
                        reflow_log(&format!("page handled in {:.1} ms", handled_at.elapsed().as_secs_f32() * 1000.));
                    }
                    Err(e) => {
                        let text = format!("{e:#}");
                        log::warn!("messages of {conv_for_check} not loaded: {text}");
                        // A meeting of another organization drops us from its
                        // roster when it ends, and its messages with it; what
                        // was read while we were in it is shown from the cache.
                        let gone = text.contains("AclCheckFailed");
                        // A chat with someone that nobody has written in
                        // yet is not there to be read (404, the service
                        // finding no such thread): an empty chat, which
                        // the first message makes.
                        let unmade = conv_for_check.ends_with("@unq.gbl.spaces") && text.contains("LocationLookupFailed");
                        if unmade {
                            chat!(this).loading_messages_since = None;
                        } else if !silent {
                            chat!(this).loading_messages_since = None;
                            this.status = Some(if gone {
                                "This chat is no longer available to you: the meeting was another organization's and has ended. Messages from while you were in it are shown.".into()
                            } else {
                                format!("Failed to load messages: {e}")
                            });
                        }
                        // Opening the chat still reads it: the read horizon
                        // takes the listed last message, and the service
                        // accepts it for a chat it no longer lets us read.
                        if !silent || chat!(this).read_sent.is_none() {
                            this.mark_open_conversation_read(cx);
                        }
                    }
                }
                cx.notify();
            },
        );
    }

    /// Whether `conv` was marked read from here up to `last_id` (its last
    /// message, as a delta names it) or beyond.
    fn marked_read_through(&self, conv: &str, last_id: Option<&str>) -> bool {
        let Some(marked) = self.read_marked.get(conv) else { return false };
        last_id.and_then(|id| id.parse::<i64>().ok()).is_none_or(|last| last <= *marked)
    }

    /// Apply a delta `/updates` response: update the chats it names in place
    /// (title, preview, time, unread), keeping a preview the delta doesn't
    /// carry; chats we don't know yet go to the top of Recent until the next
    /// cold boot places them in their folder.
    pub(super) fn merge_sidebar_delta(&mut self, updates: UpdatesResponse, cx: &mut Context<Self>) {
        self.learn_names_from_updates(&updates);
        let my_mri = format!("8:orgid:{}", self.my_id);
        for c in &updates.chats {
            let mut fresh = build_chat_vm(&my_mri, &self.my_name, c, &self.names);
            // A delta made before our read mark reached the service says
            // unread of a chat read here (two messages seconds apart, on
            // 2026-09-29: the second's mark cleared the badge, then the
            // delta for it put the badge back). What we marked read stays read.
            if fresh.unread && self.marked_read_through(&c.id, fresh.last_id.as_deref()) {
                fresh.unread = false;
            }
            let was_unread = self.find_chat(&c.id).is_some_and(|c| c.unread);
            merge_chat_delta(&mut self.folders, &mut self.recent, fresh, !c.listed());
            // Read elsewhere between polls: its notification goes with the badge.
            if was_unread && c.is_read {
                cx.dismiss_system_notification(&c.id);
            }
        }
        // Channels the delta names (under their team, or on their own for
        // private and shared ones): their read state and last post.
        let fresh_channels = updates.teams.iter().flat_map(|t| t.channels.iter().chain(t.available_channels.iter())).chain(updates.channels.iter());
        for fresh in fresh_channels {
            let last_id = fresh.last_message.as_ref().and_then(|m| m.id.clone());
            let read_here = self.marked_read_through(&fresh.id, last_id.as_deref());
            for c in self.teams.iter_mut().flat_map(|t| t.channels.iter_mut()).filter(|c| c.id == fresh.id) {
                c.unread = !fresh.is_message_read && !read_here;
                c.muted = fresh.is_muted;
                if let Some(m) = &fresh.last_message {
                    if m.id.is_some() {
                        c.last_id = m.id.clone();
                        c.last_time = m.compose_time.clone().or_else(|| c.last_time.clone());
                    }
                }
            }
        }
        if let Some(sel) = chat!(self).selected.clone() {
            if let Some(c) = self.find_chat(&sel) {
                chat!(self).selected_title = c.title.clone();
            }
        }
    }

    /// Some chats come back from /updates without a hydrated lastMessage (the
    /// "48:notes" self-chat, notably), and a chat whose last message was
    /// deleted comes with nothing to show; either leaves an empty preview
    /// line. Fetch their newest messages directly and fill the preview from
    /// the newest one still there, once per last message.
    pub(super) fn backfill_previews(&mut self, cx: &mut Context<Self>) {
        let ids: Vec<(String, Option<String>)> = self
            .folders
            .iter()
            .flat_map(|f| f.chats.iter())
            .chain(self.recent.iter())
            .filter(|c| c.preview.is_empty())
            .filter(|c| self.preview_backfilled.get(&c.id) != Some(&c.last_id))
            .map(|c| (c.id.clone(), c.last_id.clone()))
            .collect();
        for (chat_id, last_id) in ids {
            self.preview_backfilled.insert(chat_id.clone(), last_id);
            let client = self.client.clone();
            let my_id = self.my_id.clone();
            let fetch_id = chat_id.clone();
            let pane = self.pane;
            self.spawn_api(
                cx,
                async move { client.get_messages(&fetch_id, 50).await },
                move |this, result, cx| {
                    this.enter(pane);
                    let Ok(msgs) = result else { return };
                    let vms = build_message_list(&my_id, msgs);
                    // A call running in it, by its newest messages: for
                    // its row in the list.
                    if super::calls::live_call(vms.iter().filter_map(|m| m.call_event.as_ref().map(|e| (m.id.as_str(), e)))).is_some() {
                        this.live_chats.insert(chat_id.clone());
                    } else {
                        this.live_chats.remove(&chat_id);
                    }
                    // These chats never get a hydrated lastMessage from the
                    // sidebar API, so the prefetcher can't see them go stale —
                    // warm their message cache here instead (we fetched anyway).
                    if chat!(this).selected.as_deref() != Some(chat_id.as_str()) {
                        store::save(&format!("msg-{}.json", store::conv_key(&chat_id)), &vms);
                        if let Some(last) = vms.last() {
                            this.cache_last_time.insert(chat_id.clone(), last.time.clone());
                        }
                        reflow_log(&format!("backfill warmed cache for {chat_id}"));
                    }
                    // The newest message still there (a deleted one is gone
                    // from the list), skipping call events as the row does.
                    let Some(last) = vms.into_iter().rev().find(|m| m.call_event.is_none() && m.member_event.is_none()) else {
                        return;
                    };
                    let p = Self::preview_of_message(&last);
                    for c in this.folders.iter_mut().flat_map(|f| f.chats.iter_mut()).chain(this.recent.iter_mut()) {
                        if c.id == chat_id {
                            c.preview = p.text.clone();
                            c.preview_icon = p.icon;
                            if !last.iso.is_empty() {
                                c.last_time = Some(last.iso.clone());
                            }
                        }
                    }
                    this.persist_sidebar();
                    cx.notify();
                },
            );
        }
    }

    /// Fetch the other members' read positions for the open conversation and
    /// record the newest message any of them has read (for "Seen" indicators).
    pub(super) fn load_read_receipts(&mut self, cx: &mut Context<Self>) {
        let Some(conv_id) = chat!(self).selected.clone().filter(|c| super::members::draft_members(c).is_none()) else {
            return;
        };
        let conv_for_check = conv_id.clone();
        let my_mri = format!("8:orgid:{}", self.my_id);
        let client = self.client.clone();
        let pane = self.pane;
        self.spawn_api(
            cx,
            async move { client.get_consumption_horizons(&conv_id).await },
            move |this, result, cx| {
                this.enter(pane);
                if chat!(this).selected.as_deref() != Some(conv_for_check.as_str()) {
                    return;
                }
                if let Ok(horizons) = result {
                    let mut members_changed = false;
                    for (mri, ms) in &horizons {
                        if *mri == my_mri {
                            continue;
                        }
                        let id = mri.strip_prefix("8:orgid:").unwrap_or(mri).to_string();
                        let entry = chat!(this).read_by_member.entry(id).or_insert(0);
                        if *ms > *entry {
                            *entry = *ms;
                            members_changed = true;
                        }
                    }
                    if members_changed {
                        cx.notify();
                    }
                    let fresh = horizons
                        .into_iter()
                        .filter(|(mri, _)| *mri != my_mri)
                        .map(|(_, ms)| ms)
                        .max();
                    // Read positions only move forward; never regress a
                    // cached "Seen" to nothing on a thin response.
                    let merged = match (chat!(this).read_until, fresh) {
                        (Some(a), Some(b)) => Some(a.max(b)),
                        (a, b) => a.or(b),
                    };
                    if merged != chat!(this).read_until {
                        chat!(this).read_until = merged;
                        if let Some(v) = merged {
                            this.read_until_by_conv.insert(conv_for_check.clone(), v);
                            store::save("read-horizons.json", &this.read_until_by_conv);
                        }
                        cx.notify();
                    }
                }
            },
        );
    }

    /// Send our consumption horizon for the open conversation (its newest
    /// message), once per new message; the web client does this whenever a
    /// chat is open and new messages show.
    pub(super) fn mark_open_conversation_read(&mut self, cx: &mut Context<Self>) {
        if chat!(self).selected.as_deref().is_some_and(|c| super::members::draft_members(c).is_some()) {
            return;
        }
        let Some(conv_id) = chat!(self).selected.clone() else { return };
        // The chat's true last message can be newer than the newest rendered
        // one (recording cards and other system messages aren't rendered):
        // read up to whichever is newest, or the chat comes back unread on
        // the next cold boot.
        let rendered = chat!(self).messages.last().and_then(|m| m.id.parse::<i64>().ok());
        let listed = self.find_chat(&conv_id).and_then(|c| c.last_id.as_deref()?.parse::<i64>().ok());
        let Some(id) = rendered.max(listed) else { return };
        // What is read here is read in the activity feed too: a mention, a
        // reply or a reaction on a message up to this one, in this chat (or
        // in this thread, for a reply in a channel), leaves the sidebar's
        // stack and the badge as the message comes into view, rather than
        // waiting for the feed to be opened.
        self.activity_read_in(&conv_id, id, cx);
        if !self.prefs.read_receipts {
            return;
        }
        let key = (conv_id.clone(), id.to_string());
        if chat!(self).read_sent.as_ref() == Some(&key) {
            return;
        }
        chat!(self).read_sent = Some(key);
        let marked = self.read_marked.entry(conv_id.clone()).or_default();
        *marked = (*marked).max(id);
        let client = self.client.clone();
        self.spawn_api(
            cx,
            async move { client.set_consumption_horizon(&conv_id, id).await },
            |_, result, _| {
                if let Err(e) = result {
                    log::warn!("read receipt not sent: {e:#}");
                }
            },
        );
    }

    /// A sidebar preview for a transcript message. The transcript strips a
    /// message's pictures out of its HTML, so an image-only message has no
    /// text left for the preview to see; put the pictures back into the
    /// reckoning.
    pub(super) fn preview_of_message(msg: &MessageVm) -> Preview {
        if html_to_text(&msg.html).trim().is_empty() && msg.images.is_empty() {
            if let Some(file) = msg.files.first() {
                let prefix = if msg.from_me { "You: " } else { "" };
                return Preview { icon: Some(crate::util::PreviewIcon::File), text: format!("{prefix}{}", file.name) };
            }
        }
        if html_to_text(&msg.html).trim().is_empty() && !msg.images.is_empty() {
            let placeholders: String = msg.images.iter().map(|_| "<img>").collect();
            return Preview::line(&placeholders, msg.from_me);
        }
        Preview::line(&msg.html, msg.from_me)
    }

    /// The open conversation's sidebar row follows the transcript's newest
    /// settled message when that is newer than what the row shows. The
    /// notes chat never gets a hydrated last message from the service, and
    /// a delta can lag a send; the transcript is the truth once loaded.
    pub(super) fn sync_sidebar_row_from_transcript(&mut self) {
        let Some(conv_id) = chat!(self).selected.clone() else { return };
        let Some(newest) = chat!(self).messages.iter().rev().find(|m| !m.pending && m.call_event.is_none() && m.member_event.is_none()) else { return };
        let newest_ms = newest.id.parse::<i64>().unwrap_or(0);
        let preview = Self::preview_of_message(newest);
        let (id, iso) = (newest.id.clone(), newest.iso.clone());
        let mut changed = false;
        for c in self
            .folders
            .iter_mut()
            .flat_map(|f| f.chats.iter_mut())
            .chain(self.recent.iter_mut())
            .chain(self.teams.iter_mut().flat_map(|t| t.channels.iter_mut()))
            .filter(|c| c.id == conv_id)
        {
            let row_ms = c.last_id.as_deref().and_then(|l| l.parse::<i64>().ok()).unwrap_or(0);
            if newest_ms > row_ms {
                c.preview = preview.text.clone();
                c.preview_icon = preview.icon;
                c.last_id = Some(id.clone());
                if !iso.is_empty() {
                    c.last_time = Some(iso.clone());
                }
                changed = true;
            }
        }
        if changed {
            self.recent.sort_by(|a, b| b.last_time.cmp(&a.last_time));
            self.persist_sidebar();
        }
    }
}

/// How old a message a poll turns up may be and still be announced: past
/// this it was seen elsewhere long since.
const MISSED_WINDOW_MS: i64 = 10 * 60 * 1000;

/// The chats whose last message is newer than the newest known for them,
/// from someone else and within the window, as the push each would have
/// been. A chat with no record yet is only being learned.
fn newly_arrived(
    seen: &HashMap<String, i64>,
    chats: &[crate::api::models::Chat],
    my_mri: &str,
    now_ms: i64,
) -> Vec<(String, crate::realtime::PushMessage)> {
    chats
        .iter()
        .filter_map(|c| {
            let last = c.last_message.as_ref()?;
            let id: i64 = last.id.as_deref()?.parse().ok()?;
            let known = *seen.get(&c.id)?;
            if id <= known || now_ms - id > MISSED_WINDOW_MS {
                return None;
            }
            // The sender's MRI, from the contacts URL a chat's last message
            // names; without one the message can't be told from our own.
            let from = last.from.as_deref().filter(|f| !f.is_empty())?;
            let sender_mri = from.rsplit('/').next().unwrap_or(from).to_string();
            if sender_mri == my_mri {
                return None;
            }
            Some((
                c.id.clone(),
                crate::realtime::PushMessage {
                    id: id.to_string(),
                    sender_name: last.im_display_name.clone().unwrap_or_default(),
                    sender_mri,
                    content: last.content.clone().unwrap_or_default(),
                    message_type: last.message_type.clone().unwrap_or_else(|| "Text".into()),
                    mentions: crate::realtime::mentioned_mris(last.properties.as_ref()),
                    reply_to: last.parent_message_id.clone().filter(|p| *p != id.to_string()),
                },
            ))
        })
        .collect()
}

#[cfg(test)]
mod missed_tests {
    use super::*;

    fn chat(id: &str, msg_id: i64, from: &str) -> crate::api::models::Chat {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "lastMessage": {"id": msg_id.to_string(), "content": "hi", "imDisplayName": "Julian", "from": from, "messageType": "Text"}
        }))
        .expect("a chat")
    }

    #[test]
    fn a_poll_announces_only_what_is_newer_recent_and_from_someone_else() {
        let now = 1_000_000_000_000i64;
        let mut seen = HashMap::new();
        seen.insert("19:a".to_string(), now - 60_000);
        seen.insert("19:b".to_string(), now - 60_000);
        seen.insert("19:c".to_string(), now - 60_000);
        let chats = vec![
            chat("19:a", now - 30_000, "https://x/users/ME/contacts/8:orgid:julian"),
            chat("19:b", now - 90_000, "https://x/users/ME/contacts/8:orgid:julian"),
            chat("19:c", now - 30_000, "8:orgid:me"),
            chat("19:new", now - 30_000, "8:orgid:julian"),
            chat("19:old", now - 30 * 60_000, "8:orgid:julian"),
        ];
        seen.insert("19:old".to_string(), now - 60 * 60_000);
        let got = newly_arrived(&seen, &chats, "8:orgid:me", now);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, "19:a");
        assert_eq!(got[0].1.sender_mri, "8:orgid:julian");
    }
}
