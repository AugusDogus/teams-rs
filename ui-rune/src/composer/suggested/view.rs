use rune::{Color, El, Key, TextEdit, col, el, icon, row, text};
use anomaly_rune_ui::{Button as Action, ButtonSize, ButtonTone, StatusPill, Tone};
use rune_kit::{Button, ButtonVariant, Collapsible, ControlSize, IconButton, IconButtonVariant, ScrollBar, TextInput};
use teams_core::draft_feed::{Outcome, Source};
use teams_model::suggested::{DraftFile, SuggestedDraft};

use super::{Change, FeedbackFor};
use crate::chrome;
use crate::icons;
use crate::look::{self, Look};
use crate::state::{Pane, Teams};

/// How tall the list of several drafts grows before it scrolls (the GPUI
/// app's `suggested-rows`).
const LIST_MAX_H: f32 = 320.0;
/// How tall a draft's words shown whole grow before they scroll (the
/// GPUI app's `render_suggested_preview`).
const PREVIEW_MAX_H: f32 = 180.0;

/// A placeholder laid out like the composer, with Tab in the text flow.
pub fn hint(s: &Teams, pane: Pane, t: &Look) -> Option<El> {
    let draft = s.suggested_hint(pane)?;
    // The disclosure already shows the formatted message. Only suppress
    // the placeholder here so Tab still accepts the draft.
    if (draft.reply_to.is_none() || pane == Pane::Thread)
        && s.composer(pane).previewed_suggestion.as_deref() == Some(draft.id.as_str())
    {
        return None;
    }
    let words = draft.text.trim().to_owned();
    let end = words.len();
    let label = if draft.attachments.is_empty() {
        format!("{words}. Press Tab to insert the suggested draft.")
    } else {
        let names: Vec<&str> = draft.attachments.iter().map(|file| file.name.as_str()).collect();
        let count = draft.attachments.len();
        format!(
            "{words}. Includes {count} attachment{}: {}. Press Tab to insert the suggested draft.",
            if count == 1 { "" } else { "s" },
            names.join(", "),
        )
    };
    let tab = crate::chrome::keeps_focus(
        row()
            .key("insert-hint")
            .role("button")
            .label("Insert suggested draft")
            .help("Insert suggested draft (Tab)")
            .radius(4.0)
            .hover(t.kit.c.hover)
            .cursor(rune::Cursor::Pointer)
            .on_press(move |s: &mut Teams| {
                s.accept_suggested_hint(pane);
            })
            .child(t.hint("insert-hint-cap", &["Tab"])),
    );
    let style = t.message_font(look::BODY);
    // Its quotes marked as the box will draw them once it is put in.
    let quotes: Vec<rune::LineFill> = teams_core::util::quote_runs(&words)
        .into_iter()
        .map(|run| rune::LineFill::new(run.start, run.end).bg(t.quote_ground()).left_bar(3.0, t.quote_edge().alpha(0.6)).radius(4.0))
        .collect();
    let hint = text(words)
        .key("suggested-hint")
        .w_full()
        .line_fills(quotes)
        .label(label)
        .font(style)
        .color(t.tertiary)
        .wrap_anywhere()
        .inline(
            end,
            rune::text::InlineBox::new(38.0, 18.0).align(rune::text::InlineAlign::TextCenter),
            row().pl(6.0).child(tab),
        );
    // Cap the viewport, not the text. Rune measures the full wrapped
    // paragraph even when the text itself has a smaller paint clip.
    // Leave eight lines for the banner, controls and some conversation.
    let line = style.line_px();
    let lines = rune::memo::layout_size(pane.key()).map_or(1.0, |[_, h]| (h / line - 8.0).floor().clamp(1.0, 24.0));
    let files = attachment_previews(&draft.attachments, "suggested-hint-files", true, t).map(El::inert);
    Some(
        col()
            .key(format!("draft-scroll-{}", draft.id))
            .w_full()
            .max_h(lines * line)
            .scroll(rune::ScrollSpec { stick_bottom: false })
            .child(hint.cursor(rune::Cursor::Text))
            .children(files)
            .scroll_bar(&t.kit),
    )
}

pub fn card(s: &Teams, pane: Pane, t: &Look) -> Option<El> {
    let model = s.m.read();
    let id = model.open_id(pane)?;
    let inbox = &model.compose.suggested;
    let composer = s.composer(pane);
    let drafts = s.suggestion_list(pane);
    let warning = inbox.changes.get(id).filter(|_| !composer.editing() && !inbox.in_box.get(id).is_some_and(|held| inbox.applying.contains(held)));
    let source = inbox.feed.as_ref().filter(|feed| !t.streamer && !feed.source.is_empty()).map_or("Draft feed", |feed| feed.source.as_str());
    let feedback = composer
        .draft_feedback
        .as_ref()
        .filter(|note| note.source == inbox.source)
        .map(|note| feedback_row(pane, note, &composer.draft_feedback_text, source, t));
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
    let channel = id.contains("@thread.tacv2") && pane != Pane::Thread;
    if let Some(change) = warning {
        // The draft in this box, changed or withdrawn at its source since
        // its words were edited here: said in the rows' place, as the
        // GPUI app's, until it is answered.
        panel = panel.child(change_row(s, pane, change, t));
    } else if drafts.len() > 1 {
        // Several: every one a row, in the order to send them, the one
        // pressed shown whole under its row (the first until one is).
        let shown = (!composer.suggestions_folded).then(|| composer.previewed_suggestion.as_deref().filter(|id| drafts.iter().any(|draft| draft.id == *id)).unwrap_or(drafts[0].id.as_str()));
        let held = inbox.in_box.get(id).map(String::as_str);
        let head = format!("{} drafts from {source}. Send in this order, oldest message first.", drafts.len());
        panel = panel.child(text(head).key("suggested-order").wrap().w_full().font(t.kit.ty.text_xsmall).color(t.secondary).pl(6.0).pb(2.0));
        // As tall as 320 points, then scrolling (the GPUI app's list): a
        // chat with a dozen drafts would otherwise push its transcript
        // off the window.
        let mut rows = col().key("suggested-rows").w_full().gap(2.0).max_h(LIST_MAX_H).scroll(rune::ScrollSpec { stick_bottom: false });
        for (n, draft) in drafts.iter().enumerate() {
            let open = shown == Some(draft.id.as_str());
            rows = rows.child(picker_row(s, draft, n, drafts.len(), pane, open, held == Some(draft.id.as_str()), channel, source, t));
        }
        // (Clear of the reply's bar, which runs a point over what is above it.)
        panel = panel.child(rows).child(el().h(5.0));
    } else if let Some(first) = drafts.first() {
        panel = panel.child(draft_row(s, first, pane, source, channel, t));
    }
    Some(super::super::view::attached_banner(t, panel))
}

/// What a card or row says of a draft: nothing of its words while the
/// screen is being shown to others (the GPUI app's `suggested_summary`).
fn summary(draft: &SuggestedDraft, t: &Look) -> String {
    if t.streamer { "Suggested message".to_owned() } else { draft.summary() }
}

/// What Insert is waiting on for `draft`, if anything: its files being
/// fetched, or the message it answers being found (the GPUI app's
/// `suggested_controls`).
fn waiting_on(s: &Teams, pane: Pane, draft: &SuggestedDraft) -> Option<&'static str> {
    let composer = s.composer(pane);
    if composer.fetching_suggestion.as_deref() == Some(draft.id.as_str()) {
        Some("Getting files for suggested draft")
    } else if composer.pending_suggestion.as_ref().is_some_and(|pending| pending.draft.id == draft.id) {
        Some("Finding target message for suggested draft")
    } else {
        None
    }
}

/// A draft's Insert: it puts the draft in the box and sends nothing,
/// which its tip says; while its message is being found or its files
/// fetched it shows a spinner and a press does nothing.
fn insert_button(s: &Teams, pane: Pane, draft: &SuggestedDraft, t: &Look) -> El {
    let waiting = waiting_on(s, pane, draft);
    let id = draft.id.clone();
    let said = match waiting {
        Some(reason) => format!("{reason}: {}", summary(draft, t)),
        None => format!("Insert the suggested draft into your message: {}", summary(draft, t)),
    };
    let button = Action::new("Insert")
        .size(ButtonSize::Small)
        .disabled(s.composer(pane).sending.is_some())
        .busy(waiting.is_some())
        .help("Put this draft in your message to read and edit. Nothing is sent until you send it.")
        .on_press(move |s: &mut Teams| s.insert_suggestion(pane, &id))
        .label(said)
        .build(t.paint());
    chrome::keeps_focus(button).key(format!("suggestion-insert-{}", draft.id))
}

/// A draft's cross: for good, its feed told, which its tip says.
fn dismiss_button(pane: Pane, draft: &SuggestedDraft, source: &str, t: &Look) -> El {
    let id = draft.id.clone();
    cross(format!("Dismiss the suggested draft for good: {}", summary(draft, t)), format!("Dismiss this draft for good: {source} is told, and takes it off its list"), t)
        .key(format!("suggestion-dismiss-{}", draft.id))
        .on_press(move |s: &mut Teams| s.dismiss_suggestion(pane, id.clone()))
}

/// A paperclip (or media icon) and how many files a draft comes with, where it has any.
fn files_mark(draft: &SuggestedDraft, t: &Look) -> Option<El> {
    let held = draft.attachments.len();
    (held > 0).then(|| {
        let glyph = if draft.attachments.iter().all(is_video_file) {
            &icons::VIDEO
        } else if draft.attachments.iter().all(DraftFile::is_picture) {
            &icons::IMAGE
        } else {
            &icons::PAPERCLIP
        };
        row().key(format!("suggestion-files-{}", draft.id)).gap(3.0).items_center().shrink_by(0.0)
            .child(icon(glyph, 12.0).color(t.tertiary))
            .child(text(held.to_string()).font(t.kit.ty.text_xsmall).color(t.tertiary))
    })
}

fn file_ext(file: &DraftFile) -> Option<&str> {
    std::path::Path::new(&file.name).extension().and_then(|e| e.to_str()).filter(|e| !e.is_empty())
}

fn is_video_file(file: &DraftFile) -> bool {
    file_ext(file).is_some_and(|ext| crate::video::is_video(&ext.to_ascii_lowercase()))
}

fn attachment_detail(file: &DraftFile) -> String {
    let ext = file_ext(file).map(str::to_ascii_uppercase);
    let mut parts: Vec<String> = Vec::with_capacity(3);
    if is_video_file(file) {
        parts.push("Video".to_owned());
        if let Some(ext) = ext {
            parts.push(ext);
        }
    } else if file.is_picture() {
        parts.push("Image".to_owned());
        if let Some(ext) = ext {
            parts.push(ext);
        }
    } else {
        parts.push(ext.unwrap_or_else(|| "File".to_owned()));
    }
    if let Some(bytes) = file.size {
        parts.push(crate::files::human_size(bytes));
    }
    parts.join(" · ")
}

/// Preview cards for a draft's attachments, laid out below the draft words
/// where attached videos, pictures, and files sit on the sent message.
fn attachment_previews(files: &[DraftFile], key: &'static str, muted: bool, t: &Look) -> Option<El> {
    if files.is_empty() || t.streamer {
        return None;
    }
    let k = &t.kit;
    let (card_bg, title_ink, meta_ink, icon_ink) = if muted {
        (k.c.bg_deep.alpha(0.65), t.secondary, t.tertiary, t.tertiary)
    } else {
        (t.raised, t.text, t.secondary, t.secondary)
    };
    let mut strip = row().key(key).w_full().pt(8.0).gap(8.0).flex_wrap();
    for (ix, file) in files.iter().enumerate() {
        let thumb = if is_video_file(file) {
            let badge = col()
                .size(22.0, 22.0)
                .radius(11.0)
                .fill(Color::BLACK.alpha(if muted { 0.35 } else { 0.55 }))
                .border(1.0, Color::WHITE.alpha(if muted { 0.45 } else { 0.8 }))
                .center()
                .child(icon(&icons::PLAY, 10.0).color(Color::WHITE.alpha(if muted { 0.7 } else { 0.95 })));
            col()
                .size(56.0, 36.0)
                .shrink_by(0.0)
                .radius(k.radius.md)
                .fill(k.c.bg_deep)
                .border(1.0, k.c.border_muted)
                .center()
                .child(badge)
        } else {
            let glyph = if file.is_picture() { &icons::IMAGE } else { &icons::FILE };
            col()
                .size(40.0, 36.0)
                .shrink_by(0.0)
                .radius(k.radius.md)
                .fill(k.c.bg_deep)
                .border(1.0, k.c.border_muted)
                .center()
                .child(icon(glyph, 16.0).color(icon_ink))
        };
        let meta = col()
            .min_w(0.0)
            .shrink()
            .gap(1.0)
            .child(text(file.name.clone()).font(k.ty.text_xsmall_medium).color(title_ink).truncate())
            .child(text(attachment_detail(file)).font(k.ty.small).color(meta_ink).truncate());
        let card = row()
            .key(format!("{key}-{ix}"))
            .items_center()
            .gap(10.0)
            .pl(6.0)
            .pr(12.0)
            .py(6.0)
            .max_w(320.0)
            .min_w(0.0)
            .shrink()
            .radius(k.radius.lg)
            .fill(card_bg)
            .border(1.0, k.c.border_muted)
            .child(thumb)
            .child(meta);
        strip = strip.child(card);
    }
    Some(strip)
}

/// One of several drafts: its place in the order, what it says (its
/// title, else its first words) over the message it answers (who, when
/// and its words), Insert (or that it is the one in the box) and the
/// cross. A press shows it whole under the row and takes the transcript
/// to the message it answers; a press on the one shown folds it.
#[allow(clippy::too_many_arguments)]
fn picker_row(s: &Teams, draft: &SuggestedDraft, n: usize, of: usize, pane: Pane, open: bool, in_box: bool, channel: bool, source: &str, t: &Look) -> El {
    let answers = match &draft.reply_to {
        Some(target) => match s.message_in(pane, target) {
            Some(message) => {
                let said = teams_core::util::html_to_text(&message.html).split_whitespace().collect::<Vec<_>>().join(" ");
                let said = t.message_preview(&said);
                let who = if message.from_me { "you".to_owned() } else { t.shown(&message.sender).into_owned() };
                // (A message of pictures alone has no words to show.)
                if said.is_empty() { format!("Answers {who}, {} (a picture or a file)", message.display_time()) } else { format!("Answers {who}, {}: {said}", message.display_time()) }
            }
            None => "Answers an earlier message (press to go to it)".to_owned(),
        },
        None if channel => "A new post".to_owned(),
        None => "A new message".to_owned(),
    };
    let summary = summary(draft, t);
    let (uid, target) = (draft.id.clone(), draft.reply_to.clone());
    let words = col()
        .grow(1.0)
        .min_w(0.0)
        .child(text(summary.clone()).font(t.kit.ty.text_xsmall_medium).color(t.text).truncate())
        .child(text(answers.clone()).key(format!("suggestion-answers-{}", draft.id)).font(t.kit.ty.text_xsmall).color(t.secondary).truncate());
    let title = row().key(format!("suggestion-{}", draft.id))
        .gap(6.0).items_center().child(words).children(files_mark(draft, t));
    let act = if in_box {
        StatusPill::new("In the box").tone(Tone::Accent).compact(true).build(t.paint())
            .key(format!("suggestion-in-box-{}", draft.id)).help("This draft is in the message box now")
    } else {
        insert_button(s, pane, draft, t)
    };
    let mut item = Collapsible::new(format!("Draft {} of {of}. {summary}. {answers}", n + 1), open)
        .control_size(ControlSize::ExtraLarge)
        .arrow_always().arrow_end()
        .leading(text((n + 1).to_string()).font(t.kit.ty.text_xsmall_medium).color(t.secondary))
        .title_with(move |_, _| title.w_full().shrink().min_w(0.0))
        .trailing(act)
        .trailing(dismiss_button(pane, draft, source, t))
        .on_toggle(move |s: &mut Teams| {
            let composer = s.composer_mut(pane);
            composer.suggestions_folded = open;
            composer.previewed_suggestion = Some(uid.clone());
            if let (false, Some(target)) = (open, &target) {
                s.show_suggestion_target(pane, target);
            }
        });
    if open {
        item = item.child(preview(s, draft, t).pl(26.0).pr(8.0).pb(7.0));
    }
    item.build(&t.kit).key(format!("suggestion-card-{}", draft.id))
}

/// A chat's one draft: where it would go and from whom, what it says,
/// Insert and the cross. Its words are the box's hint, so a press on the
/// row goes to the message it answers, where it answers one; one that
/// answers none shows its words under the row (the hint is not there
/// while the box holds anything, which the GPUI app's row has no answer
/// for).
fn draft_row(s: &Teams, draft: &SuggestedDraft, pane: Pane, source: &str, channel: bool, t: &Look) -> El {
    let kind = if draft.reply_to.is_some() {
        "Reply"
    } else if channel {
        "New post"
    } else {
        "New message"
    };
    let target = draft.reply_to.clone().filter(|_| pane != Pane::Thread);
    let wording = summary(draft, t);
    let label = match &target {
        Some(_) => format!("Go to the message this draft answers: {wording}"),
        None => format!("{kind}. {wording}"),
    };
    let title = row().key(format!("suggestion-{}", draft.id)).gap(4.0).items_center().shrink().min_w(0.0)
        .child(icon(if draft.reply_to.is_some() { &icons::REPLY } else { &icons::NOTEBOOK_PEN }, 14.0).color(t.secondary))
        .child(text(format!("{kind} from {source}")).font(t.kit.ty.text_xsmall_medium).color(t.text).truncate().shrink().min_w(0.0))
        .child(text(wording).font(t.kit.ty.text_xsmall).color(t.secondary).truncate().shrink().min_w(0.0))
        .children(files_mark(draft, t));
    let insert = insert_button(s, pane, draft, t);
    let dismiss = dismiss_button(pane, draft, source, t);
    if let Some(target) = target {
        // A reply jumps to its parent. It has no expandable content.
        let jump = Button::new(label).variant(ButtonVariant::Ghost).control_size(ControlSize::Regular)
            .label_with(move |_, _| title)
            .on_press(move |s: &mut Teams| s.show_suggestion_target(pane, &target))
            .build(&t.kit).shrink().min_w(0.0);
        return row().w_full().gap(4.0).items_center().child(chrome::keeps_focus(jump).grow(1.0)).child(insert).child(dismiss);
    }
    draft_preview(s, pane, draft, label, title, insert, dismiss, t)
}

/// Keep actions outside the disclosure trigger so inserting or replacing
/// a draft cannot also open its preview.
#[allow(clippy::too_many_arguments)]
fn draft_preview(s: &Teams, pane: Pane, draft: &SuggestedDraft, label: String, title: El, action: El, dismiss: El, t: &Look) -> El {
    let id = draft.id.clone();
    let open = s.composer(pane).previewed_suggestion.as_deref() == Some(id.as_str());
    let mut item = Collapsible::new(label, open)
        .control_size(ControlSize::Regular)
        .arrow_always().arrow_end()
        .title_with(move |_, _| title.w_full().shrink().min_w(0.0))
        .trailing(action)
        .trailing(dismiss)
        .on_toggle_tx(move |s: &mut Teams, tx| {
            s.composer_mut(pane).previewed_suggestion = (!open).then(|| id.clone());
            // Clicking the header should leave Tab ready to insert. Keyboard
            // users can still tab through the disclosure and its actions.
            if !tx.focus_visible() && s.suggested_hint(pane).is_some() {
                s.focus_composer(pane);
            }
        });
    if open {
        item = item.child(preview(s, draft, t).pl(24.0).pr(8.0).pb(6.0));
    }
    item.build(&t.kit)
}

/// The line over a box whose draft its feed has changed or withdrawn
/// since the words were edited there (the GPUI app's
/// `render_suggested_changed` and `render_suggested_withdrawn`). Changed:
/// pressed, it shows the changed words; Replace puts them in place of
/// what the box has, the cross keeps what the box has. Withdrawn: Clear
/// empties the box, the cross keeps it.
fn change_row(s: &Teams, pane: Pane, change: &Change, t: &Look) -> El {
    let k = &t.kit;
    let (said, control, does, tip) = match change {
        Change::Updated(_) => ("Draft updated", "Replace", "Replace your message with the updated draft", "Replace your message with the updated draft. Nothing is sent."),
        Change::Withdrawn { .. } => ("Draft withdrawn", "Clear", "Clear your message", "Clear your message. Nothing is sent."),
    };
    let act = Action::new(control)
        .size(ButtonSize::Small)
        .help(tip)
        .on_press(move |s: &mut Teams| s.acknowledge_suggestion_change(pane, true))
        .label(does)
        .build(t.paint());
    let act = chrome::keeps_focus(act).key("suggested-change-act");
    let keep = cross("Keep your message", "Keep your message", t).key("suggested-change-keep").on_press(move |s: &mut Teams| s.acknowledge_suggestion_change(pane, false));
    let line = row()
        .key("suggested-change-line")
        .min_h(24.0)
        .pl(6.0)
        .gap(4.0)
        .items_center()
        .min_w(0.0)
        .radius(k.radius.md)
        .child(icon(&icons::NOTEBOOK_PEN, 14.0).color(t.secondary))
        .child(text(said).font(k.ty.text_xsmall_medium).color(t.text).shrink_by(0.0))
        .child(text("Your message is unchanged.").font(k.ty.text_xsmall).color(t.secondary).truncate().grow(1.0).min_w(0.0));
    let panel = match change {
        Change::Updated(draft) => draft_preview(s, pane, draft, "Draft updated since you edited it. Show the updated draft".into(), line, act, keep, t),
        Change::Withdrawn { .. } => row().gap(4.0).items_center().child(line.grow(1.0)).child(act).child(keep),
    };
    panel.w_full().key("suggested-change")
}

/// A draft's words whole, drawn as they would be sent (the send's own
/// markup of them, through the transcript's renderer): its quotes as
/// quotes, its lists as lists. Drawn as the text typed, a draft answering
/// a list point by point was `> ` lines among plain ones in one grey, and
/// Augie asked which was which (2026-12-10). None of them while the
/// screen is being shown to others, as the GPUI app's.
fn preview(s: &Teams, draft: &SuggestedDraft, t: &Look) -> El {
    let k = &t.kit;
    // A channel's draft that answers nothing is a post of its own, and
    // says so in a line: pressed, it has no thread to open, which "New
    // post" on its row alone did not get across (the GPUI app's
    // `render_suggested_preview`).
    let new_post = (draft.reply_to.is_none() && teams_model::is_channel(&draft.conversation)).then(|| {
        let channel = s.m.read().sidebar.title_of(&draft.conversation).map_or_else(|| "this channel".to_owned(), |title| t.shown(title).into_owned());
        let note = format!("A new post for {channel}, not a reply: no thread exists for it yet. Insert puts it in \"Start a new post\" below.");
        text(note).key("suggested-new-post").font(k.ty.text_xsmall).color(t.secondary).wrap().pb(6.0)
    });
    let recipients = draft.new_chat.as_ref().filter(|_| !t.streamer).map(|chat| {
        let users = chat.users.join(", ");
        let line = match chat.topic.as_ref().filter(|_| teams_model::send::draft_members(&draft.conversation).is_some()) {
            Some(topic) => format!("New group “{topic}” with {users}"),
            None => format!("To {users}"),
        };
        text(line).key("suggested-recipients").font(k.ty.text_xsmall).color(t.secondary).wrap().pb(6.0)
    });
    let words = if t.streamer {
        text("Hidden while the screen is being shown.").key("suggested-hidden").font(k.ty.text_xsmall).color(t.secondary).wrap()
    } else {
        let html = teams_core::util::compose_html(draft.text.trim());
        crate::html_view::piece(&html, &mut crate::html_view::Ctx::new(t, t.text, "suggested-words"))
    };
    // The files it comes with, shown as preview cards (none while the
    // screen is shown).
    let files = attachment_previews(&draft.attachments, "suggested-files", false, t);
    col()
        .key("suggested-preview")
        .w_full()
        .max_h(PREVIEW_MAX_H)
        .scroll(rune::ScrollSpec { stick_bottom: false })
        .children(new_post)
        .children(recipients)
        .child(words)
        .children(files)
}

fn cross(label: impl Into<String>, tip: impl Into<String>, t: &Look) -> El {
    chrome::keeps_focus(
        IconButton::new(&crate::icons::X)
            .variant(IconButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .label(label)
            .help(tip)
            .build(&t.kit),
    )
}

/// The line over the box of a chat whose draft was just sent or
/// dismissed (the GPUI app's `render_suggested_note`): what became of the
/// draft, a field for a note to its writer, a button that sends it to the
/// feed, and a cross.
fn feedback_row(pane: Pane, note: &super::Feedback, edit: &TextEdit, source: &str, t: &Look) -> El {
    let k = &t.kit;
    let (mark, label, asks): (&'static rune::Icon, _, _) = match note.kind {
        FeedbackFor::Edited => (&icons::CHECK, "Draft edited", "Why did you change it? (optional)"),
        FeedbackFor::Draft(Outcome::Done) => (&icons::CHECK, "Draft sent", "Anything to do differently next time? (optional)"),
        FeedbackFor::ReactionDismissed => (&icons::MESSAGE_SQUARE, "Reaction dismissed", "Anything to do differently next time? (optional)"),
        FeedbackFor::Draft(Outcome::Dismissed) => (&icons::MESSAGE_SQUARE, "Draft dismissed", "What was wrong with it? (optional)"),
    };
    let written = edit.text.trim();
    let (field_label, subject) = match note.kind {
        FeedbackFor::Draft(_) | FeedbackFor::Edited => ("Draft feedback", "draft"),
        FeedbackFor::ReactionDismissed => ("Reaction feedback", "reaction"),
    };
    let (ready, long) = (!written.is_empty() && !note.sending, written.chars().count() > teams_core::draft_feed::FEEDBACK_LIMIT);
    // Count the pane gutters and the banner inset as well as the outcome
    // and both actions. A thread can be narrow even in a large window.
    let width = rune::memo::layout_size(pane.key()).map_or(0.0, |[w, _]| w);
    let stacked = width < 700.0;
    let prompt = if width < 340.0 {
        "Feedback (optional)"
    } else if width < 420.0 && matches!(note.kind, FeedbackFor::Draft(Outcome::Done) | FeedbackFor::ReactionDismissed) {
        "What should change? (optional)"
    } else {
        asks
    };
    let field = TextInput::new(edit)
        .label(field_label)
        .description(asks)
        .width(None)
        .text_style(k.ty.ui)
        .placeholder(prompt)
        .on_key(move |s: &mut Teams, key, _| match key.key {
            Key::Escape => {
                s.composer_mut(pane).draft_feedback = None;
                s.focus_composer(pane);
                true
            }
            _ => false,
        })
        .on_edit(move |s: &mut Teams| &mut s.composer_mut(pane).draft_feedback_text)
        .on_submit(move |s: &mut Teams, _| s.send_draft_feedback(pane))
        .build(k)
        .key("draft-feedback-text")
        .min_w(0.0);
    let submit = Action::new("Send feedback")
        .tone(ButtonTone::GhostMuted)
        .size(ButtonSize::Small)
        .disabled(!ready)
        .busy(note.sending)
        .help(format!("Send this note to {source}. Nothing is posted in the chat."))
        .on_press(move |s: &mut Teams| s.send_draft_feedback(pane))
        .label(format!("Send your feedback on this {subject} to {source}"))
        .build(t.paint())
        .key("draft-feedback-send");
    let close = cross("Close without sending feedback", "Close without sending feedback", t).key("draft-feedback-close").on_press(move |s: &mut Teams| {
        // (The keyboard goes back to the box under it.)
        s.composer_mut(pane).draft_feedback = None;
        s.focus_composer(pane);
    });
    // A channel and its thread can both have feedback open.
    let scope = match pane {
        Pane::Main => "draft-feedback",
        Pane::Thread => "thread-draft-feedback",
        Pane::Meeting => "meeting-draft-feedback",
        Pane::Forward => "forward-draft-feedback",
    };
    let status = row().items_center().gap(6.0)
        .child(icon(mark, 14.0).color(t.secondary))
        .child(text(label).font(k.ty.text_xsmall_medium).color(t.text));
    let actions = row().items_center().gap(6.0).shrink_by(0.0).child(submit).child(close);
    let line = row().w_full().items_center().gap(6.0);
    let content = if stacked {
        col().w_full().gap(4.0).child(field.w_full())
            .child(line.flex_wrap().child(status.grow(1.0)).child(actions))
    } else {
        line.child(status).child(field.grow(1.0)).child(actions)
    };
    col()
        .key(scope)
        .on_key_preview(move |_: &mut Teams, event: &rune::KeyEvent, tx: &mut rune::Tx| {
            if event.key != Key::Tab { return false; }
            if event.mods.shift {
                tx.focus_previous_in(scope, true);
            } else {
                tx.focus_next_in(scope, true);
            }
            true
        })
        .w_full()
        .pl(6.0)
        .gap(2.0)
        .child(content)
        .children(long.then(|| {
            text(format!("Only the first {} characters are sent", teams_core::draft_feed::FEEDBACK_LIMIT)).key("draft-feedback-limit").font(k.ty.text_xsmall).color(t.secondary).wrap()
        }))
}

/// What Settings, Agents shows of the draft feed, as the GPUI app's rows
/// do: the address's field, the token's, what the feed last said, and
/// Save.
pub struct FeedSettings {
    pub address: El,
    pub token: El,
    pub status: (String, Tone),
    pub save: El,
}

pub fn settings(s: &Teams, t: &Look) -> FeedSettings {
    let ui = &s.ui.settings;
    let model = s.m.read();
    let inbox = &model.compose.suggested;
    let tone = match (&inbox.source, &inbox.problem, &inbox.feed) {
        (Some(_), Some(_), _) => Tone::Danger,
        (Some(_), None, Some(_)) => Tone::Success,
        _ => Tone::Muted,
    };
    let status = match (&inbox.source, &inbox.problem, &inbox.feed) {
        (None, ..) => "Off. Give a feed's address to have its drafts shown over the chats they are for.".to_owned(),
        (Some(_), Some(_), _) if t.streamer => "Could not refresh drafts. Details hidden in streamer mode. Retrying automatically.".to_owned(),
        (Some(_), Some(problem), _) => {
            let mut status = format!("Could not refresh drafts from the feed because {problem}. Retrying every {} seconds.", super::INTERVAL.as_secs());
            if let Some(at) = inbox.answered {
                status.push_str(&format!(" Last successful check at {}.", at.format(teams_core::clock::time())));
            }
            status
        }
        (Some(_), None, None) if t.streamer => "Checking for drafts.".to_owned(),
        (Some(source), None, None) => format!("Asking {}.", source.url),
        (Some(_), None, Some(feed)) => {
            let waiting = feed.drafts.iter().filter(|draft| !inbox.settled.contains(&draft.id) && !inbox.in_box.values().any(|placed| placed == &draft.id)).count();
            let from = if t.streamer || feed.source.is_empty() { "The feed" } else { feed.source.as_str() };
            let mut status = format!("{from} lists {waiting} draft{} to use.", if waiting == 1 { "" } else { "s" });
            let reactions = feed.reactions.iter().filter(|item| !inbox.settled.contains(&item.id)).count();
            if reactions > 0 {
                status.push_str(&format!(" {reactions} suggested reaction{} to review.", if reactions == 1 { "" } else { "s" }));
            }
            if let Some(at) = inbox.answered {
                status.push_str(&format!(" It last answered at {}.", at.format(teams_core::clock::time())));
            }
            status
        }
    };
    let url = ui.draft_feed_url.text.trim();
    let invalid = !t.streamer && !url.is_empty() && Source::check(url).is_err();
    let hint = invalid.then_some("Enter an HTTPS address or a local HTTP address.");
    let address = config_field(&ui.draft_feed_url, "Feed address", "https://example.com/drafts", false, t, |ui| &mut ui.draft_feed_url);
    FeedSettings {
        address: col().w(260.0).child(address).child(anomaly_rune_ui::field_error(t.paint(), "draft-feed-invalid", hint)),
        token: config_field(&ui.draft_feed_token, "Token", "Token", true, t, |ui| &mut ui.draft_feed_token),
        status: (status, tone),
        save: Action::new("Save").size(ButtonSize::Small).disabled(t.streamer || invalid).on_press(|s: &mut Teams| s.configure_draft_feed()).build(t.paint()).key("draft-feed-save").label("Save the draft feed"),
    }
}

fn config_field(
    edit: &TextEdit,
    label: &'static str,
    placeholder: &'static str,
    secure: bool,
    t: &Look,
    lens: fn(&mut crate::settings::SettingsUi) -> &mut TextEdit,
) -> El {
    if t.streamer {
        return text("Hidden in streamer mode").font(t.kit.ty.ui).color(t.tertiary).w(260.0);
    }
    let field = TextInput::new(edit)
        .width(Some(260.0))
        .text_style(t.kit.ty.ui)
        .label(label)
        .placeholder(placeholder)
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
        if self.m.read().prefs.streamer_mode || !self.svc.live() || self.svc.canary().is_some() {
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
                self.notify_private(error.to_string(), "Check the draft feed address.");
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
            self.notify_private(format!("Could not save the draft feed settings ({error})."), "Could not save the draft feed settings.");
            return;
        }
        if self.m.read().compose.suggested.source == source {
            self.m.write().compose.suggested.next = 0.0;
            self.fill_draft_feed_settings();
            return;
        }
        // Never send a previous feed's feedback to a new destination.
        for pane in Pane::ALL {
            self.composer_mut(pane).draft_feedback = None;
        }
        self.m.write().compose.suggested = super::Suggested {
            source,
            initialized: true,
            ..Default::default()
        };
        self.m.read().compose.suggested.sent.save(&mut self.svc.cache);
        self.persist_suggested();
        self.refresh_sidebar();
        self.fill_draft_feed_settings();
    }
}
