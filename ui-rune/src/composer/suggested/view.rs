use rune::{El, Key, TextEdit, col, row, text, text_input};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Keybind};
use teams_core::draft_feed::{Outcome, Source};
use teams_model::suggested::SuggestedDraft;

use super::Change;
use crate::chrome;
use crate::look::{self, Look};
use crate::state::{Pane, Teams};

/// A placeholder laid out like the composer, with Tab in the text flow.
pub fn hint(s: &Teams, pane: Pane, t: &Look) -> Option<El> {
    let draft = s.suggested_hint(pane)?;
    let words = draft.text.trim().to_owned();
    let end = words.len();
    let label = format!("{words}. Press Tab to insert the suggested draft.");
    let tab = Keybind::new(&["Tab"]).build(&t.kit);
    Some(
        text(words)
            .key("suggested-hint")
            .label(label)
            .font(look::BODY)
            .color(t.tertiary)
            .wrap()
            .max_h(look::BODY.line_px() * 16.0)
            .clip_rounded(0.0)
            .inline(
                end,
                rune::text::InlineBox::new(38.0, 18.0).align(rune::text::InlineAlign::TextCenter),
                row().pl(6.0).child(tab),
            ),
    )
}

pub fn card(s: &Teams, pane: Pane, t: &Look) -> Option<El> {
    let model = s.m.read();
    let id = model.open_id(pane)?;
    let inbox = &model.compose.suggested;
    let composer = s.composer(pane);
    let drafts: Vec<_> = inbox.waiting(id).collect();
    let warning = inbox.changes.get(id);
    let feedback = composer
        .draft_feedback
        .as_ref()
        .map(|note| feedback_row(pane, note, &composer.draft_feedback_text, t));
    if drafts.is_empty() && warning.is_none() && feedback.is_none() {
        return None;
    }
    let mut panel = col()
        .key("suggested-drafts")
        .role("group")
        .label("Suggested drafts")
        .w_full()
        .gap(6.0)
        .px(10.0)
        .py(6.0)
        .radius(t.kit.radius.lg);
    if let Some(note) = feedback {
        panel = panel.child(note);
    }
    if let Some(change) = warning {
        panel = panel.child(change_row(pane, change, t));
    }
    if let Some((first, rest)) = drafts.split_first() {
        let source = inbox.feed.as_ref().map_or("Draft feed", |feed| feed.source.as_str());
        let channel = id.contains("@thread.tacv2") && pane != Pane::Thread;
        panel = panel.child(draft_row(first, rest.len(), pane, source, channel, composer.suggestions_open, t));
        if composer.suggestions_open && !rest.is_empty() {
            panel = panel.children(rest.iter().map(|draft| draft_row(draft, 0, pane, source, channel, false, t)));
        }
        if let Some(draft) = drafts
            .iter()
            .find(|draft| composer.previewed_suggestion.as_deref() == Some(draft.id.as_str()))
        {
            panel = panel.child(preview(&draft.text, t));
        }
    }
    Some(chrome::floating(t, panel))
}

fn draft_row(draft: &SuggestedDraft, more: usize, pane: Pane, source: &str, channel: bool, open: bool, t: &Look) -> El {
    let id = draft.id.clone();
    let uid = draft.id.clone();
    let kind = if draft.reply_to.is_some() {
        "Reply"
    } else if channel {
        "New post"
    } else {
        "New message"
    };
    let files = match draft.attachments.len() {
        0 => String::new(),
        1 => " · 1 attachment".into(),
        n => format!(" · {n} attachments"),
    };
    let target = draft.reply_to.clone();
    let mut top = row().gap(6.0).items_center().child(
        text(format!("{source} · {kind}{files}"))
            .font(t.kit.ty.small)
            .color(t.secondary)
            .truncate(),
    );
    if more > 0 {
        top = top.child(
            text(if open { "Show less".into() } else { format!("+{more} more") })
                .font(t.kit.ty.small)
                .color(t.accent_text),
        );
    }
    let wording = draft.summary();
    let title = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(2.0)
        .role("button")
        .label(format!("{kind}. {wording}"))
        .child(top)
        .child(text(wording).font(t.kit.ty.ui_medium).color(t.text).truncate())
        .on_press(move |s: &mut Teams| {
            if more > 0 {
                let composer = s.composer_mut(pane);
                composer.suggestions_open = !composer.suggestions_open;
                composer.previewed_suggestion = composer.suggestions_open.then(|| uid.clone());
            } else if let Some(target) = &target {
                s.show_suggestion_target(pane, target);
            } else {
                let composer = s.composer_mut(pane);
                composer.previewed_suggestion = (composer.previewed_suggestion.as_deref() != Some(uid.as_str())).then(|| uid.clone());
            }
        });
    let insert = action("Insert", ButtonVariant::Outline, t).on_press(move |s: &mut Teams| s.insert_suggestion(pane, &id));
    let id = draft.id.clone();
    let dismiss = cross("Dismiss draft", t).on_press(move |s: &mut Teams| s.dismiss_suggestion(pane, id.clone()));
    row()
        .key(format!("suggestion-{}", draft.id))
        .gap(6.0)
        .items_center()
        .child(title)
        .child(insert)
        .child(dismiss)
}

fn change_row(pane: Pane, change: &Change, t: &Look) -> El {
    let (label, control) = match change {
        Change::Updated(_) => ("The suggested draft was updated", "Replace"),
        Change::Withdrawn { .. } => ("The suggested draft was withdrawn", "Clear"),
    };
    let replace = action(control, ButtonVariant::Outline, t).on_press(move |s: &mut Teams| s.acknowledge_suggestion_change(pane, true));
    let keep = cross("Keep my text", t).on_press(move |s: &mut Teams| s.acknowledge_suggestion_change(pane, false));
    let mut panel = col().key("suggested-change").gap(4.0).child(
        row()
            .gap(6.0)
            .items_center()
            .child(text(label).font(t.kit.ty.ui_medium).color(t.text).grow(1.0).min_w(0.0).wrap())
            .child(replace)
            .child(keep),
    );
    if let Change::Updated(draft) = change {
        panel = panel.child(preview(&draft.text, t));
    }
    panel
}

fn preview(words: &str, t: &Look) -> El {
    col()
        .key("suggested-preview")
        .w_full()
        .max_h(160.0)
        .scroll(rune::ScrollSpec { stick_bottom: false })
        .child(text(words.to_owned()).font(look::BODY).color(t.secondary).wrap())
}

fn action(label: &'static str, variant: ButtonVariant, t: &Look) -> El {
    chrome::keeps_focus(Button::new(label).variant(variant).control_size(ControlSize::Small).build(&t.kit))
}

fn cross(label: &'static str, t: &Look) -> El {
    chrome::keeps_focus(
        IconButton::new(&crate::icons::X)
            .variant(IconButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .label(label)
            .help(label)
            .build(&t.kit),
    )
}

fn feedback_row(pane: Pane, note: &super::Feedback, edit: &TextEdit, t: &Look) -> El {
    let label = match note.outcome {
        Outcome::Done => "Draft sent",
        Outcome::Dismissed => "Draft dismissed",
    };
    let field = text_input(edit, t.kit.ty.ui)
        .key("draft-feedback-text")
        .label("Draft feedback")
        .grow(1.0)
        .min_w(0.0)
        .color(t.text)
        .placeholder("Feedback for the draft writer", t.tertiary)
        .on_input_key(move |s: &mut Teams, key, _| match key.key {
            Key::Tab => true,
            Key::Escape => {
                s.composer_mut(pane).draft_feedback = None;
                s.focus_composer(pane);
                true
            }
            _ => false,
        })
        .on_edit(move |s: &mut Teams| &mut s.composer_mut(pane).draft_feedback_text)
        .on_submit(move |s: &mut Teams, _| s.send_draft_feedback(pane));
    let submit = Button::new("Send feedback")
        .variant(ButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .disabled(note.sending || edit.text.trim().is_empty())
        .on_press(move |s: &mut Teams| s.send_draft_feedback(pane))
        .build(&t.kit);
    row()
        .key("draft-feedback")
        .gap(6.0)
        .items_center()
        .child(text(label).font(t.kit.ty.ui_medium).color(t.text))
        .child(field)
        .child(submit)
        .child(cross("Close feedback", t).on_press(move |s: &mut Teams| s.composer_mut(pane).draft_feedback = None))
}

pub fn settings(s: &Teams, t: &Look) -> El {
    let ui = &s.ui.settings;
    let model = s.m.read();
    let inbox = &model.compose.suggested;
    let status = if let Some(problem) = &inbox.problem {
        format!("Could not read the draft feed ({problem}).")
    } else if let Some(feed) = &inbox.feed {
        format!("Connected to {}. {} suggested drafts.", feed.source, feed.drafts.len())
    } else if inbox.source.is_some() {
        "Waiting for the draft feed.".into()
    } else {
        "A draft feed can suggest messages for you to review.".into()
    };
    col()
        .key("draft-feed-settings")
        .gap(8.0)
        .w_full()
        .padding(12.0)
        .radius(t.kit.radius.lg)
        .border(1.0, t.kit.c.border_base)
        .child(text("Draft feed").font(t.kit.ty.ui_medium).color(t.text))
        .child(text(status).font(t.kit.ty.small).color(t.secondary).wrap())
        .child(config_field(&ui.draft_feed_url, "Feed address", false, t, |ui| {
            &mut ui.draft_feed_url
        }))
        .child(config_field(&ui.draft_feed_token, "Feed token", true, t, |ui| {
            &mut ui.draft_feed_token
        }))
        .child(
            row()
                .justify_end()
                .child(action("Save feed", ButtonVariant::Outline, t).on_press(|s: &mut Teams| s.configure_draft_feed())),
        )
}

fn config_field(
    edit: &TextEdit,
    label: &'static str,
    secure: bool,
    t: &Look,
    lens: fn(&mut crate::settings::SettingsUi) -> &mut TextEdit,
) -> El {
    let field = text_input(edit, t.kit.ty.ui)
        .w_full()
        .label(label)
        .color(t.text)
        .placeholder(label, t.tertiary)
        .on_edit(move |s: &mut Teams| lens(&mut s.ui.settings));
    row()
        .w_full()
        .padding(8.0)
        .radius(t.kit.radius.md)
        .fill(t.kit.c.layer_02)
        .child(if secure { field.secure() } else { field })
}

impl Teams {
    pub fn fill_draft_feed_settings(&mut self) {
        let model = self.m.read();
        let source = model.compose.suggested.source.as_ref();
        self.ui.settings.draft_feed_url = TextEdit::new(source.map_or("", |source| source.url.as_str()));
        // A blank token field keeps the existing secret.
        self.ui.settings.draft_feed_token = TextEdit::new("");
    }

    fn configure_draft_feed(&mut self) {
        if !self.svc.live() {
            self.notify("Draft feed settings are read-only in this copy.");
            return;
        }
        let url = self.ui.settings.draft_feed_url.text.trim().to_owned();
        let token = self.ui.settings.draft_feed_token.text.trim();
        let existing = self.m.read().compose.suggested.source.clone();
        let source = if url.is_empty() {
            None
        } else {
            if let Err(error) = Source::check(&url) {
                self.notify(error.to_string());
                return;
            }
            let token = if token.is_empty() {
                existing
                    .filter(|source| source.url == url)
                    .map(|source| source.token)
                    .unwrap_or_default()
            } else {
                token.to_owned()
            };
            Some(Source { url, token })
        };
        if let Err(error) = Source::save(source.as_ref()) {
            self.notify(format!("Could not save the draft feed settings ({error})."));
            return;
        }
        self.m.write().compose.suggested = super::Suggested {
            source,
            initialized: true,
            ..Default::default()
        };
        self.persist_suggested();
        self.refresh_sidebar();
        self.fill_draft_feed_settings();
    }
}
