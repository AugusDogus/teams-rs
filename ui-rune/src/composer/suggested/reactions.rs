//! A reaction stays on its target message. Only Approve can add it to Teams.

use rune::{El, row};
use rune_kit::{ControlSize, IconButton, IconButtonVariant};
use teams_core::api::Change;
use teams_core::draft_feed::{Outcome, Source, Told};
use teams_model::MessageVm;
use teams_model::suggested::{Reaction, SuggestedReaction};

use super::Suggested;
use crate::icons;
use crate::look::Look;
use crate::reactions::chips;
use crate::state::{Pane, Teams};

#[derive(Hash)]
pub(crate) struct Proposal<'a> {
    item: &'a SuggestedReaction,
    applying: bool,
}

impl Suggested {
    pub(crate) fn reactions_for(&self, conversation: &str, message: &MessageVm) -> impl Iterator<Item = Proposal<'_>> {
        self.feed
            .iter()
            .filter(|_| !message.pending && message.member_event.is_none() && message.call_event.is_none())
            .flat_map(|feed| &feed.reactions)
            .filter(move |item| item.matches(conversation, &message.id) && !self.settled.contains(&item.id))
            .map(|item| Proposal { item, applying: self.applying.contains(&item.id) })
    }

    fn current(&self, item: &SuggestedReaction) -> bool {
        !self.settled.contains(&item.id) && self.feed.as_ref().is_some_and(|feed| feed.reactions.contains(item))
    }
}

impl Teams {
    fn review_reaction(&mut self, pane: Pane, item: &SuggestedReaction, outcome: Outcome) {
        let Some(conversation) = self.open_id(pane) else { return };
        let Some(message) = self.message_in(pane, &item.message) else { return };
        // A refreshed feed, a different pane or a second click must not
        // approve different content from what was on the button.
        if !self
            .m
            .read()
            .compose
            .suggested
            .reactions_for(&conversation, &message)
            .any(|proposal| proposal.item == item && !proposal.applying)
        {
            return;
        }
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            if outcome == Outcome::Done {
                self.toggle_reaction(pane, &item.message, item.reaction.key(), true);
            }
            self.m.write().compose.suggested.settled.insert(item.id.clone());
            self.refresh_sidebar();
            return;
        }
        let source = self.m.read().compose.suggested.source.clone();
        let Some(source) = source.filter(|_| self.svc.live()) else {
            self.notify("Open the live app with the draft feed connected to review reactions.");
            return;
        };
        let key = item.reaction.key();
        let mine = message.reactions.iter().any(|(name, _, mine)| *mine && name == key);
        self.m.write().compose.suggested.applying.insert(item.id.clone());
        if outcome == Outcome::Dismissed || mine {
            self.report_reaction(pane, item.clone(), source, outcome);
            return;
        }
        let target = item.conversation.clone();
        let message_id = item.message.clone();
        let approved = item.clone();
        let started = self.write(
            "Approving a suggested reaction",
            Change::OnMessage { conv: &item.conversation, id: &item.message },
            |client| async move { client.set_reaction(&target, &message_id, key, true).await },
            move |s, result, _| {
                if result.is_ok() && s.open_id(pane).as_deref() == Some(&conversation) {
                    s.set_local_reaction(pane, &approved.message, key, true);
                }
                let mut model = s.m.write();
                let inbox = &mut model.compose.suggested;
                if inbox.source.as_ref() != Some(&source) {
                    return true;
                }
                if result.is_err() || !inbox.current(&approved) {
                    inbox.applying.remove(&approved.id);
                    return true;
                }
                drop(model);
                s.report_reaction(pane, approved, source, Outcome::Done);
                true
            },
        );
        if !started {
            self.m.write().compose.suggested.applying.remove(&item.id);
        }
    }

    /// Keep the controls disabled until the feed accepts the decision.
    /// If the POST fails, retrying Approve sees the confirmed local chip.
    fn report_reaction(&mut self, pane: Pane, item: SuggestedReaction, source: Source, outcome: Outcome) {
        let request = source.clone();
        let id = item.id.clone();
        self.svc.spawn(
            move |_| super::report(request, id, outcome, Told::default()),
            move |s, result, _| {
                let mut model = s.m.write();
                let inbox = &mut model.compose.suggested;
                if inbox.source.as_ref() != Some(&source) {
                    return false;
                }
                inbox.applying.remove(&item.id);
                if !inbox.current(&item) {
                    return true;
                }
                if result.is_err() {
                    drop(model);
                    let notice = match outcome {
                        Outcome::Done => "Your reaction is on the message. The feed didn't confirm it. Approve again to retry.",
                        Outcome::Dismissed => "The feed didn't confirm dismissal. Dismiss again to retry.",
                    };
                    s.notify(notice);
                    return true;
                }
                inbox.settled.insert(item.id.clone());
                drop(model);
                s.refresh_sidebar();
                if outcome == Outcome::Dismissed && s.open_id(pane).is_some_and(|id| item.matches(&id, &item.message)) {
                    s.offer_draft_feedback(pane, item.id, super::FeedbackFor::ReactionDismissed, Told::default());
                }
                true
            },
        );
    }
}

pub(super) fn sidebar_line(item: &SuggestedReaction) -> String {
    let label = item.title.as_deref().or(item.reason.as_deref()).unwrap_or("Suggested reaction");
    let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
    let face = teams_model::reactions::reaction_fallback(item.reaction.key());
    // The feed also spells laugh as 😂 and may omit the heart's emoji selector.
    let start = label.strip_prefix("React ").unwrap_or(&label);
    if start.starts_with(face.trim_end_matches('\u{fe0f}')) || (item.reaction == Reaction::Laugh && start.starts_with('😂')) {
        label
    } else {
        format!("{face} {label}")
    }
}

pub(crate) fn view(s: &Teams, pane: Pane, proposal: &Proposal<'_>, line: &str, t: &Look) -> El {
    let item = proposal.item;
    let key = item.reaction.key();
    let model = s.m.read();
    let action = |button: IconButton, outcome, label: &str, help: &str| {
        let choice = item.clone();
        button
            .control_size(ControlSize::Mini)
            .disabled(proposal.applying)
            .label(format!("{label} suggested {key} reaction"))
            .help(help)
            .on_press(move |s: &mut Teams| s.review_reaction(pane, &choice, outcome))
            .build(&t.kit)
            .key(format!("{}-reaction-{}-{}", label.to_lowercase(), pane.key(), item.id))
            // Leave the other reactions clear when the tooltip flips to the left.
            .help_anchor(line)
            .help_side(rune::Side::Right)
            .radius(chips::RADIUS)
            .keyboard_focus_only()
            .preserve_focus_on_press(true)
            .press_on_return()
    };
    let help = match item.reason.as_deref() {
        Some(reason) if !t.streamer => format!("Approve reaction\n{reason}"),
        _ => "Approve reaction".to_owned(),
    };
    let approve = if proposal.applying {
        crate::chrome::busy_icon(
            s,
            t,
            format!("approve-reaction-{}-{}", pane.key(), item.id),
            &format!("reaction-saving-{}-{}", pane.key(), item.id),
            (26.0, 13.0),
            format!("Saving suggested {key} reaction"),
            None,
        )
        .h(chips::HEIGHT)
    } else {
        let approve = IconButton::from_el(chips::face(key, chips::FACE, &model.emoji, &model.media))
            .variant(IconButtonVariant::Ghost)
            .size_px(26.0, chips::HEIGHT);
        action(approve, Outcome::Done, "Approve", &help)
    };
    let dismiss = IconButton::new(&icons::X).variant(IconButtonVariant::GhostMuted).side(chips::HEIGHT);
    row()
        .key(format!("suggested-reaction-{}-{}", pane.key(), item.id))
        .role("group")
        .label(format!("Suggested {key} reaction"))
        .shrink_by(0.0)
        .items_center()
        .radius(chips::RADIUS)
        .border(1.0, t.accent_edge.alpha(0.75))
        .border_dash(3.0, 2.0)
        .fill(t.accent.alpha(0.06))
        .child(approve)
        .child(action(dismiss, Outcome::Dismissed, "Dismiss", "Dismiss suggestion"))
}
