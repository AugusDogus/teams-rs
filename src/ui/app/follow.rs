//! Followed channel threads: following and unfollowing, reading, and the
//! Activity view's list of followed threads with replies we haven't seen,
//! as the official client's Followed threads quick view.

use std::time::{Duration, Instant};

use super::*;

/// The Followed threads list is asked for again after this long.
const REFRESH_EVERY: Duration = Duration::from_secs(5 * 60);

/// A thread we follow, as the list shows it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct FollowedThread {
    pub(super) channel_id: String,
    pub(super) team_id: String,
    pub(super) channel_name: String,
    pub(super) root_id: String,
    /// The root's text, one line.
    pub(super) preview: String,
    pub(super) replies: usize,
    /// The newest reply's id and time.
    pub(super) latest_id: i64,
    pub(super) latest_time: String,
    pub(super) unread: bool,
}

impl AppRoot {
    pub(super) fn toggle_thread_follow(&mut self, root_id: &str, cx: &mut Context<Self>) {
        let Some(channel) = self.selected.clone() else { return };
        let following = self.thread_follow.get(root_id).is_some_and(|f| f.following());
        let entry = self.thread_follow.entry(root_id.to_string()).or_default();
        entry.state = if following { "none".into() } else { "explicitFollow".into() };
        let client = self.client.clone();
        let root = root_id.to_string();
        self.spawn_api(cx, async move { client.set_thread_follow(&channel, &root, !following).await }, |this, result, cx| {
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
        let Some(channel) = self.selected.clone() else { return };
        let latest = self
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

    /// Ask every channel for its threads and our follow state, no more than
    /// every few minutes: what the official client does when Followed
    /// threads opens.
    pub(super) fn refresh_followed_threads(&mut self, cx: &mut Context<Self>) {
        if self.followed_fetched_at.is_some_and(|at| at.elapsed() < REFRESH_EVERY) {
            return;
        }
        self.followed_fetched_at = Some(Instant::now());
        let channels: Vec<(String, String, String)> = self
            .teams
            .iter()
            .flat_map(|t| t.channels.iter().map(move |c| (c.id.clone(), t.id.clone(), c.title.clone())))
            .collect();
        let client = self.client.clone();
        self.spawn_api(
            cx,
            async move {
                let mut out: Vec<FollowedThread> = Vec::new();
                for (channel_id, team_id, channel_name) in channels {
                    let page = match client.followed_thread_page(&channel_id, &team_id).await {
                        Ok(p) => p,
                        Err(e) => {
                            log::debug!("followed threads in {channel_name}: {e:#}");
                            continue;
                        }
                    };
                    for post in page.posts {
                        let Some(rc) = post.rc_metadata_response.as_ref().and_then(|r| r.rc_metadata.as_ref()) else { continue };
                        if !rc.follow_state.ends_with("Follow") {
                            continue;
                        }
                        let replies: Vec<&Message> = post.replies.as_ref().map(|r| r.messages.iter().collect()).unwrap_or_default();
                        let latest = replies.iter().filter_map(|m| m.id.parse::<i64>().ok()).max().unwrap_or(0);
                        let latest_time = replies
                            .iter()
                            .max_by_key(|m| m.id.parse::<i64>().unwrap_or(0))
                            .and_then(|m| m.composetime.clone())
                            .or(post.latest_message_time.clone())
                            .unwrap_or_default();
                        let preview = post
                            .message
                            .as_ref()
                            .and_then(|m| m.content.as_deref())
                            .map(|c| crate::util::Preview::line(c, false).text)
                            .unwrap_or_default();
                        out.push(FollowedThread {
                            channel_id: channel_id.clone(),
                            team_id: team_id.clone(),
                            channel_name: channel_name.clone(),
                            root_id: post.id.clone(),
                            preview,
                            replies: replies.len(),
                            latest_id: latest,
                            latest_time,
                            unread: latest > rc.l2ch.unwrap_or(0),
                        });
                    }
                }
                out.sort_by(|a, b| b.latest_id.cmp(&a.latest_id));
                Ok(out)
            },
            |this, result, cx| match result {
                Ok(list) => {
                    this.followed_threads = list;
                    cx.notify();
                }
                Err(e) => log::warn!("followed threads: {e:#}"),
            },
        );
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
            let (channel, root, title) = (f.channel_id.clone(), f.root_id.clone(), f.channel_name.clone());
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
                                    .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(f.channel_name.clone()))
                                    .child(div().text_size(px(13.)).text_color(t.text_secondary).child(match f.replies {
                                        1 => "1 reply".to_string(),
                                        n => format!("{n} replies"),
                                    })),
                            )
                            .child(div().min_w_0().truncate().text_size(px(12.)).text_color(t.text_tertiary).child(f.preview.clone())),
                    )
                    .children(rel_time(&f.latest_time).map(|age| div().flex_none().text_size(px(11.)).text_color(t.text_ghost).child(age)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.jump_to_message(channel.clone(), Some(root.clone()), title.clone(), cx);
                        this.open_thread = Some(root.clone());
                    })),
            );
        }
        Some(section.into_any_element())
    }
}
