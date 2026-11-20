use super::*;

impl AppRoot {
    /// The team a channel belongs to, when the conversation is a channel.
    pub(super) fn channel_team(&self, conv_id: &str) -> Option<String> {
        self.teams
            .iter()
            .find(|t| t.channels.iter().any(|c| c.id == conv_id))
            .map(|t| t.id.clone())
    }

    /// Channels: load the whole threads view (every root with its replies).
    /// Replies move threads around, so each refresh rebuilds the list; the
    /// generic transcript sync turns that into a splice.
    pub(super) fn load_channel_posts(&mut self, conv_id: String, team_id: String, silent: bool, cx: &mut Context<Self>) {
        if !silent {
            Self::begin_loading(&mut chat!(self).loading_messages_since, cx);
            cx.notify();
        }
        let my_id = self.my_id.clone();
        let client = self.client.clone();
        let conv_for_check = conv_id.clone();
        let pane = self.pane;
        self.spawn_api(
            cx,
            async move { client.get_channel_posts(&conv_id, &team_id).await },
            move |this, result, cx| {
                this.enter(pane);
                if chat!(this).selected.as_deref() != Some(conv_for_check.as_str()) {
                    return;
                }
                match result {
                    Ok(page) => {
                        let (roots, threads, follows) = build_thread_view(&my_id, page.posts);
                        this.thread_follow.extend(follows);
                        let changed = !roots.iter().eq(chat!(this).messages.iter().filter(|m| !m.pending)) || threads != chat!(this).channel_threads;
                        if !silent {
                            chat!(this).loading_messages_since = None;
                        }
                        if changed || !silent {
                            let image_ids = roots
                                .iter()
                                .chain(threads.values().flatten())
                                .flat_map(|m| m.images.iter().map(|i| i.id.clone()))
                                .collect();
                            // Our posts still on their way stay at the end
                            // until this view carries them: it is asked for
                            // again and again while one is sent, and took
                            // the post just sent out of the channel.
                            let pending = std::mem::take(&mut chat!(this).messages).into_iter().filter(|m| m.pending);
                            let mut posts = roots;
                            posts.extend(pending);
                            chat!(this).messages = posts;
                            chat!(this).channel_threads = threads;
                            this.settle_pending_messages();
                            // A thread whose root this page does not carry
                            // closes, unless a jump is still paging back to
                            // that root (an older post, opened from the
                            // activity feed): it keeps its panel for when
                            // the root lands.
                            let sought = chat!(this).pending_jump.as_ref().map(|j| j.id.clone());
                            if chat!(this)
                                .open_thread
                                .as_ref()
                                .is_some_and(|root| sought.as_ref() != Some(root) && !chat!(this).messages.iter().any(|m| &m.id == root))
                            {
                                this.set_open_thread(None, cx);
                            }
                            let settled: Vec<&MessageVm> = chat!(this).messages.iter().filter(|m| !m.pending).collect();
                            store::save(&format!("msg-{}.json", store::conv_key(&conv_for_check)), &settled);
                            store::save(&format!("threads-{}.json", store::conv_key(&conv_for_check)), &chat!(this).channel_threads);
                            this.fetch_message_images(image_ids, cx);
                            this.fetch_recording_thumbs(cx);
                            this.fetch_emoji_anims(cx);
                            this.fetch_reaction_art(cx);
                            this.learn_names_from_messages();
                            if !silent {
                                chat!(this).transcript_reset = true;
                            }
                            chat!(this).last_message_id = chat!(this).messages.last().map(|m| m.time.clone());
                            this.mark_open_conversation_read(cx);
                        }
                        cx.notify();
                    }
                    Err(e) => {
                        if !silent {
                            chat!(this).loading_messages_since = None;
                        }
                        this.status = Some(format!("Couldn't load posts: {e}"));
                        cx.notify();
                    }
                }
            },
        );
    }

    /// The "N replies" pill under a channel root, opening its thread panel.
    pub(super) fn render_thread_pill(&self, msg: &MessageVm, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let root = msg.thread_root.as_deref()?;
        if root != msg.id {
            return None;
        }
        let replies = chat!(self).channel_threads.get(root);
        let count = replies.map(|r| r.len()).unwrap_or(0);
        let label = match count {
            0 => "Reply".to_string(),
            1 => "View 1 reply".to_string(),
            n => format!("View {n} replies"),
        };
        let last_time = replies.and_then(|r| r.last()).map(|m| m.time.clone());
        // Who has answered, the latest first, each once: up to three faces.
        let mut repliers: Vec<(String, String)> = Vec::new();
        for m in replies.into_iter().flatten().rev() {
            let who = if m.from_me { (self.my_name.clone(), self.my_id.clone()) } else { (m.sender.clone(), m.sender_id.clone().unwrap_or_else(|| m.sender.clone())) };
            if !repliers.contains(&who) {
                repliers.push(who);
            }
            if repliers.len() == 3 {
                break;
            }
        }
        let open = chat!(self).open_thread.as_deref() == Some(root);
        let id = msg.id.clone();
        let hover_bg = t.overlay;
        // A footer under the post rather than an outlined button: the way
        // into its discussion, the count first, when it was last answered
        // after it.
        let pill = h_flex()
            .id(SharedString::from(format!("th-{}", msg.id)))
            .a11y_button(match &last_time {
                Some(time) => format!("{label}, last reply {time}"),
                None => label.clone(),
            })
            .gap(px(7.))
            .px(px(8.))
            .h(px(30.))
            .items_center()
            .rounded(px(7.))
            .when(open, |d| d.bg(t.accent.opacity(0.12)))
            .cursor_pointer()
            .hover(move |d| d.bg(hover_bg))
            .active(|d| d.opacity(0.65))
            // A discussion to open in the link's tone; a post with none yet
            // just offers to start one, quietly.
            // The faces of who answered where anyone has; the reply glyph
            // where no one has yet.
            .map(|d| {
                if repliers.is_empty() {
                    d.child(icon("reply", 14., t.text_secondary))
                } else {
                    d.child(h_flex().flex_none().gap(px(2.)).children(repliers.iter().map(|(name, id)| self.look().avatar_el(&self.shown_name(name), id, Some(id), 18.))))
                }
            })
            .child(
                div()
                    .text_size(px(13.))
                    .font_weight(if count > 0 { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                    .text_color(if count > 0 { crate::theme::mix(t.text, t.link(), 0.55) } else { t.text_secondary })
                    .child(label),
            )
            .children(last_time.map(|time| {
                h_flex()
                    .gap(px(6.))
                    .text_size(px(12.))
                    .text_color(t.text_tertiary)
                    .child("·")
                    .child(format!("Last reply {time}"))
            }))
            .when(count > 0, |d| d.child(icon("chevron-right", 14., t.text_tertiary)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.set_open_thread(Some(id.clone()), cx);
                this.mark_thread_read_if_followed(&id, cx);
            }));
        // One footer under every post, closed off from it by a rule: the
        // way into its replies where it has them, Reply where it has none.
        // (The rule the width of the post's words; the pill's glyph at their edge.)
        Some(div().w_full().mt(px(8.)).pt(px(4.)).border_t_1().border_color(t.border).flex().child(div().ml(px(-8.)).child(pill)).into_any_element())
    }

    /// The narrowest the main transcript is drawn beside the thread panel:
    /// room for the composer's buttons and a line of text.
    pub(super) const MAIN_BESIDE_THREAD_MIN_W: f32 = 400.;

    /// Whether an open thread takes the whole chat area: the window is too
    /// narrow for the panel and a usable transcript beside it.
    pub(super) fn thread_takes_the_area(&self) -> bool {
        self.chat_at(Pane::Main).open_thread.is_some() && self.chat_area_w > 0. && self.chat_area_w - self.prefs.thread_panel_w < Self::MAIN_BESIDE_THREAD_MIN_W
    }

    /// The thread panel beside a channel: the chain's own conversation, on
    /// the thread pane, drawn by the transcript and composer like any chat,
    /// under a header with Follow and a close, and a handle to resize it.
    /// `whole` is the narrow window's layout: the panel is the whole chat
    /// area, `width` wide, with no edge to drag.
    pub(super) fn render_thread_panel(&mut self, root_id: &str, width: f32, whole: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let prev = self.pane;
        self.enter(Pane::Thread);
        let body = self.render_transcript(cx).into_any_element();
        self.enter(prev);
        // Clipped to the sliding width while opening; the content keeps its
        // resting width so nothing reflows mid-slide.
        let resize_handle = (!whole).then(|| self.resize_handle(resize::SidePanel::Thread, cx));
        let following = self.following_thread(root_id);
        let root = root_id.to_string();
        let panel = v_flex()
            .id("thread-panel")
            .a11y_group("Thread")
            .w(px(if whole { width } else { self.prefs.thread_panel_w }))
            .relative()
            .flex_none()
            .h_full()
            .when(!whole, |d| d.border_l_1().border_color(t.border))
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .px(px(14.))
                    .h(px(40.))
                    .flex_none()
                    .border_b_1()
                    .border_color(t.border)
                    .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).child("Thread"))
                    .child(div().flex_1())
                    .child(
                        div()
                            .id("thread-follow")
                            .a11y_toggle("Follow thread", following)
                            .px(px(8.))
                            .py(px(3.))
                            .mr(px(6.))
                            .rounded(px(6.))
                            .border_1()
                            .border_color(if following { t.accent } else { t.border })
                            .text_size(px(12.))
                            .text_color(if following { t.link() } else { t.text_secondary })
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover_bg))
                            .child(if following { "Following" } else { "Follow" })
                            .on_click(cx.listener(move |this, _, _, cx| this.toggle_thread_follow(&root, cx))),
                    )
                    .child(
                        div()
                            .id("thread-close")
                            .a11y_button("Close thread")
                            .p(px(4.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover_bg))
                            .child(icon("x", 14., t.text_secondary))
                            .on_click(cx.listener(|this, _, _, cx| this.set_open_thread(None, cx))),
                    ),
            )
            .child(div().flex_1().min_h_0().min_w_0().child(body));
        div().w(px(width)).flex_none().h_full().overflow_hidden().child(panel.children(resize_handle)).into_any_element()
    }
}
