//! The forward dialog, after the official client's: who a message goes to
//! (chats and channels, several at once), a message of your own to send
//! with it, and the message itself beneath. The message is typed in a
//! chat pane's composer, `Pane::Forward`'s, as every message is.

use super::*;

/// A forward being made, from Forward until it is sent or dropped.
pub(super) struct Forward {
    /// The conversation the message is in (a thread's own id for a reply
    /// in a thread).
    source: String,
    /// The pane it was started from, which has the keyboard back after.
    from: Pane,
    msg_id: String,
    /// Its `cards` property, sent along as the official client does.
    cards: serde_json::Value,
    /// Who said it and when, and its body as the transcript draws it (in
    /// words where it has none: a picture, a file), for the dialog.
    sender: String,
    sender_id: String,
    time: String,
    body: ForwardBody,
    /// The chats picked so far.
    targets: Vec<ChatVm>,
    /// What the To field holds, and which of its matches the arrow keys
    /// are on.
    query: String,
    ix: usize,
    /// The To field takes the keyboard at the next frame.
    pub(super) focus_to: bool,
    /// Where the dialog was last drawn: its box's emoji picker opens
    /// beside it.
    pub(super) zone: Zone,
}

enum ForwardBody {
    Html(String),
    Words(String),
}

/// How many chats the To field lists.
const MATCHES: usize = 6;

impl AppRoot {
    pub(in crate::ui) fn start_forward(&mut self, loc: MsgLoc, window: &mut Window, cx: &mut Context<Self>) {
        let Some(source) = self.loc_conv(&loc) else { return };
        let Some(msg) = self.msg_at(&loc) else { return };
        let body = if html_to_text(&msg.html).trim().is_empty() { ForwardBody::Words(Self::preview_of_message(msg).text) } else { ForwardBody::Html(self.body_html(msg, cx)) };
        let (sender, sender_id) = if msg.from_me { (self.my_name.clone(), self.my_id.clone()) } else { (msg.sender.clone(), msg.sender_id.clone().unwrap_or_default()) };
        let forward = Forward {
            source,
            from: self.pane,
            msg_id: msg.id.clone(),
            cards: msg.kept_properties.get("cards").cloned().unwrap_or_else(|| "[]".into()),
            sender,
            sender_id,
            time: msg.time.clone(),
            body,
            targets: Vec::new(),
            query: String::new(),
            ix: 0,
            focus_to: true,
            zone: Zone::default(),
        };
        self.forward_to_input.update(cx, |state, cx| state.set_value("", window, cx));
        chat!(self).msg_menu = None;
        self.panes[Pane::Forward as usize].pending_clear = true;
        self.forward = Some(forward);
        cx.notify();
    }

    pub(super) fn forward_query_changed(&mut self, query: String, cx: &mut Context<Self>) {
        if let Some(forward) = self.forward.as_mut() {
            forward.query = query;
            forward.ix = 0;
            cx.notify();
        }
    }

    /// The chats the To field offers: those its words match, the picked
    /// left out. None once someone is picked and the field is empty.
    fn forward_matches(&self, forward: &Forward) -> Vec<ChatVm> {
        let q = forward.query.trim().to_lowercase();
        if q.is_empty() && !forward.targets.is_empty() {
            return Vec::new();
        }
        let mut matches = self.chats_matching(&q, MATCHES + forward.targets.len());
        matches.retain(|c| !forward.targets.iter().any(|picked| picked.id == c.id));
        matches.truncate(MATCHES);
        matches
    }

    /// Whether the keyboard is in the dialog's To field.
    pub(super) fn forward_to_focused(&self, window: &Window, cx: &App) -> bool {
        self.forward.is_some() && self.forward_to_input.read(cx).focus_handle(cx).is_focused(window)
    }

    pub(super) fn forward_move(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some(count) = self.forward.as_ref().map(|f| self.forward_matches(f).len()) else { return };
        if let Some(forward) = self.forward.as_mut() {
            forward.ix = if down { (forward.ix + 1).min(count.saturating_sub(1)) } else { forward.ix.saturating_sub(1) };
            cx.notify();
        }
    }

    /// Enter in the To field: the highlighted chat is picked; with none
    /// listed, on to the message.
    pub(super) fn forward_pick_highlighted(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(forward) = self.forward.as_ref() else { return };
        let mut matches = self.forward_matches(forward);
        if matches.is_empty() {
            if self.forward.as_ref().is_some_and(|f| !f.targets.is_empty()) {
                self.panes[Pane::Forward as usize].composer_focus_pending = true;
                cx.notify();
            }
            return;
        }
        let chat = matches.swap_remove(forward.ix.min(matches.len() - 1));
        self.forward_pick(chat, window, cx);
    }

    fn forward_pick(&mut self, chat: ChatVm, window: &mut Window, cx: &mut Context<Self>) {
        let Some(forward) = self.forward.as_mut() else { return };
        if !forward.targets.iter().any(|picked| picked.id == chat.id) {
            forward.targets.push(chat);
        }
        forward.query.clear();
        forward.ix = 0;
        self.panes[Pane::Forward as usize].composer_focus_pending = true;
        self.forward_to_input.update(cx, |state, cx| state.set_value("", window, cx));
        cx.notify();
    }

    /// Backspace in the empty To field takes the last pick back.
    pub(super) fn forward_unpick_last(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(forward) = self.forward.as_mut().filter(|f| f.query.is_empty()) else { return false };
        let took = forward.targets.pop().is_some();
        cx.notify();
        took
    }

    /// Forward to everyone picked, with the message typed. Each chat gets
    /// its own request, the one the official client's dialog was captured
    /// making for one chat.
    pub(super) fn send_forward(&mut self, cx: &mut Context<Self>) {
        if self.forward.as_ref().is_none_or(|f| f.targets.is_empty()) {
            return;
        }
        // The message, as the dialog's box has it: what a chat's box sends.
        self.enter(Pane::Forward);
        let note = self.composer_markdown(cx).trim().to_string();
        let (note, _) = self.outgoing_markup(&note, &[]);
        let Some(Forward { source, msg_id, cards, targets, .. }) = self.close_forward() else { return };
        let here = chat!(self).selected.as_ref().is_some_and(|open| targets.iter().any(|c| &c.id == open));
        let client = self.client.clone();
        let pane = self.pane;
        self.spawn_api(
            cx,
            async move {
                // Who it did not reach, and why, so that one failure does
                // not stop the rest.
                let mut failed = Vec::new();
                for chat in targets {
                    if let Err(e) = client.forward_messages(&source, std::slice::from_ref(&msg_id), std::slice::from_ref(&chat.id), &note, &cards).await {
                        failed.push(format!("{}: {e:#}", chat.title));
                    }
                }
                Ok(failed)
            },
            move |this, result, cx| {
                this.status = match this.entered(pane, result) {
                    Ok(failed) if failed.is_empty() => None,
                    Ok(failed) => Some(format!("Not forwarded to everyone picked; forward again to send it to these\n{}", failed.join("; "))),
                    Err(e) => Some(format!("Forward failed: {e:#}")),
                };
                if here {
                    this.load_messages(true, cx);
                }
                cx.notify();
            },
        );
        self.status = Some("Forwarding…".into());
        cx.notify();
    }

    /// Take the dialog down: its box is emptied when it next opens, and the
    /// pane it was opened from is current again, with the keyboard.
    pub(super) fn close_forward(&mut self) -> Option<Forward> {
        let forward = self.forward.take()?;
        self.panes[Pane::Forward as usize].close();
        self.enter(forward.from);
        chat!(self).composer_focus_pending = true;
        Some(forward)
    }

    pub(super) fn render_forward_dialog(&self, forward: &Forward, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let matches = self.forward_matches(forward);
        let highlighted = forward.ix.min(matches.len().saturating_sub(1));
        let ready = !forward.targets.is_empty();
        let label = |text: &'static str| div().px(px(20.)).pb(px(5.)).text_size(px(12.)).text_color(t.text_secondary).child(text);
        let field = || div().mx(px(20.)).rounded(px(8.)).border_1().border_color(t.border).bg(t.canvas);

        // Who it goes to: each pick a chip that a click takes back, then
        // the field that finds more.
        let mut to = h_flex().px(px(8.)).py(px(5.)).gap(px(6.)).flex_wrap().items_center();
        for (ix, chat) in forward.targets.iter().enumerate() {
            to = to.child(
                h_flex()
                    .id(SharedString::from(format!("forward-pick-{}", chat.id)))
                    .a11y_button(format!("Remove {}", self.shown_name(&chat.title)))
                    .h(px(24.))
                    .pl(px(4.))
                    .pr(px(6.))
                    .gap(px(5.))
                    .items_center()
                    .rounded_full()
                    .bg(t.sidebar_item_background)
                    .text_size(px(12.))
                    .text_color(t.text)
                    .cursor_pointer()
                    .hover(|d| d.bg(t.overlay_strong))
                    .child(self.look().chat_avatar_el(chat, 18.))
                    .child(div().max_w(px(200.)).truncate().child(self.chat_title_el(chat)))
                    .child(icon("x", 11., t.text_tertiary))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(forward) = this.forward.as_mut().filter(|f| ix < f.targets.len()) {
                            forward.targets.remove(ix);
                            forward.focus_to = true;
                        }
                        cx.notify();
                    })),
            );
        }
        let to = to.child(div().flex_1().min_w(px(140.)).child(Input::new(&self.forward_to_input).appearance(false)));

        // (As tall as it gets while it is shown, so that the dialog holds
        // still as the matches come and go.)
        let listing = forward.targets.is_empty() || !forward.query.trim().is_empty();
        let mut list = v_flex().mx(px(14.)).pt(px(4.)).gap(px(1.)).when(listing, |d| d.h(px(MATCHES as f32 * 41. + 4.)));
        for (ix, chat) in matches.iter().enumerate() {
            let picked = chat.clone();
            list = list.child(
                overlay_row(
                    SharedString::from(format!("forward-to-{}", chat.id)),
                    self.look().chat_avatar_el(chat, 26.),
                    self.chat_title_el(chat),
                    self.chat_description(chat).map(|s| s.into_any_element()),
                    t,
                    self.prefs.streamer_mode,
                )
                .a11y_row(self.shown_name(&chat.title), false)
                .when(ix == highlighted, |d| d.bg(t.sidebar_item_background))
                .on_click(cx.listener(move |this, _, window, cx| this.forward_pick(picked.clone(), window, cx))),
            );
        }
        if matches.is_empty() && !forward.query.trim().is_empty() {
            list = list.child(div().px(px(8.)).py(px(10.)).text_size(px(13.)).text_color(t.text_tertiary).child("No chat or channel by that name"));
        }

        // The message typed, and under it what is forwarded, as it will
        // stand in the chat.
        let quoted = Self::forward_box(&t)
            .child(self.forward_heading(&forward.sender, &forward.sender_id, forward.time.clone(), cx))
            .child(match &forward.body {
                ForwardBody::Html(html) => TextView::html(SharedString::from(format!("forward-quoted-{}", forward.msg_id)), html.clone()).style(Self::body_text_style(&t)).into_any_element(),
                ForwardBody::Words(words) => div().text_size(px(13.)).text_color(t.text_secondary).child(words.clone()).into_any_element(),
            });
        // (A long message scrolls in its place: the dialog keeps its buttons.)
        let quoted = div().id("forward-quoted").mx(px(10.)).mb(px(10.)).max_h(px(200.)).overflow_y_scroll().rounded(px(8.)).child(quoted);
        // The box, a chat pane's own, with what only a conversation has
        // left out (see `Pane::words_only`).
        let composer = self.chat_at(Pane::Forward).composer.clone();
        composer.update(cx, |view, cx| view.set_state(true, false, cx));
        let message = field().child(div().relative().px(px(10.)).pt(px(4.)).child(composer).child(self.pane_scope(Pane::Forward, cx))).child(quoted);

        let button = move |id: &'static str, text: &'static str, primary: bool| {
            div()
                .id(id)
                .a11y_button(text)
                .px(px(14.))
                .py(px(6.))
                .rounded(px(6.))
                .text_size(px(13.))
                .cursor_pointer()
                .border_1()
                .border_color(if primary { t.accent } else { t.border })
                .when(primary, |d| d.bg(t.accent).text_color(gpui::white()))
                .when(!primary, |d| d.hover(move |d| d.bg(hover_bg)))
                .child(text)
        };
        let panel = v_flex()
            .id("forward-dialog")
            .a11y_group("Forward message")
            .child(zone_recorder(&forward.zone))
            .w(px(520.))
            .max_w_full()
            .map(|d| t.glass_dialog(d))
            .rounded(px(12.))
            .border_1()
            .border_color(t.border_strong)
            .on_mouse_move(cx.listener(|_, _, _, cx| cx.notify()))
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().px(px(20.)).pt(px(16.)).pb(px(12.)).text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child("Forward message"))
            .child(label("To"))
            .child(field().child(to))
            .child(list)
            .child(label("Message").pt(px(12.)))
            .child(message)
            .child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .px(px(20.))
                    .pt(px(14.))
                    .pb(px(16.))
                    .child(div().flex_1().text_size(px(11.)).text_color(t.text_ghost).child(if ready { "Enter forwards, Shift+Enter breaks a line" } else { "Pick who to forward to" }))
                    .child(button("forward-cancel", "Cancel", false).on_click(cx.listener(|this, _, _, cx| this.close_layer(overlay::Layer::ForwardDialog, cx))))
                    .child(button("forward-send", "Forward", true).when(!ready, |d| d.opacity(0.45).cursor_default()).on_click(cx.listener(|this, _, _, cx| this.send_forward(cx)))),
            );
        overlay::Overlay::modal("forward-dialog").keep_on_backdrop_click().render(panel.into_any_element(), overlay::Layer::ForwardDialog, cx)
    }
}
