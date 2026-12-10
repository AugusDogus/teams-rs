//! The parts of a message row around its body, as the GPUI app draws them:
//! the quoted reply, the forwarded-from line, a post's subject, a reaction's
//! character (the chips are `reactions::chips`), file chips, a channel
//! root's replies pill, the call and membership lines, and the day and "New
//! messages" dividers.

use std::collections::HashMap;

use rune::{Color, Cursor, El, TextStyle, col, el, icon, row, text};
use teams_core::api::models::ForwardContext;
use teams_core::util::{FileCard, ReplyContext, short_time};
use teams_model::reactions::{REACTION_SET, reaction_key};
use teams_model::{CallEvent, MemberEvent, MessageVm};

use super::icons;
use crate::look::Look;
use crate::state::Teams;

// The Kit's type (OpenCode's, under `look`'s names), kit-plan §4.2: a
// sender in `ui_medium`, times in `small`, quotes, pills and the call and
// member lines in `text_xsmall`, a subject in `body_medium`.
pub const NAME: TextStyle = crate::look::SENDER.lh(17.0);
pub const TIME: TextStyle = crate::look::META;
const FORWARD: TextStyle = crate::look::XSMALL;
const SUBJECT: TextStyle = crate::look::SUBJECT;
const QUOTE_NAME: TextStyle = crate::look::XSMALL_MEDIUM;
const QUOTE_TEXT: TextStyle = crate::look::XSMALL;
const EVENT: TextStyle = crate::look::XSMALL;
const EVENT_STRONG: TextStyle = crate::look::XSMALL_MEDIUM;
const PILL: TextStyle = crate::look::XSMALL;
const DIVIDER: TextStyle = crate::look::CAPTION;
const FILE_NAME: TextStyle = crate::look::LABEL_STRONG;

/// The quoted message a reply answers: its author and a preview of up to
/// 200 characters, on the inset ground with the accent down its left. The
/// preview is the message's quote text (`q`), its emoji Teams' pictures
/// from `art` as in the GPUI app; in streamer mode the `known` names in it
/// are drawn as names (and its emoji as characters, as the GPUI app's
/// `text_with_names`). Our own words quoted (`me` is our name) are headed
/// "You", as our messages are.
pub fn reply_card(reply: &ReplyContext, me: &str, known: &[String], art: crate::html_view::Art, look: &Look) -> El {
    let quote_style = look.message_font(QUOTE_TEXT);
    let mut preview: String = reply.preview.chars().take(200).collect();
    if preview.len() < reply.preview.len() {
        preview.push('…');
    }
    row()
        .mb(6.0)
        .radius(8.0)
        .clip_rounded(8.0)
        .fill(look.inset)
        .child(el().w(2.0).self_stretch().fill(look.accent_text))
        .child(
            // Sized by its text, so a long preview widens the bubble (to
            // its cap) as the GPUI app's does, rather than wrapping in a
            // bubble sized by the reply alone; then shrunk to the bubble,
            // so it wraps there.
            col()
                .shrink()
                .pl(10.0)
                .pr(8.0)
                .py(5.0)
                .gap(1.0)
                .child(if !me.is_empty() && reply.author == me { text("You") } else { look.name(&reply.author) }.key("q.who").font(QUOTE_NAME).color(look.secondary))
                .child(if look.streamer {
                    look.with_names(known, &preview, quote_style, look.secondary, Some("q"))
                } else {
                    crate::html_view::plain(&preview, quote_style, look.secondary, "q", look, art)
                }),
        )
}

/// "↪ Forwarded from <name> · <time>": a press opens the original, when
/// the service said where it is.
pub fn forwarded(fwd: &ForwardContext, names: &HashMap<String, String>, look: &Look) -> El {
    let when = fwd.time.as_deref().map(short_time).unwrap_or_default();
    // Turning accent under the pointer when it opens the original (the
    // GPUI app's `hover(text_color(accent))`), its pieces lit together.
    let opens = fwd.thread_id.is_some();
    let words = |w: String| {
        let piece = text(w).font(FORWARD).color(look.tertiary);
        if opens { piece.group_color(look.accent_text) } else { piece }
    };
    let name = names.get(&fwd.sender_id);
    let line = match name {
        // The name apart, drawn as a name.
        Some(name) if look.streamer => {
            let shown = look.name(name).font(FORWARD).color(look.tertiary);
            let shown = if opens { shown.group_color(look.accent_text) } else { shown };
            row().child(words("↪ Forwarded from ".to_owned())).child(shown).children((!when.is_empty()).then(|| words(format!(" · {when}"))))
        }
        name => {
            let name = name.map_or("someone", String::as_str);
            row().child(words(if when.is_empty() { format!("↪ Forwarded from {name}") } else { format!("↪ Forwarded from {name} · {when}") }))
        }
    };
    let title = name.cloned().unwrap_or_else(|| "someone".to_owned());
    match (fwd.thread_id.clone(), fwd.message_id.clone()) {
        (Some(conv), target) => line
            .key("forwarded")
            .hover_group()
            .cursor(Cursor::Pointer)
            .on_press_tx(move |s: &mut Teams, tx| s.open_message(&conv, target.as_deref(), Some(title.clone()), tx)),
        (None, _) => line,
    }
}

/// A channel post's title, over its body, the `known` names in it drawn
/// as names in streamer mode.
pub fn subject(subject: &str, known: &[String], look: &Look) -> El {
    col().pb(6.0).child(look.with_names(known, subject, look.message_font(SUBJECT), look.text, None))
}

/// The face a reaction key is drawn as: the classic six and the picker's
/// own by name, a key that spells its code points (`1f52a_hocho`) as
/// those, else its name between colons. A chip never asks it for a custom
/// emoji's key (`<name>;<document id>`), which waits for its art.
pub fn reaction_face(key: &str) -> String {
    let (base, tone) = teams_model::html::split_tone(key);
    let glyph = REACTION_SET.iter().find(|(k, _)| *k == base || *k == reaction_key(base)).map(|(_, g)| (*g).to_owned()).or_else(|| {
        let hex = base.split('_').next()?;
        let chars: Option<String> = hex.split('-').map(|h| u32::from_str_radix(h, 16).ok().and_then(char::from_u32)).collect();
        chars.filter(|c| !c.is_empty() && hex.len() >= 4)
    });
    match (glyph, tone) {
        (Some(g), Some(n)) => teams_model::html::toned_glyph(&g, n),
        (Some(g), None) => g,
        (None, _) => format!(":{base}:"),
    }
}

/// A file shared with the message: its name and kind (its extension, in
/// capitals), pressed to open its link.
pub fn file_chip(file: &FileCard, look: &Look) -> El {
    let kind = if file.ext.is_empty() { "File".to_owned() } else { file.ext.to_uppercase() };
    let mut chip = row()
        .mt(6.0)
        .w(300.0)
        .gap(10.0)
        .items_center()
        .px(10.0)
        .py(8.0)
        .radius(8.0)
        .fill(look.raised)
        .border(1.0, look.border)
        .child(icon(&icons::FILE, 22.0).color(look.kit.c.icon_accent))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .child(text(&file.name).font(FILE_NAME).color(look.text).truncate())
                .child(text(kind).font(TIME).color(look.tertiary)),
        );
    if !file.url.is_empty() {
        let url = file.url.clone();
        chip = look.kit.interactive(chip).on_press_tx(move |_: &mut Teams, tx| {
            if let Err(e) = tx.open_url(&url) {
                log::warn!("a file's link didn't open: {e}");
            }
        });
    }
    chip
}

/// A file of a message on its way, the `n`th of its files (the GPUI app's
/// pending card): its name over how its upload stands, "Uploading… N%"
/// over rune-kit's Progress bar while it goes up (`progress`, 0 to 1),
/// "Uploaded, sharing…" once it is up and its link is being made, plain
/// "Uploading…" before its upload counts. Nothing to press or save yet.
pub fn uploading(file: &FileCard, progress: Option<f32>, n: usize, msg: &str, look: &Look) -> El {
    let k = &look.kit;
    let label = match progress {
        Some(f) if f >= 1.0 => "Uploaded, sharing…".to_owned(),
        Some(f) => format!("Uploading… {}%", (f * 100.0) as u32),
        None => "Uploading…".to_owned(),
    };
    let header = row()
        .w_full()
        .gap(10.0)
        .items_center()
        .child(icon(&icons::FILE, 22.0).color(k.c.icon_accent))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .shrink()
                .child(text(&file.name).font(FILE_NAME).color(look.text).truncate())
                .child(text(label.clone()).key(format!("upload-{msg}-{n}")).font(k.ty.text_xsmall).color(look.tertiary).truncate()),
        );
    let bar = progress.map(|f| rune_kit::Progress::new(Some(f)).build(k).key(format!("upload-bar-{msg}-{n}")).label(label));
    col()
        .key(format!("file-{msg}-{n}"))
        .mt(6.0)
        .w(300.0)
        .shrink()
        .min_w(0.0)
        .gap(8.0)
        .px(10.0)
        .py(8.0)
        .radius(8.0)
        .fill(k.c.layer_01)
        .border(1.0, k.c.border_base)
        .child(header)
        .children(bar)
}

/// The pill under a channel root: "Reply", "1 reply" or "N replies", and
/// when the last came; its edge is the accent while its thread is `open`.
pub fn thread_pill(replies: &[MessageVm], open: bool, look: &Look) -> El {
    let label = match replies.len() {
        0 => "Reply".to_owned(),
        1 => "1 reply".to_owned(),
        n => format!("{n} replies"),
    };
    let mut pill = row()
        .gap(6.0)
        .mt(4.0)
        .px(10.0)
        .py(3.0)
        .items_center()
        .radius(8.0)
        .border(1.0, if open { look.accent_text } else { look.border })
        .child(icon(&icons::REPLY, 13.0).color(look.accent_text))
        .child(text(label).font(PILL).color(look.accent_text));
    if let Some(last) = replies.last() {
        pill = pill.child(text(&last.time).font(TIME).color(look.tertiary));
    }
    pill
}

/// "Meeting started" or "Meeting ended: 23m 56s", a quiet line with the
/// call's time.
pub fn call_line(m: &MessageVm, call: &CallEvent, look: &Look) -> El {
    let mut line = event_line(&icons::VIDEO, &m.time, look);
    if call.ended {
        line = line.child(text("Meeting ended:").font(EVENT).color(look.tertiary));
        line = line.child(text(call.duration_secs.map(short_duration).unwrap_or_default()).font(EVENT_STRONG).color(look.tertiary));
    } else {
        line = line.child(text("Meeting started").font(EVENT).color(look.tertiary));
    }
    line
}

/// How long a call ran: "1h 2m", "23m 56s", "40s".
fn short_duration(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    if h > 0 {
        format!("{h}h {m}m")
    } else if m > 0 {
        format!("{m}m {s}s")
    } else {
        format!("{s}s")
    }
}

/// "Ana added Ben to the chat and shared all chat history": a membership
/// change as the official client words it, people by `names`, us as "You",
/// the `known` names drawn as names in streamer mode.
pub fn member_line(m: &MessageVm, event: &MemberEvent, names: &HashMap<String, String>, me: &str, known: &[String], look: &Look) -> El {
    let line = event_line(&icons::USERS, &m.time, look);
    line.child(look.with_names(known, &member_sentence(event, names, me), EVENT, look.tertiary, None).shrink())
}

pub fn member_sentence(event: &MemberEvent, names: &HashMap<String, String>, me: &str) -> String {
    let name_of = |id: &str| -> String {
        if id == me {
            "You".to_owned()
        } else {
            names.get(id).cloned().unwrap_or_else(|| "Someone".into())
        }
    };
    let list = |ids: &[String]| -> String {
        let names: Vec<String> = ids.iter().map(|id| name_of(id)).collect();
        match names.as_slice() {
            [] => "someone".into(),
            [one] => one.clone(),
            [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
        }
    };
    let by = event.initiator.as_deref();
    let self_service = event.targets.len() == 1 && by == Some(event.targets[0].as_str());
    let mut sentence = match (event.added, self_service, by) {
        (true, true, _) => format!("{} joined the chat", list(&event.targets)),
        (true, false, Some(who)) => format!("{} added {} to the chat", name_of(who), list(&event.targets)),
        (true, false, None) => format!("{} was added to the chat", list(&event.targets)),
        (false, true, _) => format!("{} left the chat", list(&event.targets)),
        (false, false, Some(who)) => format!("{} removed {} from the chat", name_of(who), list(&event.targets)),
        (false, false, None) => format!("{} was removed from the chat", list(&event.targets)),
    };
    if event.added && !self_service {
        match event.history {
            Some(-1) => sentence.push_str(" and shared all chat history"),
            Some(ms) if ms > 0 => {
                if let Some(from) = chrono::DateTime::<chrono::Utc>::from_timestamp_millis(ms) {
                    sentence.push_str(&format!(" and shared chat history from {}", from.with_timezone(&chrono::Local).format("%b %-d")));
                }
            }
            _ => {}
        }
    }
    // "You" reads as "you" mid-sentence.
    sentence.replacen(" You ", " you ", 1)
}

fn event_line(glyph: &'static rune::Icon, time: &str, look: &Look) -> El {
    row()
        .gap(8.0)
        .items_center()
        .pt(10.0)
        .pb(2.0)
        .pl(4.0)
        .child(icon(glyph, 14.0).color(look.ghost))
        .child(text(time).font(EVENT).color(look.ghost))
}

/// A line across the column with `label` in its middle: a day's start, or
/// where the unread messages begin.
pub fn divider(label: &str, color: Color, key: &str) -> El {
    row()
        .key(key)
        .w_full()
        .items_center()
        .gap(10.0)
        .pt(14.0)
        .child(el().grow(1.0).h(1.0).fill(color))
        .child(text(label).font(DIVIDER).color(color))
        .child(el().grow(1.0).h(1.0).fill(color))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reaction_keys_become_their_faces() {
        assert_eq!(reaction_face("like"), "👍");
        assert_eq!(reaction_face("yes"), "👍");
        assert_eq!(reaction_face("1f52a_hocho"), "🔪");
        assert_eq!(reaction_face("like-tone2"), "👍🏼");
        assert_eq!(reaction_face("custom;0-abc"), ":custom;0-abc:");
    }
}
