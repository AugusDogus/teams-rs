use rune::{El, Span, TextStyle, col, row, text};
use rune_kit::{IconButton, IconButtonVariant};
use teams_core::api::Change;
use teams_core::draft_feed::{Outcome, Told};
use teams_model::MessageVm;
use teams_model::suggested::{SuggestedEdit, added_ranges};

use crate::chrome;
use crate::icons;
use crate::look::Look;
use crate::state::{Pane, Teams};

#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub struct Proposal {
    id: String,
    reason: Option<String>,
    words: String,
    applying: bool,
}

fn proposal_matches(edit: &SuggestedEdit, conversation: &str, message: &MessageVm) -> bool {
    edit.message == message.id
        && if let Some(root) = &edit.thread {
            conversation
                .split_once(";messageid=")
                .is_some_and(|(channel, thread)| channel == edit.conversation && thread == root)
        } else {
            conversation == edit.conversation
        }
}

impl Teams {
    fn proposed_edit(&self, pane: Pane, message: &MessageVm) -> Option<SuggestedEdit> {
        let model = self.m.read();
        let conversation = model.open_id(pane)?;
        let inbox = &model.compose.suggested;
        inbox
            .feed
            .as_ref()?
            .edits
            .iter()
            .find(|edit| !inbox.settled.contains(&edit.id) && proposal_matches(edit, conversation, message))
            .cloned()
    }

    fn eligible_for_edit(&self, pane: Pane, message: &MessageVm) -> bool {
        message.from_me && !message.pending && !self.too_late_to_edit(pane, message)
    }

    fn too_late_to_edit(&self, pane: Pane, message: &MessageVm) -> bool {
        if !message.reactions.is_empty() {
            return true;
        }
        let model = self.m.read();
        let Some(conv) = model.panes[pane.ix()].conv.as_ref() else {
            return false;
        };
        let quote = format!("itemid=\"{}\"", message.id);
        let other = |candidate: &MessageVm| candidate.id != message.id;
        let replies = model.panes[Pane::Main.ix()].conv.as_ref()
            .and_then(|channel| channel.threads.get(&message.id))
            .is_some_and(|replies| replies.iter().any(other));
        let is_open_root = pane == Pane::Thread && message.thread_root.as_deref() == Some(message.id.as_str());
        replies || conv.messages().iter().filter(|candidate| other(candidate)).any(|candidate| {
            is_open_root || candidate.reply.as_ref().is_some_and(|reply| reply.quote.contains(&quote))
        })
    }

    pub(super) fn retire_late_edits(&mut self) -> bool {
        let late = {
            let model = self.m.read();
            let inbox = &model.compose.suggested;
            let Some(feed) = &inbox.feed else { return false };
            let mut late = Vec::new();
            for pane in [Pane::Main, Pane::Thread, Pane::Meeting] {
                let Some(conv) = model.panes[pane.ix()].conv.as_ref() else { continue };
                for edit in &feed.edits {
                    if inbox.settled.contains(&edit.id) || inbox.applying.contains(&edit.id) || !edit.is_in(&conv.id) {
                        continue;
                    }
                    if conv.messages().iter().find(|message| message.id == edit.message)
                        .is_some_and(|message| self.too_late_to_edit(pane, message)) {
                        late.push((pane, edit.id.clone()));
                    }
                }
            }
            late
        };
        let changed = !late.is_empty();
        for (pane, id) in late {
            self.dismiss_edit_proposal(pane, id);
        }
        changed
    }

    pub fn edit_proposal(&self, pane: Pane, message: &MessageVm) -> Option<Proposal> {
        let edit = self
            .proposed_edit(pane, message)
            .filter(|_| self.eligible_for_edit(pane, message))?;
        let applying = self.m.read().compose.suggested.applying.contains(&edit.id);
        Some(Proposal {
            id: edit.id,
            reason: edit.reason,
            words: edit.text,
            applying,
        })
    }

    fn dismiss_edit_proposal(&mut self, pane: Pane, id: String) {
        {
            let mut model = self.m.write();
            let inbox = &mut model.compose.suggested;
            if inbox.applying.contains(&id) || !inbox.settled.insert(id.clone()) {
                return;
            }
        }
        self.refresh_sidebar();
        self.report_suggestion(id, Outcome::Dismissed, Told::default(), false, pane);
    }

    fn apply_edit_proposal(&mut self, pane: Pane, message_id: &str, id: &str) {
        let Some(conversation) = self.open_id(pane) else { return };
        let Some(message) = self.message_in(pane, message_id) else { return };
        let Some(edit) = self.proposed_edit(pane, &message).filter(|edit| edit.id == id) else {
            return;
        };
        if !self.eligible_for_edit(pane, &message) {
            self.dismiss_edit_proposal(pane, edit.id);
            self.notify("The message already has a reaction or reply. Its suggested edit was dismissed.");
            return;
        }
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            let (body, _) = teams_core::util::compose_html_mentions(&edit.text, &[]);
            self.edit_sample(pane, message_id, body);
            self.m.write().compose.suggested.settled.insert(edit.id);
            self.refresh_sidebar();
            return;
        }
        // This gates the call before the edit is built or any work is queued.
        let change = Change::Message(&conversation);
        if let Some(why) = self.held(change) {
            self.hold("Applying a suggested edit", why);
            return;
        }
        let mut have_mentions = teams_model::html::lift_mentions(&message.html, &message.mentions).1;
        let candidates = self.mention_candidates(pane);
        for mention in teams_model::composer::mentions_named(&edit.text, &candidates) {
            if !have_mentions
                .iter()
                .any(|have| have.name == mention.name && have.mri == mention.mri)
            {
                have_mentions.push(mention);
            }
        }
        let (_, pictures) = teams_model::html::lift_pictures(&message.html, &message.images);
        let words = if pictures.is_empty() {
            edit.text.clone()
        } else {
            let tokens = (0..pictures.len())
                .map(teams_model::composer::image_slot)
                .collect::<Vec<_>>()
                .join("\n");
            format!("{}\n\n{tokens}", edit.text.trim())
        };
        let (body, mentions) = teams_core::util::compose_html_mentions(&words, &have_mentions);
        let body = teams_model::html::custom_emoji_to_teams_markup(
            &teams_model::html::emoji_to_teams_markup(&body),
            &self.m.read().compose.emoji.custom,
        );
        let body = match message.reply.as_ref().filter(|reply| !reply.quote.is_empty()) {
            Some(reply) => format!("{}\r\n{body}", reply.quote),
            None => body,
        };
        let properties = teams_core::util::edit_properties(&message.kept_properties, message.links_raw.as_deref(), &body, mentions);
        let (source, message_id) = (conversation.clone(), message_id.to_owned());
        let pending = edit.id.clone();
        if !self.m.write().compose.suggested.applying.insert(pending.clone()) {
            return;
        }
        let done = pending.clone();
        let started = self.write(
            "Applying a suggested edit",
            change,
            move |client| async move {
                teams_model::send::deliver_edit(&client, &source, &message_id, body, properties, pictures, Vec::new()).await
            },
            move |s, result, _| {
                s.m.write().compose.suggested.applying.remove(&done);
                if result.is_ok() {
                    s.m.write().compose.suggested.settled.insert(done.clone());
                    s.report_suggestion(done, Outcome::Done, Told::default(), false, pane);
                    s.refresh_sidebar();
                    s.load_messages(pane, true);
                }
                true
            },
        );
        if !started {
            self.m.write().compose.suggested.applying.remove(&pending);
        }
    }
}

pub fn view(pane: Pane, message: &MessageVm, proposal: &Proposal, t: &Look) -> El {
    let id = proposal.id.clone();
    let message_id = message.id.clone();
    let k = &t.kit;
    let apply = IconButton::new(&icons::CHECK).side(26.0)
        .skin(chrome::filled_skin(k, t.success))
        .label("Apply the suggested edit to your message")
        .help("Change your message to this now. Everyone in the chat sees the change.")
        .disabled(proposal.applying)
        .on_press(move |s: &mut Teams| s.apply_edit_proposal(pane, &message_id, &id))
        .build(k).key("apply-edit");
    let apply = chrome::keeps_focus(apply);
    let id = proposal.id.clone();
    let dismiss = IconButton::new(&icons::X).variant(IconButtonVariant::GhostMuted)
        .side(26.0).label("Dismiss the suggested edit for good")
        .help("Dismiss this suggestion for good. Your message stays as it is.")
        .disabled(proposal.applying)
        .on_press(move |s: &mut Teams| s.dismiss_edit_proposal(pane, id.clone()))
        .build(k).key("dismiss-edit");
    let font = t.message_font(TextStyle::new(15.0, 400.0).lh(22.0));
    // None of its words while the screen is being shown to others, as
    // the GPUI app's.
    let preview = if t.streamer {
        text("Hidden while the screen is being shown.").key("suggested-edit-hidden").font(font).color(t.secondary).wrap()
    } else {
        // Both as plain words, as they are read: the proposal's markdown
        // is no change to mark.
        let plain = |words: &str| teams_core::util::html_to_text(&teams_core::util::compose_html(words.trim())).trim().to_owned();
        let (old, new) = (teams_core::util::html_to_text(&message.html), plain(&proposal.words));
        let changes = added_ranges(&old, &new).into_iter().map(|range| Span::new(range.start, range.end).bg(t.success.alpha(0.18), 1.0)).collect();
        rune::rich(new, changes).key("suggested-edit-words").font(font).color(t.text).wrap()
    };
    let label = if proposal.applying { "Applying edit…" } else { "Suggested edit" };
    // Who the edit tells again: the people the message names (scrambled
    // while the screen is shown, where the GPUI app's line names them).
    let named: Vec<String> = teams_model::html::lift_mentions(&message.html, &message.mentions).1.iter().map(|mention| t.shown(mention.name.trim_start_matches('@')).into_owned()).collect();
    col()
        .key("suggested-edit")
        .role("group")
        .label(label)
        .w_full()
        .max_w(560.0)
        .mt(6.0)
        .radius(10.0)
        .fill(t.overlay)
        .border(1.0, t.border)
        .child(
            row().min_h(34.0).pl(12.0).pr(4.0)
                .gap(8.0)
                .items_center()
                .child(text(label).font(t.kit.ty.text_xsmall_medium).color(t.text))
                .child(text(proposal.reason.as_deref().unwrap_or_default())
                    .font(t.kit.ty.text_xsmall).color(t.secondary).truncate().grow(1.0).min_w(0.0))
                .child(apply)
                .child(dismiss),
        )
        .child(col().px(12.0).py(8.0).border_sides([1.0, 0.0, 0.0, 0.0], t.border).child(preview))
        .children((!named.is_empty()).then(|| {
            col().px(12.0).py(6.0).border_sides([1.0, 0.0, 0.0, 0.0], t.border)
                .child(text(format!("Applying this notifies {} again.", named.join(", "))).key("suggested-edit-named")
                    .font(t.kit.ty.text_xsmall).color(t.warning).wrap())
        }))
}
