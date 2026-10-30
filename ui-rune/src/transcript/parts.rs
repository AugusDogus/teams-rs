//! The parts of a message row around its body, as the GPUI app draws them:
//! the avatar, the quoted reply, the forwarded-from line, a post's
//! subject, reaction chips, file chips, a channel root's replies pill, the
//! call and membership lines, and the day and "New messages" dividers.

use std::collections::HashMap;

use rune::{Color, Cursor, El, TextStyle, col, el, icon, row, text};
use teams_core::api::models::ForwardContext;
use teams_core::util::{FileCard, ReplyContext, short_time};
use teams_model::reactions::{REACTION_SET, reaction_key};
use teams_model::{CallEvent, MemberEvent, MessageVm, avatar_hue, initials};

use super::icons;
use crate::look::{Look, srgb};
use crate::state::Teams;

pub const NAME: TextStyle = crate::look::SENDER.lh(17.0);
pub const TIME: TextStyle = TextStyle::new(11.0, 400.0).lh(14.0);
const FORWARD: TextStyle = TextStyle::new(11.5, 400.0).lh(15.0);
const SUBJECT: TextStyle = TextStyle::new(15.5, 600.0).lh(21.0);
const QUOTE_NAME: TextStyle = TextStyle::new(12.0, 600.0).lh(16.0);
const QUOTE_TEXT: TextStyle = TextStyle::new(12.5, 400.0).lh(17.0);
const EVENT: TextStyle = TextStyle::new(12.0, 400.0).lh(16.0);
const PILL: TextStyle = TextStyle::new(12.5, 400.0).lh(16.0);
const DIVIDER: TextStyle = TextStyle::new(11.0, 400.0).lh(14.0);
const CHIP_COUNT: TextStyle = TextStyle::new(12.0, 400.0).lh(16.0);
const CHIP_FACE: TextStyle = TextStyle::new(15.0, 400.0).lh(18.0);
const FILE_NAME: TextStyle = TextStyle::new(13.0, 600.0).lh(17.0);

/// A round avatar of `size`: the initials of `name` on the hue `key` (a
/// user id where there is one) picks, as the GPUI app draws one before
/// its picture loads.
pub fn avatar(name: &str, key: &str, size: f32) -> El {
    el().size(size, size).radius(size / 2.0).fill(hsl(avatar_hue(key), 0.5, 0.45)).center().child(
        text(initials(name)).font(TextStyle::new((size * 0.4).max(9.0), 700.0)).color(Color::WHITE),
    )
}

/// An HSL colour (each 0 to 1), opaque.
fn hsl(h: f32, s: f32, l: f32) -> Color {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = (h.fract() * 6.0).max(0.0);
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    let byte = |v: f32| (((v + m) * 255.0).round().clamp(0.0, 255.0)) as u32;
    srgb(byte(r) << 16 | byte(g) << 8 | byte(b), 1.0)
}

/// The quoted message a reply answers: its author and a preview of up to
/// 200 characters, on the inset ground with the accent down its left. The
/// preview is the message's quote text (`q`).
pub fn reply_card(reply: &ReplyContext, look: &Look) -> El {
    let mut preview: String = reply.preview.chars().take(200).collect();
    if preview.len() < reply.preview.len() {
        preview.push('…');
    }
    row()
        .mb(6.0)
        .radius(8.0)
        .clip_rounded(8.0)
        .fill(look.msg.inset)
        .child(el().w(2.0).self_stretch().fill(look.accent))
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
                .child(text(&reply.author).font(QUOTE_NAME).color(look.secondary))
                .child(
                    text(preview)
                        .key("q")
                        .font(QUOTE_TEXT)
                        .color(look.secondary)
                        .wrap()
                        .selectable(true)
                        .selection_color(look.msg.selection),
                ),
        )
}

/// "↪ Forwarded from <name> · <time>": a press opens the original, when
/// the service said where it is.
pub fn forwarded(fwd: &ForwardContext, names: &HashMap<String, String>, look: &Look) -> El {
    let name = names.get(&fwd.sender_id).cloned().unwrap_or_else(|| "someone".into());
    let when = fwd.time.as_deref().map(short_time).unwrap_or_default();
    let label = if when.is_empty() { format!("↪ Forwarded from {name}") } else { format!("↪ Forwarded from {name} · {when}") };
    let line = text(label).font(FORWARD).color(look.tertiary);
    match (fwd.thread_id.clone(), fwd.message_id.clone()) {
        (Some(conv), target) => line.cursor(Cursor::Pointer).on_press_tx(move |s: &mut Teams, tx| s.open_message(&conv, target.as_deref(), tx)),
        (None, _) => line,
    }
}

/// A channel post's title, over its body.
pub fn subject(subject: &str, look: &Look) -> El {
    col().pb(6.0).child(text(subject).font(SUBJECT).color(look.text).wrap())
}

/// The reactions as chips, read only: the reaction's face, and how many
/// when more than one; ours edged in the accent.
pub fn reactions(m: &MessageVm, look: &Look) -> El {
    let mut r = row().gap(4.0);
    for (key, count, mine) in &m.reactions {
        let mut chip = row()
            .gap(3.0)
            .items_center()
            .px(6.0)
            .py(1.0)
            .radius(10.0)
            .fill(look.msg.chip)
            .border(1.0, if *mine { look.accent } else { look.border })
            .child(text(reaction_face(key)).font(CHIP_FACE));
        if *count > 1 {
            chip = chip.child(text(count.to_string()).font(CHIP_COUNT).color(look.tertiary));
        }
        r = r.child(chip);
    }
    r
}

/// The face a reaction key is drawn as: the classic six and the picker's
/// own by name, a key that spells its code points (`1f52a_hocho`) as
/// those, else its name between colons.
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
        .fill(look.msg.raised)
        .border(1.0, look.border)
        .child(icon(&icons::FILE, 22.0).color(look.accent))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .child(text(&file.name).font(FILE_NAME).color(look.text).truncate())
                .child(text(kind).font(TIME).color(look.tertiary)),
        );
    if !file.url.is_empty() {
        let url = file.url.clone();
        chip = chip.cursor(Cursor::Pointer).hover(look.msg.overlay).on_press_tx(move |_: &mut Teams, tx| {
            if let Err(e) = tx.open_url(&url) {
                log::warn!("a file's link didn't open: {e}");
            }
        });
    }
    chip
}

/// The pill under a channel root: "Reply", "1 reply" or "N replies", and
/// when the last came.
pub fn thread_pill(replies: &[MessageVm], look: &Look) -> El {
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
        .border(1.0, look.border)
        .child(icon(&icons::REPLY, 13.0).color(look.accent))
        .child(text(label).font(PILL).color(look.accent));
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
        line = line.child(text(call.duration_secs.map(short_duration).unwrap_or_default()).font(TextStyle { weight: 600.0, ..EVENT }).color(look.tertiary));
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
/// change as the official client words it, people by `names`, us as "You".
pub fn member_line(m: &MessageVm, event: &MemberEvent, names: &HashMap<String, String>, me: &str, look: &Look) -> El {
    let line = event_line(&icons::USERS, &m.time, look);
    line.child(text(member_sentence(event, names, me)).font(EVENT).color(look.tertiary).wrap().shrink())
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
