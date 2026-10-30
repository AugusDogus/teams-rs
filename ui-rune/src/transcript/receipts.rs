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

use rune::{El, TextStyle, col, row, text};
use teams_model::MessageVm;

use crate::look::Look;
use crate::media::{Media, Pic};
use crate::state::{Pane, Teams};

/// How often a refresh with nothing new asks for the receipts again
/// (seconds).
const EVERY: f64 = 60.0;
const LABEL: TextStyle = TextStyle::new(10.0, 400.0).lh(13.0);
const HEADING: TextStyle = TextStyle::new(11.0, 400.0).lh(14.0);
const NAME: TextStyle = TextStyle::new(12.5, 400.0).lh(17.0);

/// How far the others in a conversation have read it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reads {
    /// The newest message any of them has read (a message id).
    pub until: Option<i64>,
    /// Each one's, by object id.
    pub by: HashMap<String, i64>,
    /// When they were last asked for, on the poll clock.
    pub asked_at: Option<f64>,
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

/// The receipt under message `i` of `messages`, the others having read to
/// `until` (the GPUI app's `is_last_own`, `is_last_seen_own` and
/// `is_seen`): ours on its way is Sending; our newest is Seen or Sent; the
/// newest of ours they have seen, when newer ones of ours aren't, keeps
/// its Seen. None until where they read to is known.
pub fn receipt(messages: &[MessageVm], i: usize, until: Option<i64>) -> Option<Receipt> {
    let m = messages.get(i)?;
    if m.pending {
        return Some(Receipt::Sending);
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
    /// In a group, who has read it (id and name), when it is Seen.
    pub seen_by: Vec<(String, String)>,
    /// The pointer is on the label: the list shows.
    pub open: bool,
}

impl Teams {
    /// What message `i` of `pane`'s conversation shows of its receipt.
    pub(super) fn receipt_shown(&self, pane: Pane, i: usize) -> Shown {
        let model = self.m.read();
        let Some(conv) = model.panes[pane.ix()].conv.as_ref() else { return Shown::default() };
        let messages = conv.messages();
        let Some(m) = messages.get(i) else { return Shown::default() };
        let mut receipt = receipt(messages, i, conv.reads.until);
        // A pending row whose send failed and isn't being retried.
        let c = self.composer(pane);
        if receipt == Some(Receipt::Sending) && c.sending.is_none() && c.failed.as_ref().is_some_and(|f| f.pending_id == m.id) {
            receipt = Some(Receipt::Failed);
        }
        let seen_by = if receipt == Some(Receipt::Seen) { self.seen_by(pane, m) } else { Vec::new() };
        let open = !seen_by.is_empty() && self.ui.transcript.seen_by[pane.ix()].as_deref() == Some(m.id.as_str());
        Shown { receipt, seen_by, open }
    }
}

/// The time under our bubble, and its receipt beside it: Seen in the
/// accent, the rest in the ghost colour; over a Seen in a group, the list
/// of who has read it while the pointer is on the label.
pub fn foot(time: El, shown: &Shown, pane: Pane, msg: &str, media: &Media, t: &Look) -> El {
    let foot = row().gap(6.0).items_center().child(time);
    let Some(receipt) = shown.receipt else { return foot };
    let color = match receipt {
        Receipt::Seen => t.accent,
        Receipt::Failed => t.danger,
        _ => t.ghost,
    };
    let mut label = col().key("receipt").child(text(receipt.label()).font(LABEL).color(color));
    if !shown.seen_by.is_empty() {
        let id = msg.to_owned();
        label = label.cursor(rune::Cursor::Pointer).on_hover_change(move |s: &mut Teams, inside, _| {
            let open = &mut s.ui.transcript.seen_by[pane.ix()];
            *open = if inside { Some(id.clone()) } else { open.take().filter(|open| *open != id) };
        });
        if shown.open {
            label = label.child(list(&shown.seen_by, media, t));
        }
    }
    foot.child(label)
}

/// The "Seen by" list (the GPUI app's `render_seen_by`): on glass over the
/// label's right edge, reaching down over the label so the pointer never
/// leaves it on the way up.
fn list(people: &[(String, String)], media: &Media, t: &Look) -> El {
    let glass = t.theme.glass_surface();
    let mut list = col()
        .padding(4.0)
        .gap(1.0)
        .radius(8.0)
        .fill(crate::look::color(glass.surface))
        .border(1.0, crate::look::color(glass.outline))
        .backdrop_blur(glass.blur)
        .child(col().px(8.0).pt(4.0).pb(2.0).child(text(format!("Seen by {}", people.len())).font(HEADING).color(t.tertiary)));
    for (id, name) in people {
        let picture = media.picture(&Pic::Avatar(id.clone()));
        list = list.child(
            row()
                .gap(8.0)
                .items_center()
                .px(8.0)
                .py(3.0)
                .child(crate::avatar::person(name, id, picture.as_ref(), 18.0))
                .child(t.name(name).font(NAME).color(t.text)),
        );
    }
    col().key("seen-by").pin(None, None, Some(0.0), Some(0.0)).pb(16.0).raise().child(list)
}
