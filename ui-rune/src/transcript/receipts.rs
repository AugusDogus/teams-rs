//! Read receipts as the GPUI app draws them under our messages: "Sent" or
//! "Seen" (in the accent) beside the time under our newest message, "Seen"
//! kept under the newest of ours they have read when newer ones of ours
//! aren't, "Sending" under one on its way, and in a group the "Seen by"
//! list of who has read that far, over the label while the pointer is on
//! it. Where the others have read to comes from the service's consumption
//! horizons (a read), asked for when a page lands as the GPUI app asks:
//! on open, when something arrived, else once a minute; and from
//! `read-horizons.json` at open, which the live copy writes as they move
//! (`sync::persist`).

use std::collections::HashMap;
use std::time::Duration;

use rune::{El, TextStyle, Vec2, col, row, text};
use teams_model::MessageVm;

use crate::look::Look;
use crate::media::Media;
use crate::state::{Pane, Teams};

/// How often a refresh with nothing new asks for the receipts again
/// (seconds).
const EVERY: f64 = 60.0;
const LABEL: TextStyle = crate::look::CAPTION;
/// How long the pointer rests on a Seen before its list opens, and how
/// long the list outlasts it (the GPUI app's `seen_hover`).
const OPEN_AFTER: Duration = Duration::from_millis(350);
const GRACE: Duration = Duration::from_millis(80);

/// How far the others in a conversation have read it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reads {
    /// The newest message any of them has read (a message id).
    pub until: Option<i64>,
    /// Each one's, by object id.
    pub by: HashMap<String, i64>,
    /// When they were last asked for, on the poll clock.
    pub asked_at: Option<f64>,
    /// Previous Seen lines that still take space while the tail is unchanged.
    pub(crate) held: HeldLines,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct HeldLines {
    tail: String,
    messages: Vec<String>,
}

impl HeldLines {
    fn contains(&self, messages: &[MessageVm], id: &str) -> bool {
        !self.messages.is_empty() && messages.last().is_some_and(|m| m.id == self.tail) && self.messages.iter().any(|held| held == id)
    }
}

/// What shows under one of our messages.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub enum Receipt {
    Sending,
    /// Ours whose send failed, until Retry or the toast's close.
    Failed,
    Sent,
    Seen,
}

impl Receipt {
    fn label(self) -> &'static str {
        match self {
            Receipt::Sending => "Sending",
            Receipt::Failed => "Not sent",
            Receipt::Sent => "Sent",
            Receipt::Seen => "Seen",
        }
    }
}

/// Precomputed tail indices for [`receipt`]: our newest message and our newest
/// message read by someone else. Computed once per `(messages, until)` in a
/// single reverse scan so each row's receipt check is O(1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct ReceiptIndex {
    last_own: Option<usize>,
    last_seen_own: Option<usize>,
}

impl ReceiptIndex {
    pub(super) fn new(messages: &[MessageVm], until: Option<i64>) -> Self {
        let Some(until) = until else { return Self::default() };
        let mut index = Self::default();
        for (i, m) in messages.iter().enumerate().rev().filter(|(_, m)| m.from_me) {
            index.last_own.get_or_insert(i);
            if m.id.parse::<i64>().is_ok_and(|id| until >= id) {
                index.last_seen_own = Some(i);
                break;
            }
        }
        index
    }

    pub(super) fn receipt(&self, messages: &[MessageVm], i: usize, until: Option<i64>) -> Option<Receipt> {
        let m = messages.get(i)?;
        if m.pending {
            return until.map(|_| Receipt::Sending);
        }
        if !m.from_me {
            return None;
        }
        let _ = until?;
        if self.last_own == Some(i) {
            return Some(if self.last_seen_own == Some(i) { Receipt::Seen } else { Receipt::Sent });
        }
        (self.last_seen_own == Some(i)).then_some(Receipt::Seen)
    }
}

/// The receipt under message `i` of `messages`, the others having read to
/// `until` (the GPUI app's `is_last_own`, `is_last_seen_own` and
/// `is_seen`): ours on its way is Sending; our newest is Seen or Sent; the
/// newest of ours they have seen, when newer ones of ours aren't, keeps
/// its Seen. None until where they read to is known: one on its way too
/// (the GPUI app's `pending_receipt`), since in a chat with no receipts (a
/// channel, the notes chat) the line came for the half second of the send
/// and went, moving the transcript twice. Such a message's words are drawn
/// faint instead (`row`).
pub fn receipt(messages: &[MessageVm], i: usize, until: Option<i64>) -> Option<Receipt> {
    let m = messages.get(i)?;
    if m.pending {
        return until.map(|_| Receipt::Sending);
    }
    if !m.from_me {
        return None;
    }
    let until = until?;
    ReceiptIndex::new(messages, Some(until)).receipt(messages, i, Some(until))
}

impl Teams {
    /// Ask for where the others in `pane`'s conversation have read to,
    /// after a page landed: a full page (an open), one that brought
    /// something newer, or a minute since they were last asked.
    pub(crate) fn receipts_after_page(&mut self, pane: Pane, delta: bool, newer: bool) {
        let now = self.ui.clock.now();
        let mut g = self.m.write();
        let Some(conv) = g.conv_mut(pane) else { return };
        let due = conv.reads.asked_at.is_none_or(|at| now - at > EVERY);
        if delta && !newer && !due {
            return;
        }
        conv.reads.asked_at = Some(now);
        let (id, conv_id) = (conv.id.clone(), conv.id.clone());
        self.svc.spawn(
            move |client| async move { client.get_consumption_horizons(&id).await },
            move |s: &mut Teams, result, _| s.on_receipts(pane, &conv_id, result),
        );
    }

    /// The consumption horizons of `pane`'s `conv_id`, by MRI: each
    /// member's position, and the newest of the others' (which only ever
    /// moves forward: a thin answer never takes a Seen back). Whether
    /// anything shown changed.
    pub fn on_receipts(&mut self, pane: Pane, conv_id: &str, result: anyhow::Result<Vec<(String, i64)>>) -> bool {
        let horizons = match result {
            Ok(horizons) => horizons,
            Err(e) => {
                log::warn!("read receipts of {conv_id} not loaded: {e:#}");
                return false;
            }
        };
        let me = self.m.read().me.mri();
        let mut g = self.m.write();
        let Some(conv) = g.conv_mut(pane).filter(|c| c.id == conv_id) else { return false };
        let mut changed = false;
        for (mri, ms) in horizons.iter().filter(|(mri, _)| *mri != me) {
            let id = mri.strip_prefix("8:orgid:").unwrap_or(mri);
            let entry = conv.reads.by.entry(id.to_owned()).or_insert(0);
            if *ms > *entry {
                *entry = *ms;
                changed = true;
            }
        }
        let fresh = horizons.iter().filter(|(mri, _)| *mri != me).map(|(_, ms)| *ms).max();
        let merged = match (conv.reads.until, fresh) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        if merged != conv.reads.until {
            // When Seen moves up to a newer message, dropping its old line
            // would shift the history under the reader. Keep the line's
            // height until a new message moves the transcript anyway.
            if let Some(until) = conv.reads.until
                && let Some(last) = conv.messages().last()
                && let Some(i) = conv.messages().iter().rposition(|m| m.from_me && !m.pending && m.id.parse::<i64>().is_ok_and(|id| id <= until))
                && receipt(conv.messages(), i, merged).is_none()
            {
                let id = conv.messages()[i].id.clone();
                if conv.reads.held.tail != last.id {
                    conv.reads.held = HeldLines { tail: last.id.clone(), messages: Vec::new() };
                }
                conv.reads.held.messages.push(id);
            }
            conv.reads.until = merged;
            changed = true;
        }
        if let Some(until) = merged
            && g.read_horizons.insert(conv_id.to_owned(), until) != Some(until)
        {
            drop(g);
            self.persist_read_horizons();
        }
        changed
    }

    /// In a group, who has read message `m` of `pane`'s conversation, by
    /// name (a 1:1 needs no list).
    pub fn seen_by(&self, pane: Pane, m: &MessageVm) -> Vec<(String, String)> {
        let model = self.m.read();
        let Some(conv) = model.panes[pane.ix()].conv.as_ref() else { return Vec::new() };
        let Some(chat) = model.sidebar.find(&conv.id).filter(|c| c.user_id.is_none() && c.member_ids.len() >= 2) else { return Vec::new() };
        let id = m.id.parse::<i64>().unwrap_or(i64::MAX);
        let names = &model.sidebar.names;
        let mut people: Vec<(String, String)> = chat
            .member_ids
            .iter()
            .filter(|p| conv.reads.by.get(*p).is_some_and(|ms| *ms >= id))
            .map(|p| (p.clone(), names.get(p).cloned().unwrap_or_else(|| "Unknown".into())))
            .collect();
        people.sort_by_key(|(_, name)| name.to_lowercase());
        people
    }
}

/// What a message's foot shows of its receipt: everything its row's memo
/// hashes for it.
#[derive(Clone, Debug, Default, Hash, PartialEq)]
pub struct Shown {
    pub receipt: Option<Receipt>,
    pub held: bool,
    /// In a group, who has read it (id and name), when it is Seen.
    pub seen_by: Vec<(String, String)>,
    /// The pointer rested on the label: the list shows.
    pub open: bool,
    /// A list closed a moment ago: the next opens without the rest and
    /// without its entrance (the GPUI app's `seen_hover.instant()`).
    pub instant: bool,
}

/// A "Seen by" list open over message `msg`: the pointer rested on its
/// label (`label`), or is on the list (`list`), or left one of them less
/// than the grace ago (the GPUI app's `seen_hover`, its anchor and panel).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SeenHover {
    pub msg: String,
    label: bool,
    list: bool,
}

impl Teams {
    /// What message `i` of `pane`'s conversation shows of its receipt.
    pub(super) fn receipt_shown(&self, pane: Pane, i: usize, index: ReceiptIndex) -> Shown {
        let model = self.m.read();
        let Some(conv) = model.panes[pane.ix()].conv.as_ref() else { return Shown::default() };
        let messages = conv.messages();
        let Some(m) = messages.get(i) else { return Shown::default() };
        let mut receipt = index.receipt(messages, i, conv.reads.until);
        // A pending row whose send failed and isn't being retried, whether
        // or not the chat has receipts.
        let c = self.composer(pane);
        if m.pending && c.sending.is_none() && self.failed_row(pane) == Some(m.id.as_str()) {
            receipt = Some(Receipt::Failed);
        }
        let seen_by = if receipt == Some(Receipt::Seen) { self.seen_by(pane, m) } else { Vec::new() };
        let open = !seen_by.is_empty() && self.ui.transcript.seen_by[pane.ix()].as_ref().is_some_and(|h| h.msg == m.id);
        let instant = !seen_by.is_empty() && crate::profile::in_instant_window(self.ui.transcript.seen_closed[pane.ix()], self.ui.clock.now());
        let held = receipt.is_none() && conv.reads.held.contains(messages, &m.id);
        Shown { receipt, held, seen_by, open, instant }
    }

    /// The pointer has rested on message `msg`'s Seen (`inside`), or has
    /// been off it for the grace.
    fn note_seen_label(&mut self, pane: Pane, msg: &str, inside: bool) {
        let open = &mut self.ui.transcript.seen_by[pane.ix()];
        match open {
            Some(h) if h.msg == msg => h.label = inside,
            _ if inside => *open = Some(SeenHover { msg: msg.to_owned(), label: true, list: false }),
            _ => {}
        }
        self.seen_gone(pane);
    }

    fn dismiss_seen(&mut self, pane: Pane, msg: &str) -> bool {
        let open = &mut self.ui.transcript.seen_by[pane.ix()];
        if open.as_ref().is_some_and(|h| h.msg == msg) {
            *open = None;
            return true;
        }
        false
    }

    /// The pointer came onto `pane`'s open "Seen by" list, or has been off
    /// it for the grace.
    fn note_seen_list(&mut self, pane: Pane, inside: bool) {
        let open = &mut self.ui.transcript.seen_by[pane.ix()];
        if let Some(h) = open {
            h.list = inside;
        }
        self.seen_gone(pane);
    }

    /// The list closes once the pointer is on neither it nor its label,
    /// the instant window starting.
    fn seen_gone(&mut self, pane: Pane) {
        let open = &mut self.ui.transcript.seen_by[pane.ix()];
        if open.as_ref().is_some_and(|h| !h.label && !h.list) {
            *open = None;
            self.ui.transcript.seen_closed[pane.ix()] = Some(self.hover_list_closed());
        }
    }
}

/// The time under our bubble, and its receipt beside it: Seen in the
/// accent's ink, the rest in the ghost colour; over a Seen in a group, the list
/// of who has read it while the pointer is on the label.
pub fn foot(time: El, shown: &Shown, pane: Pane, msg: &str, media: &Media, t: &Look) -> El {
    let foot = row().gap(6.0).items_center().child(time);
    let Some(receipt) = shown.receipt else {
        return if shown.held { foot.min_h(LABEL.line_height) } else { foot };
    };
    let color = match receipt {
        Receipt::Seen => t.accent_text,
        Receipt::Failed => t.danger,
        _ => t.ghost,
    };
    // In a group, how many have seen it (the GPUI app's "Seen by 3").
    let words = if shown.seen_by.is_empty() { receipt.label().to_owned() } else { format!("Seen by {}", shown.seen_by.len()) };
    let caption = text(words.clone()).font(LABEL).color(color);
    if shown.seen_by.is_empty() {
        return foot.child(col().key("receipt").child(caption));
    }
    let toggle = msg.to_owned();
    let dismiss = msg.to_owned();
    let blur = msg.to_owned();
    let button = rune_kit::Button::new(words)
        .variant(rune_kit::ButtonVariant::Ghost).control_size(rune_kit::ControlSize::Mini)
        .label_with(move |_, _| caption)
        .on_press(move |s: &mut Teams| {
            if !s.dismiss_seen(pane, &toggle) {
                s.note_seen_label(pane, &toggle, true);
            }
        })
        .build(&t.kit).key("seen-trigger").expanded(shown.open)
        .h(LABEL.line_height).px(0.0).keyboard_focus_only().press_on_return()
        .on_key(move |s: &mut Teams, ev, _| ev.key == rune::Key::Escape && s.dismiss_seen(pane, &dismiss))
        .on_focus_within_change(move |s: &mut Teams, focused, _| {
            if !focused { s.dismiss_seen(pane, &blur); }
        });
    let mut label = col().key("receipt").child(button);
    // Hover intent as the GPUI app's `seen_hover`: the list opens once the
    // pointer has rested on the label (at once just after one closed), is
    // held open while the pointer is on it, and outlasts both by the
    // grace; it pops in from the label, but not in the instant window.
    let id = msg.to_owned();
    let rest = if shown.instant { Duration::ZERO } else { OPEN_AFTER };
    label = label
        .on_hover_change(move |s: &mut Teams, inside, tx| {
            s.note_seen_label(pane, &id, inside);
            s.wake_for_timers(tx);
        })
        .hover_delays(rest, GRACE);
    if shown.open {
        // It arrives as the kit's popovers do, from its corner over the
        // label, but not in the instant window.
        let list = crate::reactions::popup::entrance(t, list(&shown.seen_by, media, t), Vec2::new(1.0, 1.0), shown.instant)
            .on_hover_change(move |s: &mut Teams, inside, tx| {
                s.note_seen_list(pane, inside);
                s.wake_for_timers(tx);
            })
            .hover_delays(Duration::ZERO, GRACE);
        label = label.child(list);
    }
    foot.child(label)
}

/// The "Seen by" list (the GPUI app's `render_seen_by`): on the kit's
/// raised popover surface (the glass while glass is on), over the label's
/// right edge, reaching down over the label so the pointer never leaves it
/// on the way up.
fn list(people: &[(String, String)], media: &Media, t: &Look) -> El {
    let k = &t.kit;
    let mut list = crate::reactions::popup::surface(t, col().key("seen-by-list").role("list").label("Seen by").padding(4.0).gap(1.0), k.radius.lg)
        .child(col().px(8.0).pt(4.0).pb(2.0).child(text(format!("Seen by {}", people.len())).font(k.ty.small).color(t.tertiary)));
    for (id, name) in people {
        list = list.child(crate::reactions::popup::person_row(id, name, &format!("seen-name-{id}"), media, t));
    }
    col().key("seen-by").pin(None, None, Some(0.0), Some(0.0)).pb(16.0).raise().child(list)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(id: &str, from_me: bool, pending: bool) -> MessageVm {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "sender": if from_me { "Theo Hartley" } else { "Sloane Avery" },
            "html": "<p>hi</p>",
            "time": "10:00 AM",
            "iso": "2026-10-28T15:00:00.000Z",
            "from_me": from_me,
            "reactions": [],
            "images": [],
            "pending": pending,
        }))
        .expect("fixture message")
    }

    fn reference_receipt(messages: &[MessageVm], i: usize, until: Option<i64>) -> Option<Receipt> {
        let m = messages.get(i)?;
        if m.pending {
            return until.map(|_| Receipt::Sending);
        }
        if !m.from_me {
            return None;
        }
        let until = until?;
        let seen = |m: &MessageVm| m.id.parse::<i64>().is_ok_and(|id| until >= id);
        if messages.iter().rposition(|m| m.from_me) == Some(i) {
            return Some(if seen(m) { Receipt::Seen } else { Receipt::Sent });
        }
        let newer_seen = messages[i + 1..].iter().any(|n| n.from_me && seen(n));
        (seen(m) && !newer_seen).then_some(Receipt::Seen)
    }

    #[test]
    fn receipt_index_matches_reference_across_histories() {
        let list = [
            msg("10", true, false),
            msg("20", false, false),
            msg("30", true, false),
            msg("40", true, false),
            msg("pending-1", true, true),
        ];
        for slice in [&list[..], &list[..4], &list[..2], &[]] {
            for until in [None, Some(5), Some(10), Some(25), Some(30), Some(35), Some(40), Some(99)] {
                let index = ReceiptIndex::new(slice, until);
                for i in 0..=slice.len() {
                    let expected = reference_receipt(slice, i, until);
                    assert_eq!(index.receipt(slice, i, until), expected, "len={} i={i} until={until:?}", slice.len());
                    assert_eq!(receipt(slice, i, until), expected, "fn len={} i={i} until={until:?}", slice.len());
                }
            }
        }
    }

    #[test]
    fn receipt_index_handles_large_history_in_constant_time_per_row() {
        let mut list = Vec::with_capacity(600);
        for i in 0..600i64 {
            let id = (1_000 + i * 10).to_string();
            list.push(msg(&id, i % 3 == 0, false));
        }
        // Last own message is at index 597 (id = 6970); pick a horizon mid-history.
        let until = Some(3_500);
        let index = ReceiptIndex::new(&list, until);
        for i in 0..list.len() {
            assert_eq!(index.receipt(&list, i, until), reference_receipt(&list, i, until), "i={i}");
        }
        assert_eq!(index.receipt(&list, 597, until), Some(Receipt::Sent));
        assert_eq!(index.receipt(&list, 249, until), Some(Receipt::Seen));
    }
}
