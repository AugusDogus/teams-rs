use rune::{El, Key, TextEdit, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Keybind, TextInput};
use teams_core::draft_feed::{Outcome, Source};
use teams_model::suggested::SuggestedDraft;

use super::Change;
use crate::chrome;
use crate::icons;
use crate::look::{self, Look};
use crate::state::{Pane, Teams};

/// A placeholder laid out like the composer, with Tab in the text flow.
pub fn hint(s: &Teams, pane: Pane, t: &Look) -> Option<El> {
    let draft = s.suggested_hint(pane)?;
    let words = draft.text.trim().to_owned();
    let end = words.len();
    let label = format!("{words}. Press Tab to insert the suggested draft.");
    let tab = Keybind::new(&["Tab"]).build(&t.kit);
    let style = t.message_font(look::BODY);
    // Its quotes marked as the box will draw them once it is put in.
    let quotes: Vec<rune::LineFill> = teams_core::util::quote_runs(&words)
        .into_iter()
        .map(|run| rune::LineFill::new(run.start, run.end).bg(t.quote_ground()).left_bar(3.0, t.quote_edge().alpha(0.6)).radius(4.0))
        .collect();
    Some(
        text(words)
            .key("suggested-hint")
            .line_fills(quotes)
            .label(label)
            .font(style)
            .color(t.tertiary)
            .wrap()
            .max_h(style.line_px() * 16.0)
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
    let drafts = s.suggestion_list(pane);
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
        .gap(2.0)
        .px(4.0)
        .pt(5.0)
        .pb(6.0);
    if let Some(note) = feedback {
        panel = panel.child(note);
    }
    if let Some(change) = warning {
        panel = panel.child(change_row(pane, change, t));
    }
    let source = inbox.feed.as_ref().map_or("Draft feed", |feed| feed.source.as_str());
    let channel = id.contains("@thread.tacv2") && pane != Pane::Thread;
    if drafts.len() > 1 {
        // Several: every one a row, in the order to send them, the one
        // pressed shown whole under its row (the first until one is).
        let shown = (!composer.suggestions_folded).then(|| composer.previewed_suggestion.as_deref().filter(|id| drafts.iter().any(|draft| draft.id == *id)).unwrap_or(drafts[0].id.as_str()));
        let held = inbox.in_box.get(id).map(String::as_str);
        let head = format!("{} drafts from {source}. Send in this order, oldest message first.", drafts.len());
        panel = panel.child(text(head).key("suggested-order").font(t.kit.ty.text_xsmall).color(t.secondary).pl(6.0).pb(2.0));
        for (n, draft) in drafts.iter().enumerate() {
            let open = shown == Some(draft.id.as_str());
            let line = picker_row(s, draft, n, drafts.len(), pane, open, held == Some(draft.id.as_str()), channel, t);
            // The one shown whole: a card of its own, the accent down its
            // left, its words under its row inside it.
            let card = col().key(format!("suggestion-card-{}", draft.id)).w_full().radius(t.kit.radius.md);
            panel = panel.child(if open {
                card.fill(t.overlay)
                    .child(el().w(2.0).pin(Some(0.0), Some(5.0), None, Some(5.0)).radius(1.0).fill(t.accent_text))
                    .child(line)
                    .child(el().h(1.0).ml(26.0).mr(8.0).fill(t.kit.c.border_muted))
                    .child(preview(&draft.text, t).pl(26.0).pr(8.0).pt(5.0).pb(7.0))
            } else {
                card.child(line)
            });
        }
        // (Clear of the reply's bar, which runs a point over what is above it.)
        panel = panel.child(el().h(5.0));
    } else if let Some(first) = drafts.first() {
        panel = panel.child(draft_row(first, 0, pane, source, channel, false, t));
        if composer.previewed_suggestion.as_deref() == Some(first.id.as_str()) {
            panel = panel.child(preview(&first.text, t));
        }
    }
    Some(super::super::view::attached_banner(t, panel))
}

/// One of several drafts: its place in the order, what it says (its
/// title, else its first words) over the message it answers (who, when
/// and its words), Insert (or that it is the one in the box) and the
/// cross. A press shows it whole under the row and takes the transcript
/// to the message it answers; a press on the one shown folds it.
#[allow(clippy::too_many_arguments)]
fn picker_row(s: &Teams, draft: &SuggestedDraft, n: usize, of: usize, pane: Pane, open: bool, in_box: bool, channel: bool, t: &Look) -> El {
    let answers = match &draft.reply_to {
        Some(target) => match s.message_in(pane, target) {
            Some(message) => {
                let said = teams_core::util::html_to_text(&message.html).split_whitespace().collect::<Vec<_>>().join(" ");
                let who = if message.from_me { "you".to_owned() } else { t.shown(&message.sender).into_owned() };
                // (A message of pictures alone has no words to show.)
                if said.is_empty() { format!("Answers {who}, {} (a picture or a file)", message.time) } else { format!("Answers {who}, {}: {said}", message.time) }
            }
            None => "Answers an earlier message (press to go to it)".to_owned(),
        },
        None if channel => "A new post".to_owned(),
        None => "A new message".to_owned(),
    };
    let summary = draft.summary();
    let (uid, target) = (draft.id.clone(), draft.reply_to.clone());
    let words = col()
        .grow(1.0)
        .min_w(0.0)
        .child(text(summary.clone()).font(t.kit.ty.text_xsmall_medium).color(t.text).truncate())
        .child(text(answers.clone()).key(format!("suggestion-answers-{}", draft.id)).font(t.kit.ty.text_xsmall).color(t.secondary).truncate());
    let title = row()
        .grow(1.0)
        .min_w(0.0)
        .min_h(36.0)
        .px(6.0)
        .gap(8.0)
        .items_center()
        .radius(t.kit.radius.md)
        .role("button")
        .label(format!("Draft {} of {of}. {summary}. {answers}", n + 1))
        .child(text(format!("{}", n + 1)).font(t.kit.ty.text_xsmall_medium).color(t.secondary).w(12.0))
        .child(words)
        .on_press(move |s: &mut Teams| {
            let composer = s.composer_mut(pane);
            composer.suggestions_folded = open;
            composer.previewed_suggestion = Some(uid.clone());
            if let (false, Some(target)) = (open, &target) {
                s.show_suggestion_target(pane, target);
            }
        });
    let title = if open { title } else { t.kit.interactive(title) };
    let id = draft.id.clone();
    let act = if in_box {
        row()
            .key(format!("suggestion-in-box-{}", draft.id))
            .h(20.0)
            .px(8.0)
            .items_center()
            .radius(10.0)
            .fill(t.accent_text.alpha(0.16))
            .help("This draft is in the message box now")
            .child(text("In the box").font(t.kit.ty.text_xsmall_medium).color(t.accent_text))
    } else {
        action("Insert", ButtonVariant::Outline, t).key(format!("suggestion-insert-{}", draft.id)).on_press(move |s: &mut Teams| s.insert_suggestion(pane, &id))
    };
    let id = draft.id.clone();
    let dismiss = cross("Dismiss this draft for good (its feed is told)", t).on_press(move |s: &mut Teams| s.dismiss_suggestion(pane, id.clone()));
    row().key(format!("suggestion-{}", draft.id)).gap(4.0).pr(2.0).items_center().child(title).child(act).child(dismiss)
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
    let wording = draft.summary();
    let title = row().min_h(24.0).pl(6.0).gap(4.0).items_center()
        .grow(1.0)
        .min_w(0.0)
        .role("button")
        .label(format!("{kind}. {wording}"))
        .child(icon(if draft.reply_to.is_some() { &icons::REPLY } else { &icons::NOTEBOOK_PEN }, 14.0).color(t.secondary))
        .child(text(format!("{kind} from {source}")).font(t.kit.ty.text_xsmall_medium).color(t.text).shrink())
        .child(text(wording).font(t.kit.ty.text_xsmall).color(t.secondary).truncate().grow(1.0).min_w(0.0))
        .children((!files.is_empty()).then(|| text(files).font(t.kit.ty.small).color(t.secondary)))
        .children((more > 0).then(|| {
            text(if open { "Show less".into() } else { format!("+{more} more") })
                .font(t.kit.ty.text_xsmall).color(t.secondary)
        }))
        .on_press(move |s: &mut Teams| {
            if let Some(target) = &target {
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
        .gap(4.0)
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

/// A draft's words whole, drawn as they would be sent (the send's own
/// markup of them, through the transcript's renderer): its quotes as
/// quotes, its lists as lists. Drawn as the text typed, a draft answering
/// a list point by point was `> ` lines among plain ones in one grey, and
/// Augie asked which was which (2026-12-10).
fn preview(words: &str, t: &Look) -> El {
    let html = teams_core::util::compose_html(words.trim());
    col()
        .key("suggested-preview")
        .w_full()
        .max_h(240.0)
        .scroll(rune::ScrollSpec { stick_bottom: false })
        .child(crate::html_view::piece(&html, &mut crate::html_view::Ctx::new(t, t.text, "suggested-words")))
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
    let field = TextInput::new(edit)
        .label("Draft feedback")
        .plain()
        .width(None)
        .text_style(t.kit.ty.ui)
        .placeholder("Feedback for the draft writer")
        .on_key(move |s: &mut Teams, key, _| match key.key {
            Key::Tab => true,
            Key::Escape => {
                s.composer_mut(pane).draft_feedback = None;
                s.focus_composer(pane);
                true
            }
            _ => false,
        })
        .on_edit(move |s: &mut Teams| &mut s.composer_mut(pane).draft_feedback_text)
        .on_submit(move |s: &mut Teams, _| s.send_draft_feedback(pane))
        .build(&t.kit)
        .key("draft-feedback-text")
        .grow(1.0)
        .min_w(0.0);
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
    let field = TextInput::new(edit)
        .width(None)
        .text_style(t.kit.ty.ui)
        .label(label)
        .placeholder(label)
        .on_edit(move |s: &mut Teams| lens(&mut s.ui.settings));
    let field = if secure { field.secure() } else { field };
    field.build(&t.kit)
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
        if !self.svc.live() || self.svc.canary().is_some() {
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
