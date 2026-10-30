//! A pane's transcript: the open chat's messages as plain text (sender,
//! time, the body's text; a channel's roots with their reply counts), in a
//! virtual list anchored to the bottom, one memo per message. Nearing the
//! top of what is loaded asks for the page before it.

use std::borrow::Cow;

use rune::{El, GrowthSpec, ScrollSpec, col, el, memo, row, text};
use teams_core::util::html_to_text;
use teams_model::MessageVm;

use crate::look::{self, Look};
use crate::state::{History, Pane, Teams};
use crate::sync::OLDER_WITHIN;

/// The list's estimate for a message not yet built.
const ROW_H: f32 = 64.0;

pub fn view(s: &Teams, pane: Pane) -> El {
    let t = Look::current();
    let p = &s.m.panes[pane.ix()];
    let column = col().key(pane.key()).grow(1.0).h_full().min_w(0.0);
    let Some(conv) = &p.conv else {
        return column.center().child(text("Pick a chat to read it").font(look::NOTE).color(t.tertiary));
    };
    let header = row()
        .key("chat-header")
        .w_full()
        .h(44.0)
        .px(20.0)
        .items_center()
        .child(text(&conv.title).key("chat-title").font(look::HEADING).color(t.text).truncate().shrink());
    let body = match &conv.history {
        History::NotCached => {
            let note = match (&conv.net.failed, s.svc.online()) {
                (Some(failed), _) => format!("This chat's messages didn't load: {failed}"),
                (None, true) => "Loading messages…".to_owned(),
                (None, false) => "No messages cached for this chat: teams-client hasn't opened it on this computer.".to_owned(),
            };
            col().key("transcript-note").w_full().grow(1.0).center().child(text(note).font(look::NOTE).color(t.tertiary))
        }
        History::Known(messages) => {
            // Room below the newest message, none above the oldest: with
            // padding on top, a page prepended while the reader is at the
            // very top moves what they read (rune re-anchors on the new row
            // whose bottom shows in that padding, by its estimated height).
            let rows = col()
                .key("messages")
                .w_full()
                .pb(8.0)
                .growth(GrowthSpec::default())
                .virtual_rows(
                    messages.len(),
                    ROW_H,
                    move |s: &Teams, i| Cow::Owned(message_key(s, pane, i)),
                    move |s: &Teams, i| build_message(s, pane, i),
                )
                .virtual_rows_version(p.rev)
                .on_visible_rows(move |s: &mut Teams, rows| s.on_transcript_rows(pane, rows));
            col()
                .key("transcript")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec { stick_bottom: true })
                .on_at_bottom(move |s: &mut Teams, at| s.ui.at_bottom[pane.ix()] = at)
                .selection_group(true)
                .child(rows)
        }
    };
    column.child(header).child(el().w_full().h(1.0).fill(t.border)).child(body)
}

fn messages(s: &Teams, pane: Pane) -> &[MessageVm] {
    s.m.panes[pane.ix()].conv.as_ref().map(|c| c.messages()).unwrap_or(&[])
}

impl Teams {
    /// The rows `rows` of `pane`'s transcript are in view: once the reader
    /// has left its newest and nears the oldest loaded, the page before is
    /// asked for (only then: a short chat shows its first row from the
    /// start, and would page its whole history in).
    fn on_transcript_rows(&mut self, pane: Pane, rows: std::ops::Range<usize>) -> bool {
        if rows.start < OLDER_WITHIN && !self.ui.at_bottom[pane.ix()] {
            self.load_older(pane);
        }
        false
    }
}

/// A message row's key: `m-` and its id.
fn message_key(s: &Teams, pane: Pane, i: usize) -> String {
    match messages(s, pane).get(i) {
        Some(m) => format!("m-{}", m.id),
        // Past the end: the count and the rows come from the same state, so
        // only a bug gets here.
        None => format!("gone-{i}"),
    }
}

fn build_message(s: &Teams, pane: Pane, i: usize) -> El {
    let key = message_key(s, pane, i);
    let Some(m) = messages(s, pane).get(i) else {
        return col().key(key);
    };
    // A channel root's replies, counted under it.
    let replies = s.m.panes[pane.ix()].conv.as_ref().and_then(|c| c.threads.get(&m.id)).map_or(0, Vec::len);
    // Everything the row draws comes from these, so they are its version.
    let what = (m.call_event.as_ref().map(|c| c.ended), m.member_event.as_ref().map(|e| e.added), m.recording.is_some());
    let version = (&m.sender, &m.time, &m.html, what, m.images.len(), m.files.len(), replies);
    memo(key, version, || {
        let t = Look::current();
        let meta = row()
            .gap(8.0)
            .items_center()
            .child(text(&m.sender).font(look::SENDER).color(t.text).truncate().shrink())
            .child(text(&m.time).font(look::META).color(t.tertiary));
        let row = col()
            .w_full()
            .px(20.0)
            .py(6.0)
            .gap(2.0)
            .arrives_whole()
            .child(meta)
            .child(text(body_text(m)).font(look::BODY).color(t.text).wrap().w_full().selectable(true));
        match replies {
            0 => row,
            1 => row.child(text("1 reply").font(look::META).color(t.accent)),
            n => row.child(text(format!("{n} replies")).font(look::META).color(t.accent)),
        }
    })
}

/// A message's text as the transcript shows it for now, or what it is when
/// it has none (a call, a picture, a file).
fn body_text(m: &MessageVm) -> String {
    let text = html_to_text(&m.html);
    if !text.trim().is_empty() {
        return text;
    }
    let what = if let Some(call) = &m.call_event {
        if call.ended { "Call ended" } else { "Call started" }
    } else if let Some(event) = &m.member_event {
        if event.added { "Members added" } else { "Members removed" }
    } else if m.recording.is_some() {
        "A recording"
    } else if !m.images.is_empty() {
        "A picture"
    } else if !m.files.is_empty() {
        "A file"
    } else {
        "No text"
    };
    format!("({what})")
}
