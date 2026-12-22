//! The Forward dialog, after the GPUI app's (`src/ui/app/forward.rs`): a
//! To field that finds chats and channels already known and holds the
//! picks as chips, a message of your own in a bare box, and the message
//! beneath as the transcript draws it.
//!
//! Each chat picked gets its own request, the one captured from the
//! official client, so one failure does not stop the rest. Where the GPUI
//! app takes the dialog down as the forward starts and says in a toast
//! who it did not reach, this one stays up until it is through: the
//! chats it reached come off the To field, and the ones it did not stay
//! picked with the reason under the message, whole and with Copy, the
//! message typed still in its box, so Forward tries them again.

use rune::{El, Key, KeyEvent, ScrollSpec, TextEdit, Tx, col, icon, row, text};
use anomaly_rune_ui::{Button, ButtonTone};
use rune_kit::{Callout, Field, PopupItem, PopupList, PopupRowMetrics, TextInput};
use teams_core::api::Change;
use teams_model::{ChatVm, MessageVm};

use crate::avatar::Face;
use crate::chrome;
use crate::icons;
use crate::look::Look;
use crate::state::{Pane, Teams};

pub struct Forward {
    source: String,
    message: MessageVm,
    targets: Vec<(String, String)>,
    /// The arrow keys' selection. Editing the To field starts at the first match.
    ix: usize,
    sending: bool,
    /// The chats the last try did not reach, by title, with why.
    problem: Vec<(String, String)>,
}

/// How many chats the To field lists.
const MATCHES: usize = 6;
/// Room for the chat name and its description.
const ROW_H: f32 = 41.0;

impl Forward {
    pub fn message_id(&self) -> &str {
        &self.message.id
    }

    fn highlighted(&self, count: usize) -> usize {
        self.ix.min(count.saturating_sub(1))
    }
}

impl Teams {
    pub fn start_forward(&mut self, pane: Pane, id: &str) {
        let Some(source) = self.open_id(pane) else { return };
        let Some(message) = self.message_in(pane, id) else { return };
        self.ui.forward = Some(Forward { source, message, targets: Vec::new(), ix: 0, sending: false, problem: Vec::new() });
        self.ui.forward_query = TextEdit::new("");
        self.ui.forward_query.focused = true;
        self.ui.composer[Pane::Forward.ix()] = Default::default();
    }

    pub fn close_forward(&mut self) {
        if self.ui.forward.as_ref().is_some_and(|forward| forward.sending) {
            return;
        }
        self.ui.forward = None;
        self.composer_mut(Pane::Forward).set_text("");
        self.return_keyboard();
    }

    /// Pick `id` to forward to, or take it back if it is picked.
    pub fn toggle_forward_target(&mut self, id: &str, title: &str) {
        let Some(forward) = self.ui.forward.as_mut().filter(|forward| !forward.sending) else {
            return;
        };
        if let Some(index) = forward.targets.iter().position(|(target, _)| target == id) {
            forward.targets.remove(index);
        } else {
            forward.targets.push((id.to_owned(), title.to_owned()));
        }
        forward.ix = 0;
        self.ui.forward_query.clear();
    }

    /// The chats the To field offers: those its words match, the picked
    /// left out. None once someone is picked and the field is empty.
    fn forward_matches(&self, forward: &Forward) -> Vec<ChatVm> {
        let query = self.ui.forward_query.text.trim().to_lowercase();
        if query.is_empty() && !forward.targets.is_empty() {
            return Vec::new();
        }
        let mut matches = self.chats_matching(&query, MATCHES + forward.targets.len());
        let model = self.m.read();
        matches.retain(|chat| !model.sidebar.notification_only(&chat.id) && !forward.targets.iter().any(|(picked, _)| picked == &chat.id));
        matches.truncate(MATCHES);
        matches
    }

    /// A listed chat picked: a chip in the To field, the field emptied,
    /// and the keyboard on to the message (the GPUI app's `forward_pick`).
    fn forward_pick(&mut self, id: &str, title: &str) {
        let Some(forward) = self.ui.forward.as_mut().filter(|forward| !forward.sending) else { return };
        if !forward.targets.iter().any(|(picked, _)| picked == id) {
            forward.targets.push((id.to_owned(), title.to_owned()));
        }
        forward.ix = 0;
        self.ui.forward_query.clear();
        self.ui.forward_query.focused = false;
        self.focus_composer(Pane::Forward);
    }

    /// A chip pressed: its chat is taken back, the keyboard in the To
    /// field to find another.
    fn forward_unpick(&mut self, id: &str) {
        let Some(forward) = self.ui.forward.as_mut().filter(|forward| !forward.sending) else { return };
        forward.targets.retain(|(picked, _)| picked != id);
        self.composer_mut(Pane::Forward).edit.focused = false;
        self.ui.forward_query.focused = true;
    }

    /// Enter in the To field: the highlighted chat is picked; with none
    /// listed, on to the message.
    fn forward_enter(&mut self) {
        let Some(forward) = self.ui.forward.as_ref() else { return };
        let matches = self.forward_matches(forward);
        match matches.get(forward.highlighted(matches.len())) {
            Some(chat) => self.forward_pick(&chat.id, &chat.title),
            None if !forward.targets.is_empty() => {
                self.ui.forward_query.focused = false;
                self.focus_composer(Pane::Forward);
            }
            None => {}
        }
    }

    /// The To field's own keys: Up and Down walk its matches, Backspace
    /// in the empty field takes the last pick back. Whether it took one.
    fn forward_key(&mut self, ev: &KeyEvent, _: &mut Tx) -> bool {
        let mods = ev.mods;
        if mods.cmd || mods.ctrl || mods.shift || mods.alt || mods.logo {
            return false;
        }
        let Some(count) = self.ui.forward.as_ref().map(|forward| self.forward_matches(forward).len()) else { return false };
        let Some(forward) = self.ui.forward.as_mut().filter(|forward| !forward.sending) else { return false };
        match ev.key {
            Key::Up | Key::Down => {
                let at = forward.highlighted(count);
                forward.ix = if ev.key == Key::Down { (at + 1).min(count.saturating_sub(1)) } else { at.saturating_sub(1) };
                true
            }
            Key::Backspace if self.ui.forward_query.text.is_empty() => forward.targets.pop().is_some(),
            _ => false,
        }
    }

    pub fn submit_forward(&mut self, tx: &mut Tx) {
        let Some(forward) = self
            .ui
            .forward
            .as_ref()
            .filter(|forward| !forward.sending && !forward.targets.is_empty())
        else {
            return;
        };
        if let Some(why) = self.held(Change::Other)
            && !(cfg!(target_arch = "wasm32") && !self.svc.online())
        {
            self.close_forward();
            self.hold("Forwarding a message", why);
            self.wake_for_timers(tx);
            return;
        }
        let blocked: Vec<_> = forward.targets.iter().filter(|(id, _)| self.m.read().sidebar.notification_only(id))
            .map(|(_, title)| (title.clone(), "Remove this notification-only bot to continue.".to_owned())).collect();
        if !blocked.is_empty() {
            if let Some(forward) = &mut self.ui.forward {
                forward.problem = blocked;
            }
            return;
        }
        let source = forward.source.clone();
        let id = forward.message.id.clone();
        let cards = forward
            .message
            .kept_properties
            .get("cards")
            .cloned()
            .unwrap_or_else(|| serde_json::Value::String("[]".into()));
        let targets = forward.targets.clone();
        let mut note = teams_core::util::compose_html(self.composer(Pane::Forward).text());
        if !note.is_empty() {
            let model = self.m.read();
            note = teams_model::html::custom_emoji_to_teams_markup(
                &teams_model::html::emoji_to_teams_markup(&note),
                &model.compose.emoji.custom,
            );
        }
        let note = if self.composer(Pane::Forward).text().is_empty() {
            String::new()
        } else {
            note
        };
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            let message = forward.message.clone();
            let mut failed = Vec::new();
            for (target, title) in targets {
                if let Err(reason) = self.forward_sample(&source, &message, &note, &target) {
                    failed.push((target, title, reason));
                }
            }
            if failed.is_empty() {
                self.close_forward();
                self.notify("Forwarded in this demo.");
            } else if let Some(forward) = self.ui.forward.as_mut() {
                forward.targets.retain(|(id, _)| failed.iter().any(|(target, _, _)| id == target));
                forward.problem = failed.into_iter().map(|(_, title, reason)| (title, reason)).collect();
            }
            return;
        }
        if let Some(forward) = self.ui.forward.as_mut() {
            forward.sending = true;
            forward.problem.clear();
        }
        self.svc.spawn(
            move |client| async move {
                // Who it did not reach, and why, so that one failure does
                // not stop the rest.
                let mut failed = Vec::new();
                for (target, title) in targets {
                    if let Err(error) = client.forward_messages(&source, std::slice::from_ref(&id), std::slice::from_ref(&target), &note, &cards).await {
                        log::warn!("forwarding a message to {target} failed: {error:#}");
                        failed.push((target, title, crate::status::whole(&error)));
                    }
                }
                failed
            },
            move |s, failed: Vec<(String, String, String)>, _| {
                let Some(forward) = s.ui.forward.as_mut() else { return false };
                forward.sending = false;
                // The chats it reached show it now.
                let reached: Vec<String> = forward.targets.iter().map(|(id, _)| id.clone()).filter(|id| !failed.iter().any(|(target, _, _)| target == id)).collect();
                forward.targets.retain(|(id, _)| !reached.contains(id));
                forward.problem = failed.into_iter().map(|(_, title, why)| (title, why)).collect();
                if forward.problem.is_empty() {
                    s.close_forward();
                }
                for pane in Pane::ALL {
                    if s.open_id(pane).is_some_and(|id| reached.contains(&id)) {
                        s.load_messages(pane, true);
                    }
                }
                true
            },
        );
    }
}

/// The recipient chips and the message preview each share a surface with their input.
fn field(label: &'static str, content: El, t: &Look) -> El {
    let control = col().w_full().radius(8.0).border(1.0, t.border).fill(t.inset).child(content);
    col().px(20.0).child(Field::new().label(label).control(control).build(&t.kit))
}

/// The face of chat `id`: its own where the sidebar knows it, else its
/// title's.
fn face(s: &Teams, id: &str, title: &str, size: f32) -> El {
    let model = s.m.read();
    match model.sidebar.find(id) {
        Some(chat) => Face::of(chat, &model).el(size),
        None => crate::avatar::disc(title, id, size),
    }
}

pub fn view(s: &Teams, t: &Look, height: f32) -> Option<El> {
    let state = s.ui.forward.as_ref()?;
    let k = &t.kit;
    let ready = !state.targets.is_empty();
    let query = s.ui.forward_query.text.trim();

    // Who it goes to: each pick a chip that a press takes back, then the
    // field that finds more, wrapping as they fill the line.
    let mut to = row().key("forward-to").px(8.0).py(5.0).gap(6.0).flex_wrap().items_center();
    for (id, title) in &state.targets {
        let picked = id.clone();
        let chip = chrome::recipient(t, face(s, id, title, 18.0), title, move |s| s.forward_unpick(&picked));
        to = to.child(chip.key(format!("forward-pick-{id}")));
    }
    let search = TextInput::new(&s.ui.forward_query)
        .label("To")
        .plain()
        .width(None)
        .text_style(k.ty.ui)
        .placeholder(if ready { "Add another chat or channel" } else { "Search chats and channels" })
        .on_edit(|s: &mut Teams| &mut s.ui.forward_query)
        .on_key(Teams::forward_key)
        .on_change(|s: &mut Teams, _| {
            if let Some(forward) = &mut s.ui.forward {
                forward.ix = 0;
            }
        })
        .on_submit(|s: &mut Teams, _| s.forward_enter())
        .build(k)
        .key("forward-targets");
    let to = to.child(col().grow(1.0).min_w(140.0).child(search));

    // (As tall as it gets while it is shown, so that the dialog holds
    // still as the matches come and go.)
    let mut list = col().key("forward-destinations").mx(14.0).pt(4.0);
    if state.targets.is_empty() || !query.is_empty() {
        // Reserve room for both fields and the fixed actions on short screens.
        // Keep all matches in the keyboard-navigable popup.
        let results_h = (height - 400.0).clamp(ROW_H, MATCHES as f32 * ROW_H);
        list = list.h(results_h + 4.0).shrink().min_h(ROW_H + 4.0);
        let matches = s.forward_matches(state);
        if matches.is_empty() && !query.is_empty() {
            list = list.child(text("No chat or channel by that name").key("forward-none").font(k.ty.ui).color(t.tertiary).px(8.0).py(10.0));
        } else if !matches.is_empty() {
            let items = matches.iter().map(|chat| {
                let words = col().min_w(0.0)
                    .child(t.name(&chat.title).font(k.ty.ui).color(t.text).truncate())
                    .children(s.chat_description(chat).map(|what| text(what).font(k.ty.small).color(t.tertiary).truncate()));
                PopupItem::new(&chat.id, t.shown(&chat.title))
                    .leading(Face::of(chat, &s.m.read()).el(26.0))
                    .label_with(words)
            });
            let mut kit = k.clone();
            kit.metrics.popup_row = Some(PopupRowMetrics { height: ROW_H, ..k.metrics.popup_row.unwrap_or_else(|| PopupRowMetrics::kit(k)) });
            let options = PopupList::<Teams>::new("forward", "forward-targets")
                .label("Chats and channels")
                .items(items)
                .active(Some(state.highlighted(matches.len())))
                .max_height(results_h)
                .on_choose(|s, id, _| {
                    let Some(forward) = &s.ui.forward else { return };
                    if let Some(chat) = s.forward_matches(forward).into_iter().find(|chat| chat.id == id) {
                        s.forward_pick(id, &chat.title);
                    }
                })
                .build_list(&kit);
            list = list.child(options);
        }
    }

    // The message typed, and under it what is forwarded, as it will stand
    // in the chat.
    let mut floating = Vec::new();
    let composer = crate::composer::view(s, Pane::Forward, None, t, &mut floating);
    let model = s.m.read();
    let art = crate::html_view::Art {
        media: &model.media,
        custom: &model.emoji.custom,
    };
    let message = &state.message;
    let (sender, sender_id) = if message.from_me { (model.me.name.clone(), model.me.id.clone()) } else { (message.sender.clone(), message.sender_id.clone().unwrap_or_default()) };
    let picture = model.media.picture(&crate::media::Pic::Avatar(sender_id.clone()));
    let heading = row()
        .gap(6.0)
        .items_center()
        .child(icon(&icons::FORWARD, 13.0).color(t.tertiary))
        .child(crate::avatar::person(&sender, &sender_id, picture.as_ref(), 18.0))
        .child(t.name(&sender).font(k.ty.small).color(t.secondary))
        .child(text(message.display_time().into_owned()).font(k.ty.small).color(t.tertiary));
    // (A message of pictures or files alone has no words to draw: what
    // it holds, said.)
    let wordless = teams_core::util::html_to_text(&message.html).trim().is_empty() && message.images.is_empty();
    let body = if wordless {
        let names: Vec<String> = message.files.iter().map(|file| t.shown(&file.name).into_owned()).collect();
        text(if names.is_empty() { "A message with no words".to_owned() } else { names.join(", ") }).font(k.ty.ui).color(t.secondary).wrap()
    } else {
        crate::transcript::body::body(Pane::Forward, message, art, t, t.text, &[])
    };
    let quoted = col()
        .w_full()
        .px(10.0)
        .py(7.0)
        .gap(6.0)
        .radius(8.0)
        .fill(k.c.layer_02)
        .border_sides([0.0, 0.0, 0.0, 2.0], t.border_strong)
        .child(heading)
        .child(body);
    // (A long message scrolls in its place: the dialog keeps its buttons.)
    let original = col().key("forward-original").mx(10.0).mb(10.0).max_h(200.0).scroll(ScrollSpec { stick_bottom: false }).radius(8.0).child(quoted);
    let composer = if state.sending { composer.inert() } else { composer };
    let message = col().key("forward-message").w_full().pt(4.0).child(composer).child(original);

    // Who the last try did not reach, and why, whole, with a button that
    // copies it; what is still here said first.
    let problem = (!state.problem.is_empty()).then(|| {
        let head = "Some chats didn’t receive your message. Forward again to retry only those chats.";
        let mut details = Vec::new();
        let lines = state.problem.iter().enumerate().map(|(n, (title, why))| {
            let why = if t.streamer { "Failure details hidden in streamer mode." } else { why.as_str() };
            details.push(format!("{}: {why}", t.shown(title)));
            col()
                .key(format!("forward-problem-{n}"))
                .w_full()
                .child(t.name(title).font(k.ty.small_medium).color(t.text).w_full().wrap().wrap_anywhere())
                .child(text(why.to_owned()).font(k.ty.small).color(t.secondary).w_full().wrap().wrap_anywhere().selectable(true).selection_color(t.selection))
        }).collect::<Vec<_>>();
        let copy = crate::notice::error_copy(s, &details.join("\n"), "forward-problem-copy")
            .label("Copy forwarding errors").show_label(true).build(t.paint()).help("Copy what went wrong");
        let alert = Callout::danger().role("alert").title(head).children(lines).action(copy).build(k).key("forward-problem");
        col().key("forward-failure").px(20.0).pt(10.0).child(alert)
    });

    let submit = Button::new(if state.sending { "Forwarding…" } else { "Forward" })
        .tone(ButtonTone::Primary)
        .disabled(state.sending || !ready)
        .on_press(|s: &mut Teams, tx: &mut rune::Tx| s.submit_forward(tx))
        .build(t.paint())
        .key("forward-send");
    let cancel = Button::new("Cancel")
        .tone(ButtonTone::GhostMuted)
        .disabled(state.sending)
        .on_press(Teams::close_forward)
        .build(t.paint())
        .key("forward-cancel");
    // What the keys do here, at the foot's left.
    let hint = if ready { "Enter forwards, Shift+Enter breaks a line" } else { "Pick who to forward to" };
    let fields = col().key("forward-fields").w_full()
        .child(field("To", if state.sending { to.inert() } else { to }, t))
        .child(if state.sending { list.inert() } else { list })
        .child(field("Message", message, t).pt(12.0))
        .children(problem);
    let mut panel = anomaly_rune_ui::ModalPanel::new("forward-message-dialog", "Forward message", anomaly_rune_ui::ModalWidth::Medium)
        .body(fields)
        .footer_lead(text(hint).key("forward-hint").font(k.ty.text_xsmall).color(t.ghost).truncate().min_w(0.0))
        .button(cancel).button(submit);
    if !state.sending {
        panel = panel.close_button(Teams::close_forward);
    }
    Some(chrome::mount_sheet(t, "forward-message", panel.build(t.paint()), Teams::close_forward, false, state.sending)
        .children(floating))
}
