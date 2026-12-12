use super::*;
use gpui_base::ElementExt as _;

/// The room kept above the composer's box, under the last message when
/// the transcript is at its end: where the typing tab stands.
const COMPOSER_AIR: f32 = 38.;

/// The height a message's reactions are given, whatever their chips come
/// to: what the room above the composer gives up for the last message's
/// is then exactly what they take (see `AppRoot::last_reactions_room`).
const REACTIONS_H: f32 = 26.;

/// A code block to render (see [`AppRoot::render_code_block`]).
pub(super) struct CodeBlock<'a> {
    pub(super) msg_id: &'a str,
    /// Its place among the message's segments, for the elements' ids.
    pub(super) n: usize,
    pub(super) language: Option<&'a str>,
    pub(super) code: String,
    /// The message's text before the block, so a selection that starts
    /// there copies through it.
    pub(super) lead: &'a str,
    /// The message's copy heading key and text.
    pub(super) heading: (u64, String),
}

/// A message body as drawn: its text in the segments `split_code_blocks`
/// gives, and its pictures where the text has them.
enum BodyPiece {
    Text(BodySegment),
    Picture(usize),
}

/// A body in the pieces it is drawn in, in order, each with whether it is
/// of what a forward carries (drawn in the forward's box, under who it is
/// from) and not of the message sent with it.
fn body_pieces(html: &str, forwarded: bool) -> Vec<(BodyPiece, bool)> {
    let parts = match super::html::split_forward(html).filter(|_| forwarded) {
        Some((before, quoted, after)) => vec![(before, false), (quoted, true), (after, false)],
        None => vec![(html, false)],
    };
    let single = parts.len() == 1;
    let mut pieces = Vec::new();
    let mut picture = 0;
    // (A forward's empty parts, no message with it or nothing after it,
    // draw nothing.)
    for (part, quoted) in parts.into_iter().filter(|(part, _)| single || !part.is_empty()) {
        for (i, piece) in super::html::split_pictures(part).iter().enumerate() {
            if i > 0 {
                pieces.push((BodyPiece::Picture(picture), quoted));
                picture += 1;
            }
            pieces.extend(crate::util::split_code_blocks(piece).into_iter().map(|segment| (BodyPiece::Text(segment), quoted)));
        }
    }
    pieces
}

impl AppRoot {
    /// The transcript is showing its oldest loaded messages: fetch the page
    /// of history before them and splice it in above (the scroll helpers
    /// re-anchor across the splice, so a running fling coasts on).
    pub(super) fn load_older_messages(&mut self, cx: &mut Context<Self>) {
        if chat!(self).messages_back_loading {
            return;
        }
        let Some((conv_id, url)) = chat!(self).messages_back.clone() else { return };
        if chat!(self).selected.as_deref() != Some(conv_id.as_str()) {
            return;
        }
        chat!(self).messages_back_loading = true;
        let my_id = self.my_id.clone();
        let client = self.client.clone();
        let conv_for_check = conv_id.clone();
        let pane = self.pane;
        self.spawn_api(
            cx,
            async move { client.get_messages_delta(&url).await },
            move |this, result, cx| {
                this.enter(pane);
                chat!(this).messages_back_loading = false;
                if chat!(this).selected.as_deref() != Some(conv_for_check.as_str()) {
                    return;
                }
                match result {
                    Ok(page) => {
                        let older = build_message_list(&my_id, page.messages);
                        reflow_log(&format!(
                            "older page arrived: {} msgs [{}..{}], backward={}",
                            older.len(),
                            older.first().map(|m| m.id.as_str()).unwrap_or("-"),
                            older.last().map(|m| m.id.as_str()).unwrap_or("-"),
                            page.backward_link.is_some(),
                        ));
                        // The next-older page, or the end of the history.
                        chat!(this).messages_back = match (&page.backward_link, older.is_empty()) {
                            (Some(u), false) => Some((conv_for_check.clone(), u.clone())),
                            _ => None,
                        };
                        if older.is_empty() {
                            return;
                        }
                        // Prepend what we don't already have.
                        let mut merged: Vec<MessageVm> = older
                            .into_iter()
                            .filter(|m| !chat!(this).messages.iter().any(|e| e.id == m.id))
                            .collect();
                        if merged.is_empty() {
                            return;
                        }
                        let image_ids: Vec<String> =
                            merged.iter().flat_map(|m| m.images.iter().map(|i| i.id.clone())).collect();
                        let sender_ids: Vec<String> = merged.iter().filter_map(|m| m.sender_id.clone()).collect();
                        chat!(this).transcript_order_base += merged.len() as u64;
                        merged.append(&mut chat!(this).messages);
                        merged.sort_by_key(|m| m.id.parse::<i64>().unwrap_or(i64::MAX));
                        chat!(this).messages = merged;
                        this.fetch_message_images(image_ids, cx);
                        this.fetch_recording_thumbs(cx);
                        this.fetch_avatars_for(sender_ids, cx);
                        cx.notify();
                    }
                    Err(e) => log::warn!("older messages page failed: {e:#}"),
                }
            },
        );
    }

    /// Add or take back our `key` reaction on a message: apply locally at
    /// once, tell the service, then silently refresh to converge.
    /// The message at `loc`, if it's still there.
    pub(super) fn msg_at(&self, loc: &MsgLoc) -> Option<&MessageVm> {
        match loc {
            MsgLoc::Feed(ix) => chat!(self).messages.get(*ix),
        }
    }

    /// The conversation the service addresses a message at `loc` by: the
    /// pane's own (a thread pane's is the chain's).
    pub(super) fn loc_conv(&self, _loc: &MsgLoc) -> Option<String> {
        chat!(self).selected.clone()
    }

    /// Where a message with this id is in the pane's transcript.
    pub(super) fn locate_by_id(&self, msg_id: &str) -> Option<MsgLoc> {
        chat!(self).messages.iter().position(|m| m.id == msg_id).map(MsgLoc::Feed)
    }

    /// A message's code block, like the official client's: a header with
    /// the language and Copy, then the code in a monospaced, selectable
    /// block that keeps its whitespace.
    pub(super) fn render_code_block(&self, block: CodeBlock, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let CodeBlock { msg_id, heading, n, language, code, lead } = block;
        let hover_bg = t.overlay;
        let (label, fence_lang) = match language.map(|l| l.to_ascii_lowercase()) {
            None => ("Plain Text".to_string(), String::new()),
            Some(l) if matches!(l.as_str(), "plaintext" | "plain" | "text" | "txt") => ("Plain Text".to_string(), String::new()),
            Some(l) => {
                let mut chars = l.chars();
                let label = match chars.next() {
                    Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                    None => String::new(),
                };
                (label, l)
            }
        };
        // A fence longer than any run of backticks in the code.
        let longest_run = code.split(|c| c != '`').map(str::len).max().unwrap_or(0);
        let fence = "`".repeat(longest_run.max(2) + 1);
        let markdown = format!("{fence}{fence_lang}\n{code}\n{fence}");
        let spanning = format!("{lead}{markdown}");
        let copy_text = code;
        // Long lines scroll sideways, as in the official client, instead of wrapping.
        // (Its code 12 in from the card's edges, as its label is.)
        let mut code_style = gpui::StyleRefinement::default().bg(gpui::transparent_black()).whitespace_nowrap().px(px(11.));
        code_style.overflow.x = Some(gpui::Overflow::Scroll);
        v_flex()
            // (Clear of a bubble's edge as a quote and a table are.)
            .my(px(4.))
            .rounded(px(8.))
            .border_1()
            .border_color(t.border)
            .bg(t.code_bg)
            .text_color(t.code_text)
            .overflow_hidden()
            .child(
                h_flex()
                    .items_center()
                    .justify_between()
                    .px(px(11.))
                    .py(px(4.))
                    .border_b_1()
                    .border_color(t.border)
                    .text_size(px(12.))
                    .text_color(t.text_tertiary)
                    .child(label)
                    .child(
                        div()
                            .id(SharedString::from(format!("copy-{msg_id}-{n}")))
                            .a11y_button("Copy code")
                            // (Its word at the card's inset, its plate past it.)
                            .mr(px(-6.))
                            .px(px(6.))
                            .py(px(1.))
                            .rounded(px(4.))
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover_bg))
                            .child("Copy")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(copy_text.clone()));
                                this.status = Some("Code copied.".into());
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div().child(
                    TextView::markdown(SharedString::from(format!("m-{msg_id}-{n}")), markdown)
                        .selectable(true)
                        .spanning_copy_text(spanning)
                        .copy_heading(heading.0, heading.1)
                        .style(gpui_component::text::TextViewStyle::default().code_block(code_style)),
                ),
            )
            .into_any_element()
    }

    /// The per-message menu: the "…" overflow button and right-click both
    /// open it (our own panel, themed like the rest of the app).
    pub(super) fn render_msg_menu(&self, loc: MsgLoc, pos: gpui::Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let msg = self.msg_at(&loc);
        let from_me = msg.map(|m| m.from_me).unwrap_or(false);
        let msg_text = msg.map(|m| self.message_copy_text(m)).unwrap_or_default();
        // A link to the message itself, as the official client's Copy link
        // gives; the link right-clicked on, if it was one, has its own row
        // (a link anywhere else in the message is no answer to either).
        let message_link = msg.map(|m| self.message_link_for(m));
        let link = chat!(self).menu_link.clone();
        let row = |label: &str| menu::row(&t, SharedString::from(format!("msg-menu-{label}")), label.to_string());
        // Asked from inside this view's own update: the gaps are filled
        // here rather than by the registered filler, which reads the view.
        let selection = self.expand_short_links(gpui_base::TextSelection::selected_text_filled(window, cx, |gap, _| self.fill_copy_gap(gap)).trim());
        let mut menu = menu::panel(&t).min_w(px(170.));
        // Quick reactions up top, like Discord's context menu.
        {
            let msg_id = msg.map(|m| m.id.clone()).unwrap_or_default();
            let msg_rx: Vec<(String, bool)> = msg
                .map(|m| m.reactions.iter().map(|(k, _, mine)| (k.clone(), *mine)).collect())
                .unwrap_or_default();
            let mut r = h_flex().gap(px(2.)).px(px(4.)).py(px(2.));
            for key in self.top_reactions() {
                let mine = msg_rx.iter().any(|(k, m)| *k == key && *m);
                let face = self.reaction_face(&key, 18.);
                let id2 = msg_id.clone();
                r = r.child(
                    div()
                        .size(px(30.))
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .when(mine, |d| d.bg(hover_bg))
                        .hover(move |d| d.bg(hover_bg))
                        .child(face)
                        .on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener({
                                let key = key.clone();
                                move |this, _, _, cx| {
                                    this.close_layer(overlay::Layer::MsgMenu, cx);
                                    this.toggle_reaction(&id2, &key, !mine, cx);
                                }
                            }),
                        ),
                );
            }
            let ppos = pos;
            r = r.child(
                div()
                    .size(px(30.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover_bg))
                    .child(icon("smile-plus", 15., t.text_secondary))
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            let Some((loc, _)) = chat!(this).msg_menu.take() else { return };
                            if let Some(id) = this.msg_at(&loc).map(|m| m.id.clone()) {
                                this.open_reaction_picker(id, ppos, window, cx);
                            }
                            cx.notify();
                        }),
                    ),
            );
            menu = menu.child(r).child(menu::separator(&t));
        }
        if !selection.is_empty() {
            let payload = selection.clone();
            menu = menu.child(row("Copy").on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.close_layer(overlay::Layer::MsgMenu, cx);
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(payload.clone()));
                    cx.notify();
                }),
            ));
        }
        let (l_reply, l_edit, l_delete, l_forward) = (loc.clone(), loc.clone(), loc.clone(), loc.clone());
        menu = menu.child(row("Reply").on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                this.close_layer(overlay::Layer::MsgMenu, cx);
                this.start_reply(l_reply.clone(), cx);
            }),
        ));
        if from_me {
            menu = menu.child(row("Edit message").on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.close_layer(overlay::Layer::MsgMenu, cx);
                    this.start_edit(l_edit.clone(), cx);
                }),
            ));
            menu = menu.child(row("Delete message").text_color(t.danger).on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, ev: &gpui::MouseDownEvent, _, cx| {
                    this.close_layer(overlay::Layer::MsgMenu, cx);
                    this.request_delete_message(l_delete.clone(), ev.modifiers.shift, cx);
                }),
            ));
        }
        menu = menu.child(row("Forward").on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(move |this, _, window, cx| {
                this.close_layer(overlay::Layer::MsgMenu, cx);
                this.start_forward(l_forward.clone(), window, cx);
            }),
        ));
        menu = menu.child(menu::separator(&t));
        menu = menu.child(row("Copy message").on_mouse_down(
            gpui::MouseButton::Left,
            cx.listener(move |this, _, _, cx| {
                this.close_layer(overlay::Layer::MsgMenu, cx);
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(msg_text.clone()));
                cx.notify();
            }),
        ));
        if let Some(url) = message_link {
            menu = menu.child(row("Copy link").on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.close_layer(overlay::Layer::MsgMenu, cx);
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(url.clone()));
                    cx.notify();
                }),
            ));
        }
        if let Some(url) = link {
            menu = menu.child(row("Copy link address").on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.close_layer(overlay::Layer::MsgMenu, cx);
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(url.clone()));
                    cx.notify();
                }),
            ));
        }
        overlay::Overlay::popover(format!("msg-menu-{}", loc.key()), pos, 60).render(
            menu.child(self.pane_scope(self.pane, cx))
                .on_mouse_move(cx.listener(|_, _, _, cx| cx.notify()))
                .into_any_element(),
            overlay::Layer::MsgMenu,
            cx,
        )
    }

    /// The link to `m` in the open conversation: a chat's, or a channel's
    /// with its team and channel and the post it is in (a thread pane's
    /// conversation is `<channel>;messageid=<post>`).
    fn message_link_for(&self, m: &MessageVm) -> String {
        let selected = chat!(self).selected.clone().unwrap_or_default();
        let (conversation, post) = match selected.split_once(";messageid=") {
            Some((channel, post)) => (channel.to_string(), Some(post.to_string())),
            None => (selected, None),
        };
        let place = self.teams.iter().find_map(|team| team.channels.iter().find(|c| c.id == conversation).map(|channel| (team, channel)));
        match place {
            Some((team, channel)) if channel.group_id.is_some() => {
                let parent = post.or_else(|| m.thread_root.clone()).unwrap_or_else(|| m.id.clone());
                message_link(
                    &conversation,
                    &m.id,
                    Some(&ChannelPlace {
                        tenant_id: &self.tenant_id,
                        group_id: channel.group_id.as_deref().unwrap_or_default(),
                        team_name: &team.name,
                        channel_name: &channel.title,
                        parent_id: &parent,
                    }),
                )
            }
            _ => message_link(&conversation, &m.id, None),
        }
    }

    /// See [`Look::name_el`].
    pub(super) fn name_el(&self, name: &str) -> AnyElement {
        self.look().name_el(name)
    }

    /// Names of everyone we know of: message senders, people in 1:1 and
    /// unnamed group chats, resolved ids, and ourselves. Longest first so a
    /// scan matches "Mary Restivo" before "Mary".
    pub(super) fn collect_known_names(&self) -> Vec<String> {
        let mut names: Vec<String> = Vec::new();
        names.push(self.my_name.clone());
        names.extend(chat!(self).messages.iter().map(|m| m.sender.clone()));
        names.extend(chat!(self).messages.iter().filter_map(|m| m.reply.as_ref()).map(|r| r.author.clone()));
        names.extend(self.names.values().cloned());
        for chat in self.folders.iter().flat_map(|f| f.chats.iter()).chain(self.recent.iter()) {
            if chat.user_id.is_some() {
                names.push(chat.title.trim_end_matches(" (You)").to_string());
            } else if !chat.members_label.is_empty() {
                names.extend(chat.members_label.split(", ").map(str::to_string));
            }
        }
        names.retain(|n| n.split_whitespace().count() >= 2);
        names.sort_by(|a, b| b.len().cmp(&a.len()).then(a.cmp(b)));
        names.dedup();
        names
    }

    /// Plain text with any known person's name smudged (streamer mode);
    /// otherwise just the text. Word-wraps like text does.
    pub(super) fn text_with_names(&self, text: &str) -> AnyElement {
        if !self.prefs.streamer_mode {
            return text.to_string().into_any_element();
        }
        let mut row = div().flex().flex_wrap().items_baseline();
        let mut rest = text;
        let mut word = String::new();
        while !rest.is_empty() {
            let at_boundary = word.is_empty();
            let hit = at_boundary
                .then(|| {
                    self.known_names.iter().find(|n| {
                        rest.starts_with(n.as_str())
                            && rest[n.len()..].chars().next().is_none_or(|c| !c.is_alphanumeric())
                    })
                })
                .flatten();
            if let Some(name) = hit {
                row = row.child(self.name_el(name));
                rest = &rest[name.len()..];
                continue;
            }
            let c = rest.chars().next().unwrap_or(' ');
            word.push(c);
            rest = &rest[c.len_utf8()..];
            if c.is_whitespace() {
                row = row.child(std::mem::take(&mut word));
            }
        }
        if !word.is_empty() {
            row = row.child(word);
        }
        row.into_any_element()
    }

    /// The quoted message a reply answers: author and a preview, in a card.
    /// `msg_id` is the replying message's, keying the quote's text view: a
    /// key shared between messages (the quoted author's, once) had every
    /// quote of one author in the frame read as one participant, so a
    /// selection on one copied another's text and highlighted neither.
    /// A reply always carries its quote, as the official client draws it.
    /// From 2026-11-10 one that answered the message directly above it
    /// carried none (the same words twice running), and a reply so sent
    /// read as no reply at all: Augie, 2026-12-03, of one to the message
    /// just over it, "it didn't send as a reply".
    pub(super) fn render_reply_card(&self, msg: &MessageVm, reply: &ReplyContext, t: Theme) -> AnyElement {
        let mut preview: String = reply.preview.chars().take(200).collect();
        if preview.len() < reply.preview.len() {
            preview.push('…');
        }
        v_flex()
            .w_full()
            .mb(px(6.))
            .pl(px(10.))
            .pr(px(8.))
            .py(px(5.))
            .gap(px(1.))
            .rounded(px(8.))
            .bg(t.inset)
            .border_l_2()
            .border_color(t.border_strong)
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(t.text)
                    // Your own words quoted are headed as your messages are.
                    .child(if reply.author == self.my_name { div().child("You").into_any_element() } else { self.name_el(&reply.author) }),
            )
            .child(div().text_size(px(12.5)).text_color(t.text_secondary).child(self.quoted_text_el(msg, reply, &preview)))
            .into_any_element()
    }

    /// A quoted preview: plain text from the service, with its emoji drawn
    /// as the Fluent pictures the message itself shows, selectable like the
    /// body and the reply's "Replying to" line in a selection spanning
    /// messages. In streamer mode the name-smudging text path is kept
    /// instead.
    pub(super) fn quoted_text_el(&self, msg: &MessageVm, reply: &ReplyContext, text: &str) -> AnyElement {
        if self.prefs.streamer_mode {
            return self.text_with_names(text);
        }
        let html = emoji_to_fluent(&escape_text(text));
        TextView::html(SharedString::from(format!("quote-{}", msg.id)), html)
            .selectable(true)
            .spanning_copy_text(Self::reply_copy_line(reply))
            .copy_heading(Self::heading_key(msg), self.message_heading(msg))
            .into_any_element()
    }

    /// `Some(true)` if the other member has read `msg`, `Some(false)` if merely
    /// delivered, or `None` if we have no read-position data yet.
    /// The "Seen by" list over a group's receipt: everyone whose read
    /// position covers the message, with their avatars.
    /// Sending, Not sent, Sent or Seen for one of our messages; in a group
    /// Seen lists who has read this far when pointed at.
    fn receipt_el(&self, receipt: Receipt, seen_by: &[(String, String)], ix: usize, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let (label, color) = match receipt {
            Receipt::Seen => ("Seen", t.text_tertiary),
            Receipt::Sent => ("Sent", t.text_tertiary),
            Receipt::Sending => ("Sending", t.text_tertiary),
            Receipt::Failed => ("Not sent", t.danger),
        };
        let listed = !seen_by.is_empty();
        // In a group, how many have read it; who they are is under the pointer.
        let label = if listed && receipt == Receipt::Seen { format!("Seen by {}", seen_by.len()) } else { label.to_string() };
        div()
            .id(("seen", ix))
            .relative()
            .text_size(px(11.5))
            .text_color(color)
            .child(label)
            .when(listed, |d| {
                d.cursor_pointer()
                    .child(zone_recorder(&chat!(self).seen_hover.anchor_zone))
                    .on_hover(cx.listener(|this, h: &bool, _, cx| {
                        if chat!(this).seen_hover.note_anchor(*h, false) {
                            cx.notify();
                        }
                    }))
                    .on_mouse_move(cx.listener(|this, _, _, cx| {
                        if chat!(this).seen_hover.note_anchor(true, false) {
                            cx.notify();
                        }
                    }))
            })
            .when(listed && chat!(self).seen_hover.is_open(), |d| d.child(self.render_seen_by(seen_by, t, cx)))
            .into_any_element()
    }

    pub(super) fn render_seen_by(&self, people: &[(String, String)], t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let mut list = v_flex()
            .p(px(4.))
            .gap(px(1.))
            .map(|d| t.glass(d))
            .rounded(px(8.))
            .text_color(t.text)
            .child(
                div()
                    .px(px(8.))
                    .pt(px(4.))
                    .pb(px(2.))
                    .text_size(px(11.))
                    .text_color(t.text_tertiary)
                    .child(format!("Seen by {}", people.len())),
            );
        for (id, name) in people {
            list = list.child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .px(px(8.))
                    .py(px(3.))
                    .child(self.avatar_el(&self.shown_name(name), id, Some(id), 18., cx))
                    .child(div().map(|d| self.name_clip(d)).text_size(px(12.5)).whitespace_nowrap().child(self.selectable_name(id, name))),
            );
        }
        // The wrapper reaches down over the label itself (the bottom
        // padding), so the pointer never crosses a gap on its way up into
        // the list, and its own hover keeps the list open once there.
        div()
            .id("seen-by")
            .absolute()
            .bottom(px(0.))
            .right(px(0.))
            .pb(px(16.))
            .child(zone_recorder(&chat!(self).seen_hover.panel_zone))
            .on_hover(cx.listener(|this, h: &bool, _, cx| {
                if chat!(this).seen_hover.note_panel(*h, false) {
                    cx.notify();
                }
            }))
            // Occluding: a press inside it selects its names, never the
            // bubble text painted behind it. It covers the label too (the
            // bridge), so it carries the label's pointer cursor.
            .occlude()
            .cursor_pointer()
            .child(if chat!(self).seen_hover.instant() {
                list.into_any_element()
            } else {
                crate::ui::motion::pop_in("seen-by-in", list, 0., 4.)
            })
            .into_any_element()
    }

    /// A person's name that can be selected and copied (the smudge in
    /// streamer mode can't be, and shouldn't).
    pub(super) fn selectable_name(&self, id: &str, name: &str) -> AnyElement {
        if self.look().streamer {
            return self.name_el(name);
        }
        TextView::html(SharedString::from(format!("name-{id}")), escape_text(name))
            .selectable(true)
            .into_any_element()
    }

    /// Open `conv` and land on `msg_id` (a forwarded message's original).
    pub(super) fn jump_to_message(&mut self, conv: String, msg_id: Option<String>, title: String, cx: &mut Context<Self>) {
        self.select_conversation(conv.clone(), title, cx);
        chat!(self).pending_jump = msg_id.map(|id| PendingJump { conv, id, pages_left: 8, phase: JumpPhase::Seek });
        cx.notify();
    }

    /// Once per frame while a jump is pending: scroll to the message when
    /// it's loaded (a little context above it, and a flash), else fetch
    /// the next older page, up to a limit. The view glides onto the
    /// message rather than cutting to it. A glide is only ever run over
    /// rows the list has measured (a pixel distance through unmeasured
    /// ones is a guess that lands short or long): a message whose row is
    /// laid out is glided to directly; for one further off the view is
    /// cut to the message at its top, which lays out the screen below it,
    /// then stepped a screen away and glided back onto it, from the side
    /// it was on (up onto a message that was above the view, down onto
    /// one that was below, the step there over estimated rows that the
    /// glide's steering takes up as they measure). For a
    /// few frames after that the message is checked to be in view, as rows
    /// settle their heights, and any shortfall glided away.
    pub(super) fn advance_pending_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(jump) = chat!(self).pending_jump.clone() else { return };
        if chat!(self).selected.as_deref() != Some(jump.conv.as_str()) {
            chat!(self).pending_jump = None;
            return;
        }
        // Not before the fresh page has landed and the list has settled on
        // its end; the reset would undo the scroll.
        if chat!(self).transcript_reset || chat!(self).loading_messages_since.is_some() || chat!(self).messages_back_loading {
            window.request_animation_frame();
            return;
        }
        if let Some(ix) = chat!(self).messages.iter().position(|m| m.id == jump.id) {
            let list = chat!(self).transcript_list.clone();
            let handle = ScrollTarget::from(&list);
            // The view, less the strip of it under the composer's overlay.
            let mut view = list.viewport_bounds();
            let composer_h = chat!(self).composer_zone.get().map(|b| b.size.height).unwrap_or(px(0.));
            view.size.height = (view.size.height - composer_h).max(px(0.));
            // How far down the view must move for the message to sit a
            // little below the top (up when negative): None while its row
            // is not laid out.
            let ideal = || list.bounds_for_item(ix).map(|b| b.top() - view.top() - JUMP_CONTEXT);
            // That, or nothing when the message is in view already (or
            // within a couple of pixels of where it would be put).
            let shortfall = || {
                list.bounds_for_item(ix).map(|b| {
                    let dy = (b.top() - view.top() - JUMP_CONTEXT).min(b.top() - view.top());
                    if (b.top() < view.top() + JUMP_CONTEXT || b.bottom() > view.bottom()) && dy.abs() > px(2.) {
                        dy
                    } else {
                        px(0.)
                    }
                })
            };
            let phase = match jump.phase {
                JumpPhase::Seek => {
                    chat!(self).flash_msg = Some((jump.id.clone(), std::time::Instant::now()));
                    match shortfall() {
                        Some(dy) => {
                            chat!(self).transcript_smooth.glide_by(&handle, dy);
                            JumpPhase::Settle(JUMP_SETTLE_FRAMES)
                        }
                        None => {
                            let from_below = ix <= list.logical_scroll_top().item_ix;
                            list.scroll_to(gpui::ListOffset { item_ix: ix, offset_in_item: px(0.) });
                            JumpPhase::Cut { from_below }
                        }
                    }
                }
                JumpPhase::Cut { from_below } => {
                    // Measured before the step: the list places no row
                    // above its top.
                    let screen = if from_below { view.size.height } else { -view.size.height };
                    if let Some(dy) = ideal().filter(|_| screen != px(0.)) {
                        handle.scroll_by(-screen);
                        chat!(self).transcript_smooth.glide_by(&handle, dy - screen);
                    }
                    JumpPhase::Settle(JUMP_SETTLE_FRAMES)
                }
                // A glide under way is steered onto the message's measured
                // place as that firms up, rather than followed by another.
                JumpPhase::Settle(left) if chat!(self).transcript_smooth.is_gliding() => {
                    if let Some(dy) = ideal() {
                        chat!(self).transcript_smooth.glide_retarget(dy);
                    }
                    JumpPhase::Settle(left)
                }
                JumpPhase::Settle(left) => {
                    let shortfall = shortfall();
                    log::trace!("jump settle: {left} frames left, shortfall {shortfall:?}");
                    match shortfall {
                        Some(dy) if dy != px(0.) => chat!(self).transcript_smooth.glide_by(&handle, dy),
                        Some(_) => {}
                        None => list.scroll_to(gpui::ListOffset { item_ix: ix, offset_in_item: px(0.) }),
                    }
                    JumpPhase::Settle(left.saturating_sub(1))
                }
            };
            chat!(self).pending_jump = (phase != JumpPhase::Settle(0)).then(|| PendingJump { phase, ..jump });
            window.request_animation_frame();
        } else if jump.pages_left > 0 && chat!(self).messages_back.is_some() {
            chat!(self).pending_jump = Some(PendingJump { pages_left: jump.pages_left - 1, ..jump });
            self.load_older_messages(cx);
        } else {
            chat!(self).pending_jump = None;
            self.status = Some("The original message is further back than the loaded history".into());
        }
    }

    /// A message body's text style: inline code on the code surface in the
    /// code text colour (the renderer would otherwise fall back to its own
    /// theme's accent behind it).
    pub(super) fn body_text_style(t: &Theme) -> gpui_component::text::TextViewStyle {
        // A quote as the official client draws one (its blockquote rule:
        // 1px border, 4px down the left, 4px radius, 7px 15px padding, 7px
        // above and below, at least 36px tall), on its own surface with the
        // text in the message's colour; the renderer's default is a bar in
        // the component theme's secondary colour and muted text, all but
        // vanished on a bubble. Paragraphs have no gap of their own, as the
        // official client draws them: the space between lines is what the
        // sender left (a blank line after a quote is one they typed, or
        // its editor put there, and can take out).
        let quote = gpui::StyleRefinement::default()
            .border_1()
            .border_l(px(4.))
            .border_color(t.border_strong)
            .bg(t.overlay.opacity(0.4))
            // (Its words 12 in from its edges, as a code block's and a
            // table's are, and a block's corner.)
            .rounded(px(8.))
            .pl(px(8.))
            .pr(px(11.))
            // (A line's capitals as far under its top edge as the line's
            // foot is over its bottom one.)
            .pt(px(6.))
            .pb(px(7.))
            .my(px(7.))
            .text_color(t.text);
        // A list stands a little off the lines round it, its markers in a
        // gutter at the text's edge and its items' text hanging from that
        // gutter (as Discord sets one). Without the space a list ran into
        // the lines round it.
        let list = gpui::StyleRefinement::default().my(px(8.)).pl(px(2.));
        // A table's columns are as wide as what is in them (measured), its
        // cells wrapping only once the message is too narrow for that, and
        // the table scrolling sideways past a floor: the renderer's other
        // layout shares the width out by each column's letter count, which
        // broke "One bedroom" in two beside a price with room to spare.
        let mut table = gpui::StyleRefinement::default();
        table.overflow.x = Some(gpui::Overflow::Scroll);
        // On a code block's ground inside its outline, its head a step up
        // from that with its words in the secondary tone: the renderer's
        // own table was a black box whose head could hardly be read.
        let table_frame = gpui::StyleRefinement::default().bg(t.code_bg).border_color(t.border);
        let table_head = gpui::StyleRefinement::default().bg(crate::theme::mix(t.code_bg, t.text, 0.07)).text_color(t.text_secondary);
        gpui_component::text::TextViewStyle::default()
            .paragraph_gap(gpui::rems(0.))
            .inline_code(gpui::HighlightStyle {
                // (A wash of the text's colour: a palette's code surface can
                // all but match the transcript or a bubble, the code then
                // told from the words round it by its colour alone.)
                background_color: Some(gpui::Hsla { a: 0.11, ..t.text }),
                color: Some(t.code_text),
                ..Default::default()
            })
            .blockquote(quote)
            .list(list)
            .table(table)
            .table_frame(table_frame)
            .table_head(table_head)
    }

    /// Links and mentions in message text take our accent's link tone, as
    /// the official client draws them in its accent, instead of the HTML
    /// renderer's default link colour.
    pub(super) fn tint_links(cx: &mut App) {
        let t = Theme::current(cx);
        // The text's own colour under its underline: the accent is for what
        // is unread, yours, picked or the thing to press, and a message full
        // of links reads as text. Hovering one brings up the link tone.
        // A mention's name is drawn in the renderer's `link_hover`, which
        // nothing else in a message takes: the chip's colour.
        // (A restrained tint of the link tone, so a link is told from the
        // words round it by more than its underline.)
        let soft = crate::theme::mix(t.text, t.link(), 0.28);
        let theme = CpntTheme::global_mut(cx);
        theme.link = soft;
        theme.link_hover = t.mention();
        theme.link_active = t.link();
        // And the text selection, which the renderer paints from its theme.
        theme.selection = t.selection;
    }

    /// A channel post's title, over its body.
    pub(super) fn subject_el(&self, msg: &MessageVm, t: &Theme) -> Option<AnyElement> {
        let subject = msg.subject.as_ref()?;
        Some(
            div()
                .pb(px(6.))
                .text_size(px(15.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.text)
                .child(self.text_with_names(subject))
                .into_any_element(),
        )
    }

    /// A translucent accent wash over a just-jumped-to bubble, fading out.
    pub(super) fn flash_overlay(&self, msg_id: &str, t: &Theme) -> Option<AnyElement> {
        let (id, at) = chat!(self).flash_msg.as_ref()?;
        if id != msg_id {
            return None;
        }
        let k = (at.elapsed().as_secs_f32() / FLASH.as_secs_f32()).clamp(0., 1.);
        let wash = gpui::Hsla { a: 0.35 * (1. - k), ..t.accent };
        Some(div().absolute().inset_0().rounded(px(12.)).bg(wash).into_any_element())
    }

    /// The two messages of ours a receipt stands under: our newest (Sending
    /// or Not sent while it is on its way; Sent or Seen once the chat's
    /// read position is known), and the newest they have seen, when that
    /// is an earlier one, which keeps its Seen as Teams shows where they
    /// read to.
    fn receipt_messages(&self) -> (Option<usize>, Option<usize>) {
        let messages = &chat!(self).messages;
        let last_own = chat!(self)
            .transcript_last_own
            .filter(|ix| messages.get(*ix).is_some_and(|m| if m.pending { self.pending_receipt().is_some() } else { self.is_seen(m).is_some() }));
        let last_seen = messages.iter().rposition(|m| m.from_me && self.is_seen(m) == Some(true)).filter(|ix| Some(*ix) != chat!(self).transcript_last_own);
        (last_own, last_seen)
    }

    /// What stands under a message of ours still on its way: Not sent
    /// when its send failed; Sending where Sent will take its place (the
    /// chat's read position is known); and nothing in a chat with no
    /// receipts (a channel, the notes chat), where the line came for the
    /// half second of the send and went, moving the transcript twice.
    /// Such a message's words are drawn faint instead.
    fn pending_receipt(&self) -> Option<Receipt> {
        if chat!(self).failed_send.is_some() && !chat!(self).sending {
            Some(Receipt::Failed)
        } else {
            chat!(self).read_until.map(|_| Receipt::Sending)
        }
    }

    /// Keep which messages have had a receipt's line since the last
    /// message came: one that loses its receipt meanwhile (they read on,
    /// and Seen moved to a newer message) keeps the line's height, empty,
    /// so nothing in the transcript moves; the room closes when the next
    /// message comes, which moves the transcript anyway.
    pub(super) fn note_receipt_lines(&mut self) {
        let last = chat!(self).messages.last().map(|m| m.id.clone());
        let (a, b) = self.receipt_messages();
        let now: Vec<String> = [a, b].into_iter().flatten().filter_map(|ix| chat!(self).messages.get(ix)).map(|m| m.id.clone()).collect();
        let held = std::mem::take(&mut chat!(self).receipt_lines);
        chat!(self).receipt_lines = receipt_lines_after(held, last, now);
    }

    /// What the room above the composer gives up to the reactions under
    /// the transcript's last message, so that their coming moves nothing:
    /// the message grows by their row and the room under it shrinks by as
    /// much. Not while someone types (the typing tab stands in that room)
    /// and not for a post, whose reactions are inside its card.
    fn last_reactions_room(&self) -> f32 {
        let Some(last) = chat!(self).messages.last() else { return 0. };
        if last.reactions.is_empty() || last.thread_root.as_deref() == Some(last.id.as_str()) || self.typing_line().is_some() {
            return 0.;
        }
        // (What the row adds to its message's column: its own height, the
        // room over it, and the column's gap where it is a part of the
        // column; under a receipt's line it shares that line's part.)
        let over = if last.from_me && self.prefs.own_bubbles {
            UNDER_BUBBLE + OWN_BUBBLE_GAP
        } else if self.prefs.own_bubbles && last.recording.is_none() {
            UNDER_BUBBLE + BUBBLE_COLUMN_GAP
        } else if chat!(self).receipt_lines.1.contains(&last.id) {
            UNDER_WORDS
        } else {
            UNDER_WORDS + WORDS_COLUMN_GAP
        };
        REACTIONS_H + over
    }

    pub(super) fn is_seen(&self, msg: &MessageVm) -> Option<bool> {
        let read_until = chat!(self).read_until?;
        let id = msg.id.parse::<i64>().ok()?;
        Some(read_until >= id)
    }

    /// Everything about a message that decides its laid-out height (at a
    /// given column width); when it changes, the list re-measures the item.
    pub(super) fn message_height_key(&self, msg: &MessageVm) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        msg.html.len().hash(&mut h);
        msg.reactions.hash(&mut h);
        msg.reply.is_some().hash(&mut h);
        msg.only_emoji.hash(&mut h);
        msg.forced_colors.is_empty().hash(&mut h);
        msg.forwarded.is_some().hash(&mut h);
        msg.member_event.is_some().hash(&mut h);
        for img in &msg.images {
            self.msg_image_dims.get(&img.id).map(|d| (d.0.to_bits(), d.1.to_bits())).hash(&mut h);
            self.msg_images.contains_key(&img.id).hash(&mut h);
            self.msg_image_pages.contains_key(&img.id).hash(&mut h);
        }
        // The cards under the text: a link preview taken off shortens the item.
        msg.links.len().hash(&mut h);
        msg.files.len().hash(&mut h);
        h.finish()
    }

    /// Bring the list's items in line with `messages`: splice the changed
    /// run (an appended page, prepended history, or a whole new chat) and
    /// re-measure messages whose content changed in place (an image that
    /// got its size, an edit).
    pub(super) fn reconcile_transcript_list(&mut self) {
        let new: Vec<(String, u64)> = chat!(self).messages.iter().map(|m| (m.id.clone(), self.message_height_key(m))).collect();
        if new == chat!(self).transcript_items {
            return;
        }
        let old = std::mem::take(&mut chat!(self).transcript_items);
        let prefix = old.iter().zip(&new).take_while(|(a, b)| a.0 == b.0).count();
        let suffix = old[prefix..]
            .iter()
            .rev()
            .zip(new[prefix..].iter().rev())
            .take_while(|(a, b)| a.0 == b.0)
            .count();
        let old_mid = prefix..old.len() - suffix;
        let new_mid = new.len() - suffix - prefix;
        if prefix == 0 && suffix == 0 {
            // A different conversation: start over, with every item carrying
            // a typical height until measured, so the scroll range and the
            // scrollbar are sensible before the history is laid out.
            chat!(self).transcript_list.reset_with_uniform_height(new.len(), px(Self::TYPICAL_MESSAGE_H));
            chat!(self).transcript_smooth = SmoothScroll::default();
            if std::env::var_os("TEAMS_DEBUG_LIST").is_some() {
                eprintln!("list reset: {} items, max_offset_for_scrollbar={:?}", new.len(), chat!(self).transcript_list.max_offset_for_scrollbar().y);
            }
        } else if !old_mid.is_empty() || new_mid > 0 {
            if std::env::var_os("TEAMS_DEBUG_LIST").is_some() {
                eprintln!("list splice: {old_mid:?} -> {new_mid} (prefix {prefix}, suffix {suffix}, old {} new {})", old.len(), new.len());
            }
            chat!(self).transcript_list.splice(old_mid, new_mid);
            // Items spliced in above the view shift the list's item indices
            // and pixel offsets under a running wheel curve or fling (older
            // messages loading in while a swipe coasts up); keep it going.
            chat!(self).transcript_smooth.rebase(&ScrollTarget::from(&chat!(self).transcript_list));
        }
        for i in 0..prefix {
            if old[i].1 != new[i].1 {
                chat!(self).transcript_list.remeasure_items(i..i + 1);
            }
        }
        for k in 0..suffix {
            let (oi, ni) = (old.len() - suffix + k, new.len() - suffix + k);
            if old[oi].1 != new[ni].1 {
                chat!(self).transcript_list.remeasure_items(ni..ni + 1);
            }
        }
        chat!(self).transcript_items = new;
        chat!(self).transcript_last_own = chat!(self).messages.iter().rposition(|m| m.from_me);
    }

    /// One list item: the message in the capped, centred column.
    pub(super) fn render_message_item(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        if let Some(msg) = chat!(self).messages.get(ix) {
            let (id, html, files, links) = (msg.id.clone(), self.body_html(msg, cx), msg.files.clone(), msg.links.clone());
            let handle_keys = Self::copy_handle_keys(msg);
            let forwarded = msg.forwarded.is_some();
            self.ensure_body_states(&id, &html, forwarded, cx);
            self.ensure_copy_handles(handle_keys, cx);
            self.ensure_file_previews(&files, cx);
            self.ensure_link_thumbs(&links, cx);
        }
        // Items order their text for window selection by index (plus what
        // was put in front since), stable across frames and scrolling.
        let base = chat!(self).transcript_order_base + ix as u64;
        let item = gpui_component::text::with_document_order_base(base, || self.render_message_item_inner(ix, cx));
        // Where the row is painted is noted for the day label at the top.
        let spans = chat!(self).row_spans.clone();
        div()
            .relative()
            .w_full()
            .child(item)
            .child(gpui::canvas(|_, _, _| (), move |bounds, _, _, _| spans.borrow_mut().push((ix, f32::from(bounds.top()), f32::from(bounds.bottom())))).absolute().inset_0())
            .into_any_element()
    }

    /// A message's name in the accessibility tree: who said it, when, and
    /// its words as drawn (`html` is `body_html`'s, so a mention is as
    /// hidden here as on the screen under streamer mode). None while
    /// nothing reads the tree.
    fn message_a11y_name(&self, msg: &MessageVm, html: &str) -> Option<String> {
        if !self.a11y_on {
            return None;
        }
        let who = if msg.from_me { "You".to_string() } else { self.shown_name(&msg.sender) };
        let mut words = html_to_text(html).replace(INLINE_PAD, "");
        if let Some(subject) = msg.subject.as_deref().filter(|s| !s.trim().is_empty()) {
            words = format!("{subject}. {words}");
        }
        if words.trim().is_empty() {
            words = if msg.recording.is_some() {
                "Recording"
            } else if !msg.images.is_empty() {
                "Picture"
            } else if !msg.files.is_empty() {
                "File"
            } else {
                ""
            }
            .to_string();
        }
        Some(format!("{who}, {}: {}", msg.time, words.trim()))
    }

    /// A message's body HTML as drawn: redacted under streamer mode.
    pub(super) fn body_html(&self, msg: &MessageVm, cx: &App) -> String {
        let html = match &self.body_smudge {
            Some(style) => crate::ui::streamer::redact_mentions(&msg.html, style),
            None => msg.html.clone(),
        };
        // In our own bubble, where that is the opposite shade of the
        // canvas, a mention is in the bubble's text colour (T3 Code's rule
        // for a chip there): the chip's colour was solved for the canvas.
        let own_bubble = msg.from_me && self.prefs.own_bubbles && msg.thread_root.as_deref() != Some(msg.id.as_str());
        let as_text = own_bubble && Theme::current(cx).message_is_other_shade();
        let html = pad_inline_code(&mention_chips(&shortened_links(&html).0, &self.my_name, as_text));
        // A channel post's own heading line is its title.
        if msg.thread_root.as_deref() == Some(msg.id.as_str()) { post_title(&html) } else { html }
    }

    /// Copied text with every shortened address in it written out whole:
    /// a long address is drawn short (see `shortened_links`), and what is
    /// copied is the address itself.
    pub(super) fn expand_short_links(&self, text: &str) -> String {
        // (And without the spaces a mention's chip and inline code's plate are drawn with.)
        let text = text.replace(INLINE_PAD, "");
        if !text.contains('…') {
            return text;
        }
        let mut out = text;
        for pane in &self.panes {
            for msg in pane.messages.iter().filter(|m| m.html.contains("<a ")) {
                for (short, full) in shortened_links(&msg.html).1 {
                    if out.contains(&short) {
                        out = out.replace(&short, &full);
                    }
                }
            }
        }
        out
    }

    /// Create or refresh the text states of a message's body segments (see
    /// `body_states`).
    pub(super) fn ensure_body_states(&mut self, id: &str, html: &str, forwarded: bool, cx: &mut Context<Self>) {
        for (n, (piece, _)) in body_pieces(html, forwarded).into_iter().enumerate() {
            let BodyPiece::Text(BodySegment::Html(h)) = piece else { continue };
            let key = format!("m-{id}-{n}");
            match chat!(self).body_states.get_mut(&key) {
                Some((last, state)) if *last != h => {
                    state.update(cx, |state, cx| state.set_text(&h, cx));
                    *last = h;
                }
                Some(_) => {}
                None => {
                    let state = cx.new(|cx| TextViewState::html(&h, cx));
                    chat!(self).body_states.insert(key, (h, state));
                }
            }
        }
    }

    pub(super) fn render_message_item_inner(&mut self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        const MAX_W: f32 = crate::ui::composer::MAX_W;
        const GAP: f32 = 12.;
        let Some(msg) = chat!(self).messages.get(ix) else {
            return div().into_any_element();
        };
        let is_last_own = chat!(self).transcript_last_own == Some(ix);
        // The newest of our messages they have seen, when newer ones of
        // ours are not: it keeps its Seen, as Teams shows where they read
        // to, and the newest says Sent.
        let is_last_seen_own = !is_last_own
            && msg.from_me
            && self.is_seen(msg) == Some(true)
            && chat!(self).messages[ix + 1..].iter().all(|m| !m.from_me || self.is_seen(m) != Some(true));
        // The inter-message gap lives inside the message's bubble column
        // (see `render_message`), where the hover bar floats.
        let _ = GAP;
        let t = Theme::current(cx);
        let prev = ix.checked_sub(1).and_then(|p| chat!(self).messages.get(p));
        // A day label above the first message of each day.
        let day = day_label(&msg.iso);
        let new_day = day.is_some() && prev.map(|p| day_label(&p.iso)) != Some(day.clone());
        // The "new messages" line before the first message from someone else
        // past where the chat had been read.
        let point = |m: &MessageVm| (m.from_me, m.id.parse::<i64>().unwrap_or(0));
        let unread_line = chat!(self).unread_divider_after.is_some_and(|after| opens_unread(chat!(self).messages[..ix].iter().map(point), point(msg), after));
        let in_channel = chat!(self).selected.as_deref().is_some_and(teams_model::is_channel);
        // (A day's label is a pill on its rule, the same pill that stays
        // at the transcript's top once the rule has scrolled away.)
        let divider = |label: String, color: gpui::Hsla, rule: gpui::Hsla, pill: bool| {
            h_flex()
                .w_full()
                .max_w(px(MAX_W))
                .items_center()
                .gap(px(if pill { 0. } else { 10. }))
                .pt(px(if in_channel { 8. } else { 14. }))
                // (Clear of the post's card under it; a message brings its
                // own room.)
                .pb(px(if in_channel { 12. } else { 0. }))
                .child(div().flex_1().h(px(1.)).bg(rule))
                .child(
                    div()
                        .text_size(px(if pill { 11.5 } else { 12. }))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(color)
                        .when(pill, |d| d.h(px(22.)).px(px(10.)).flex().items_center().rounded_full().bg(t.raised).border_1().border_color(t.border_strong))
                        .child(label),
                )
                .child(div().flex_1().h(px(1.)).bg(rule))
        };
        v_flex()
            .w_full()
            .items_center()
            // A day's rules in the faint border tone, its label carrying it;
            // the new-messages line keeps its colour throughout.
            // In a channel each post closes on its own rule: the day is a
            // label in the room between two posts, not a second rule.
            .when(new_day, |col| col.child(divider(day.clone().unwrap_or_default(), crate::theme::mix(t.text_secondary, t.text, 0.5), t.border, true)))
            .when(unread_line, |col| col.child(divider("New messages".into(), t.accent, t.accent, false)))
            .child(div().w_full().max_w(px(MAX_W)).child(self.render_message(msg, ix, is_last_own || is_last_seen_own, cx)))
            .into_any_element()
    }

    /// Track which message's bubble the pointer is over. Leaving starts a
    /// short grace window instead of unmounting the reactor bar at once, so
    /// the pointer can travel onto the parts of the bar that stick out past
    /// the bubble (hover intent, the moral equivalent of a safe triangle).
    pub(super) fn note_hover(&mut self, loc: MsgLoc, hovered: bool, cx: &mut Context<Self>) {
        let pinned = self.hover_pinned_now();
        if hovered {
            let mut changed = false;
            if chat!(self).hovered_msg.as_ref() != Some(&loc) {
                chat!(self).hovered_msg = Some(loc);
                chat!(self).msg_hover.reset();
                changed = true;
            }
            // Also driven by every mouse move over the bubble.
            changed |= chat!(self).msg_hover.note_anchor(true, pinned);
            if changed {
                cx.notify();
            }
        } else if chat!(self).hovered_msg.as_ref() == Some(&loc) && chat!(self).msg_hover.note_anchor(false, pinned) {
            cx.notify();
        }
    }

    /// An overlay belonging to the hovered message (its overflow menu or
    /// reaction picker) is open: its scrim takes the pointer, but the bar
    /// should stay put under it, like Discord's.
    pub(super) fn hover_pinned_now(&self) -> bool {
        let Some(loc) = &chat!(self).hovered_msg else { return false };
        if matches!(&chat!(self).msg_menu, Some((menu_loc, _)) if menu_loc == loc) {
            return true;
        }
        match (&chat!(self).reaction_picker, self.msg_at(loc)) {
            (Some((id, _)), Some(m)) => *id == m.id,
            _ => false,
        }
    }

    /// The pointer entered or left the reactor bar itself: while on it, the
    /// bar stays regardless of the bubble's hover state.
    pub(super) fn note_bar_hover(&mut self, loc: &MsgLoc, hovered: bool, cx: &mut Context<Self>) {
        if chat!(self).hovered_msg.as_ref() != Some(loc) {
            return;
        }
        let pinned = self.hover_pinned_now();
        chat!(self).msg_hover.note_panel(hovered, pinned);
        cx.notify();
    }

    pub(super) fn open_msg_menu(&mut self, loc: MsgLoc, pos: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        chat!(self).reaction_picker = None;
        // The link under the pointer, if the click was on one (the renderer
        // reports it with its text's bounds; a mention is not a link).
        chat!(self).menu_link = gpui_component::text::link_under_pointer()
            .filter(|(bounds, url)| bounds.contains(&pos) && !url.starts_with("mention:"))
            .map(|(_, url)| url.to_string());
        chat!(self).msg_menu = Some((loc, pos));
        cx.notify();
    }

    /// Discord's "reactor": top reactions, any-emoji picker, edit or reply,
    /// forward, and the overflow menu, floated over the hovered message.
    pub(super) fn render_msg_toolbar(&self, loc: MsgLoc, cx: &mut Context<Self>) -> AnyElement {
        let Some(msg) = self.msg_at(&loc) else { return div().into_any_element() };
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let msg_id = msg.id.clone();
        let from_me = msg.from_me;
        let key = loc.key();
        // The bar hangs off the bubble's right edge, like the official
        // client's, unless the bubble is narrower than the bar: an incoming
        // "ok" near the left would push it out of the transcript. Then it
        // hangs off the left edge instead. Width from the button count.
        let buttons = self.top_reactions().len() + 3 + usize::from(from_me);
        let bar_w = buttons as f32 * 26. + (buttons.saturating_sub(1)) as f32 * 1. + 8.;
        let bubble_w = chat!(self).msg_hover.anchor_zone.get().map(|b| f32::from(b.size.width)).unwrap_or(f32::MAX);
        // (Our own message is only at the right in the bubble layout; in
        // one column a short one of ours is as near the left as anyone's.)
        let at_right = from_me && self.prefs.own_bubbles && msg.thread_root.as_deref() != Some(msg.id.as_str());
        let from_right = at_right || bubble_w >= bar_w;
        // Feedback on press, not release: a pressed button dims at once.
        let btn_key = key.clone();
        let btn = move |id: &str, name: &str| {
            div()
                .id(SharedString::from(format!("{id}-{btn_key}")))
                .a11y_button(name.to_string())
                .size(px(26.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .active(|d| d.opacity(0.65))
        };
        let mut bar = h_flex()
            .id(SharedString::from(format!("msg-bar-{key}")))
            .on_hover({
                let loc = loc.clone();
                cx.listener(move |this, h: &bool, _, cx| this.note_bar_hover(&loc, *h, cx))
            })
            .on_mouse_move({
                let loc_move = loc.clone();
                cx.listener(move |this, _, _, cx| {
                if !chat!(this).msg_hover.on_panel() || chat!(this).msg_hover.leaving() {
                    this.note_bar_hover(&loc_move, true, cx);
                }
                // Redraw so the button under the pointer lights up.
                cx.notify();
                })
            })
            .absolute()
            // Anchored to the bubble's wrapper (so incoming messages, whose
            // column starts with the sender line, get the same placement as
            // our own): mostly above the bubble (its own hover keeps it
            // alive out there), overlapping only its top 10 px.
            .top(px(-22.))
            .map(|d| if from_right { d.right(px(0.)) } else { d.left(px(0.)) })
            .gap(px(1.))
            .p(px(3.))
            .rounded(px(8.))
            // (On the glass every overlay floats on, at the opacity the
            // settings give it.)
            .map(|d| t.glass_chip(d))
            .child(zone_recorder(&chat!(self).msg_hover.panel_zone));
        for key in self.top_reactions() {
            let mine = msg.reactions.iter().any(|(k, _, m)| *k == key && *m);
            let face = self.reaction_face(&key, 16.);
            bar = bar.child(
                // (An id of its own for each: they are told apart by it.)
                btn(&format!("bar-1-{key}"), &format!("React with {key}"))
                    .aria_toggled(if mine { gpui::Toggled::True } else { gpui::Toggled::False })
                    .when(mine, |d| d.bg(hover_bg))
                    .child(face)
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener({
                            let (msg_id, key) = (msg_id.clone(), key.clone());
                            move |this, _, _, cx| this.toggle_reaction(&msg_id, &key, !mine, cx)
                        }),
                    ),
            );
        }
        bar = bar.child(
            btn("bar-2", "Add a reaction").child(icon("smile-plus", 15., t.text_secondary)).on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener({
                    let msg_id = msg_id.clone();
                    move |this, e: &gpui::MouseDownEvent, window, cx| {
                        this.close_layer(overlay::Layer::MsgMenu, cx);
                        this.open_reaction_picker(msg_id.clone(), e.position, window, cx);
                    }
                }),
            ),
        );
        bar = bar.child(div().w(px(1.)).h(px(16.)).my_auto().bg(t.border));
        bar = bar.child(btn("bar-4", "Reply").child(icon("reply", 15., t.text_secondary)).on_mouse_down(
            gpui::MouseButton::Left,
            {
                let loc = loc.clone();
                cx.listener(move |this, _, _, cx| this.start_reply(loc.clone(), cx))
            },
        ));
        bar = bar.child(btn("bar-5", "Forward").child(icon("forward", 15., t.text_secondary)).on_mouse_down(
            gpui::MouseButton::Left,
            {
                let loc = loc.clone();
                cx.listener(move |this, _, window, cx| this.start_forward(loc.clone(), window, cx))
            },
        ));
        if from_me {
            bar = bar.child(btn("bar-3", "Edit").child(icon("pencil", 14., t.text_secondary)).on_mouse_down(
                gpui::MouseButton::Left,
                {
                    let loc = loc.clone();
                    cx.listener(move |this, _, _, cx| this.start_edit(loc.clone(), cx))
                },
            ));
        }
        bar = bar.child(btn("bar-6", "More").child(icon("more-horizontal", 15., t.text_secondary)).on_mouse_down(
            gpui::MouseButton::Left,
            {
                let loc_more = loc.clone();
                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| {
                this.close_layer(overlay::Layer::ReactionPicker, cx);
                // Just below the bar, so the menu doesn't cover the bar it
                // came from (the bar stays pinned while the menu is open).
                chat!(this).msg_menu = Some((loc_more.clone(), e.position + gpui::point(px(0.), px(18.))));
                cx.notify();
            })
            },
        ));
        // Not deferred: it is the last child of the bubble's column, so it
        // paints over the bubble, and it stays inside the list's clip (a
        // deferred bar drew over the header when its bubble was scrolled
        // partly under it).
        bar.into_any_element()
    }

    /// What a message contributes to a copy beyond its body, as the head
    /// of its first piece's spanning text (see `spanning_copy_text`): its
    /// name and time, and a quoted line naming where a forward came from
    /// or what a reply answers.
    pub(super) fn message_copy_context(&self, m: &MessageVm) -> String {
        let mut out = String::new();
        // The name and time are the message's copy heading, which every
        // piece of it carries (`message_heading`); only the forwarded-from
        // line leads the text.
        if let Some(fwd) = &m.forwarded {
            out.push_str(&self.forwarded_copy_line(fwd));
            out.push('\n');
        }
        out
    }

    /// A message's name-and-time line as a drag from the name copies it.
    pub(super) fn header_line(name: &str, time: &str) -> String {
        format!("{name} · {time}")
    }

    fn forwarded_copy_line(&self, fwd: &ForwardContext) -> String {
        let who = self.names.get(&fwd.sender_id).cloned().unwrap_or_else(|| "someone".into());
        let when = fwd.time.as_deref().map(short_time).unwrap_or_default();
        let when = if when.is_empty() { String::new() } else { format!(" · {when}") };
        format!("> ↪ Forwarded from **{who}**{when}")
    }

    /// The quoted reply's line in a copy spanning messages, and in a copy
    /// of the message: the quote's own participant carries it.
    pub(super) fn reply_copy_line(reply: &ReplyContext) -> String {
        let preview: String = reply.preview.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(100).collect();
        format!("> ↩ Replying to **{}**: {preview}", reply.author)
    }

    /// The whole message as "Copy message" puts it on the clipboard: the
    /// same pieces a drag from its name to its end would gather (name and
    /// time, the forwarded-from line, the quoted reply, the text), so the
    /// two ways of copying a message agree.
    pub(super) fn message_copy_text(&self, m: &MessageVm) -> String {
        let mut out = self.message_heading(m);
        out.push('\n');
        if let Some(fwd) = &m.forwarded {
            out.push_str(&self.forwarded_copy_line(fwd));
            out.push('\n');
        }
        if let Some(r) = &m.reply {
            out.push_str(&Self::reply_copy_line(r));
            out.push('\n');
        }
        if let Some(card) = &m.recording {
            out.push_str(&Self::recording_copy_line(card));
        } else {
            // The pictures, as their placeholders, where the text has
            // them; any the text has no place for after it.
            let pieces = super::html::split_pictures(&m.html);
            let mut text = String::new();
            for (i, piece) in pieces.iter().enumerate() {
                if i > 0 && i - 1 < m.images.len() {
                    if !text.is_empty() && !text.ends_with('\n') {
                        text.push('\n');
                    }
                    text.push_str(&Self::image_placeholder(i - 1, m.images.len()));
                    text.push('\n');
                }
                text.push_str(html_to_text(piece).trim());
            }
            for n in pieces.len().saturating_sub(1)..m.images.len() {
                if !text.is_empty() && !text.ends_with('\n') {
                    text.push('\n');
                }
                text.push_str(&Self::image_placeholder(n, m.images.len()));
            }
            out.push_str(text.trim());
        }
        out
    }

    /// A recording card's line in a copy.
    pub(super) fn recording_copy_line(card: &RecordingCard) -> String {
        let duration = card.duration.as_deref().map(|d| format!(" ({d})")).unwrap_or_default();
        format!("[Meeting recording: {}]({}){duration}", card.title, card.href)
    }

    /// The keys of the stand-in participants a message's header row (the
    /// name and time, or the time under our own), pictures, recording and
    /// standalone emoji select and copy by.
    pub(super) fn copy_handle_keys(m: &MessageVm) -> Vec<String> {
        let mut keys: Vec<String> = m.images.iter().map(|im| format!("img-{}-{}", m.id, im.id)).collect();
        keys.push(format!("hdr-{}", m.id));
        if m.recording.is_some() {
            keys.push(format!("rec-{}", m.id));
        }
        if !m.only_emoji.is_empty() {
            keys.push(format!("emoji-{}", m.id));
        }
        keys
    }

    /// Create the stand-in participants for `keys` that don't exist yet.
    pub(super) fn ensure_copy_handles(&mut self, keys: Vec<String>, cx: &mut Context<Self>) {
        for key in keys {
            chat!(self).copy_handles.entry(key).or_insert_with(|| gpui_base::TextSelectionHandle::new("", cx));
        }
    }

    /// The key every piece of `msg` shares in a copy, so its heading (name
    /// and time) goes out once ahead of them.
    /// The messages between a copy's first and last that it lacks (a drag
    /// across more than a screen of the transcript scrolls its middle past
    /// unpainted): each whole, from the pane that holds both ends.
    pub(super) fn fill_copy_gap(&self, gap: &gpui_base::CopyGap) -> Vec<gpui_base::CopyFill> {
        for pane in &self.panes {
            let keys: Vec<u64> = pane.messages.iter().map(Self::heading_key).collect();
            if !(keys.contains(&gap.first_key) && keys.contains(&gap.last_key)) {
                continue;
            }
            return pane
                .messages
                .iter()
                .zip(keys)
                .filter(|(_, key)| *key >= gap.first_key && *key <= gap.last_key && !gap.present.contains(key))
                .map(|(m, key)| {
                    let full = self.message_copy_text(m);
                    // The heading is its own line at the top; the copy adds it.
                    let text = full.split_once('\n').map(|(_, rest)| rest.to_string()).unwrap_or_default();
                    gpui_base::CopyFill { key, heading: SharedString::from(self.message_heading(m)), text }
                })
                .collect();
        }
        Vec::new()
    }

    pub(super) fn heading_key(msg: &MessageVm) -> u64 {
        msg.id.parse().unwrap_or_else(|_| {
            use std::hash::{Hash as _, Hasher as _};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            msg.id.hash(&mut h);
            h.finish()
        })
    }

    /// A message's heading in a copy: name and time.
    pub(super) fn message_heading(&self, msg: &MessageVm) -> String {
        let name = if msg.from_me { self.my_name.as_str() } else { msg.sender.as_str() };
        Self::header_line(name, &msg.time)
    }

    /// `child` (a message's name-and-time row, or the time under our own)
    /// as the message's header row: it copies nothing itself, but a
    /// selection reaching it copies the message's heading.
    /// Where the message at `ix` stands in its sender's run (see [`run_of`]).
    fn run_at(&self, ix: usize) -> Run {
        let messages = &chat!(self).messages;
        let (Some(prev), Some(msg)) = (ix.checked_sub(1).and_then(|p| messages.get(p)), messages.get(ix)) else { return Run::Starts };
        run_of(&RunPoint::of(prev), &RunPoint::of(msg), chat!(self).unread_divider_after)
    }

    pub(super) fn header_stand_in(&self, msg: &MessageVm, child: AnyElement) -> AnyElement {
        match chat!(self).copy_handles.get(&format!("hdr-{}", msg.id)) {
            Some(handle) => crate::ui::copy_stand_in::copy_stand_in(handle, "", "", child)
                .heading(Self::heading_key(msg), self.message_heading(msg))
                .heading_row()
                .into_any_element(),
            None => child,
        }
    }

    /// `child` as a selection participant copying `text` on its own and
    /// `spanning` within a wider selection, when its handle exists (it is
    /// made before the item renders); the bare child otherwise.
    pub(super) fn stand_in(&self, msg: &MessageVm, key: &str, text: impl Into<SharedString>, spanning: impl Into<SharedString>, child: AnyElement) -> AnyElement {
        match chat!(self).copy_handles.get(key) {
            Some(handle) => crate::ui::copy_stand_in::copy_stand_in(handle, text, spanning, child)
                .heading(Self::heading_key(msg), self.message_heading(msg))
                .into_any_element(),
            None => child,
        }
    }

    /// Records the composer overlay's painted bounds, and asks for another
    /// frame when its height changed: the list's bottom padding is taken
    /// from the record at render time, a frame behind, and the frame that
    /// would catch up is not otherwise requested.
    fn composer_zone_recorder(&self, cx: &mut Context<Self>) -> AnyElement {
        let zone = chat!(self).composer_zone.clone();
        let me = cx.entity_id();
        gpui::canvas(
            |_, _, _| (),
            move |bounds, _, _, cx| {
                // (Its width is the pane's, which pictures are fitted to.)
                let grew = zone.get().map(|b| b.size) != Some(bounds.size);
                zone.set(Some(bounds));
                if grew {
                    cx.notify(me);
                }
            },
        )
        .absolute()
        .inset_0()
        .into_any_element()
    }

    /// The day of the message at the top of `pane`'s transcript, when the
    /// divider that names it is out of view above: read from where the
    /// rows were last painted.
    fn top_day_label(&self, pane: Pane) -> Option<String> {
        let chat = self.chat_at(pane);
        let top = f32::from(chat.transcript_zone.get()?.top());
        let spans = chat.row_spans.borrow();
        // The first row any of which shows under the top edge's fade.
        let &(ix, row_top, _) = spans.iter().filter(|(_, _, bottom)| *bottom > top + 30.).min_by_key(|(ix, ..)| *ix)?;
        let day = day_label(&chat.messages.get(ix)?.iso)?;
        // The first of its day carries the divider, in view while the
        // row's top is.
        let heads_day = ix.checked_sub(1).and_then(|above| chat.messages.get(above)).is_none_or(|above| day_label(&above.iso).as_ref() != Some(&day));
        (!heads_day || row_top < top - 4.).then_some(day)
    }

    pub(super) fn render_transcript(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let pane = self.pane;
        let has_selection = chat!(self).selected.is_some();
        let sending = chat!(self).sending;
        let t = Theme::current(cx);
        // The calls recorded here, for a meeting's ended lines to lead to.
        if !self.recorded.listed {
            self.recorded.listed = true;
            self.recorded.entries = crate::call::record::entries();
        }
        // The day at the top, from where the rows were painted last frame;
        // this frame's rows note themselves afresh.
        let top_day = self.top_day_label(pane);
        // Shown only while the list scrolls, held and faded with its
        // scrollbar, so at rest the line under it is whole (Augie,
        // 2026-12-12).
        let day_shown = chat!(self).transcript_bar.shown(std::time::Instant::now());
        let day_pinned = top_day.is_some();
        chat!(self).row_spans.borrow_mut().clear();
        // The thread panel slides open like the sidebar; frames keep coming
        // through `frame_expected` while the tween is live. In a window too
        // narrow to hold it and a usable transcript beside it, the thread
        // takes the whole area instead (its close brings the channel back),
        // as the official client lays it out.
        let panel_w = self.prefs.thread_panel_w;
        let thread_w = match chat!(self).thread_slide.as_ref().and_then(|s| s.width_toward(panel_w)) {
            Some(w) => w,
            None => {
                chat!(self).thread_slide = None;
                panel_w
            }
        };
        if pane == Pane::Main && self.thread_takes_the_area() {
            chat!(self).thread_slide = None;
            if let Some(root) = chat!(self).open_thread.clone() {
                let panel = self.render_thread_panel(&root, self.chat_area_w, true, cx);
                return div().flex().flex_row().flex_1().min_w_0().h_full().child(panel);
            }
        }
        let thread_panel = chat!(self).open_thread.clone().map(|root| self.render_thread_panel(&root, thread_w, false, cx));

        self.debug_live_row();
        self.reconcile_transcript_list();
        self.note_receipt_lines();
        self.fetch_reaction_art(cx);
        if std::mem::take(&mut chat!(self).transcript_reset) {
            chat!(self).transcript_list.set_follow_mode(FollowMode::Tail);
        }
        // Endless history: nearing the top of what is loaded pulls the page
        // before it (15 items is about two viewports of headroom). Only once
        // the user has left the tail: a short chat sits with its first item
        // in view and would otherwise page its whole history in.
        if !chat!(self).messages.is_empty()
            && !chat!(self).transcript_list.is_following_tail()
            && chat!(self).transcript_list.logical_scroll_top().item_ix < 15
        {
            self.load_older_messages(cx);
        }
        let target = ScrollTarget::from(&chat!(self).transcript_list);

        // The list scrolls itself on wheel events; ours are eased along
        // Chromium's curve instead, so take the event ahead of it (capture
        // phase) from a layer over the list. The layer's hitbox blocks
        // nothing, but it is how the layer knows it is the topmost thing
        // under the pointer: whatever floats above the transcript (a
        // picker, a menu, a card, a viewer, a surface; each occludes)
        // stops the hit test before it, and keeps the wheel. A capture
        // listener fires regardless of what is on top, and without the
        // check it scrolled the chat behind the overlay.
        let wheel_capture = {
            let app = cx.entity();
            let target = target.clone();
            gpui::canvas(
                |bounds, window, _| window.insert_hitbox(bounds, gpui::HitboxBehavior::Normal),
                move |_, hitbox, window, _| {
                    let app = app.clone();
                    let target = target.clone();
                    window.on_mouse_event(move |e: &gpui::ScrollWheelEvent, phase, window, cx| {
                        if phase != gpui::DispatchPhase::Capture || !hitbox.should_handle_scroll(window) {
                            return;
                        }
                        let e = e.clone();
                        let size = window.viewport_size();
                        app.update(cx, |this, cx| {
                            this.enter(pane);
                            chat!(this).transcript_smooth.on_wheel(&target, &e, size, false);
                            cx.notify();
                        });
                        cx.stop_propagation();
                    });
                },
            )
            .absolute()
            .inset_0()
        };

        // The composer floats over the bottom of the transcript (as T3
        // Code's does), the messages scrolling under its glass and its
        // sides open, so the list keeps the overlay's height clear below
        // its last message and the jump button sits above it.
        let composer_h: f32 = chat!(self).composer_zone.get().map(|b| f32::from(b.size.height)).unwrap_or(0.);
        let group = chat!(self).selection_group;
        let column = v_flex()
            .flex_1()
            .min_w_0()
            .h_full()
            .relative()
            // What happens in the column happens to this pane.
            .child(self.pane_scope(pane, cx))
            .capture_key_down(cx.listener(move |this, _: &gpui::KeyDownEvent, _, _| this.enter(pane)))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        // The column's horizontal padding lives on this
                        // wrapper (the list lays its items out edge to edge);
                        // the vertical padding is an item's own bottom gap
                        // plus the list's top inset.
                        div()
                            .id("transcript")
                            .a11y_list("Messages")
                            .size_full()
                            // (The message box's gutter, so the two keep one edge
                            // at any width.)
                            .px(px(crate::ui::composer::SIDE_PAD))

                            .map(|d| self.autoscroll_on_middle_click(d, &target, cx))
                            .child(
                                list(
                                    chat!(self).transcript_list.clone(),
                                    cx.processor(move |this, ix: usize, _window, cx| {
                                        // Laid out after the render: the pane is set again here.
                                        this.enter(pane);
                                        this.render_message_item(ix, cx)
                                    }),
                                )
                                .size_full()
                                .pt(px(14.))
                                // Room below the last message for the composer
                                // overlay and the typing tab on its top
                                // edge (see `render_typing`).
                                .pb(px(composer_h + COMPOSER_AIR - self.last_reactions_room())),
                            ),
                    )
                    .child(wheel_capture)
                    // The link under the pointer, noted once the text has
                    // painted (which is when the text says which it is):
                    // where it differs from the one shown, the next frame
                    // shows it. Another pane's is left to that pane.
                    .child({
                        let app = cx.entity().downgrade();
                        let shown = self.hovered_link.clone();
                        gpui::canvas(
                            |_, _, _| (),
                            move |bounds, _, window, _| {
                                let pointer = window.mouse_position();
                                let here = bounds.contains(&pointer).then(|| AppRoot::link_in_text_at(pointer)).flatten();
                                let now = match (here, &shown) {
                                    (Some((text, url)), _) => {
                                        // (Where it already shows for this link, it stays.)
                                        let kept = shown.as_ref().filter(|(over, was, _)| *over == pane && *was == url).map(|(_, _, at)| *at);
                                        let at = link_tip_at(pointer, text, bounds, px(composer_h + 10.), link_tip_w(&url), kept);
                                        Some((pane, url, at))
                                    }
                                    (None, Some((over, _, _))) if *over == pane => None,
                                    (None, other) => other.clone(),
                                };
                                if now != shown {
                                    let app = app.clone();
                                    window.on_next_frame(move |_, cx| {
                                        app.update(cx, |this, cx| {
                                            this.hovered_link = now;
                                            cx.notify();
                                        })
                                        .ok();
                                    });
                                }
                            },
                        )
                        .absolute()
                        .inset_0()
                    })
                    // Where a link goes, in full, while the pointer is on
                    // it: an address drawn short is whole here, by the link.
                    .children(self.hovered_link.clone().filter(|(over, _, _)| *over == pane).map(|(_, url, at)| {
                        div()
                            .absolute()
                            .left(at.x)
                            .top(at.y)
                            .max_w(px(LINK_TIP_MAX_W))
                            .h(px(LINK_TIP_H))
                            .px(px(8.))
                            .flex()
                            .items_center()
                            .rounded(px(6.))
                            .map(|d| t.glass_chip(d))
                            .text_size(px(11.5))
                            .text_color(t.text_secondary)
                            .child(div().min_w_0().truncate().child(url))
                    }))
                    // What scrolls up under the header fades out there
                    // rather than being sliced by its edge.
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .right_0()
                            // (The same with a day pinned: its pill floats
                            // over the messages by itself. A band of the
                            // page's ground behind it, solid for the pill's
                            // height, read as a bar across the chat.)
                            .h(px(20.))
                            .bg(gpui::linear_gradient(180., gpui::linear_color_stop(t.canvas, 0.), gpui::linear_color_stop(Hsla { a: 0., ..t.canvas }, 1.))),
                    )
                    // The day of what is at the top, once its divider has
                    // scrolled away: a heading gives the time alone, and
                    // this says of which day.
                    .children(top_day.clone().filter(|_| day_shown > 0.0).map(|day| {
                        // A pill by itself, with no band or rule of its
                        // own under the header's: the messages scroll
                        // behind it.
                        // (On the glass the message box and the menus
                        // are made of: what is behind it shows through,
                        // blurred.)
                        div().absolute().top(px(6.)).left_0().right_0().flex().justify_center().opacity(day_shown).child(
                            t.glass_chip(div())
                                .h(px(22.))
                                .px(px(10.))
                                .flex()
                                .items_center()
                                .rounded_full()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(crate::theme::mix(t.text_secondary, t.text, 0.5))
                                .child(day),
                        )
                    }))
                    .child(zone_recorder(&chat!(self).transcript_zone))
                    // Painted after the rows: where they now are may name
                    // another day than the label drawn (the first frame, a
                    // scroll); then one more frame is asked for.
                    .child({
                        let app = cx.entity().downgrade();
                        gpui::canvas(
                            |_, _, _| (),
                            move |_, _, window, cx| {
                                let now = app.upgrade().and_then(|app| app.read(cx).top_day_label(pane));
                                if now != top_day {
                                    let app = app.clone();
                                    window.on_next_frame(move |_, cx| {
                                        app.update(cx, |_, cx| cx.notify()).ok();
                                    });
                                }
                            },
                        )
                        .absolute()
                        .size_0()
                    })
                    .child(crate::ui::scrollbar::vertical(&target, &chat!(self).transcript_bar))
                    // After the bar has seen this frame's scroll: where the
                    // day's pill should now show otherwise than it was drawn,
                    // one more frame (a scroll repaints the list alone).
                    .when(day_pinned, |d| {
                        let app = cx.entity().downgrade();
                        let bar = chat!(self).transcript_bar.clone();
                        d.child(
                            gpui::canvas(
                                |_, _, _| (),
                                move |_, _, window, _| {
                                    if (bar.shown(std::time::Instant::now()) - day_shown).abs() > 0.01 {
                                        let app = app.clone();
                                        window.on_next_frame(move |_, cx| {
                                            app.update(cx, |_, cx| cx.notify()).ok();
                                        });
                                    }
                                },
                            )
                            .absolute()
                            .size_0(),
                        )
                    })
                    // Under the lightbox the toast is drawn by the lightbox
                    // itself, above its backdrop.
                    .children(if self.lightbox.is_none() { self.render_toast(composer_h, cx) } else { None })
                    .when(chat!(self).file_drag_over && has_selection, |d| d.child(self.render_drop_zone(&t, cx)))
                    // Scrolled up into history: a way back to the newest.
                    // Scrolled up into history: the round button back to the
                    // newest, centred just above the composer.
                    .when(!chat!(self).messages.is_empty() && !chat!(self).transcript_list.is_following_tail(), |d| {
                        // On the glass every overlay floats on. The hover wash
                        // is flattened onto the glass's colour at the glass's
                        // own opacity: as a 5 % tint on its own it was the
                        // button's whole fill, and the messages showed sharp
                        // through it.
                        let glass = t.glass_surface().surface;
                        let washed = |by: f32| gpui::Hsla { a: glass.a, ..crate::theme::mix(gpui::Hsla { a: 1., ..glass }, gpui::Hsla { a: 1., ..t.overlay }, (t.overlay.a * by).min(1.)) };
                        let hover_bg = washed(1.);
                        // Pressed: a stronger fill, not a dimming of the button.
                        let active_bg = washed(2.5);
                        d.child(
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .bottom(px(composer_h + 10.))
                                .flex()
                                .justify_center()
                                .child(
                                    div()
                                        .id("jump-to-latest")
                                        .a11y_button("Jump to latest")
                                        // Over the transcript: a press on it is its own,
                                        // never also the message (a video's play) under it.
                                        .occlude()
                                        .size(px(34.))
                                        .rounded_full()
                                        .map(|d| t.glass_chip(d))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(move |d| d.bg(hover_bg))
                                        .active(move |d| d.bg(active_bg))
                                        .child(icon("chevron-down", 16., t.text_secondary))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            chat!(this).transcript_smooth.glide_to_end(&ScrollTarget::from(&chat!(this).transcript_list));
                                            cx.notify();
                                        })),
                                ),
                        )
                    })
                    // Right-click → Copy for selected message text. The text is
                    // captured when the menu opens: the later left-click on the
                    // menu item clears the window selection before any action
                    // could read it, so dispatching Copy would copy nothing.
                    // The composer overlay, painted last so it is over the
                    // list. Its open sides hold no hitbox: the messages
                    // beside the box are clicked and scrolled as usual.
                    .child(
                        v_flex()
                            .absolute()
                            .left_0()
                            .right_0()
                            .bottom_0()
                            .child(self.composer_zone_recorder(cx))
                            // (No ground of its own: the box is glass, and
                            // the messages scroll on under and beside it.)
                            .children(self.render_composer_dock(has_selection, cx))
                            .child(self.render_composer_view(has_selection, sending, cx)),
                    ),
            );
        div()
            .flex()
            .flex_row()
            .flex_1()
            .min_w_0()
            .h_full()
            // A selection begun in this transcript stays in it: the thread
            // pane and the main transcript share a window.
            .child(column.text_selection_group(group))
            .children(thread_panel)
            .children((pane == Pane::Main && self.members_panel_shown()).then(|| self.render_members_panel(cx)))
    }

    pub(super) fn render_message(
        &self,
        msg: &MessageVm,
        ix: usize,
        is_last_own: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if let Some(event) = &msg.call_event {
            return self.render_call_event(msg, event, cx);
        }
        if let Some(event) = &msg.member_event {
            return self.render_member_event(msg, event, cx);
        }
        // The hover "reactor" bar floats in this message's own top padding,
        // anchored to the bubble column so hovering beside the bubble does
        // nothing.
        // Deferred, so it would draw over the lightbox: not while that's open.
        let toolbar = (chat!(self).hovered_msg == Some(MsgLoc::Feed(ix)) && self.lightbox.is_none()).then(|| self.render_msg_toolbar(MsgLoc::Feed(ix), cx));
        let t = Theme::current(cx);
        let entity = cx.entity();
        let html = self.body_html(msg, cx);
        // Whether what it forwards is drawn in a box of its own, headed by
        // who it is from; else that line heads the message.
        let forward_boxed = msg.forwarded.is_some() && msg.recording.is_none() && super::html::split_forward(&html).is_some();
        let a11y_name = self.message_a11y_name(msg, &html);
        let on_link = move |url: &SharedString, event: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                // A right-click is for the context menu, not a visit (without
                // this it joined meetings); left and middle open, like a
                // browser.
                let activates = match event {
                    gpui::ClickEvent::Mouse(c) => {
                        matches!(c.up.button, gpui::MouseButton::Left | gpui::MouseButton::Middle)
                    }
                    gpui::ClickEvent::Keyboard(_) => true,
                    gpui::ClickEvent::Touch(t) => !t.long_press,
                };
                if !activates {
                    return;
                }
                if url.starts_with("mention:") {
                    return;
                }
                if is_meeting_link(url) {
                    entity.update(cx, |this, cx| this.start_call(url, None, cx));
                    return;
                }
                // A channel we're in opens here; one we aren't, in the
                // browser.
                let channel = channel_from_link(url).and_then(|id| entity.read(cx).find_chat(&id).map(|c| (id, c.title.clone())));
                match channel {
                    Some((id, title)) => entity.update(cx, |this, cx| this.select_conversation(id, title, cx)),
                    None => cx.open_url(url),
                }
        };
        // Code blocks are drawn apart from the prose: the HTML renderer would
        // flatten their whitespace and line breaks.
        // A selection spanning messages copies each as markdown: the
        // message's context (name, time, quoted reply) heads its first
        // piece's text, and every piece speaks for itself.
        let context = self.message_copy_context(msg);
        let image_only = msg.only_emoji.is_empty()
            && msg.reply.is_none()
            && msg.recording.is_none()
            && !msg.images.is_empty()
            && !msg.html.contains("<img")
            && html_to_text(&msg.html).trim().is_empty()
            // (A forwarded picture is drawn in the forward's box.)
            && !forward_boxed;
        // Every picture, each taken where the text places it, or under
        // the text when it places none.
        // (In a bubble with words, a picture has the bubble's width less
        // its padding: at the column's it ran out past the bubble's edge.)
        let picture_w = if self.prefs.own_bubbles && !image_only { READING_W - 2. * 12. } else { READING_W };
        // In a narrow pane (a thread beside its channel, a meeting's chat)
        // the column is narrower than that: a picture keeps to what the
        // pane has, as last laid out, past its gutters, the face beside
        // the message and a post's card. (The width the composer's zone
        // was painted at, which is the pane's: the list itself cannot be
        // asked while it is laying its rows out.)
        let pane_w = chat!(self).composer_zone.get().map_or(0., |zone| f32::from(zone.size.width));
        let in_card = self.pane != Pane::Thread && msg.thread_root.as_deref() == Some(msg.id.as_str());
        let room = pane_w - 2. * crate::ui::composer::SIDE_PAD - FACE - FACE_GAP - if in_card { 2. * 16. } else { 0. };
        let picture_w = if pane_w > 0. { picture_w.min(room.max(120.)) } else { picture_w };
        // (A file's or a link's card keeps to the same room, inside a
        // bubble's padding where there is one.)
        let card_room = if pane_w > 0. { (room - if self.prefs.own_bubbles { 2. * 12. } else { 0. }).max(120.) } else { f32::MAX };
        let mut pictures: Vec<Option<AnyElement>> = self
            .render_msg_images(msg, &t, picture_w, image_only.then(|| context.clone()), cx)
            .into_iter()
            .map(Some)
            .collect();
        let body = if let Some(card) = &msg.recording {
            let line = Self::recording_copy_line(card);
            let card = self.render_recording_card(msg, card, &t, cx);
            self.stand_in(msg, &format!("rec-{}", msg.id), line.clone(), format!("{context}{line}"), card)
        } else {
            let mut body_col = v_flex().gap(px(6.));
            // What a forward carries is boxed under who it is from, as the
            // official client has it, below the message sent with it.
            let mut forward_head = msg.forwarded.as_ref().filter(|_| forward_boxed).map(|fwd| self.render_forward_header(fwd, cx));
            let mut forward_box: Option<gpui::Div> = None;
            // The pictures sit in the text where they were sent: the body
            // is drawn in pieces with each picture between its two.
            for (n, (piece, quoted)) in body_pieces(&html, msg.forwarded.is_some()).into_iter().enumerate() {
                let lead = if n == 0 { context.as_str() } else { "" };
                let child = match piece {
                    // An image-only message draws no body column: its
                    // pictures stay bare (below) rather than going into
                    // the column that is not drawn.
                    BodyPiece::Picture(_) if image_only => continue,
                    BodyPiece::Picture(i) => match pictures.get_mut(i).and_then(Option::take) {
                        Some(picture) => picture,
                        None => continue,
                    },
                    BodyPiece::Text(segment) => match segment {
                        BodySegment::Html(h) => {
                            let key = format!("m-{}-{n}", msg.id);
                            let spanning = format!("{lead}{}", crate::util::html_to_markdown(&h));
                            // The state held in `body_states` when it has this
                            // text; a throwaway keyed one otherwise.
                            let view = match chat!(self).body_states.get(&key) {
                                Some((last, state)) if *last == h => TextView::new(state),
                                _ => TextView::html(SharedString::from(key), h),
                            };
                            view.selectable(true)
                                .spanning_copy_text(spanning)
                                .copy_heading(Self::heading_key(msg), self.message_heading(msg))
                                .style(Self::body_text_style(&t))
                                .on_link_click(on_link.clone())
                                .into_any_element()
                        }
                        BodySegment::Code { language, code } => {
                            self.render_code_block(CodeBlock { msg_id: &msg.id, heading: (Self::heading_key(msg), self.message_heading(msg)), n, language: language.as_deref(), code, lead }, &t, cx)
                        }
                    },
                };
                if quoted {
                    let boxed = forward_box.take().unwrap_or_else(|| Self::forward_box(&t).children(forward_head.take()));
                    forward_box = Some(boxed.child(child));
                } else {
                    body_col = body_col.children(forward_box.take()).child(child);
                }
            }
            // What was forwarded brings its files: their cards go in its
            // box, under its words, as the official client sets them (they
            // had stood under the box, as if the sender's own; the dialog a
            // forward is sent from attaches none).
            let forwarded_files = if forward_boxed { self.render_file_cards(msg, (card_room - FORWARD_BOX_INSET).max(120.), &t, cx) } else { Vec::new() };
            let forward_box = match forward_box {
                Some(boxed) => Some(boxed.children(forwarded_files)),
                // (A file forwarded with no words: the box is its alone.)
                None if !forwarded_files.is_empty() => Some(Self::forward_box(&t).children(forward_head.take()).children(forwarded_files)),
                None => None,
            };
            body_col.children(forward_box).into_any_element()
        };
        // Sending, Not sent, Sent or Seen under our newest message, and
        // Seen under the newest they have seen (`is_last_own` is either).
        let receipt: Option<Receipt> = if msg.pending {
            self.pending_receipt()
        } else {
            is_last_own.then(|| self.is_seen(msg)).flatten().map(|seen| if seen { Receipt::Seen } else { Receipt::Sent })
        };
        // On its way with no line to say so (see `pending_receipt`): its
        // words are faint until the service has it.
        let body = if msg.pending && receipt.is_none() { div().opacity(0.55).child(body).into_any_element() } else { body };
        // A receipt that was under this message and has moved on: its
        // line stays, empty (see `note_receipt_lines`).
        let receipt_held = receipt.is_none() && chat!(self).receipt_lines.1.contains(&msg.id);
        // In a group, who has read this far (a 1:1 needs no list).
        let seen_by: Vec<(String, String)> = match (receipt, chat!(self).selected.as_deref().and_then(|id| self.find_chat(id))) {
            (Some(Receipt::Seen), Some(chat)) if chat.user_id.is_none() && chat.member_ids.len() >= 2 => {
                let id_ms = msg.id.parse::<i64>().unwrap_or(i64::MAX);
                let mut people: Vec<(String, String)> = chat
                    .member_ids
                    .iter()
                    .filter(|id| chat!(self).read_by_member.get(*id).is_some_and(|ms| *ms >= id_ms))
                    .map(|id| (id.clone(), self.names.get(id).cloned().unwrap_or_else(|| "Unknown".into())))
                    .collect();
                people.sort_by_key(|(_, name)| name.to_lowercase());
                people
            }
            _ => Vec::new(),
        };
        // An emoji-only message plays each emoji's animated artwork bare (no
        // bubble), like Teams; until one loads, its still picture stands in.
        let emoji_run = || msg.only_emoji.iter().map(|key| (key, self.emoji_anim.get(key).cloned())).collect::<Vec<_>>();

        // An image-only message is just its images: no empty bubble, and the
        // images themselves are the hover and right-click target.
        // Your own messages read down the same column as everyone's,
        // under your name, unless you'd rather have them on the right in
        // bubbles (Settings, Appearance).
        let drawn_in = self.pane;
        // (A channel's post of yours is a card in the feed with everyone's,
        // as the official client sets it: not a bubble on the right.)
        let own_bubble = msg.from_me && self.prefs.own_bubbles && msg.thread_root.as_deref() != Some(msg.id.as_str());
        let align_end = own_bubble;
        // Pictures the text has no place for (sent after it, or by an
        // older client) go inside the bubble under the text, or stand
        // alone when there is no text; a little air above them either
        // way. Bare pictures are the message: the first carries its
        // context.
        let images: Vec<AnyElement> = pictures
            .into_iter()
            .flatten()
            .map(|img| div().pt(px(6.)).child(img).into_any_element())
            .collect();
        let (bubble_images, bare_images): (Vec<AnyElement>, Vec<AnyElement>) =
            if image_only { (Vec::new(), images) } else { (images, Vec::new()) };
        let mut file_cards = if forward_boxed { Vec::new() } else { self.render_file_cards(msg, card_room, &t, cx) };
        file_cards.extend(self.render_link_cards(msg, card_room, &t, cx));
        if own_bubble {
            // Our messages sent within minutes of each other are one run:
            // close together, timed once under the last.
            let messages = &chat!(self).messages;
            let follows = ix.checked_sub(1).and_then(|p| messages.get(p)).is_some_and(|prev| own_run_continues(&RunPoint::of(prev), &RunPoint::of(msg)));
            let followed = messages.get(ix + 1).is_some_and(|next| own_run_continues(&RunPoint::of(msg), &RunPoint::of(next)));
            // Own messages: right-aligned rounded bubble.
            return h_flex()
                .w_full()
                .justify_end()
                .child(
                    v_flex()
                        .relative()
                        .pt(px(if follows { 3. } else { 12. }))
                        .max_w(px(560.))
                        // Narrow transcripts (thread panel open): shrink and
                        // wrap rather than overflow off the left edge.
                        .min_w_0()
                        .max_w_full()
                        .items_end()
                        .gap(px(OWN_BUBBLE_GAP))
                        .when_some(msg.forwarded.as_ref().filter(|_| !forward_boxed), |d, fwd| {
                            d.child(self.render_forward_header(fwd, cx))
                        })
                        .child(
                            div()
                                .id(("hz", ix))
                                .when_some(a11y_name, |d, name| d.a11y_message(name))
                                .relative()
                                .min_w_0()
                                .max_w_full()
                                .when(chat!(self).hovered_msg == Some(MsgLoc::Feed(ix)), |d| d.child(zone_recorder(&chat!(self).msg_hover.anchor_zone)))
                                // The pointer leaving is this pane's news, wherever it went:
                                // the pane current then may be another (a thread beside a
                                // feed, left for the top bar in one move).
                                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                    let prev = this.pane;
                                    this.enter(drawn_in);
                                    this.note_hover(MsgLoc::Feed(ix), *h, cx);
                                    this.enter(prev);
                                }))
                                .on_mouse_move(cx.listener(move |this, _, _, cx| this.note_hover(MsgLoc::Feed(ix), true, cx)))
                                .on_mouse_down(
                                    gpui::MouseButton::Right,
                                    cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| this.open_msg_menu(MsgLoc::Feed(ix), e.position, cx)),
                                )
                                .child(
                                    v_flex()
                                        .gap(px(6.))
                                        .map(|col| if align_end { col.items_end() } else { col.items_start() })
                                        .when(!image_only, |col| {
                                            col.child(if !msg.only_emoji.is_empty() {
                                                // Fixed 40x40 slot whether the animated artwork has
                                                // loaded yet or not, so the swap never reflows the
                                                // transcript.
                                                {
                                                    let text = crate::util::html_to_markdown(&msg.html);
                                                    self.stand_in(msg, &format!("emoji-{}", msg.id), text.clone(), format!("{context}{text}"), emoji_run_el(&msg.id, emoji_run()))
                                                }
                                            } else {
                                                // The pixel max_w must be on the bubble itself: an
                                                // auto-width div sizes to max-content, so list-heavy
                                                // HTML would otherwise lay out unwrapped and overflow
                                                // the transcript (percentage caps collapse here since
                                                // the parent's width is content-determined).
                                                div()
                                                    .max_w(px(560.))
                                                    .rounded(px(12.))
                                                    // A recording card frames itself; no bubble around it.
                                                    .when(msg.recording.is_none(), |d| d.bg(t.message).px(px(12.)).py(px(8.)))
                                                    .line_height(px(BODY_LINE))
                                                    .text_size(px(BODY_TEXT))
                                                    .text_color(t.message_text)
                                                .when_some(msg.reply.as_ref(), |d, r| d.child(self.render_reply_card(msg, r, t)))
                                                    .children(self.subject_el(msg, &t))
                                                    .child(body)
                                                    .relative()
                                                    .children(self.flash_overlay(&msg.id, &t))
                                                    // Images sent with text sit inside the bubble,
                                                    // under it, as the official client lays them out.
                                                    .children(bubble_images)
                                                    .children(file_cards)
                                                    .into_any_element()
                                            })
                                        })
                                        .children(bare_images),
                                )
                                // Last, so it paints over the bubble (absolute;
                                // no part in the layout).
                                .children(toolbar),
                        )
                        .children(self.render_forced_color_note(msg, &t, cx))
                    .children(self.render_suggested_edit(msg, &t, cx))
                        .when(!msg.reactions.is_empty(), |d| d.child(reactions_under(self.render_reactions(msg, t, cx))))
                        .children(self.render_thread_pill(msg, &t, cx))
                        .when(!followed || receipt.is_some() || receipt_held, |d| d.child(
                            h_flex()
                                .gap(px(6.))
                                .items_center()
                                // (A line kept for a receipt that moved on,
                                // under a message timed further down.)
                                .when(followed && receipt_held, |d| d.invisible())
                                .child(self.header_stand_in(
                                    msg,
                                    timed(self.pane, msg, div().text_size(px(11.5)).text_color(t.text_tertiary).child(clock_time(msg))).into_any_element(),
                                ))
                                .when_some(receipt, |d, receipt| d.child(self.receipt_el(receipt, &seen_by, ix, &t, cx))),
                        )),
                )
                .into_any_element();
        }

        // Incoming: avatar on the left, sender + time header, then body. A
        // message that continues its sender's run goes under the run's
        // header, as the official client groups them.
        let run = self.run_at(ix);
        let continued = run != Run::Starts;
        // A channel's post: the way into its replies is a line under it.
        let post_footer = self.render_thread_pill(msg, &t, cx);
        // A message is its words under its sender's name, on the transcript
        // itself, as Slack and Discord set them: one column to read down,
        // not a column of tinted boxes. A channel's posts are a feed of the
        // same: each under its own author and time, its replies' line
        // under its words, a hairline before the next.
        let is_post = post_footer.is_some();
        let (run, continued) = if is_post { (Run::Starts, false) } else { (run, continued) };
        // With bubbles on (Settings, Appearance) someone else's words are
        // in one too, under their name, as the official client sets them.
        // A post is a card already and a recording frames itself.
        let bubble = self.prefs.own_bubbles && !is_post && msg.recording.is_none();
        // Your own are headed "You": in one column, that is what tells
        // yours from the rest at a glance (your picture is beside it).
        let (sender_name, sender_id) =
            if msg.from_me { (self.my_name.clone(), Some(self.my_id.clone())) } else { (msg.sender.clone(), msg.sender_id.clone()) };
        // Yours are headed "You", set as any other author's name is.
        let header_name = if msg.from_me { self.name_el("You") } else { self.name_el(&sender_name) };
        // A message inside a run has its time in the pictures' column,
        // shown while the pointer is on the message.
        let row_group = SharedString::from(format!("msg-row-{}", msg.id));
        let avatar = if continued {
            let at = chrono::DateTime::parse_from_rfc3339(&msg.iso).ok().map(|d| d.with_timezone(&chrono::Local).format("%-I:%M").to_string()).unwrap_or_default();
            div()
                .w(px(FACE))
                .flex_none()
                .pt(px(if run == Run::ContinuesLater { 12. } else { 7. } + if bubble { 0. } else { 7. }))
                .flex()
                .justify_end()
                .child(timed(self.pane, msg, div().invisible().group_hover(row_group.clone(), |d| d.visible()).text_size(px(10.)).text_color(t.text_tertiary).child(at)))
                .into_any_element()
        } else {
            let avatar = self.avatar_el(&self.shown_name(&sender_name), sender_id.as_deref().unwrap_or(&sender_name), sender_id.as_deref(), FACE, cx);
            // (A speaker's first message stands well off the one before it.)
            div().pt(px(if is_post { 16. } else { 20. })).child(self.person_anchor(avatar, sender_id.clone().unwrap_or_default(), sender_name.clone(), &msg.id, cx)).into_any_element()
        };
        // The message a picked Activity row is about, marked while its
        // conversation shows beside the feed.
        let picked = self.view == AppView::Activity && self.activity_peek_msg.as_deref() == Some(msg.id.as_str());
        // Whether ours went and was read: a quiet line of its own after the
        // message (and its reactions), never between two messages.
        let delivery = receipt
            .filter(|_| msg.from_me)
            .map(|receipt| self.receipt_el(receipt, &seen_by, ix, &t, cx))
            .or_else(|| receipt_held.then(|| div().invisible().text_size(px(11.5)).child("Seen").into_any_element()));
        h_flex()
            .group(row_group)
            .w_full()
            .gap(px(FACE_GAP))
            .items_start()
            // A post is a unit of its own: a faint ground under its author, its
            // words and its replies' line.
            // (As wide as the column it is in, the message box's and the
            // day's rule's; 16 inside it on every side.)
            .when(is_post, |d| d.px(px(16.)).pb(px(10.)).mb(px(14.)).rounded(px(10.)).bg(crate::theme::mix(t.canvas, t.text, 0.055)))
            .when(picked, |d| {
                // (The feed's open row has the same bar down its edge.)
                d.relative()
                    .child(div().absolute().top(px(8.)).bottom(px(-5.)).left(px(-10.)).right(px(-10.)).rounded(px(8.)).bg(crate::theme::mix(t.canvas, t.text, 0.07)))
                    .child(div().absolute().top(px(12.)).bottom(px(-1.)).left(px(-10.)).w(px(3.)).rounded(px(2.)).bg(t.text))
            })
            .child(avatar)
            .child(
                v_flex()
                    .relative()
                    // (In one column a run's messages stand apart by more
                    // than a line's leading, or they read as the lines of
                    // one message; bubbles are told apart by their edges.)
                    .pt(px(match run {
                        _ if is_post => 14.,
                        Run::Starts => 18.,
                        Run::ContinuesLater => if bubble { 8. } else { 15. },
                        // (More than the break between two paragraphs of one.)
                        Run::Continues => if bubble { 3. } else { 10. },
                    }))
                    // (A post's words and its replies' line run the card's width.)
                    .when(is_post, |d| d.flex_1())
                    // Narrow transcripts (the thread panel): shrink and wrap
                    // rather than run off the right edge, as own messages do.
                    .min_w_0()
                    .max_w_full()
                    .items_start()
                    .gap(px(if bubble { BUBBLE_COLUMN_GAP } else { WORDS_COLUMN_GAP }))
                    .when(!continued, |col| {
                        col.child(self.header_stand_in(
                            msg,
                            h_flex()
                                .gap(px(6.))
                                .items_baseline()
                                .child(
                                    div()
                                        .text_size(px(14.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(t.text)
                                        .child(header_name),
                                )
                                .child(timed(self.pane, msg, div().text_size(px(12.)).text_color(t.text_tertiary).child(clock_time(msg))))
                                .into_any_element(),
                        ))
                    })
                    .when_some(msg.forwarded.as_ref().filter(|_| !forward_boxed), |d, fwd| {
                        d.child(self.render_forward_header(fwd, cx))
                    })
                    .child(
                        div()
                            .id(("hz-in", ix))
                            .when_some(a11y_name, |d, name| d.a11y_message(name))
                            .relative()
                            .min_w_0()
                            .max_w_full()
                            .when(chat!(self).hovered_msg == Some(MsgLoc::Feed(ix)), |d| d.child(zone_recorder(&chat!(self).msg_hover.anchor_zone)))
                            // The pointer leaving is this pane's news, wherever it went:
                                // the pane current then may be another (a thread beside a
                                // feed, left for the top bar in one move).
                                .on_hover(cx.listener(move |this, h: &bool, _, cx| {
                                    let prev = this.pane;
                                    this.enter(drawn_in);
                                    this.note_hover(MsgLoc::Feed(ix), *h, cx);
                                    this.enter(prev);
                                }))
                            .on_mouse_move(cx.listener(move |this, _, _, cx| this.note_hover(MsgLoc::Feed(ix), true, cx)))
                            .on_mouse_down(
                                gpui::MouseButton::Right,
                                cx.listener(move |this, e: &gpui::MouseDownEvent, _, cx| this.open_msg_menu(MsgLoc::Feed(ix), e.position, cx)),
                            )
                            .child(
                                v_flex()
                                    .gap(px(6.))
                                    .map(|col| if align_end { col.items_end() } else { col.items_start() })
                                    .when(!image_only, |col| {
                                        col.child(if !msg.only_emoji.is_empty() {
                                            {
                                                    let text = crate::util::html_to_markdown(&msg.html);
                                                    self.stand_in(msg, &format!("emoji-{}", msg.id), text.clone(), format!("{context}{text}"), emoji_run_el(&msg.id, emoji_run()))
                                                }
                                        } else {
                                            div()
                                                // A reading width, some 70 letters a line; a
                                                // bubble's is its own.
                                                .max_w(px(if bubble { 560. } else { READING_W }))
                                                .when(bubble, |d| d.rounded(px(12.)).bg(incoming_surface(&t)).px(px(12.)).py(px(8.)))
                                                // (A quote that opens a message in one column
                                                // stands as far under the name as a line's
                                                // letters do.)
                                                .when(!bubble && msg.html.trim_start().starts_with("<blockquote"), |d| d.pt(px(4.)))
                                                .line_height(px(BODY_LINE))
                                                .text_size(px(BODY_TEXT))
                                                .text_color(t.text)
                                                .when_some(msg.reply.as_ref(), |d, r| d.child(self.render_reply_card(msg, r, t)))
                                                .children(self.subject_el(msg, &t))
                                                    .child(body)
                                                    .relative()
                                                    .children(self.flash_overlay(&msg.id, &t))
                                                .children(bubble_images)
                                                .children(file_cards)
                                                .into_any_element()
                                        })
                                    })
                                    // The post's replies: a line under its words,
                                    // on their left edge.
                                    .children(post_footer.map(|footer| div().w_full().mt(px(-4.)).child(footer)))
                                    .children(bare_images),
                            )
                            .children(toolbar),
                    )
                    .children(self.render_forced_color_note(msg, &t, cx))
                    .children(self.render_suggested_edit(msg, &t, cx))
                    // Under a message: its reactions, then whether ours went
                    // and was read on a line of its own (beside the
                    // reactions it read as one of them).
                    .when(!msg.reactions.is_empty() || delivery.is_some(), |d| {
                        let reactions = (!msg.reactions.is_empty()).then(|| self.render_reactions(msg, t, cx));
                        if bubble {
                            d.children(reactions.map(reactions_under)).children(delivery)
                        } else {
                            d.child(v_flex().mt(px(UNDER_WORDS)).gap(px(UNDER_WORDS)).items_start().children(reactions.map(reactions_row)).children(delivery))
                        }
                    }),
            )
            .into_any_element()
    }

    /// The note under a message whose markup forces a colour: the
    /// transcript draws no such colour, so the message reads here as any
    /// other while a colleague may see near-white words on a white page
    /// (text pasted into the phone's Teams from a dark app keeps that
    /// app's text colour). On one of ours, Remove sends it back without.
    fn render_forced_color_note(&self, msg: &MessageVm, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let first = msg.forced_colors.first()?;
        let colors = match msg.forced_colors.len() {
            1 => first.clone(),
            n => format!("{first} and {} more", n - 1),
        };
        // (An edit of a message that names people tells them again: Julian
        // asked whether he had just been tagged, 2026-11-20.)
        let about = match (msg.from_me, msg.mentions.is_empty()) {
            (true, true) => "Others see this message in that colour, whatever their theme: near-white words are unreadable on a light one. Not drawn here. Remove edits the message to its words alone.",
            (true, false) => "Others see this message in that colour, whatever their theme: near-white words are unreadable on a light one. Not drawn here. Remove edits the message to its words alone, which notifies the people it mentions again.",
            (false, _) => "The sender gave this message that colour. It is not drawn here.",
        };
        let id = msg.id.clone();
        let hover_bg = t.overlay;
        Some(
            h_flex()
                .id(SharedString::from(format!("forced-color-{}", msg.id)))
                .mt(px(UNDER_WORDS))
                .gap(px(5.))
                .items_center()
                .text_size(px(11.5))
                .text_color(t.text_tertiary)
                .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(about).build(window, cx))
                .child(icon("triangle-alert", 12., t.text_tertiary))
                .child(format!("Has a forced colour ({colors})"))
                .when(msg.from_me && !msg.pending, |d| {
                    d.child(
                        div()
                            .id(SharedString::from(format!("forced-color-remove-{}", msg.id)))
                            .a11y_button("Remove forced colours")
                            .px(px(5.))
                            .rounded(px(5.))
                            .text_color(t.link())
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover_bg))
                            .active(|d| d.opacity(0.65))
                            .child("Remove")
                            .on_click(cx.listener(move |this, _, _, cx| this.remove_forced_colors(&id, cx))),
                    )
                })
                .into_any_element(),
        )
    }

    /// Edit one of our messages to force no colour (see
    /// `TeamsClient::remove_forced_colors`), then read the transcript again.
    fn remove_forced_colors(&mut self, msg_id: &str, cx: &mut Context<Self>) {
        let Some(conv) = self.locate_by_id(msg_id).and_then(|loc| self.loc_conv(&loc)) else { return };
        let client = self.client.clone();
        let id = msg_id.to_string();
        let pane = self.pane;
        self.spawn_api(cx, async move { client.remove_forced_colors(&conv, &id).await }, move |this, result, cx| {
            this.enter(pane);
            match result {
                Ok(_) => this.load_messages(true, cx),
                Err(e) => this.status = Some(format!("The colour was not removed: {e}")),
            }
            cx.notify();
        });
    }

    /// Who a forward is from and when they said it, as the official client
    /// heads what was forwarded: the arrow, their face, their name and the
    /// time, a click on it opening the original where we can reach it.
    pub(super) fn render_forward_header(&self, fwd: &ForwardContext, cx: &mut Context<Self>) -> AnyElement {
        let name = self.names.get(&fwd.sender_id).cloned().unwrap_or_else(|| "someone".into());
        let when = fwd.time.as_deref().map(short_time).unwrap_or_default();
        let thread = fwd.thread_id.clone();
        let target = fwd.message_id.clone();
        let title = name.clone();
        self.forward_heading(&name, &fwd.sender_id, when, cx)
            .id(SharedString::from(format!("fwd-{}", fwd.sender_id)))
            .when(thread.is_some(), |d| {
                let t = Theme::current(cx);
                d.cursor_pointer().hover(|d| d.text_color(t.link())).on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(tid) = thread.clone() {
                        this.jump_to_message(tid, target.clone(), title.clone(), cx);
                    }
                }))
            })
            .into_any_element()
    }

    /// The line over what is forwarded, in a message and in the forward
    /// dialog.
    pub(super) fn forward_heading(&self, name: &str, sender_id: &str, when: String, cx: &mut Context<Self>) -> gpui::Div {
        let t = Theme::current(cx);
        h_flex()
            .gap(px(6.))
            .items_center()
            .text_size(px(12.))
            .text_color(t.text_tertiary)
            // (The toolbar's own Forward glyph: the arrow as a letter is
            // drawn from the emoji font.)
            .child(icon("forward", 13., t.text_tertiary).flex_none())
            .child(self.avatar_el(&self.shown_name(name), sender_id, Some(sender_id), 18., cx))
            .child(div().text_color(t.text_secondary).child(self.name_el(name)))
            .child(when)
    }

    /// The box what is forwarded stands in, like a quoted reply's.
    pub(super) fn forward_box(t: &Theme) -> gpui::Div {
        v_flex().w_full().pl(px(10.)).pr(px(10.)).py(px(7.)).gap(px(6.)).rounded(px(8.)).bg(t.inset).border_l_2().border_color(t.border_strong)
    }
}

/// How much narrower than its message a forward's box leaves what is in
/// it: its padding either side and its left rule.
const FORWARD_BOX_INSET: f32 = 10. + 10. + 2.;

/// Someone else's bubble: a neutral step off the transcript, the canvas
/// lifted toward the text rather than the palette's card (which a tinted
/// palette colours like your own bubble), so whose is whose reads at a
/// glance and not by side alone.
fn incoming_surface(t: &Theme) -> Hsla {
    crate::theme::mix(t.canvas, t.text, if t.is_dark { 0.075 } else { 0.05 })
}

/// A message's reactions under its bubble, at the bubble's edge with four
/// clear rows between the two (its column's gap closes two of the seven
/// it sets): over the edge by a couple of pixels they read as a slip, not
/// as the bubble's.
fn reactions_under(reactions: impl IntoElement) -> gpui::Div {
    reactions_row(reactions).mt(px(UNDER_BUBBLE))
}

/// The messages with a receipt's line (see `AppRoot::note_receipt_lines`):
/// `held` is those since the last message became `held.0`, `now` those a
/// receipt stands under at present, `last` the last message's id. While
/// the last message is the same one, a line once had is kept; a new last
/// message starts over from `now`.
fn receipt_lines_after(held: (Option<String>, Vec<String>), last: Option<String>, now: Vec<String>) -> (Option<String>, Vec<String>) {
    let (since, mut lines) = held;
    if since != last {
        return (last, now);
    }
    for id in now {
        if !lines.contains(&id) {
            lines.push(id);
        }
    }
    (last, lines)
}

/// A message's reactions in a row of one height (`REACTIONS_H`).
fn reactions_row(reactions: impl IntoElement) -> gpui::Div {
    div().h(px(REACTIONS_H)).flex().items_center().child(reactions)
}

/// The room between a bubble and the reactions under it.
const UNDER_BUBBLE: f32 = 1.;
/// The gap our own bubble's column sets between its parts.
const OWN_BUBBLE_GAP: f32 = 2.;
/// The gap between the parts of someone else's message: in a bubble, and
/// as words under their name.
const BUBBLE_COLUMN_GAP: f32 = 3.;
const WORDS_COLUMN_GAP: f32 = 1.;
/// The room between a message's words and what is under them (its
/// reactions, its receipt), and between those two.
const UNDER_WORDS: f32 = 3.;

/// A message's time: today's the time of day alone (its divider says
/// "Today"), an older one's with its date too, which its divider may be
/// scrolled away from.
fn clock_time(msg: &MessageVm) -> String {
    // The time alone: the day is its divider's.
    match chrono::DateTime::parse_from_rfc3339(&msg.iso).map(|d| d.with_timezone(&chrono::Local)) {
        Ok(d) => d.format("%-I:%M %p").to_string(),
        Err(_) => msg.time.clone(),
    }
}

/// A moment's day and time in full, as the tip on a message's time says
/// it (the time drawn is the time alone: the day is its divider's, which
/// may be far up the transcript).
fn in_full<Tz: chrono::TimeZone>(at: &chrono::DateTime<Tz>) -> String
where
    Tz::Offset: std::fmt::Display,
{
    at.format("%A, %B %-d, %Y at %-I:%M %p").to_string()
}

/// A message's time as drawn, with its day and time in full shown while
/// the pointer rests on it.
fn timed(pane: Pane, msg: &MessageVm, time: gpui::Div) -> gpui::Stateful<gpui::Div> {
    let whole = chrono::DateTime::parse_from_rfc3339(&msg.iso).ok().map(|d| SharedString::from(in_full(&d.with_timezone(&chrono::Local))));
    time.id(SharedString::from(format!("time-{}-{}", pane as usize, msg.id)))
        .when_some(whole, |d, whole| d.tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(whole.clone()).build(window, cx)))
}

#[cfg(test)]
mod time_tests {
    #[test]
    fn a_time_in_full_names_its_day() {
        let at = chrono::DateTime::parse_from_rfc3339("2026-11-24T09:00:41-06:00").expect("a date");
        assert_eq!(super::in_full(&at), "Tuesday, November 24, 2026 at 9:00 AM");
    }
}

#[cfg(test)]
mod receipt_line_tests {
    use super::receipt_lines_after;

    #[test]
    fn a_receipts_line_is_kept_until_the_next_message_comes() {
        let ids = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<Vec<_>>();
        // A was seen; B, our newest, says Sent: a line under each.
        let held = receipt_lines_after((None, Vec::new()), Some("B".into()), ids(&["B", "A"]));
        assert_eq!(held, (Some("B".into()), ids(&["B", "A"])));
        // They read B: Seen is B's alone, and A keeps its line.
        let held = receipt_lines_after(held, Some("B".into()), ids(&["B"]));
        assert_eq!(held, (Some("B".into()), ids(&["B", "A"])));
        // The next message: A's line closes as the transcript moves anyway.
        let held = receipt_lines_after(held, Some("C".into()), ids(&["B"]));
        assert_eq!(held, (Some("C".into()), ids(&["B"])));
    }
}

#[cfg(test)]
mod link_tests {
    use super::shortened_links;

    /// A long bare address is drawn short and paired with the whole of it;
    /// a short one, and a link with words of its own, are left alone.
    #[test]
    fn long_bare_addresses_are_drawn_short_and_copied_whole() {
        let long = "https://ask-git-margot-pending-tols-larkspur.vercel.app/chat/00000000-0000-4000-8000-0000000e7d7f";
        let html = format!(
            "<p>See <a href=\"{long}\" title=\"{long}\">{long}</a>, <a href=\"https://larkspur.example/a?b=1&amp;c=2\">https://larkspur.example/a?b=1&amp;c=2</a> and <a href=\"{long}\">the chat</a>.</p>"
        );
        let (shown, pairs) = shortened_links(&html);
        let short = "ask-git-margot-pending-tols-larkspur.vercel.app/chat/…e7d7f";
        assert_eq!(pairs, vec![(short.to_string(), long.to_string()), ("larkspur.example/a?b=1&c=2".to_string(), "https://larkspur.example/a?b=1&c=2".to_string())]);
        assert_eq!(
            shown,
            format!(
                "<p>See <a href=\"{long}\" title=\"{long}\">{short}</a>, <a href=\"https://larkspur.example/a?b=1&amp;c=2\">larkspur.example/a?b=1&amp;c=2</a> and <a href=\"{long}\">the chat</a>.</p>"
            )
        );
        assert_eq!(shortened_links("<p>no links, an ellipsis…</p>"), ("<p>no links, an ellipsis…</p>".to_string(), Vec::new()));
        // A long site name with no path, and a long path on a short site.
        // A site's name is whole where a line has room for it; a longer one is cut between its words.
        assert_eq!(super::short_address("https://ask-git-margot-pending-tols-larkspur.vercel.app").as_deref(), Some("ask-git-margot-pending-tols-larkspur.vercel.app"));
        assert_eq!(
            super::short_address("https://ask-git-t3-margot-pending-tols-and-more-of-the-same-larkspur.vercel.app").as_deref(),
            Some("ask-git-t3-margot-…-larkspur.vercel.app")
        );
        assert_eq!(
            super::short_address("https://ask.larkspur.example/chat/00000000-0000-4000-8000-0000000e6b66").as_deref(),
            Some("ask.larkspur.example/chat/…e6b66")
        );
        assert_eq!(super::short_address("https://larkspur.example/apartments").as_deref(), Some("larkspur.example/apartments"));
        assert_eq!(super::short_address("larkspur.example/apartments"), None);
        // A mention of you is marked in its link and set between its box's spaces; another's is left as it is.
        assert_eq!(
            super::mention_chips("<p><a href=\"mention:0\">Celeste Byron</a> and <a href=\"mention:1\">Julian</a>, see <a href=\"https://x.io\">x</a></p>", "Celeste Byron", false),
            "<p><a href=\"mention:0#me\">\u{202f}\u{202f}Celeste Byron\u{202f}\u{202f}</a> and <a href=\"mention:1\">Julian</a>, see <a href=\"https://x.io\">x</a></p>"
        );
        // In a bubble no chip colour reads on, the others are marked for the text's colour.
        assert_eq!(
            super::mention_chips("<p><a href=\"mention:0\">Celeste Byron</a> and <a href=\"mention:1\">Julian</a></p>", "Celeste Byron", true),
            "<p><a href=\"mention:0#me\">\u{202f}\u{202f}Celeste Byron\u{202f}\u{202f}</a> and <a href=\"mention:1#text\">Julian</a></p>"
        );
        // Inline code has room either side of it; a code block has none.
        assert_eq!(
            super::pad_inline_code("<p>run <code>a()</code></p><pre class=\"x\"><code>b()</code></pre>"),
            "<p>run \u{202f}\u{202f}<code>a()</code>\u{202f}\u{202f}</p><pre class=\"x\"><code>b()</code></pre>"
        );
    }
}

/// Whether `next` is ours and follows our `prev` within five minutes the
/// same day: the two are one run, timed once, under its last message.
fn own_run_continues(prev: &RunPoint, next: &RunPoint) -> bool {
    if !(prev.from_me && next.from_me) || prev.event || next.event {
        return false;
    }
    let at = |iso: &str| chrono::DateTime::parse_from_rfc3339(iso).ok().map(|d| d.with_timezone(&chrono::Local));
    match (at(prev.iso), at(next.iso)) {
        (Some(a), Some(b)) => a.date_naive() == b.date_naive() && b >= a && b - a <= chrono::Duration::minutes(5),
        _ => false,
    }
}

/// What deciding a sender's run reads of a message.
struct RunPoint<'a> {
    from_me: bool,
    /// A meeting's or the roster's line, not a message.
    event: bool,
    sender: Option<&'a str>,
    /// The message id, its time in ms.
    at: i64,
    iso: &'a str,
}

impl<'a> RunPoint<'a> {
    fn of(m: &'a MessageVm) -> Self {
        RunPoint { from_me: m.from_me, event: m.call_event.is_some() || m.member_event.is_some(), sender: m.sender_id.as_deref(), at: m.id.parse().unwrap_or(0), iso: &m.iso }
    }
}

/// Where a message from someone else stands in its sender's run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Run {
    /// It starts one: avatar, name and time.
    Starts,
    /// It follows within five minutes: under the run's header, no header
    /// of its own.
    Continues,
    /// It follows within a quarter of an hour: under the run's avatar and
    /// name, its own time on a quiet line. Past that the sender is named
    /// again.
    ContinuesLater,
}

/// Whether the new-messages line stands before a message (each one given
/// as whether it is ours, and when): it is from someone else, past where
/// the chat had been read, and the first such. What they write after we
/// have answered is new too, but the line is drawn once.
fn opens_unread(earlier: impl DoubleEndedIterator<Item = (bool, i64)>, (from_me, at): (bool, i64), read_until: i64) -> bool {
    !from_me && at > read_until && earlier.rev().find(|(ours, _)| !ours).is_none_or(|(_, before)| before <= read_until)
}

/// Where `msg` stands after `prev`: in `prev`'s run when it's from the same
/// person within a quarter of an hour, with nothing between them (a
/// meeting's line, the new-messages line past `unread_after`).
fn run_of(prev: &RunPoint, msg: &RunPoint, unread_after: Option<i64>) -> Run {
    // Ours are one sender (they carry no id of their own), anyone else's
    // by their id.
    if prev.event || msg.event || prev.from_me != msg.from_me || (!msg.from_me && (msg.sender.is_none() || prev.sender != msg.sender)) {
        return Run::Starts;
    }
    if unread_after.is_some_and(|after| prev.at <= after && msg.at > after) {
        return Run::Starts;
    }
    let at = |iso: &str| chrono::DateTime::parse_from_rfc3339(iso).ok().map(|d| d.with_timezone(&chrono::Local));
    match (at(prev.iso), at(msg.iso)) {
        (Some(a), Some(b)) if a.date_naive() == b.date_naive() && b >= a => {
            let gap = b - a;
            if gap <= chrono::Duration::minutes(5) {
                Run::Continues
            } else if gap <= chrono::Duration::minutes(60) {
                Run::ContinuesLater
            } else {
                Run::Starts
            }
        }
        _ => Run::Starts,
    }
}

/// A post whose first bold line reads as a heading (a paragraph that
/// opens with a bold run of a dozen letters or more, alone on its line and
/// not a label ending in a colon) has that line set as a title: the body's
/// size, heavier, on a line of its own (a step under the header's own
/// title). Posts carry no subject of their own when written this way.
fn post_title(html: &str) -> String {
    let mut from = 0;
    while let Some(at) = html[from..].find("<p><strong>").map(|at| at + from) {
        let inner = at + "<p><strong>".len();
        let Some(close) = html[inner..].find("</strong>").map(|c| c + inner) else { break };
        let after = &html[close + "</strong>".len()..];
        let title = &html[inner..close];
        let text = crate::util::html_to_text(title);
        let letters = text.trim().chars().count();
        // What follows the bold run: a line break (the paragraph goes on)
        // or the paragraph's end.
        let rest = if let Some(rest) = after.strip_prefix("<br>") {
            Some(format!("<p>{}", rest.trim_start()))
        } else {
            after.strip_prefix("</p>").map(str::to_string)
        };
        match rest {
            Some(rest) if (12..=90).contains(&letters) && !text.trim().ends_with(':') && !title.contains("<br") => {
                return format!("{}<h5>{title}</h5>{rest}", &html[..at]);
            }
            _ => from = close,
        }
    }
    html.to_string()
}

#[cfg(test)]
mod post_title_tests {
    use super::post_title;

    #[test]
    fn a_posts_bold_line_becomes_its_title() {
        assert_eq!(post_title("<p>Hi all</p><p><strong>Margot: pending TOLs (#263)</strong><br>\r\nAsk can count them.</p>"), "<p>Hi all</p><h5>Margot: pending TOLs (#263)</h5><p>Ask can count them.</p>");
        assert_eq!(post_title("<p><strong>Release notes for today</strong></p><p>Body</p>"), "<h5>Release notes for today</h5><p>Body</p>");
        // A label before its value, a short bold word and bold inside a sentence stay as they are.
        for same in ["<p><strong>User story:</strong> ADO 5978</p>", "<p><strong>Note</strong><br>Body</p>", "<p><strong>Margot: pending TOLs (#263)</strong> is ready</p>"] {
            assert_eq!(post_title(same), same);
        }
    }
}

#[cfg(test)]
mod link_tip_tests {
    use super::{LINK_TIP_GAP, LINK_TIP_H, link_tip_at};
    use gpui::{Bounds, point, px, size};

    #[test]
    fn a_links_address_is_under_its_line_at_the_pointer_and_over_it_above_the_composer() {
        let transcript = Bounds::new(point(px(300.), px(50.)), size(px(800.), px(600.)));
        let floor = px(90.);
        let width = px(280.);
        // A line of text mid-transcript: under it, at the pointer.
        let line = Bounds::new(point(px(500.), px(200.)), size(px(400.), px(21.)));
        let at = link_tip_at(point(px(560.), px(210.)), line, transcript, floor, width, None);
        assert_eq!(at, point(px(260.), px(171. + LINK_TIP_GAP)));
        // Moving along the link leaves it where it is.
        assert_eq!(link_tip_at(point(px(700.), px(212.)), line, transcript, floor, width, Some(at)), at);
        // The transcript scrolling under the pointer takes it with the line.
        let scrolled = Bounds::new(point(px(500.), px(190.)), size(px(400.), px(21.)));
        assert_eq!(link_tip_at(point(px(700.), px(200.)), scrolled, transcript, floor, width, Some(at)), point(at.x, at.y - px(10.)));
        // The last line before the composer: over it.
        let last = Bounds::new(point(px(500.), px(530.)), size(px(400.), px(21.)));
        let over = link_tip_at(point(px(560.), px(540.)), last, transcript, floor, width, None);
        assert_eq!(over.y, px(480. - LINK_TIP_GAP - LINK_TIP_H));
        // Near the right side: kept within it.
        let right = link_tip_at(point(px(1080.), px(210.)), line, transcript, floor, width, None);
        assert_eq!(right.x, px(800. - 280. - 8.));
        // In a paragraph of several lines, the pointer says which line.
        let paragraph = Bounds::new(point(px(500.), px(200.)), size(px(400.), px(84.)));
        let within = link_tip_at(point(px(560.), px(250.)), paragraph, transcript, floor, width, None);
        assert_eq!(within, point(px(260.), px(212. + LINK_TIP_GAP)));
        assert_eq!(link_tip_at(point(px(600.), px(256.)), paragraph, transcript, floor, width, Some(within)), within);
    }
}

#[cfg(test)]
mod run_tests {
    use super::*;

    fn point<'a>(sender: &'a str, iso: &'a str, at: i64) -> RunPoint<'a> {
        RunPoint { from_me: false, event: false, sender: Some(sender), at, iso }
    }

    #[test]
    fn a_senders_messages_go_under_one_header_for_an_hour_with_later_ones_timed() {
        let first = point("julian", "2026-11-06T17:18:00-06:00", 1);
        assert_eq!(run_of(&first, &point("julian", "2026-11-06T17:21:00-06:00", 2), None), Run::Continues);
        assert_eq!(run_of(&first, &point("julian", "2026-11-06T17:30:00-06:00", 2), None), Run::ContinuesLater, "12 minutes on keeps the run, with its time");
        assert_eq!(run_of(&first, &point("julian", "2026-11-06T17:35:00-06:00", 2), None), Run::ContinuesLater, "17 minutes on is the run still");
        assert_eq!(run_of(&first, &point("julian", "2026-11-06T18:19:00-06:00", 2), None), Run::Starts, "over an hour on names the sender again");
        assert_eq!(run_of(&first, &point("julian", "2026-11-07T09:00:00-06:00", 2), None), Run::Starts, "the next day starts a new run");
        assert_eq!(run_of(&first, &point("dan", "2026-11-06T17:19:00-06:00", 2), None), Run::Starts, "someone else starts a new run");
        assert_eq!(run_of(&first, &point("julian", "2026-11-06T17:19:00-06:00", 2), Some(1)), Run::Starts, "the new-messages line starts a new run");
        let mine = RunPoint { from_me: true, ..point("julian", "2026-11-06T17:19:00-06:00", 2) };
        assert_eq!(run_of(&first, &mine, None), Run::Starts, "our own messages keep their own layout");
    }

    #[test]
    fn the_new_messages_line_is_drawn_once() {
        // Read up to 10; theirs at 20, ours at 30, theirs at 40, ours still
        // being sent (no time yet), theirs at 50.
        let chat = [(false, 5), (false, 10), (false, 20), (true, 30), (false, 40), (true, 0), (false, 50)];
        let lines: Vec<usize> = (0..chat.len()).filter(|&ix| opens_unread(chat[..ix].iter().copied(), chat[ix], 10)).collect();
        assert_eq!(lines, vec![2], "only before the first of theirs past what was read");
        // Our own message past the read position does not take the line.
        let ours_first = [(false, 10), (true, 15), (false, 20)];
        assert!(!opens_unread(ours_first[..1].iter().copied(), ours_first[1], 10));
        assert!(opens_unread(ours_first[..2].iter().copied(), ours_first[2], 10));
    }

    #[test]
    fn our_messages_within_five_minutes_the_same_day_are_one_run() {
        fn ours(iso: &str) -> RunPoint<'_> {
            RunPoint { from_me: true, ..point("me", iso, 1) }
        }
        let first = ours("2026-11-06T17:18:00-06:00");
        assert!(own_run_continues(&first, &ours("2026-11-06T17:22:00-06:00")));
        assert!(!own_run_continues(&first, &ours("2026-11-06T17:25:00-06:00")), "seven minutes on is timed again");
        assert!(!own_run_continues(&first, &point("julian", "2026-11-06T17:19:00-06:00", 2)), "a reply ends our run");
        // Either side of local midnight, wherever the test runs.
        let midnight = chrono::NaiveDate::from_ymd_opt(2026, 11, 7)
            .and_then(|d| d.and_hms_opt(0, 0, 0))
            .and_then(|n| n.and_local_timezone(chrono::Local).single())
            .expect("local midnight on 2026-11-07");
        let (before, after) = ((midnight - chrono::Duration::minutes(2)).to_rfc3339(), (midnight + chrono::Duration::minutes(1)).to_rfc3339());
        assert!(!own_run_continues(&ours(&before), &ours(&after)), "a new day ends it");
    }
}

/// A message's HTML with its mentions as the renderer draws them: a name
/// in the mention's tone, and one of you marked in its link and set
/// between the spaces of the box it is drawn in. `as_text` marks the
/// others for the text's own colour (a bubble no chip colour reads on).
fn mention_chips(html: &str, my_name: &str, as_text: bool) -> String {
    const OPEN: &str = "<a href=\"mention:";
    if !html.contains(OPEN) {
        return html.to_string();
    }
    let mut out = String::with_capacity(html.len() + 64);
    let mut rest = html;
    while let Some(at) = rest.find(OPEN) {
        let (before, tag) = rest.split_at(at);
        out.push_str(before);
        let parts = tag.find('>').and_then(|end| tag[end + 1..].find("</a>").map(|close| (end, end + 1 + close)));
        let Some((tag_end, close)) = parts else {
            out.push_str(tag);
            rest = "";
            break;
        };
        let inner = &tag[tag_end + 1..close];
        let named = crate::util::html_to_text(inner);
        // A mention is its name in the mention's tone, as the box you
        // write in draws a person picked into a message (T3 Code's chip,
        // which has no box). One of you says so in its link and is drawn
        // in a box, which the narrow spaces either side of the name are
        // the room of (the renderer draws the box round the link's text).
        if named.trim() == my_name {
            out.push_str(&tag[..tag_end - 1]);
            out.push_str("#me\">");
            out.push_str(INLINE_PAD);
            out.push_str(inner);
            out.push_str(INLINE_PAD);
        } else if as_text {
            out.push_str(&tag[..tag_end - 1]);
            out.push_str("#text\">");
            out.push_str(inner);
        } else {
            out.push_str(&tag[..=tag_end]);
            out.push_str(inner);
        }
        out.push_str("</a>");
        rest = &tag[close + 4..];
    }
    out.push_str(rest);
    out
}

/// A message's HTML with room either side of its inline code for the plate
/// the code is drawn on, which reaches out into it. The room is outside
/// the code, in the text's own face: inside, it would be as wide as the
/// code's letters. (A code block's text is left as it is.)
fn pad_inline_code(html: &str) -> String {
    if !html.contains("<code") {
        return html.to_string();
    }
    let mut out = String::with_capacity(html.len() + 16);
    let (mut rest, mut in_block) = (html, false);
    while let Some(at) = rest.find('<') {
        let (before, tag) = rest.split_at(at);
        out.push_str(before);
        let end = tag.find('>').map_or(tag.len(), |end| end + 1);
        let (tag, after) = tag.split_at(end);
        if tag.starts_with("<pre") {
            in_block = true;
        } else if tag.starts_with("</pre") {
            in_block = false;
        }
        let (opens, closes) = (tag.starts_with("<code"), tag.starts_with("</code"));
        if opens && !in_block {
            out.push_str(INLINE_PAD);
        }
        out.push_str(tag);
        if closes && !in_block {
            out.push_str(INLINE_PAD);
        }
        rest = after;
    }
    out.push_str(rest);
    out
}

/// The room set inside each end of a mention's chip and either side of
/// inline code: two narrow spaces that a line is never broken at (a breaking one
/// left a chip's edge at the end of one line and its name on the next).
/// No message is written with two of them together, so what is copied can
/// be had without them.
const INLINE_PAD: &str = "\u{202f}\u{202f}";

/// The widest a message's words run: a line of some 70 letters.
const READING_W: f32 = 560.;
/// A sender's face beside their messages, and its distance from the words.
const FACE: f32 = 36.;
const FACE_GAP: f32 = 12.;
/// A message's words: their size and their line.
const BODY_TEXT: f32 = 15.;
const BODY_LINE: f32 = 22.;

/// A hovered link's address: its height, its widest, and its gap from
/// the link's line.
const LINK_TIP_H: f32 = 22.;
const LINK_TIP_MAX_W: f32 = 560.;
const LINK_TIP_GAP: f32 = 4.;

/// About how wide an address is drawn there.
fn link_tip_w(url: &str) -> Pixels {
    px((url.chars().count() as f32 * 6.4 + 18.).min(LINK_TIP_MAX_W))
}

/// Where a hovered link's address goes, from the transcript's corner:
/// under the link's line at the pointer, over it where the composer
/// (the lowest `floor` of the transcript) is in the way, and within the
/// transcript's sides. `text` is the text the link is in: one of a single
/// line says where the line is, and in a longer one the pointer does.
/// `kept` is where it already shows for this link: it stays put under
/// the pointer, following only its line.
fn link_tip_at(
    pointer: gpui::Point<Pixels>,
    text: gpui::Bounds<Pixels>,
    transcript: gpui::Bounds<Pixels>,
    floor: Pixels,
    width: Pixels,
    kept: Option<gpui::Point<Pixels>>,
) -> gpui::Point<Pixels> {
    let one_line = text.size.height < px(30.);
    if let Some(kept) = kept.filter(|_| !one_line) {
        return kept;
    }
    let (top, bottom) = if one_line { (text.top(), text.bottom()) } else { (pointer.y - px(12.), pointer.y + px(12.)) };
    let reach = px(LINK_TIP_GAP + LINK_TIP_H);
    let y = if bottom + reach > transcript.bottom() - floor { top - reach } else { bottom + px(LINK_TIP_GAP) };
    let x = kept.map_or_else(|| (pointer.x - transcript.left()).min(transcript.size.width - width - px(8.)).max(px(8.)), |kept| kept.x);
    gpui::point(x, y - transcript.top())
}

/// The longest a site's name is drawn whole.
const SITE_SHOWN: usize = 48;
/// The longest a path is shown whole after its site.
const PATH_SHOWN: usize = 16;

/// A web address drawn short, when it is long: the scheme off, a very
/// long site name as its start and its end (the end says whose site it
/// is), then the first of the path, an ellipsis and its last few letters.
/// `None` for an address short enough to show as it is.
fn short_address(address: &str) -> Option<String> {
    let shown = address.strip_prefix("https://").or_else(|| address.strip_prefix("http://")).unwrap_or(address);
    let shown = shown.strip_prefix("www.").unwrap_or(shown).trim_end_matches('/');
    let (site, path) = shown.split_once('/').unwrap_or((shown, ""));
    let site_len = site.chars().count();
    let letters = |text: &str, skip: usize, take: usize| text.chars().skip(skip).take(take).collect::<String>();
    // A very long site name keeps most of its start (what tells one
    // deployment from another) and its end (whose site it is).
    // Cut between its words where it has them ("ask-git-t3-margot-…-larkspur
    // .vercel.app"): the first few, an ellipsis, the last, and the rest of
    // the name whole.
    let site = if site_len > SITE_SHOWN {
        let (label, rest) = site.split_once('.').map_or((site, String::new()), |(label, rest)| (label, format!(".{rest}")));
        let words: Vec<&str> = label.split('-').collect();
        let mut head = String::new();
        for word in words.iter().take(words.len().saturating_sub(1)) {
            if head.chars().count() + word.chars().count() + 1 > 19 {
                break;
            }
            if !head.is_empty() {
                head.push('-');
            }
            head.push_str(word);
        }
        match words.last() {
            Some(last) if words.len() > 2 && !head.is_empty() && rest.chars().count() <= 16 => format!("{head}-…-{last}{rest}"),
            _ => format!("{}…{}", letters(site, 0, 28), letters(site, site_len - 11, 11)),
        }
    } else {
        site.to_string()
    };
    // A long path is its first part and its last few letters ("chat/…e6b66"):
    // enough to tell one address from another, the whole of it in the link.
    let path_len = path.chars().count();
    let short = if path.is_empty() {
        site
    } else if path_len <= PATH_SHOWN {
        format!("{site}/{path}")
    } else {
        let first = path.split(['/', '?', '#']).next().unwrap_or_default();
        let tail = letters(path, path_len - 5, 5);
        if first.chars().count() <= 12 && first.len() < path.len() { format!("{site}/{first}/…{tail}") } else { format!("{site}/…{tail}") }
    };
    (short != address).then_some(short)
}

/// A message's HTML with each long bare web address (a link whose text is
/// its own address) drawn short (see `short_address`:
/// "ask.larkspur.example/chat/19f5e03e-86de-4310-8df7-…e6b66").
/// With it, each short form beside the address it stands for, so a copy
/// can put the address back.
fn shortened_links(html: &str) -> (String, Vec<(String, String)>) {
    if !html.contains("<a ") {
        return (html.to_string(), Vec::new());
    }
    let plain = |s: &str| s.replace("&amp;", "&");
    let mut out = String::with_capacity(html.len());
    let mut pairs = Vec::new();
    let mut rest = html;
    while let Some(at) = rest.find("<a ") {
        let (before, tag) = rest.split_at(at);
        out.push_str(before);
        // The tag, its text and its close; anything unexpected is kept as is.
        let parts = tag.find('>').and_then(|end| tag[end + 1..].find("</a>").map(|close| (end, end + 1 + close)));
        let Some((tag_end, close)) = parts else {
            out.push_str(tag);
            rest = "";
            break;
        };
        let (open, inner) = (&tag[..=tag_end], &tag[tag_end + 1..close]);
        let href = open.find("href=\"").map(|h| &open[h + 6..]).and_then(|h| h.find('"').map(|q| plain(&h[..q])));
        let text = plain(inner);
        let bare = href.as_deref().is_some_and(|href| !inner.contains('<') && text.starts_with("http") && text.trim_end_matches('/') == href.trim_end_matches('/'));
        out.push_str(open);
        match bare.then(|| short_address(&text)).flatten() {
            Some(short) => {
                out.push_str(&short.replace('&', "&amp;"));
                pairs.push((short, text));
            }
            None => out.push_str(inner),
        }
        out.push_str("</a>");
        rest = &tag[close + 4..];
    }
    out.push_str(rest);
    (out, pairs)
}

