use rune::{El, Span, col, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize};
use teams_core::api::Change;
use teams_core::draft_feed::{Outcome, Told};
use teams_model::MessageVm;
use teams_model::suggested::{SuggestedEdit, added_ranges};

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
    let apply = Button::new("Apply edit")
        .variant(ButtonVariant::Outline)
        .control_size(ControlSize::Small)
        .disabled(proposal.applying)
        .on_press(move |s: &mut Teams| s.apply_edit_proposal(pane, &message_id, &id))
        .build(&t.kit);
    let id = proposal.id.clone();
    let dismiss = Button::new("Dismiss")
        .variant(ButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .disabled(proposal.applying)
        .on_press(move |s: &mut Teams| s.dismiss_edit_proposal(pane, id.clone()))
        .build(&t.kit);
    let old = teams_core::util::html_to_text(&message.html);
    let changes = added_ranges(&old, &proposal.words)
        .into_iter()
        .map(|range| Span::new(range.start, range.end).bg(t.success.alpha(0.18), 1.0))
        .collect();
    let preview = rune::rich(proposal.words.clone(), changes)
        .font(t.message_font(crate::look::BODY))
        .color(t.text)
        .wrap();
    let label = if proposal.applying { "Applying edit…" } else { "Suggested edit" };
    col()
        .key("suggested-edit")
        .role("group")
        .label(label)
        .gap(6.0)
        .w_full()
        .padding(10.0)
        .radius(t.kit.radius.md)
        .fill(t.kit.c.layer_01)
        .child(
            row()
                .gap(6.0)
                .items_center()
                .child(text(label).font(t.kit.ty.ui_medium).color(t.text).grow(1.0))
                .child(apply)
                .child(dismiss),
        )
        .children(
            proposal
                .reason
                .as_ref()
                .map(|reason| text(reason.clone()).font(t.kit.ty.small).color(t.secondary).wrap()),
        )
        .child(preview)
        .children((!message.mentions.is_empty()).then(|| {
            text("People mentioned in this message may be notified again.")
                .font(t.kit.ty.small)
                .color(t.secondary)
                .wrap()
        }))
}
