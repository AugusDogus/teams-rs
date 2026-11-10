//! Typing indicators: who is composing in a chat, from `Control/Typing`
//! pushes, and telling a chat that we are.

use std::time::{Duration, Instant};

use gpui::prelude::*;
use gpui::{div, px, AnyElement, Context};

use crate::theme::Theme;

use super::AppRoot;

/// The official client's `typingIndicator` settings (`notificationFrequency`
/// 20 s, `userTimeout` 22 s): it posts a typing notification at most every
/// 20 s while composing, and a typist drops out 22 s after their last one.
const NOTIFY_EVERY: Duration = Duration::from_secs(20);
const TYPIST_TIMEOUT: Duration = Duration::from_secs(22);

/// Someone composing a message in a chat.
pub(super) struct Typist {
    pub(super) mri: String,
    pub(super) name: String,
    pub(super) since: Instant,
}

impl AppRoot {
    /// A `Control/Typing` (or `ClearTyping`) push: `active` is whether they
    /// are still composing.
    pub(super) fn note_typing(&mut self, conv: String, mri: String, name: String, active: bool, cx: &mut Context<Self>) {
        if mri == format!("8:orgid:{}", self.my_id) {
            return;
        }
        let name = if name.is_empty() {
            let id = mri.strip_prefix("8:orgid:").unwrap_or(&mri);
            self.names.get(id).cloned().unwrap_or_else(|| "Someone".into())
        } else {
            name
        };
        let list = self.typing_by_conv.entry(conv.clone()).or_default();
        list.retain(|t| t.mri != mri);
        if active {
            list.push(Typist { mri, name, since: Instant::now() });
            // Draw again once this typist would have timed out.
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(TYPIST_TIMEOUT + Duration::from_millis(50)).await;
                this.update(cx, |this, cx| this.expire_typists(cx)).ok();
            })
            .detach();
        }
        if list.is_empty() {
            self.typing_by_conv.remove(&conv);
        }
        if !self.panes_showing(&conv).is_empty() {
            cx.notify();
        }
    }

    /// Dev hook: `TEAMS_DEBUG_TYPING=<name>[,<name>…]` has them typing in
    /// the chat `TEAMS_OPEN` opens, for as long as the app runs, so the
    /// typing line can be looked at without someone typing.
    pub(super) fn debug_typing(&mut self) {
        let (Ok(names), Ok(conv)) = (std::env::var("TEAMS_DEBUG_TYPING"), std::env::var("TEAMS_OPEN")) else { return };
        let list = self.typing_by_conv.entry(conv).or_default();
        for (ix, name) in names.split(',').map(str::trim).filter(|n| !n.is_empty()).enumerate() {
            list.push(Typist { mri: format!("8:orgid:debug-typist-{ix}"), name: name.to_string(), since: Instant::now() + Duration::from_secs(24 * 3600) });
        }
    }

    /// Presence by person as the app shows it: the service's, except that
    /// someone typing to you right now is here, whatever it last said (it
    /// lags, or they appear offline). The chat's header and the list both
    /// read this, so they agree.
    pub(super) fn shown_presence(&self) -> std::collections::HashMap<String, String> {
        let mut presence = self.presence_by_id.clone();
        for (conv, list) in &self.typing_by_conv {
            let live = || list.iter().filter(|t| t.since.elapsed() < TYPIST_TIMEOUT);
            // Who is typing, by their id; in a chat of two, the other
            // person, whose id the conversation's own carries.
            let other = conv.strip_prefix("19:").and_then(|c| c.strip_suffix("@unq.gbl.spaces")).and_then(|pair| pair.split('_').find(|id| *id != self.my_id));
            let typists = live().filter_map(|t| t.mri.strip_prefix("8:orgid:")).chain(other.filter(|_| live().next().is_some()));
            for id in typists {
                if matches!(super::availability_label(presence.get(id).map(String::as_str)), "Unknown" | "Offline") {
                    presence.insert(id.to_string(), "Available".to_string());
                }
            }
        }
        presence
    }

    /// A message from someone ends their typing.
    pub(super) fn typist_sent(&mut self, conv: &str, mri: &str) {
        if let Some(list) = self.typing_by_conv.get_mut(conv) {
            list.retain(|t| t.mri != mri);
            if list.is_empty() {
                self.typing_by_conv.remove(conv);
            }
        }
    }

    fn expire_typists(&mut self, cx: &mut Context<Self>) {
        let before: usize = self.typing_by_conv.values().map(Vec::len).sum();
        for list in self.typing_by_conv.values_mut() {
            list.retain(|t| t.since.elapsed() < TYPIST_TIMEOUT);
        }
        self.typing_by_conv.retain(|_, list| !list.is_empty());
        let after: usize = self.typing_by_conv.values().map(Vec::len).sum();
        if before != after {
            cx.notify();
        }
    }

    /// Who is typing in the open chat, as the official client words it.
    pub(super) fn typing_line(&self) -> Option<String> {
        let list = self.typing_by_conv.get(chat!(self).selected.as_deref()?)?;
        let live: Vec<&str> = list
            .iter()
            .filter(|t| t.since.elapsed() < TYPIST_TIMEOUT)
            .map(|t| first_name(&t.name))
            .collect();
        Some(match live.as_slice() {
            [] => return None,
            [a] => format!("{a} is typing…"),
            [a, b] => format!("{a} and {b} are typing…"),
            _ => "Several people are typing…".to_string(),
        })
    }

    /// The typing line, when someone is: floated just above the box at the
    /// messages' text column, on a patch of the page's ground so it reads
    /// over whatever scrolls under it, and moves nothing when it comes and
    /// goes.
    pub(super) fn render_typing(&self, t: &Theme) -> Option<AnyElement> {
        let line = self.typing_line()?;
        let dot = || div().size(px(4.)).rounded_full().bg(t.text_tertiary);
        Some(
            div()
                .absolute()
                .top(px(-29.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    // Its left edge is the messages' text column (past their pictures).
                    div().w_full().max_w(px(crate::ui::composer::MAX_W)).pl(px(42.)).pr(px(20.)).flex().child(
                        // Words and dots on the page's own ground, no chip
                        // round them (a chip there read as a reaction).
                        div()
                            .h(px(24.))
                            .pr(px(8.))
                            .rounded(px(6.))
                            .bg(t.canvas.opacity(0.92))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(div().flex().items_center().gap(px(3.)).child(dot()).child(dot()).child(dot()))
                            .child(div().text_size(px(12.)).text_color(t.text_secondary).child(line)),
                    ),
                )
                .into_any_element(),
        )
    }

    /// The composer changed: tell the chat we're typing, no more than once
    /// every 20 s, as the official client does.
    pub(super) fn maybe_send_typing(&mut self, cx: &mut Context<Self>) {
        let Some(conv) = chat!(self).selected.clone().filter(|c| super::members::draft_members(c).is_none()) else {
            return;
        };
        if chat!(self).input.read(cx).value().trim().is_empty() {
            return;
        }
        if let Some((sent_to, at)) = &chat!(self).typing_sent {
            if *sent_to == conv && at.elapsed() < NOTIFY_EVERY {
                return;
            }
        }
        chat!(self).typing_sent = Some((conv.clone(), Instant::now()));
        let client = self.client.clone();
        self.rt.spawn(async move {
            if let Err(e) = client.send_typing(&conv).await {
                log::debug!("typing notification for {conv} failed: {e:#}");
            }
        });
    }
}

/// "Henry" of "Henry Langford": the indicator names people by first name.
pub(super) fn first_name(name: &str) -> &str {
    name.split_whitespace().next().unwrap_or(name)
}
