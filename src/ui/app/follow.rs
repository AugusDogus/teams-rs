//! Followed channel threads: following and unfollowing, reading, and the
//! Activity view's list of followed threads with replies we haven't seen,
//! as the official client's Followed threads quick view.

use std::time::{Duration, Instant};

use super::*;

/// The Followed threads list is asked for again after this long.
const REFRESH_EVERY: Duration = Duration::from_secs(5 * 60);

/// The stream of threads we follow, one row per thread, each with the
/// service's read mark: what the official client's Followed threads view
/// reads.
pub(super) const THREADS_CONV: &str = "48:threads";

/// A thread we follow, as the list shows it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct FollowedThread {
    /// The stream row's id, whose read mark is the thread's.
    pub(super) feed_id: String,
    pub(super) channel_id: String,
    pub(super) channel_name: String,
    pub(super) root_id: String,
    /// The newest reply's id and time.
    pub(super) latest_id: i64,
    pub(super) latest_time: String,
    /// Who replied last, and the reply's text.
    pub(super) actor: String,
    pub(super) preview: String,
    pub(super) unread: bool,
}

impl AppRoot {
    pub(super) fn toggle_thread_follow(&mut self, root_id: &str, cx: &mut Context<Self>) {
        let Some(channel) = chat!(self).selected.clone() else { return };
        let following = self.thread_follow.get(root_id).is_some_and(|f| f.following());
        let entry = self.thread_follow.entry(root_id.to_string()).or_default();
        entry.state = if following { "none".into() } else { "explicitFollow".into() };
        let client = self.client.clone();
        let root = root_id.to_string();
        let pane = self.pane;
        self.spawn_api(cx, async move { client.set_thread_follow(&channel, &root, !following).await }, move |this, result, cx| {
            this.enter(pane);
            if let Err(e) = result {
                this.status = Some(format!("Couldn't change following: {e:#}"));
                cx.notify();
            }
        });
        cx.notify();
    }

    /// Opening a thread we follow marks its replies read, as the official
    /// client does.
    pub(super) fn mark_thread_read_if_followed(&mut self, root_id: &str, cx: &mut Context<Self>) {
        let Some(channel) = chat!(self).selected.clone() else { return };
        let latest = chat!(self)
            .channel_threads
            .get(root_id)
            .and_then(|replies| replies.iter().filter_map(|m| m.id.parse::<i64>().ok()).max())
            .unwrap_or(0);
        let Some(follow) = self.thread_follow.get_mut(root_id) else { return };
        if !follow.following() || latest == 0 || follow.read_until >= latest {
            return;
        }
        follow.read_until = latest;
        if let Some(f) = self.followed_threads.iter_mut().find(|f| f.root_id == root_id) {
            f.unread = false;
        }
        let client = self.client.clone();
        let root = root_id.to_string();
        self.spawn_api(cx, async move { client.mark_thread_read(&channel, &root, latest).await }, |_, result, _| {
            if let Err(e) = result {
                log::debug!("thread read mark: {e:#}");
            }
        });
    }

    /// Read the followed-threads stream, no more than every few minutes:
    /// one request, as the official client makes when the view opens.
    pub(super) fn refresh_followed_threads(&mut self, cx: &mut Context<Self>) {
        if self.followed_fetched_at.is_some_and(|at| at.elapsed() < REFRESH_EVERY) {
            return;
        }
        self.followed_fetched_at = Some(Instant::now());
        let client = self.client.clone();
        let pane = self.pane;
        self.spawn_api(cx, async move { client.get_messages(THREADS_CONV, 200).await }, move |this, result, cx| match this.entered(pane, result) {
            Ok(msgs) => {
                let rows = build_activity_list(msgs);
                this.followed_threads = rows
                    .into_iter()
                    .filter(|a| !a.thread_id.is_empty())
                    .map(|a| {
                        let channel_name = this
                            .find_chat(&a.thread_id)
                            .map(|c| c.title.clone())
                            .or_else(|| a.topic.clone())
                            .unwrap_or_else(|| "a channel".into());
                        FollowedThread {
                            feed_id: a.id.clone(),
                            channel_id: a.thread_id.clone(),
                            channel_name,
                            root_id: a.reply_chain_id.clone().or_else(|| a.message_id.clone()).unwrap_or_default(),
                            latest_id: a.message_id.as_deref().and_then(|m| m.parse().ok()).unwrap_or(0),
                            latest_time: a.when.clone(),
                            actor: a.actor.clone(),
                            preview: a.preview.clone(),
                            unread: !a.read,
                        }
                    })
                    .collect();
                cx.notify();
            }
            Err(e) => log::warn!("followed threads: {e:#}"),
        });
    }

    /// A followed thread was opened from the list: its stream row is read.
    fn mark_followed_read(&mut self, feed_id: &str, cx: &mut Context<Self>) {
        let Some(f) = self.followed_threads.iter_mut().find(|f| f.feed_id == feed_id) else { return };
        if !f.unread {
            return;
        }
        f.unread = false;
        let client = self.client.clone();
        let id = feed_id.to_string();
        self.spawn_api(cx, async move { client.set_message_property(THREADS_CONV, &id, "isread", serde_json::Value::from("true")).await }, |_, result, _| {
            if let Err(e) = result {
                log::debug!("followed thread read mark: {e:#}");
            }
        });
    }

    /// The followed threads with unread replies, above the feed.
    pub(super) fn render_followed_section(&self, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let unread: Vec<&FollowedThread> = self.followed_threads.iter().filter(|f| f.unread).collect();
        if unread.is_empty() {
            return None;
        }
        let hover_bg = t.overlay;
        let mut section = v_flex().px(px(8.)).pt(px(8.)).pb(px(4.)).border_b_1().border_color(t.border);
        section = section.child(div().px(px(10.)).pb(px(4.)).text_size(px(11.)).text_color(t.text_tertiary).child(format!("Followed threads · {}", unread.len())));
        for f in unread.into_iter().take(6) {
            let (channel, root, title, feed_id) = (f.channel_id.clone(), f.root_id.clone(), f.channel_name.clone(), f.feed_id.clone());
            section = section.child(
                h_flex()
                    .id(SharedString::from(format!("followed-{}", f.root_id)))
                    .px(px(10.))
                    .py(px(6.))
                    .gap(px(10.))
                    .items_center()
                    .rounded(px(8.))
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover_bg))
                    .child(div().size(px(8.)).flex_none().rounded_full().bg(t.accent))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(
                                h_flex()
                                    .gap(px(6.))
                                    .min_w_0()
                                    .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(f.actor.clone()))
                                    .child(div().min_w_0().truncate().text_size(px(13.)).text_color(t.text_secondary).child(format!("replied in {}", f.channel_name))),
                            )
                            .child(div().min_w_0().truncate().text_size(px(12.)).text_color(t.text_tertiary).child(f.preview.clone())),
                    )
                    .children(rel_time(&f.latest_time).map(|age| div().flex_none().text_size(px(11.)).text_color(t.text_ghost).child(age)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.enter(Pane::Main);
                        this.mark_followed_read(&feed_id, cx);
                        this.jump_to_message(channel.clone(), Some(root.clone()), title.clone(), cx);
                        this.set_open_thread(Some(root.clone()), cx);
                    })),
            );
        }
        Some(section.into_any_element())
    }
}
