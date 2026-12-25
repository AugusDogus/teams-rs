//! An event as the grids draw it, and the presses on it (the GPUI app's
//! `event_block`, `allday_chip` and the month's rows): a card in its day
//! column, its calendar's colour down its leading edge, read top down as
//! its height allows (its RSVP mark and title, then its time and the
//! organizer's picture, then its place); a bar in the all-day band in its
//! calendar's colour; a row in a month's day, an all-day event a bar in
//! that colour and a timed one its colour's dot and start. A cancelled
//! event is struck through over no fill (`teams_model::calendar::CardTint`). A press opens the event's flyout beside where it
//! landed, a second press its dialog; one of the user's own events moves
//! with the pointer from its body and stretches from its top or bottom
//! edge, and a secondary press opens its menu. A move or stretch let go
//! goes through the write gate: an observer's snaps back and says so.

use chrono::NaiveDateTime;
use rune::{Color, Cursor, Drag, El, Phase, PointerPress, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize};
use teams_model::EventVm;
use teams_model::calendar::{self as cal, CalDrag, CardTint, Released, Room};

use super::{Press, grid::Columns, ts};
use crate::avatar;
use crate::icons;
use crate::look::Look;
use crate::media::Pic;
use crate::state::Teams;

/// How far the pointer goes before an event picked up is carried, as far
/// as a sidebar row's.
const CARRY_SLOP: f32 = 4.0;

/// The hue an event is drawn in: shared calendars' in the second hue, so
/// they read apart from the user's own.
fn hue(e: &EventVm, t: &Look) -> Color {
    if e.calendar.is_some() { t.success } else { t.accent }
}

/// The overlay that brings a fill of `hue` at opacity `fill` to `hover`
/// under the pointer: rune draws a hover over the fill, where the GPUI app
/// swaps the fill for a stronger one.
fn hover_over(hue: Color, fill: f32, hover: f32) -> Color {
    hue.alpha(((hover - fill) / (1.0 - fill)).max(0.0))
}

/// An event's title in `font` (a name in streamer mode), struck through
/// in the tertiary colour when the event is cancelled.
fn title_text(e: &EventVm, font: TextStyle, t: &Look) -> El {
    let title = t.name(&e.subject).font(font);
    if e.cancelled { title.color(t.tertiary).strike(0, t.shown(&e.subject).len(), None) } else { title.color(t.text) }
}

/// About how wide a line of a card's 12 point text is, from its letters
/// (figures, capitals and punctuation differ enough to matter in a card a
/// hundred points wide): the GPUI app's `line_px`, which its cards' rules
/// for what fits are written in, with Inter's wider figures and dash, so
/// that a time said to fit is never cut here either.
pub(super) fn line_px(text: &str) -> f32 {
    text.chars()
        .map(|c| match c {
            ' ' | ':' | '·' | '.' | ',' => 3.4,
            '0'..='9' => 7.4,
            '–' => 7.6,
            c if c.is_uppercase() => 9.0,
            _ => 6.7,
        })
        .sum()
}

/// A meeting's name as a card or a month's row shows it: one that was
/// cancelled is struck through there, so its "Canceled: " is left off.
pub(super) fn shown_subject(e: &EventVm) -> &str {
    if !e.cancelled {
        return &e.subject;
    }
    e.subject.strip_prefix("Canceled: ").or_else(|| e.subject.strip_prefix("Canceled event: ")).unwrap_or(&e.subject)
}

/// How you answered `e`, in a word or two, as its tooltip says it.
pub(super) fn answer_said(e: &EventVm) -> &'static str {
    match e.response.as_deref() {
        _ if e.cancelled => "Canceled",
        Some("Organizer") => "Your meeting",
        Some("Accepted") => "Accepted",
        Some("TentativelyAccepted") => "Tentative",
        Some("Declined") => "Declined",
        _ => "Not answered",
    }
}

/// "9:00 – 9:30 AM": the half of the day said once where both ends share it.
pub(super) fn span_words(from: chrono::NaiveDateTime, to: chrono::NaiveDateTime) -> String {
    let same_half = from.format("%p").to_string() == to.format("%p").to_string();
    format!("{} – {}", from.format(if same_half { teams_core::clock::compact() } else { teams_core::clock::time() }), to.format(teams_core::clock::time()))
}

/// An event's whole time, as its tooltip and a card with the room say it:
/// "9:00 – 9:30 AM", the first half-day mark left out when both ends
/// share it.
pub(super) fn whole_range(e: &EventVm) -> String {
    match (e.start, e.end) {
        (Some(s), Some(en)) => span_words(s.naive_local(), en.naive_local()),
        (Some(s), None) => s.format(teams_core::clock::time()).to_string(),
        _ => String::new(),
    }
}

/// Whether `e` is on at `now`, or starts within five minutes of it, and
/// can be joined: its card then has Join on it.
pub(super) fn joinable(e: &EventVm, now: NaiveDateTime) -> bool {
    !e.cancelled && e.join_url.is_some() && e.start.zip(e.end).is_some_and(|(s, en)| now >= s.naive_local() - chrono::Duration::minutes(5) && now < en.naive_local())
}

/// `text` as it fits `rows` lines of `per_line` letters when wrapped at
/// its spaces: whole when it fits, else its words up to the last that
/// does (a lone separator at the end left off), then an ellipsis (a word
/// longer than a line is cut there). The GPUI app's `cut_at_word`.
fn cut_at_word(text: &str, per_line: usize, rows: usize) -> String {
    let per_line = per_line.max(4);
    let rows = rows.max(1);
    let mut lines: Vec<Vec<&str>> = Vec::new();
    let mut used = 0;
    for word in text.split_whitespace() {
        let len = word.chars().count();
        // A word longer than a line is cut there, after what came before
        // it: never left to break across lines.
        if len > per_line {
            let kept = lines.concat().join(" ");
            if lines.len() >= rows {
                return format!("{kept}…");
            }
            let head: String = word.chars().take(per_line - 1).collect();
            return format!("{kept}{}{head}…", if kept.is_empty() { "" } else { " " });
        }
        match lines.last_mut() {
            Some(line) if used + 1 + len <= per_line => {
                line.push(word);
                used += 1 + len;
            }
            _ => {
                lines.push(vec![word]);
                used = len;
            }
        }
    }
    if lines.len() <= rows {
        return text.to_string();
    }
    lines.truncate(rows);
    let mut kept: Vec<&str> = lines.concat();
    // The last line shares its width with the ellipsis.
    if let Some(last) = lines.last() {
        let width: usize = last.iter().map(|w| w.chars().count() + 1).sum();
        if width > per_line && last.len() > 1 {
            kept.pop();
        }
    }
    // Not ending on a separator left hanging ("Schedule |…").
    while kept.len() > 1 && kept.last().is_some_and(|w| w.chars().count() == 1) {
        kept.pop();
    }
    format!("{}…", kept.join(" "))
}

/// The line height of a name in a conflict's block, and the height of
/// the block's first line.
pub(super) const CONFLICT_LINE_H: f32 = 14.0;
pub(super) const CONFLICT_HEAD_H: f32 = 17.0;

/// Where an event's card sits in its day column and what it has room for
/// (the GPUI app's `Placement`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    /// Its top and height down the columns' row.
    pub top: f32,
    pub height: f32,
    /// Its lane among the `lanes` of events overlapping it.
    pub lane: usize,
    pub lanes: usize,
    pub room: Room,
    /// The card's width in points, 0 when not yet known.
    pub width: f32,
    /// It is a row of a conflict's block (the block's line gives the time
    /// they take together, the row the meeting's name and its own): the
    /// lines its name has, and which of the block's rows it is.
    pub conflict: Option<(usize, usize)>,
    /// Its sheet is open beside it, or the keyboard is on it.
    pub picked: bool,
    /// Another meeting that is still on is at its time.
    pub shares_time: bool,
}

/// What is yet to be answered, a tentative yes and a no, told apart by a
/// small mark: a ring for one that waits on you, a question for tentative,
/// a barred circle for declined.
fn answer_mark(e: &EventVm, past: bool, t: &Look) -> El {
    let tone = if past { t.tertiary } else { t.text };
    match e.response.as_deref() {
        Some("TentativelyAccepted") => icon(&icons::CIRCLE_HELP, 13.0).color(tone),
        Some("Declined") => icon(&icons::BAN, 13.0).color(if past { t.tertiary } else { t.secondary }),
        // A ring, as in the month: hollow reads as still open.
        _ => el().size(10.0, 10.0).radius(5.0).border(2.0, tone),
    }
}

/// Join, on the card of a meeting that is on: the pre-join screen, as its
/// sheet's Join opens. On one you declined it stands back, outlined.
fn join_pill(e: &EventVm, url: String, declined: bool, t: &Look) -> El {
    let subject = e.subject.clone();
    Button::new("Join")
        .variant(if declined { ButtonVariant::Outline } else { ButtonVariant::Submit })
        .control_size(ControlSize::Mini)
        .on_press(move |s: &mut Teams| s.start_call(&url, Some(subject.clone())))
        .build(&t.kit)
        .key(format!("evj-{}", e.id))
}

/// The ghost of an event in the slot it is leaving.
pub(super) fn origin(e: &EventVm, left: f32, top: f32, width: f32, height: f32, t: &Look) -> El {
    let color = hue(e, t);
    col().key("cal-drag-origin")
        .pin(Some(left + 3.0), Some(top + 1.5), None, None)
        .size((width - 6.0).max(0.0), (height - 3.0).max(20.0))
        .radius(5.0).clip_rounded(5.0)
        .opacity(0.4).fill(color.alpha(0.18)).border(1.0, color).border_dash(3.0, 3.0)
        .px(7.0).py(2.0).inert()
        .child(title_text(e, ts(12.0, 500.0), t).truncate())
}

/// An event's card at `at` in day column `day_col`, active while it is carried or stretched.
pub(super) fn timed(s: &Teams, e: &EventVm, at: Spot, day_col: usize, layout: Columns, active: bool, t: &Look) -> El {
    let key = format!("evb-{}", e.id);
    let Spot { top, height, lane, lanes, room, width, conflict, picked, shares_time } = at;
    let in_conflict = conflict.is_some();
    let (lines, nth) = conflict.unwrap_or((0, 0));
    // A conflict's row isn't carried or stretched: where it sits isn't its time.
    let ours = s.event_is_ours(e) && !in_conflict;
    let hue = hue(e, t);
    let tint = CardTint::timed(e, active);
    let now = s.ui.cal.now;
    let streamer = t.streamer;
    // How you answered is the card's own treatment: accepted (or yours) a
    // block filled in its calendar's colour; an answer still owed is
    // hollow, the page's ground inside a hairline, with its mark.
    let answered = matches!(e.response.as_deref(), Some("Accepted") | Some("Organizer"));
    // What has ended is told apart from how you answered: the same
    // treatment for its answer, its ground and edge at half strength and
    // its words a step back.
    let past = !active && e.end.is_some_and(|end| end.naive_local() < now);
    let hollow = !answered && !e.cancelled && !active && !in_conflict;
    let unanswered = !answered && !e.cancelled && !active;
    let declined = unanswered && e.response.as_deref() == Some("Declined");
    // Its answer in words after its time, where the card has the room:
    // the outline is not left to be learned.
    let cue = match e.response.as_deref() {
        _ if !hollow || past => None,
        Some("TentativelyAccepted") => Some("Tentative"),
        Some("Declined") => Some("Declined"),
        _ => Some("Not answered"),
    };
    let cramped = room == Room::Cramped;
    // Beside another meeting, a card is half a column.
    let side = lanes > 1 && !in_conflict && !cramped;
    // Whether a line of the card's text fits its width (by its letters; a
    // width not yet known fits anything).
    let fits = |text: &str| width <= 0.0 || line_px(text) <= width - 26.0;
    let whole = whole_range(e);
    // The time is never cut: its whole range where that fits, else the
    // range with its end's half of the day alone, else its two times
    // alone (the grid says which half), else its start.
    let range = match (e.start, e.end) {
        (Some(s), _) if cramped => s.format(teams_core::clock::time()).to_string(),
        (Some(s), Some(en)) if !fits(&whole) => {
            let compact = format!("{} – {}", s.format(teams_core::clock::compact()), en.format(teams_core::clock::time()));
            let bare = format!("{} – {}", s.format(teams_core::clock::compact()), en.format(teams_core::clock::compact()));
            if fits(&compact) {
                compact
            } else if fits(&bare) {
                bare
            } else {
                s.format(teams_core::clock::time()).to_string()
            }
        }
        _ => whole.clone(),
    };
    // A place only when it's somewhere: "Microsoft Teams Meeting", a join
    // link or a pasted URL says nothing a card needs (its sheet has it).
    let place = if e.location.starts_with("http") || e.location.starts_with("Microsoft Teams") { String::new() } else { e.location.clone() };
    // Two forms and no third: a strip too short for two lines is its name
    // with its start at its end; any taller card, a half-hour's included,
    // is its name over its time's range.
    let one_row = height < 34.0 && !in_conflict;
    let can_join = joinable(e, now);
    // Join and the card's time share the line under its name where the
    // time (its start, at the least) fits beside the button; in a narrower
    // card the time keeps its line and Join has one under it.
    let beside_join = |text: &str| width <= 0.0 || line_px(text) + 44.0 <= width - 20.0;
    let join_under = can_join && !one_row && !in_conflict && !e.start.is_some_and(|s| beside_join(&s.format(teams_core::clock::time()).to_string()));
    let join_line = if join_under { 20.0 } else { 0.0 };
    let wrap_title = (!one_row && height >= 48.0 || in_conflict) && !streamer;
    let shows_time = !one_row && !in_conflict;
    let line_h = if in_conflict {
        CONFLICT_LINE_H
    } else if cramped || side || height < 48.0 || join_under {
        15.0
    } else {
        16.0
    };
    // The lines its name has: a conflict's row its slot's, else what its
    // height holds under its padding and over its time's row (two in a
    // half hour, a third in an hour; two at most with Join on the card).
    let title_rows = if in_conflict {
        lines.max(1)
    } else if cramped {
        (((height - 8.0 - join_line - if shows_time { 16.0 } else { 0.0 }) / 15.0).floor() as usize).max(1)
    } else {
        let pad = if height < 40.0 { 4.0 } else { 8.0 };
        (((height - 2.0 - pad - join_line - if shows_time { line_h } else { 0.0 }) / line_h).floor() as usize).clamp(1, if can_join { 2 } else { 3 })
    };
    let name = shown_subject(e);
    // In a conflict's block each meeting says its own time at its row's
    // end, as briefly as the block's heading does ("9–9:15").
    let own_time = e.start.zip(e.end).filter(|_| in_conflict).map(|(s, en)| {
        let brief = |at: chrono::DateTime<chrono::Local>| at.format(if at.format("%M").to_string() == "00" { teams_core::clock::hour() } else { teams_core::clock::compact() }).to_string();
        format!("{}–{}", brief(s), brief(en))
    });
    // Keep a readable name when the conflict time would cover it. The
    // full range stays on the event and in the agenda.
    let own_time = own_time.filter(|time| width <= 0.0 || width >= line_px(time) + if unanswered { 68.0 } else { 50.0 });
    // Side by side, the title is cut at a word, not through one.
    let subject = if cramped && wrap_title && width > 0.0 && !(in_conflict && title_rows <= 1) {
        let taken = if in_conflict {
            30.0 + own_time.as_deref().map_or(0.0, |time| line_px(time) + 2.0)
        } else if unanswered {
            29.0
        } else {
            14.0
        };
        cut_at_word(name, ((width - taken) / if in_conflict { 6.3 } else { 6.9 }).floor() as usize, title_rows)
    } else {
        name.to_string()
    };
    let shows_place = height >= if wrap_title { 74.0 } else { 58.0 } && !place.is_empty() && !cramped;
    // A strip always says when: its whole range beside a name that leaves
    // the room, else its start alone (the grid says which half of the
    // day), the name cut to make way; its start gives way before the name
    // is left under ten letters' room.
    let start = e
        .start
        .filter(|_| one_row && (width <= 0.0 || width >= if cramped { 58.0 } else { 76.0 }))
        .map(|s| {
            let whole = match e.end {
                Some(en) => format!("{} – {}", s.format(teams_core::clock::compact()), en.format(teams_core::clock::time())),
                None => s.format(teams_core::clock::time()).to_string(),
            };
            if width <= 0.0 || line_px(&e.subject) + line_px(&whole) + 10.0 <= width - 13.0 { whole } else { s.format(teams_core::clock::compact()).to_string() }
        })
        .filter(|time| width <= 0.0 || width - 13.0 - line_px(time) - 26.0 >= line_px(name).min(65.0));
    let join = can_join.then(|| e.join_url.clone()).flatten().map(|url| join_pill(e, url, declined, t));
    let (strip_join, card_join) = if one_row || in_conflict { (join, None) } else { (None, join) };
    // A strip with a day's width to itself has its time beside its name,
    // not a column's width away.
    let roomy_strip = one_row && width >= 200.0;
    // (A strip with Join on it leaves its start to the grid.)
    let start = start.filter(|_| strip_join.is_none());
    // A card's line under its name: its time (never cut), then its answer
    // in words where the whole line still fits. Beside Join the time is
    // still whole: its range where that fits beside the button, else its
    // two times alone, else its start.
    let time_line = match (card_join.is_some(), e.start, e.end) {
        (true, ..) if join_under => (height >= 58.0).then(|| range.clone()),
        (true, Some(s), Some(en)) => {
            let bare = format!("{} – {}", s.format(teams_core::clock::compact()), en.format(teams_core::clock::compact()));
            let with_answer = cue.map(|cue| format!("{whole} · {cue}")).filter(|line| beside_join(line));
            Some(if let Some(line) = with_answer {
                line
            } else if beside_join(&whole) {
                whole.clone()
            } else if beside_join(&bare) {
                bare
            } else {
                s.format(teams_core::clock::time()).to_string()
            })
        }
        (true, ..) => Some(range.clone()),
        (false, ..) => Some(cue.map(|cue| format!("{range} · {cue}")).filter(|line| fits(line)).unwrap_or_else(|| range.clone())),
    };
    let (join_beside, join_below) = if join_under { (None, card_join) } else { (card_join, None) };

    let title_ink = if e.cancelled || past || declined { t.tertiary } else { t.text };
    let detail_ink = if past { t.tertiary } else { t.secondary };
    let title_font = ts(12.0, 500.0).lh(if one_row { 16.0 } else { line_h });
    let mut words = t.name(&subject).key(format!("{key}-title")).font(title_font).color(title_ink).min_w(0.0);
    if e.cancelled {
        words = words.strike(0, t.shown(&subject).len(), None);
    }
    let words = if wrap_title && (width <= 0.0 || width >= 80.0) && (!in_conflict || title_rows > 1) {
        words.wrap().max_lines(title_rows).grow(1.0).shrink()
    } else if in_conflict || one_row && !roomy_strip {
        words.truncate().grow(1.0).shrink()
    } else {
        words.truncate().shrink()
    };
    let mut title = row().w_full().min_w(0.0).items_start().gap(if one_row { 3.0 } else { 5.0 });
    // (A strip's mark, and a conflict's row's, before its name, as a
    // month's row has it; a card's is in its corner.)
    if unanswered && (one_row || in_conflict) {
        title = title.child(col().key(format!("{key}-mark")).h(if in_conflict { CONFLICT_LINE_H } else { 16.0 }).justify_center().child(answer_mark(e, past, t)));
    }
    title = title.child(words);
    if unanswered && !one_row && !in_conflict {
        title = title.pr(15.0);
    }
    if let Some(time) = own_time {
        title = title.child(text(time).key(format!("{key}-own-time")).font(ts(11.0, 400.0).lh(CONFLICT_LINE_H)).color(t.secondary).pr(4.0));
    }
    if let Some(time) = start {
        title = title.child(text(time).key(format!("{key}-start")).font(ts(11.0, 400.0).lh(16.0)).color(detail_ink).pl(if roomy_strip { 6.0 } else { 2.0 }));
    }
    title = title.children(strip_join);

    let fill = if hollow {
        // (Opaque, so the hatching and the hours' lines don't run through
        // its words.)
        t.canvas
    } else if in_conflict {
        Color::TRANSPARENT
    } else if past {
        hue.alpha(tint.fill * 0.35)
    } else {
        hue.alpha(tint.fill)
    };
    let hover = if in_conflict {
        t.overlay
    } else if hollow {
        Color::TRANSPARENT
    } else {
        hover_over(hue, tint.fill, tint.hover)
    };
    let mut card = col()
        .key(key.clone())
        .role("button")
        .label(t.shown(name).into_owned())
        .hover_group()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .clip_rounded(5.0)
        .radius(5.0)
        .fill(fill)
        .hover(hover)
        .cursor(Cursor::Pointer)
        .pl(if in_conflict {
            8.0
        } else if cramped {
            5.0
        } else {
            7.0
        })
        .pr(if cramped {
            3.0
        } else if one_row {
            5.0
        } else {
            6.0
        })
        .py(if in_conflict {
            0.0
        } else if one_row || height < 40.0 {
            2.0
        } else {
            4.0
        })
        .gap(1.0);
    // The whole title and time under the pointer, whatever the card had
    // room for, and how you answered in words: not told by colour alone.
    if !streamer {
        let said = if whole.is_empty() { answer_said(e).to_string() } else { format!("{whole} · {}", answer_said(e)) };
        card = card.help(e.subject.clone()).help_row(said);
    }
    // The time now, where it falls in this card: the day's line carried
    // across it, over its ground and under its words.
    if let Some((from, to)) = e.start.zip(e.end).filter(|_| !in_conflict && !active).map(|(from, to)| (from.naive_local(), to.naive_local()))
        && from <= now
        && now < to
    {
        let y = (now - from).num_seconds() as f32 / 3600.0 * s.hour_h() - 1.5;
        card = card.child(el().key(format!("{key}-now")).pin(Some(0.0), Some(y), Some(0.0), None).h(2.0).fill(t.accent).inert());
    }
    if hollow {
        // A hairline (one you declined is dashed), brighter under the
        // pointer: filled there, it would read as accepted.
        let line = t.text.alpha(if past {
            0.12
        } else if declined {
            0.2
        } else {
            0.24
        });
        let frame = |ink: Color| {
            let frame = el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).radius(5.0).border(1.0, ink).inert();
            if declined { frame.border_dash(3.0, 3.0) } else { frame }
        };
        card = card.child(frame(line).key(format!("{key}-outline"))).child(frame(t.text.alpha(0.6)).group_opacity(0.0, 1.0));
    } else if !in_conflict {
        if let Some(outline) = tint.outline {
            card = card.border(1.0, hue.alpha(outline));
        }
        // The calendar's colour down the card's leading edge (what has
        // ended a step back).
        let edge = if past && !e.cancelled { t.tertiary.alpha(0.5) } else { hue.alpha(tint.bar) };
        card = card.child(el().key(format!("{key}-edge")).pin(Some(0.0), Some(0.0), None, Some(0.0)).w(3.0).fill(edge).inert());
    }
    // Beside another meeting at its time: the conflict's own colour along
    // the top of each.
    if shares_time && !in_conflict {
        card = card.child(el().key(format!("{key}-clash")).pin(Some(0.0), Some(0.0), Some(0.0), None).h(2.0).fill(t.warning).inert());
    }
    // A hairline between a conflict's rows: two meetings, not one long name.
    if in_conflict && nth > 0 {
        card = card.child(el().pin(Some(0.0), Some(0.0), Some(0.0), None).h(1.0).fill(t.border_strong).inert());
    }
    card = card.child(title);
    if one_row || in_conflict {
        card = card.justify_center();
    } else if unanswered {
        card = card.child(col().key(format!("{key}-mark")).pin(None, Some(5.0), Some(5.0), None).inert().child(answer_mark(e, past, t)));
    }
    if shows_time {
        // The organizer's picture only where a card has room to spare (an
        // hour, a column to itself in a day or two's view): in a week the
        // width is the meeting's name's. A shared calendar's own events
        // (the department's PTO) are organized by the calendar itself: its
        // picture says nothing.
        let shows_face = !cramped && height >= 56.0 && width >= 220.0 && !e.organizer.is_empty() && e.calendar.as_deref() != Some(e.organizer.as_str());
        let avatar = shows_face.then(|| {
            let m = s.m.read();
            let id = m.calendar.organizer_ids.get(&e.organizer);
            let picture = id.and_then(|id| m.media.picture(&Pic::Avatar(id.clone())));
            avatar::person(&e.organizer, id.map_or(e.organizer.as_str(), String::as_str), picture.as_ref(), 16.0)
        });
        let detail_font = ts(12.0, 400.0).lh(if height < 44.0 || side || join_under { 15.0 } else { 16.0 });
        let line = time_line.map(|line| text(line).key(format!("{key}-time")).font(detail_font).color(detail_ink).truncate().shrink().min_w(0.0));
        card = card.child(row().w_full().gap(4.0).items_center().children(join_beside).children(line).child(el().grow(1.0)).children(avatar));
        card = card.children(join_below.map(|join| row().child(join)));
    }
    if shows_place {
        card = card.child(t.name(&place).key(format!("{key}-place")).font(ts(12.0, 400.0).lh(16.0)).color(detail_ink).truncate().shrink().min_w(0.0));
    }
    // Where the card sits in the columns' row: its lane's box, the card
    // inset in it so neighbours never touch (3 clear of its day's edges).
    let (left, top) = (layout.left(day_col as i64) + lane as f32 * width, top + 1.5);
    let height = (height - 3.0).max(20.0);
    let ev = e.clone();
    card = card
        .on_drag(move |s: &mut Teams, d: &mut Drag, tx: &mut Tx| s.drag_on_event(&ev, ours.then_some((left + 3.0, top)), layout, d, tx.mods().alt))
        .on_press({
            let (ev, key) = (e.clone(), key.clone());
            move |s: &mut Teams| s.event_pressed(&ev, &key)
        })
        .on_double_press({
            let ev = e.clone();
            move |s: &mut Teams| s.open_event(ev.clone())
        });
    if ours {
        let ev = e.clone();
        card = card.on_secondary_press(move |s: &mut Teams, p: PointerPress, _| s.open_event_menu(ev.clone(), (p.x, p.y)));
        // Grips along the top and bottom edges: a press on one stretches
        // the event, the bottom one a bar while the card is hovered.
        for top_edge in [true, false] {
            let ev = e.clone();
            let grip_top = if top_edge { top } else { top + height - 7.0 };
            let mut grip = row()
                .key(format!("evg-{}-{}", if top_edge { "t" } else { "b" }, e.id))
                .pin(Some(0.0), if top_edge { Some(0.0) } else { None }, Some(0.0), if top_edge { None } else { Some(0.0) })
                .h(7.0)
                .justify_center()
                .items_center()
                .cursor(Cursor::ResizeRow)
                .on_drag(move |s: &mut Teams, d: &mut Drag, tx: &mut Tx| s.stretch_event(&ev, day_col, top_edge, grip_top, d, tx.mods().alt));
            if !top_edge {
                grip = grip.child(el().size(18.0, 3.0).radius(1.5).fill(t.secondary.alpha(0.7)).group_opacity(0.0, 1.0));
            }
            card = card.child(grip);
        }
    }
    // Include the focus ring in the lane box, without moving the card.
    let ring = if !picked { 0.0 } else if lanes > 1 { 2.0 } else { 3.0 };
    let mut lane_box = row().pin(Some(left - ring), Some(top), None, None).size(width + ring * 2.0, height).px(3.0 + ring).child(card);
    // The one the keyboard is on, or whose sheet is open: a ring in the
    // accent, a point clear of the card, on a band of the canvas so that
    // where it crosses the now line the two don't read as one shape.
    if picked {
        lane_box = lane_box
            .child(el().pin(Some(0.0), Some(-5.0), Some(0.0), Some(-5.0)).radius(10.0).border(2.0, t.canvas).inert())
            .child(el().key(format!("{key}-ring")).pin(Some(2.0), Some(-3.0), Some(2.0), Some(-3.0)).radius(8.0).border(2.0, t.accent).inert());
    }
    lane_box
}

/// An all-day bar: the subject in its calendar's colour (as the timed
/// cards have it), and a mark at an edge where it runs on past the days
/// shown.
pub fn all_day_chip(s: &Teams, e: &EventVm, before: bool, after: bool, key: &str, t: &Look) -> El {
    let hue = hue(e, t);
    let tint = CardTint::all_day(e);
    let mut chip = row()
        .key(key)
        .w_full()
        .h_full()
        .pl(if before { 4.0 } else { 8.0 })
        .pr(4.0)
        .gap(4.0)
        .items_center()
        .radius(4.0)
        .clip_rounded(4.0)
        .fill(hue.alpha(tint.fill))
        .hover(hover_over(hue, tint.fill, tint.hover))
        .cursor(Cursor::Pointer);
    if before {
        chip = chip.child(text("‹").font(ts(11.0, 400.0)).color(t.tertiary));
    } else {
        chip = chip.child(el().key(format!("{key}-edge")).pin(Some(0.0), Some(0.0), None, Some(0.0)).w(3.0).fill(hue.alpha(tint.bar)).inert());
    }
    chip = chip.child(title_text(e, ts(11.0, 400.0), t).truncate().shrink().min_w(0.0)).child(el().grow(1.0));
    if after {
        chip = chip.child(text("›").font(ts(11.0, 400.0)).color(t.tertiary));
    }
    pressable(s, chip, e, key, t)
}

/// A row in a month's day, as Google's month reads (and the GPUI app's):
/// an all-day event a bar in its calendar's colour, joined across the days
/// it runs over (its name on its first day, or the week's); a timed one a
/// mark, its name, then its start in quieter text at the row's end where
/// the name leaves the room. The mark is how you answered, as the grid's
/// cards say it: its calendar's dot once accepted (or yours), a ring while
/// an answer is owed, a question for tentative, a barred circle for
/// declined. What has ended stands back; the whole name, time and answer
/// are under the pointer. `dow` is the day's place in its week and
/// `width` its cell's.
pub fn month_row(s: &Teams, e: &EventVm, day: chrono::NaiveDate, dow: i64, width: f32, t: &Look) -> El {
    let key = format!("evm-{}-{day}", e.id);
    let hue = hue(e, t);
    let name = shown_subject(e);
    let answer = e.response.as_deref();
    let declined = !e.cancelled && answer == Some("Declined");
    let past = e.end.is_some_and(|end| end.naive_local() < s.ui.cal.now);
    // One line a meeting, its start at the row's end: left out only where
    // the name would be left under eight letters' room and doesn't fit
    // beside it (its time is then under the pointer), and where the name
    // is whole without its start but cut beside it. Widths by the letters,
    // at the row's sizes; a width not yet known fits anything.
    let start = e.start.filter(|_| !e.all_day).map(|s| s.format(teams_core::clock::compact()).to_string()).filter(|time| {
        let (room, name_px, time_px) = (width - 23.0, line_px(name) * 0.89, line_px(time) * 0.82 + 4.0);
        width <= 0.0 || name_px + time_px <= room || (room - time_px >= 46.0 && name_px > room - 3.0)
    });
    let fill = if e.all_day { 0.18 } else { 0.0 };
    let mut chip = row().key(key.clone()).self_stretch().gap(3.0).items_center().px(1.0).fill(hue.alpha(fill)).hover(hover_over(hue, fill, 0.26)).cursor(Cursor::Pointer);
    if !e.all_day {
        let mark = match answer {
            // (Called off: nothing to answer.)
            _ if e.cancelled => el(),
            Some("Accepted") | Some("Organizer") => el().size(6.0, 6.0).radius(3.0).fill(hue),
            Some("TentativelyAccepted") => icon(&icons::CIRCLE_HELP, 10.0).color(t.text),
            Some("Declined") => icon(&icons::BAN, 10.0).color(t.tertiary),
            _ => el().size(7.0, 7.0).radius(3.5).border(1.0, t.text),
        };
        chip = chip.child(col().key(format!("{key}-mark")).w(9.0).items_center().child(mark));
    }
    // An all-day event that runs over days is one bar across their cells:
    // its ends square, out to the cell's own edge, where it goes on.
    let (first_day, last_day) = if e.all_day { cal::all_day_span(e) } else { (day, day) };
    let (from_before, runs_on) = (first_day < day && dow > 0, last_day > day && dow < 6);
    let ink = if e.cancelled || declined { t.tertiary } else { t.text };
    let words = if from_before {
        text("\u{a0}").font(ts(11.5, 400.0))
    } else {
        let words = t.name(name).font(ts(11.5, 400.0)).color(ink);
        if e.cancelled { words.strike(0, t.shown(name).len(), None) } else { words }
    };
    chip = chip.child(words.truncate().grow(1.0).shrink().min_w(0.0));
    if let Some(time) = start {
        chip = chip.child(text(time).key(format!("{key}-start")).font(ts(10.0, 400.0)).color(t.tertiary));
    }
    let (near, far) = (if from_before { 0.0 } else { 2.0 }, if runs_on { 0.0 } else { 2.0 });
    chip = chip.corners([near, far, far, near]);
    if from_before {
        chip = chip.ml(-3.0);
    }
    if runs_on {
        chip = chip.mr(-3.0);
    }
    if past {
        chip = chip.opacity(0.55);
    }
    if !t.streamer {
        let detail = match (e.start, e.end) {
            (Some(from), Some(to)) if !e.all_day => format!("{} – {} · {}", from.format(teams_core::clock::compact()), to.format(teams_core::clock::time()), answer_said(e)),
            _ => String::new(),
        };
        chip = chip.help(name.to_string());
        if !detail.is_empty() {
            chip = chip.help_row(detail);
        }
    }
    pressable(s, chip, e, &key, t)
}

/// `chip` (keyed `key`) opening `e`'s sheet on a press.
fn pressable(s: &Teams, chip: El, e: &EventVm, key: &str, t: &Look) -> El {
    let (ev, ev2, k, k2) = (e.clone(), e.clone(), key.to_owned(), key.to_owned());
    let chip = if s.ui.cal.focus.as_deref() == Some(e.id.as_str()) {
        chip.outline(2.0, -2.0, t.accent)
    } else {
        chip
    };
    let chip = chip.role("button").label(t.shown(shown_subject(e)).into_owned());
    chip.on_drag(move |s: &mut Teams, d: &mut Drag, _: &mut Tx| {
        if d.phase == Phase::Down {
            // A press of its own: whatever a gesture before it let go of
            // is no part of it.
            s.ui.cal.just_dragged = false;
            let [x, y] = d.window_point();
            s.ui.cal.press = Some(Press { key: k.clone(), x, y });
        }
    })
    .on_press(move |s: &mut Teams| s.event_pressed(&ev, &k2))
    .on_double_press(move |s: &mut Teams| s.open_event(ev2.clone()))
}

impl Teams {
    /// A gesture on an event's card: the press is noted for its flyout;
    /// one of the user's own (`grab`: the card's corner in the columns'
    /// row) is picked up to carry, and moves once
    /// the pointer has, to the day and quarter hour under it (five
    /// minutes with Alt held, `fine`).
    fn drag_on_event(&mut self, e: &EventVm, grab: Option<(f32, f32)>, layout: Columns, d: &mut Drag, fine: bool) {
        let step = if fine { cal::DRAG_STEP_FINE } else { cal::DRAG_STEP };
        match d.phase {
            Phase::Down => {
                // A press of its own: a carry let go off the card before it
                // had no press after it to take its mark.
                self.ui.cal.just_dragged = false;
                let [x, y] = d.window_point();
                self.ui.cal.press = Some(Press { key: format!("evb-{}", e.id), x, y });
                self.ui.cal.grab = None;
                if let Some((left, top)) = grab
                    && d.clicks == 1
                {
                    self.ui.cal.grab = Some((left + d.x, top + d.y));
                    self.ui.cal.drag = CalDrag::carry(e, cal::minute_at_h(top + d.y, self.hour_h()));
                }
            }
            Phase::Move => {
                let Some((x, y)) = self.ui.cal.grab else { return };
                // (A click's own tremble is no carry.)
                let picked_up = self.ui.cal.drag.as_ref().is_some_and(|drag| drag.in_flight().is_some());
                if !picked_up && d.dx.abs().max(d.dy.abs()) < CARRY_SLOP {
                    return;
                }
                let (start, _) = self.ui.cal.range();
                let Some(col) = layout.at(x + d.dx) else { return };
                let hour_h = self.hour_h();
                if let Some(drag) = self.ui.cal.drag.as_mut() {
                    drag.follow_by(start, col, cal::minute_at_step(y + d.dy, hour_h, step), step);
                }
            }
            Phase::Up => {
                self.ui.cal.grab = None;
                let Some(drag) = self.ui.cal.drag.take() else { return };
                if d.cancelled() {
                    return;
                }
                if let Released::Moved { event_id, start, end } = drag.release() {
                    self.ui.cal.just_dragged = true;
                    self.move_event(event_id, start, end, "Moving an event");
                }
            }
        }
    }

    /// A gesture on an edge of one of the user's own events (the top one
    /// when `top`), its grip `grip_top` points down the columns' row: the
    /// edge follows the pointer by quarter hours (fives with Alt held,
    /// `fine`).
    fn stretch_event(&mut self, e: &EventVm, col: usize, top: bool, grip_top: f32, d: &mut Drag, fine: bool) {
        let step = if fine { cal::DRAG_STEP_FINE } else { cal::DRAG_STEP };
        match d.phase {
            Phase::Down => {
                d.data = grip_top + d.y;
                self.ui.cal.drag = CalDrag::resize(e, col, top);
            }
            Phase::Move => {
                let (start, _) = self.ui.cal.range();
                let hour_h = self.hour_h();
                if let Some(drag) = self.ui.cal.drag.as_mut() {
                    drag.follow_by(start, col, cal::minute_at_step(d.data + d.dy, hour_h, step), step);
                }
            }
            Phase::Up => {
                let Some(drag) = self.ui.cal.drag.take() else { return };
                if d.cancelled() {
                    return;
                }
                // No press follows a grip's release (the grip has no press
                // of its own), so nothing is marked for one.
                if let Released::Moved { event_id, start, end } = drag.release() {
                    self.move_event(event_id, start, end, "Changing an event's time");
                }
            }
        }
    }

    /// A press on event `e`'s card or row (keyed `key`): its sheet opens,
    /// as Enter on it and a press in the agenda do (one surface for a
    /// meeting's details), its details asked for. The release that ended a
    /// carry on the card is no press (each gesture's Down clears the mark
    /// first, so it never outlives its own press).
    pub fn event_pressed(&mut self, e: &EventVm, key: &str) {
        if std::mem::take(&mut self.ui.cal.just_dragged) {
            return;
        }
        let at = self.ui.cal.press.as_ref().filter(|p| p.key == key).map(|p| (p.x, p.y));
        self.open_event_at(e.clone(), at);
    }
}
