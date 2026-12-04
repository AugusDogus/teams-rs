//! Select destinations and write an optional note before forwarding a message.

use rune::{El, ScrollSpec, TextEdit, Tx, col, row, text, text_input};
use rune_kit::{Button, ButtonVariant, ControlSize};
use teams_core::api::Change;
use teams_model::MessageVm;

use crate::chrome::Dialog;
use crate::look::Look;
use crate::state::{Pane, Teams};

pub struct Forward {
    source: String,
    message: MessageVm,
    targets: Vec<(String, String)>,
    sending: bool,
    problem: Option<String>,
}

impl Forward {
    pub fn message_id(&self) -> &str {
        &self.message.id
    }
}

impl Teams {
    pub fn start_forward(&mut self, pane: Pane, id: &str) {
        let Some(source) = self.open_id(pane) else { return };
        let Some(message) = self.message_in(pane, id) else { return };
        self.ui.forward = Some(Forward {
            source,
            message,
            targets: Vec::new(),
            sending: false,
            problem: None,
        });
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

    pub fn toggle_forward_target(&mut self, id: &str, title: &str) {
        let Some(forward) = self.ui.forward.as_mut().filter(|forward| !forward.sending) else {
            return;
        };
        if let Some(index) = forward.targets.iter().position(|(target, _)| target == id) {
            forward.targets.remove(index);
        } else {
            forward.targets.push((id.to_owned(), title.to_owned()));
        }
        self.ui.forward_query.clear();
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
        if let Some(why) = self.held(Change::Other) {
            self.close_forward();
            self.hold("Forwarding a message", why);
            self.wake_for_timers(tx);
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
        let targets: Vec<_> = forward.targets.iter().map(|(id, _)| id.clone()).collect();
        let refresh: Vec<_> = Pane::ALL
            .into_iter()
            .filter(|pane| self.open_id(*pane).is_some_and(|id| targets.contains(&id)))
            .collect();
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
        if let Some(forward) = self.ui.forward.as_mut() {
            forward.sending = true;
            forward.problem = None;
        }
        self.svc.spawn(
            move |client| async move { client.forward_messages(&source, &[id], &targets, &note, &cards).await },
            move |s, result, _| {
                if let Some(forward) = s.ui.forward.as_mut() {
                    forward.sending = false;
                }
                match result {
                    Ok(()) => {
                        s.close_forward();
                        for pane in refresh {
                            s.load_messages(pane, true);
                        }
                    }
                    Err(error) => {
                        log::warn!("forwarding a message failed: {error:#}");
                        if let Some(forward) = s.ui.forward.as_mut() {
                            forward.problem = Some(format!(
                                "Could not forward the message ({}). Your note and destinations are still here.",
                                crate::status::short(&error)
                            ));
                        }
                    }
                }
                true
            },
        );
    }
}

pub fn view(s: &Teams, t: &Look) -> Option<El> {
    let state = s.ui.forward.as_ref()?;
    let k = &t.kit;
    let picked = row().gap(4.0).children(state.targets.iter().map(|(id, title)| {
        let (id, title) = (id.clone(), title.clone());
        Button::new(format!("{} ×", t.shown(&title)))
            .variant(ButtonVariant::Outline)
            .control_size(ControlSize::Small)
            .disabled(state.sending)
            .on_press(move |s: &mut Teams| s.toggle_forward_target(&id, &title))
            .build(k)
    }));
    let query = s.ui.forward_query.text.trim().to_lowercase();
    let search = text_input(&s.ui.forward_query, k.ty.ui)
        .key("forward-targets")
        .label("To")
        .w_full()
        .color(t.text)
        .placeholder("Search chats and channels", t.tertiary)
        .single_line()
        .on_edit(|s: &mut Teams| &mut s.ui.forward_query);
    let results = s.chats_matching(&query, 8);
    let list = col()
        .key("forward-destinations")
        .w_full()
        .max_h(112.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .children(results.into_iter().map(|chat| {
            let selected = state.targets.iter().any(|(target, _)| target == &chat.id);
            let label = t.shown(&chat.title).into_owned();
            let target = row()
                .key(format!("forward-to-{}", chat.id))
                .h(28.0)
                .px(8.0)
                .items_center()
                .radius(k.radius.sm)
                .role("button")
                .label(label)
                .child(t.name(&chat.title).font(k.ty.ui).color(t.text).truncate());
            k.interactive(if selected { target.fill(k.c.layer_03) } else { target })
                .on_press(move |s: &mut Teams| s.toggle_forward_target(&chat.id, &chat.title))
        }));
    let to = col()
        .px(16.0)
        .gap(6.0)
        .child(text("To").font(k.ty.small).color(t.secondary))
        .child(picked)
        .child(row().padding(8.0).radius(k.radius.md).border(1.0, k.c.border_base).child(search))
        .child(list);
    let mut floating = Vec::new();
    let composer = crate::composer::view(s, Pane::Forward, None, t, &mut floating);
    let model = s.m.read();
    let art = crate::html_view::Art {
        media: &model.media,
        custom: &model.emoji.custom,
    };
    let original = col()
        .key("forward-original")
        .mx(16.0)
        .px(12.0)
        .py(10.0)
        .gap(4.0)
        .max_h(180.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .radius(k.radius.md)
        .fill(k.c.layer_02)
        .child(t.name(&state.message.sender).font(k.ty.ui_medium).color(t.text))
        .child(crate::transcript::body::body(Pane::Forward, &state.message, art, t, t.text, &[]))
        .children(
            state
                .message
                .files
                .iter()
                .map(|file| text(file.name.clone()).font(k.ty.small).color(t.secondary)),
        );
    let submit = Button::new(if state.sending { "Forwarding…" } else { "Forward" })
        .variant(ButtonVariant::Submit)
        .disabled(state.sending || state.targets.is_empty())
        .on_press_tx(|s: &mut Teams, tx| s.submit_forward(tx))
        .build(k);
    let cancel = Button::new("Cancel")
        .variant(ButtonVariant::GhostMuted)
        .disabled(state.sending)
        .on_press(Teams::close_forward)
        .build(k);
    let footer = row().gap(6.0).px(16.0).py(12.0).justify_end().child(cancel).child(submit);
    Some(
        Dialog::new("forward-message", "Forward message", Teams::close_forward)
            .width(560.0)
            .keep()
            .child(if state.sending { to.inert() } else { to })
            .child(if state.sending { composer.inert() } else { composer })
            .child(original)
            .children(
                state
                    .problem
                    .as_ref()
                    .map(|problem| text(problem.clone()).px(16.0).pt(8.0).font(k.ty.small).color(t.danger).wrap()),
            )
            .child(footer)
            .floating(floating)
            .build(t),
    )
}
