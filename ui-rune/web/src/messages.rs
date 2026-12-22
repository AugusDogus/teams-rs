//! Session-local deliveries through the same history and sidebar as typed messages.
use crate::{Cache, History, Pane, Teams};
use teams_core::api::models::{ForwardContext, Gif};
use teams_model::{MessageVm, activity::FollowedThread};

pub(super) fn sample_thread(channel: &str, name: &str, post: &MessageVm, latest: &MessageVm) -> FollowedThread {
    FollowedThread {
        feed_id: format!("fx-follow-{channel}-{}", post.id), channel_id: channel.into(), channel_name: name.into(),
        root_id: post.id.clone(), title: post.subject.clone().unwrap_or_else(|| teams_core::util::html_to_text(&post.html)),
        latest_ms: chrono::DateTime::parse_from_rfc3339(&latest.iso).map_or(0, |t| t.timestamp_millis()),
        latest_id: latest.id.parse().unwrap_or_default(),
        latest_time: latest.time.clone(), actor: latest.sender.clone(), preview: teams_core::util::html_to_text(&latest.html),
        unread: false,
    }
}

impl Teams {
    pub(super) fn sample_target(&self, conversation: &str, id: &str) -> String {
        if teams_model::send::draft_members(conversation).is_some() {
            format!("19:fx-group-{id}@thread.v2")
        } else {
            conversation.into()
        }
    }

    fn sample_message(&self, html: &str) -> MessageVm {
        let now = chrono::Utc::now();
        let me = &self.m.read().me;
        let mut row = teams_model::send::pending_message(&now.timestamp_millis().to_string(), (&me.id, &me.name), now, html, &[], &[]);
        row.pending = false;
        row
    }

    pub(crate) fn send_sample_gif(&mut self, pane: Pane, conv: &str, gif: &Gif) {
        let html = format!(r#"<img src="{}" width="{}" height="{}" alt="{}">"#, gif.url, gif.width, gif.height, gif.title);
        let row = self.sample_message(&html);
        if let Err(reason) = self.deliver_sample(Some(pane), conv, row) {
            self.notify(reason);
        }
    }

    pub(crate) fn forward_sample(&mut self, source: &str, original: &MessageVm, note: &str, target: &str) -> Result<(), String> {
        let html = format!(r#"{note}<blockquote itemtype="http://schema.skype.com/Forward">{}</blockquote>"#, original.html);
        let mut row = self.sample_message(&html);
        row.forwarded = Some(ForwardContext {
            sender_id: original.sender_id.clone().unwrap_or_default(), time: Some(original.iso.clone()),
            thread_id: Some(source.into()), message_id: Some(original.id.clone()),
        });
        row.images.clone_from(&original.images);
        row.files.clone_from(&original.files);
        row.recording.clone_from(&original.recording);
        let pane = Pane::ALL.into_iter().find(|&p| self.m.read().open_id(p) == Some(target));
        self.deliver_sample(pane, target, row)
    }

    fn deliver_sample(&mut self, pane: Option<Pane>, conv: &str, mut row: MessageVm) -> Result<(), String> {
        let id = row.id.clone();
        let target = self.sample_target(conv, &id);
        if teams_model::is_channel(conv) {
            row.thread_root = Some(id.clone());
        }
        if let Some(pane) = pane {
            {
                let mut m = self.m.write();
                let Some(History::Known(rows)) = m.conv_mut(pane).map(|c| &mut c.history) else {
                    return Err("Reopen the conversation and try again.".into());
                };
                rows.push(row);
                m.panes[pane.ix()].rev += 1;
            }
            if target != conv {
                self.draft_became(conv, &target);
            }
            self.persist_sample(pane, &id);
            self.refresh_chat_preview(pane, &target);
        } else {
            let preview = crate::sync::preview_of_message(&row);
            let time = row.iso.clone();
            let mut rows = self.svc.cache.load::<Vec<MessageVm>>(&Cache::messages_file(conv)).unwrap_or_default();
            rows.push(row);
            self.svc.cache.save(&Cache::messages_file(&target), &rows).map_err(|e| format!("Could not save the forward in this tab: {e}"))?;
            if target != conv {
                self.draft_became(conv, &target);
            }
            let mut m = self.m.write();
            m.sync.take_previous_direct(conv);
            for chat in m.sidebar.rows_of_mut(&target) {
                chat.preview.clone_from(&preview.text);
                chat.preview_icon = preview.icon;
                chat.last_time = Some(time.clone());
                chat.last_id = Some(id.clone());
            }
            m.sidebar.recent.sort_by(|a, b| b.last_time.cmp(&a.last_time));
            drop(m);
            self.refresh_sidebar();
        }
        Ok(())
    }

    pub(crate) fn follow_sample_thread(&mut self, channel: &str, root: &str, following: bool) {
        let mut m = self.m.write();
        m.activity.followed.retain(|f| f.channel_id != channel || f.root_id != root);
        if following && let Some(chat) = &m.panes[Pane::Main.ix()].conv
            && let Some(post) = chat.messages().iter().find(|row| row.id == root)
        {
            let latest = chat.threads.get(root).and_then(|rows| rows.last()).unwrap_or(post);
            let thread = sample_thread(channel, &chat.title, post, latest);
            m.follows.entry(root.to_owned()).or_default().read_until = thread.latest_id;
            m.activity.followed.insert(0, thread);
        }
        drop(m);
        self.refresh_sidebar();
    }
}
