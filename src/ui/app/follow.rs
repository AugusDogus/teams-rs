//! Followed channel threads: following and unfollowing, reading, the
//! Activity view's list of followed threads with replies we haven't seen
//! (as the official client's Followed threads quick view), and the ones
//! still going, which the sidebar lists under their channels.

use std::time::{Duration, Instant};

use super::*;

/// The Followed threads list is asked for again after this long, when
/// the Activity view opens.
pub(super) const REFRESH_EVERY: Duration = Duration::from_secs(5 * 60);

/// A followed thread is listed under its channel for this long after its
/// last reply, and for as long as it holds a reply unread.
const ACTIVE_FOR_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// No more of one channel's threads than this are listed.
const ACTIVE_MAX: usize = 5;

/// The most of a post's words a thread is named by.
const TITLE_MAX: usize = 120;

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
    /// What the thread is named by: its post's subject, or its first words.
    pub(super) title: String,
    /// The newest reply's id and time (ISO-8601, and epoch ms).
    pub(super) latest_id: i64,
    pub(super) latest_time: String,
    pub(super) latest_ms: i64,
    /// Who replied last, and the reply's text.
    pub(super) actor: String,
    pub(super) preview: String,
    pub(super) unread: bool,
}

/// The threads of `channel` that are still going, the one replied to
/// last first: those with a reply in the last week or one unread.
pub(super) fn active_threads<'a>(followed: &'a [FollowedThread], channel: &str, now_ms: i64) -> Vec<&'a FollowedThread> {
    let mut active: Vec<&FollowedThread> = followed
        .iter()
        .filter(|f| f.channel_id == channel && !f.root_id.is_empty() && (f.unread || now_ms - f.latest_ms <= ACTIVE_FOR_MS))
        .collect();
    active.sort_by_key(|f| std::cmp::Reverse(f.latest_ms));
    active.truncate(ACTIVE_MAX);
    active
}

impl AppRoot {
    /// `rows` with each channel's threads that are still going under it.
    pub(super) fn with_active_threads(&self, rows: Vec<SideRow>) -> Vec<SideRow> {
        if self.followed_threads.is_empty() {
            return rows;
        }
        let now_ms = chrono::Utc::now().timestamp_millis();
        let main = self.chat_at(Pane::Main);
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let channel = match &row {
                SideRow::Channel(c) => Some((c.id.clone(), c.title.clone())),
                _ => None,
            };
            out.push(row);
            let Some((channel, channel_title)) = channel else { continue };
            let active = active_threads(&self.followed_threads, &channel, now_ms);
            let count = active.len();
            let here = main.selected.as_deref() == Some(channel.as_str());
            out.extend(active.into_iter().enumerate().map(|(ix, f)| {
                SideRow::Thread(ThreadRowVm {
                    channel_id: channel.clone(),
                    channel_title: channel_title.clone(),
                    root_id: f.root_id.clone(),
                    title: f.title.clone(),
                    actor: f.actor.clone(),
                    latest_time: f.latest_time.clone(),
                    unread: f.unread,
                    open: here && main.open_thread.as_deref() == Some(f.root_id.as_str()),
                    last: ix + 1 == count,
                })
            }));
        }
        out
    }

    /// A followed thread opened from a list of them: its channel at the
    /// post, the thread beside it, and its replies read.
    pub(in crate::ui) fn open_followed_thread(&mut self, channel: &str, root: &str, cx: &mut Context<Self>) {
        self.enter(Pane::Main);
        let title = self
            .find_chat(channel)
            .map(|c| c.title.clone())
            .or_else(|| self.followed_threads.iter().find(|f| f.root_id == root).map(|f| f.channel_name.clone()))
            .unwrap_or_default();
        self.mark_followed_read(root, cx);
        self.jump_to_message(channel.to_string(), Some(root.to_string()), title, cx);
        self.set_open_thread(Some(root.to_string()), cx);
    }

    /// Whether we follow the thread on `root`: by its follow state where
    /// we have one (set here, or come with its channel's posts), or by
    /// its being in the stream of followed threads, which says so of a
    /// thread whose post came without a state.
    pub(super) fn following_thread(&self, root_id: &str) -> bool {
        self.thread_follow.get(root_id).is_some_and(|f| f.following()) || self.followed_threads.iter().any(|f| f.root_id == root_id)
    }

    pub(super) fn toggle_thread_follow(&mut self, root_id: &str, cx: &mut Context<Self>) {
        let Some(channel) = chat!(self).selected.clone() else { return };
        let following = self.following_thread(root_id);
        let entry = self.thread_follow.entry(root_id.to_string()).or_default();
        entry.state = if following { "none".into() } else { "explicitFollow".into() };
        // (No longer followed: off the lists of followed threads.)
        if following {
            self.followed_threads.retain(|f| f.root_id != root_id);
        }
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
        // (Its row in the stream of followed threads too, which the lists
        // of them go by.)
        self.mark_followed_read(root_id, cx);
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
        let client = self.client.clone();
        let root = root_id.to_string();
        self.spawn_api(cx, async move { client.mark_thread_read(&channel, &root, latest).await }, |_, result, _| {
            if let Err(e) = result {
                log::debug!("thread read mark: {e:#}");
            }
        });
    }

    /// Read the followed-threads stream unless it was read within `fresh`.
    pub(super) fn refresh_followed_threads(&mut self, fresh: Duration, cx: &mut Context<Self>) {
        if self.followed_fetched_at.is_some_and(|at| at.elapsed() < fresh) {
            return;
        }
        self.load_followed_threads(cx);
    }

    /// Read the followed-threads stream: one request, which the official
    /// client makes beside the activity feed's as it starts. Here it is
    /// made then, and again when a push says the stream has changed.
    pub(super) fn load_followed_threads(&mut self, cx: &mut Context<Self>) {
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
                            title: thread_title(a.parent.as_deref().unwrap_or(&a.preview)),
                            latest_id: a.message_id.as_deref().and_then(|m| m.parse().ok()).unwrap_or(0),
                            latest_time: a.when.clone(),
                            latest_ms: a.when_ms,
                            actor: a.actor.clone(),
                            preview: a.preview.clone(),
                            unread: !a.read,
                        }
                    })
                    .collect();
                // Dev hook: `TEAMS_DEBUG_UNREAD_THREADS=<n>` takes the n
                // replied to last as unread in a test copy, so the unread
                // look can be seen.
                if !crate::store::persists() {
                    let unread: usize = std::env::var("TEAMS_DEBUG_UNREAD_THREADS").ok().and_then(|n| n.parse().ok()).unwrap_or(0);
                    this.followed_threads.iter_mut().take(unread).for_each(|f| f.unread = true);
                }
                // The thread open beside its channel is read as its
                // replies land.
                let open = this.chat_at(Pane::Main).open_thread.clone().filter(|_| this.view == AppView::Chat && this.any_window_active());
                if let Some(root) = open {
                    this.mark_followed_read(&root, cx);
                }
                cx.notify();
            }
            Err(e) => log::warn!("followed threads: {e:#}"),
        });
    }

    /// A followed thread was opened: its stream row is read, as the
    /// official client marks it.
    fn mark_followed_read(&mut self, root_id: &str, cx: &mut Context<Self>) {
        let Some(f) = self.followed_threads.iter_mut().find(|f| f.root_id == root_id) else { return };
        if !f.unread {
            return;
        }
        f.unread = false;
        let client = self.client.clone();
        let id = f.feed_id.clone();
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
            let (channel, root) = (f.channel_id.clone(), f.root_id.clone());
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
                    .on_click(cx.listener(move |this, _, _, cx| this.open_followed_thread(&channel, &root, cx))),
            );
        }
        Some(section.into_any_element())
    }
}

/// What a thread is named by, from its post's subject or words: one line,
/// no longer than a row's tooltip can show.
fn thread_title(words: &str) -> String {
    let line = words.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(TITLE_MAX) {
        Some((cut, _)) => format!("{}…", line[..cut].trim_end()),
        None => line,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn thread(channel: &str, root: &str, days_ago: i64, unread: bool) -> FollowedThread {
        FollowedThread {
            feed_id: format!("feed-{root}"),
            channel_id: channel.into(),
            channel_name: "General".into(),
            root_id: root.into(),
            title: "A post".into(),
            latest_id: 0,
            latest_time: String::new(),
            latest_ms: NOW - days_ago * DAY,
            actor: "Someone".into(),
            preview: String::new(),
            unread,
        }
    }

    const DAY: i64 = 24 * 60 * 60 * 1000;
    const NOW: i64 = 400 * DAY;

    #[test]
    fn a_channel_lists_its_threads_replied_to_this_week_or_unread_newest_first() {
        let followed = vec![
            thread("a", "old", 30, false),
            thread("a", "old-unread", 30, true),
            thread("a", "week", 6, false),
            thread("a", "today", 0, false),
            thread("b", "elsewhere", 0, true),
        ];
        let roots = |channel: &str| active_threads(&followed, channel, NOW).into_iter().map(|f| f.root_id.as_str()).collect::<Vec<_>>();
        assert_eq!(roots("a"), ["today", "week", "old-unread"]);
        assert_eq!(roots("b"), ["elsewhere"]);
        assert!(roots("c").is_empty());

        let many: Vec<FollowedThread> = (0..9).map(|n| thread("a", &n.to_string(), n % 7, false)).collect();
        assert_eq!(active_threads(&many, "a", NOW).len(), ACTIVE_MAX);
    }

    #[test]
    fn a_thread_is_named_by_one_line_of_its_post() {
        assert_eq!(thread_title("  Deploy\r\n notes \n today "), "Deploy notes today");
        let long = "word ".repeat(60);
        let title = thread_title(&long);
        assert_eq!(title.chars().count(), TITLE_MAX);
        assert!(title.ends_with("word…"));
    }
}
