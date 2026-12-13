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
const PILL_STRONG: TextStyle = crate::look::XSMALL_MEDIUM;
const DIVIDER: TextStyle = crate::look::CAPTION;
const DAY: TextStyle = TextStyle { weight: 500.0, ..crate::look::CAPTION };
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

/// Who a forward is from and when they said it, as the official client
/// heads what was forwarded (the GPUI app's `forward_heading`): the
/// Forward glyph, their face, their name and the time; a press opens the
/// original, when the service said where it is.
pub fn forwarded(fwd: &ForwardContext, names: &HashMap<String, String>, media: &crate::media::Media, look: &Look) -> El {
    let when = fwd.time.as_deref().map(short_time).unwrap_or_default();
    // Turning accent under the pointer when it opens the original (the
    // GPUI app's `hover(text_color(link))`), its pieces lit together.
    let opens = fwd.thread_id.is_some();
    let lit = |piece: El| if opens { piece.group_color(look.accent_text) } else { piece };
    let name = names.get(&fwd.sender_id).map_or("someone", String::as_str);
    let picture = media.picture(&crate::media::Pic::Avatar(fwd.sender_id.clone()));
    let line = row()
        .key("forwarded")
        .gap(6.0)
        .min_w(0.0)
        .shrink()
        .items_center()
        .child(icon(&crate::icons::FORWARD, 13.0).color(look.tertiary).shrink_by(0.0))
        .child(crate::avatar::person(name, &fwd.sender_id, picture.as_ref(), 18.0))
        // A long name is cut before the time is.
        .child(lit(look.name(name).key("forwarded-name").font(FORWARD).color(look.secondary).truncate().min_w(0.0).shrink()))
        .children((!when.is_empty()).then(|| lit(text(when).key("forwarded-time").font(FORWARD).color(look.tertiary).shrink_by(0.0))));
    let title = name.to_owned();
    match (fwd.thread_id.clone(), fwd.message_id.clone()) {
        (Some(conv), target) => line
            .hover_group()
            .cursor(Cursor::Pointer)
            .on_press(move |s: &mut Teams, tx: &mut rune::Tx| s.open_message(&conv, target.as_deref(), Some(title.clone()), tx)),
        (None, _) => line,
    }
}

/// The box what is forwarded stands in, like a quoted reply's (the GPUI
/// app's `forward_box`): on the inset ground, a rule down its left.
pub fn forward_box(look: &Look) -> El {
    // Unkeyed, so its texts' key paths stay the row's (`m-<id>/b1.0`).
    col()
        .w_full()
        .pl(10.0 + FORWARD_RULE)
        .pr(10.0)
        .py(7.0)
        .gap(6.0)
        .radius(8.0)
        .clip_rounded(8.0)
        .fill(look.inset)
        .child(el().w(FORWARD_RULE).pin(Some(0.0), Some(0.0), None, Some(0.0)).fill(look.border_strong))
}

/// The rule down a forward's box.
const FORWARD_RULE: f32 = 2.0;
/// How much narrower than its message a forward's box leaves what is in
/// it: its padding either side and its rule.
pub const FORWARD_BOX_INSET: f32 = 10.0 + 10.0 + FORWARD_RULE;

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
/// capitals), pressed to open its link. No wider than `room` (a narrow
/// pane's, or a forward's box).
pub fn file_chip(file: &FileCard, room: f32, look: &Look) -> El {
    let kind = if file.ext.is_empty() { "File".to_owned() } else { file.ext.to_uppercase() };
    let mut chip = row()
        .mt(6.0)
        .w(300.0f32.min(room))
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
        chip = look.kit.interactive(chip).on_press(move |_: &mut Teams, tx: &mut rune::Tx| {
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
pub fn uploading(file: &FileCard, progress: Option<f32>, n: usize, msg: &str, room: f32, look: &Look) -> El {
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
        .w(300.0f32.min(room))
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

/// Who has answered a post, the latest first, each once: up to three, by
/// name and id (ours by `me`).
pub fn repliers(replies: &[MessageVm], me: &crate::state::Me) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for m in replies.iter().rev() {
        let who = if m.from_me { (me.name.clone(), me.id.clone()) } else { (m.sender.clone(), m.sender_id.clone().unwrap_or_else(|| m.sender.clone())) };
        if !out.contains(&who) {
            out.push(who);
        }
        if out.len() == 3 {
            break;
        }
    }
    out
}

/// What the footer under a post says: "Reply" where no one has answered,
/// else "View 1 reply" or "View N replies".
pub fn replies_label(count: usize) -> String {
    match count {
        0 => "Reply".to_owned(),
        1 => "View 1 reply".to_owned(),
        n => format!("View {n} replies"),
    }
}

/// The way into a post's replies (the GPUI app's `render_thread_pill`): a
/// footer under the post rather than an outlined button. The `faces` of
/// who answered where anyone has, the reply glyph where no one has yet;
/// the count; when it was last answered; a chevron where there is a
/// discussion to open. Washed in the accent while its thread is `open`.
pub fn thread_pill(replies: &[MessageVm], faces: Vec<El>, open: bool, look: &Look) -> El {
    let count = replies.len();
    let label = replies_label(count);
    let last = replies.last().map(|m| m.time.clone());
    let said = match &last {
        Some(time) => format!("{label}, last reply {time}"),
        None => label.clone(),
    };
    // In a narrow channel (its thread open beside it) the pill keeps to
    // the post's card: when it was last answered gives way, cut short.
    let mut pill = row().role("button").label(said).gap(7.0).px(8.0).h(30.0).items_center().radius(7.0).min_w(0.0).shrink();
    if open {
        pill = pill.fill(look.accent_text.alpha(0.12));
    }
    pill = if faces.is_empty() { pill.child(icon(&icons::REPLY, 14.0).color(look.secondary)) } else { pill.child(row().key("repliers").shrink_by(0.0).gap(2.0).children(faces)) };
    // A discussion to open in the accent's ink; a post with none yet just
    // offers to start one, quietly.
    let words = if count > 0 { text(label).font(PILL_STRONG).color(look.accent_text) } else { text(label).font(PILL).color(look.secondary) };
    pill = pill.child(words.key("replies").shrink_by(0.0));
    if let Some(time) = last {
        let when = text(format!("Last reply {time}")).key("last-reply").font(TIME).color(look.tertiary).truncate().min_w(0.0).shrink();
        pill = pill.child(row().gap(6.0).min_w(0.0).shrink().child(text("·").font(TIME).color(look.tertiary).shrink_by(0.0)).child(when));
    }
    if count > 0 {
        pill = pill.child(icon(&crate::icons::CHEVRON_RIGHT, 14.0).color(look.tertiary).shrink_by(0.0));
    }
    pill
}

/// The footer a post's `pill` sits in: closed off from the post by a rule
/// the width of its words, the pill's glyph at their edge.
pub fn thread_footer(pill: El, look: &Look) -> El {
    col().w_full().mt(8.0).child(el().w_full().h(1.0).fill(look.border)).child(row().w_full().pt(4.0).ml(-8.0).child(pill))
}

/// What a meeting's line shows past the call's own event.
#[derive(Clone, Debug, Default, Hash, PartialEq, Eq)]
pub struct CallLine {
    /// A started line whose call has since ended: its ended line stands
    /// for both.
    pub folded: bool,
    /// The call is the one running now.
    pub live: bool,
    /// The way into it while it runs: the meeting's link.
    pub join: Option<String>,
    /// The call as recorded on this computer: its id, and whether it has
    /// a transcript.
    pub recording: Option<(String, bool)>,
}

/// A meeting's call in its chat (the GPUI app's `render_call_event`): a
/// quiet line across the reading column, not a card. One that has ended
/// is one row, where its end was posted: "Meeting ended", its time from
/// start to end and how long it ran, and its recording here when there is
/// one (its started line folds into it). One still going says when it
/// started, for how long it has run (`clock`, the header's), and Join. In
/// a pane too narrow for the line it breaks between its pieces, each
/// whole.
pub fn call_line(m: &MessageVm, call: &CallEvent, shown: CallLine, clock: &rune::LiveText, look: &Look) -> El {
    if shown.folded {
        return col().key("call-folded");
    }
    let k = &look.kit;
    let local = |iso: &str| chrono::DateTime::parse_from_rfc3339(iso).ok().map(|d| d.with_timezone(&chrono::Local));
    let piece = || row().shrink_by(0.0).gap(7.0).items_center();
    let named = |name: &str| piece().child(icon(&icons::VIDEO, 13.0).color(look.tertiary)).child(text(name).key("call-name").font(EVENT_STRONG).color(look.secondary));
    let words = |w: String| text(w).font(EVENT).color(look.tertiary);
    let mut band = row().key("call-line").w_full().mt(8.0).min_h(24.0).flex_wrap().gap(7.0).items_center().justify_center();
    if call.ended {
        let end = local(&m.iso);
        let start = end.zip(call.duration_secs).map(|(end, secs)| end - chrono::Duration::seconds(secs as i64));
        // The time alone: the day is its divider's, as it is a message's.
        let span = match (start, end) {
            (Some(s), Some(e)) => format!("{} – {}", s.format("%-I:%M"), e.format("%-I:%M %p")),
            _ => m.time.clone(),
        };
        let mut when = piece().child(words(span).key("call-span"));
        if let Some(secs) = call.duration_secs {
            when = when.child(words("·".to_owned())).child(words(short_duration(secs)).key("call-length"));
        }
        band = band.child(named("Meeting ended")).child(when);
        if let Some((id, transcript)) = shown.recording {
            let label = if transcript { "Recording and transcript" } else { "Recording" };
            let open = rune_kit::Button::new(label)
                .icon(&crate::icons::PLAY)
                .variant(rune_kit::ButtonVariant::Outline)
                .control_size(rune_kit::ControlSize::Small)
                .on_press(move |s: &mut Teams| s.open_call_recording(&id))
                .build(k)
                .key("call-recording");
            band = band.child(crate::chrome::keeps_focus(open).ml(4.0).shrink_by(0.0));
        }
    } else {
        let at = local(&m.iso).map(|d| d.format("%-I:%M %p").to_string()).unwrap_or_else(|| m.time.clone());
        let mut when = piece().child(words(at).key("call-span"));
        if shown.live {
            // The header's clock, in its words ("17 min"): it follows the
            // minute with no view run.
            when = when.child(words("·".to_owned())).child(text(clock.get().to_string()).key("call-live").font(EVENT).color(look.tertiary).min_w(LIVE_W).live_text(clock));
        }
        band = band.child(named("Meeting started")).child(when);
        if let Some(url) = shown.join {
            // Outlined, as the recording's button is: the header's Join is
            // the filled one.
            let join = rune_kit::Button::new("Join")
                .variant(rune_kit::ButtonVariant::Outline)
                .control_size(rune_kit::ControlSize::Small)
                .on_press(move |s: &mut Teams| s.start_live_call(&url))
                .build(k)
                .key("transcript-join");
            band = band.child(crate::chrome::keeps_focus(join).ml(4.0).shrink_by(0.0));
        }
    }
    col().w_full().pt(8.0).pb(2.0).child(band)
}

/// The room a running call's time in words is given ("1 h 59 min"): the
/// text is live, and keeps the box it was laid out with.
const LIVE_W: f32 = 62.0;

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

/// "Lila added Ben to the chat and shared all chat history": a membership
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

/// A line across the column with `label` in its middle, in `color`: where
/// the unread messages begin.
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

/// A day's start (the GPUI app's divider): its label a pill on its rule,
/// the same pill that stays at the transcript's top once the rule has
/// scrolled away ([`day_pill`]). In a channel it is a label in the room
/// between two posts, clear of the card under it.
pub fn day_divider(label: &str, in_channel: bool, look: &Look) -> El {
    let rule = || el().grow(1.0).h(1.0).fill(look.border);
    let pill = day_pill(label, look).fill(look.raised).border(1.0, look.border_strong);
    row().key("day").w_full().items_center().pt(if in_channel { 8.0 } else { 14.0 }).pb(if in_channel { 12.0 } else { 0.0 }).child(rule()).child(pill).child(rule())
}

/// A day's label as a pill, with no ground of its own.
pub fn day_pill(label: &str, look: &Look) -> El {
    row().h(22.0).px(10.0).items_center().radius(11.0).child(text(label).key("day-label").font(DAY).color(look.secondary))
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
