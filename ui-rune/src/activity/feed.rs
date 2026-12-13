//! The feed of all activity, as the GPUI app draws it (`render_activity`,
//! `render_activity_row` and `render_activity_run` in
//! `src/ui/app/activity.rs`): one list down the middle of the view, a
//! heading over each stretch of days, a row for each thing that happened
//! (who did what and when, over where and the words it is about), and a
//! run of one person's reactions folded into one row until it is opened.
//! What a row is reads at a glance from the badge on its picture: a
//! mention's @, a reply's arrow, a notice's calendar.

use std::borrow::Cow;
use std::rc::Rc;

use rune::{El, GrowthSpec, ScrollSpec, Span, TextStyle, col, el, icon, memo, row, text};
use rune_kit::ListRow;
use teams_model::activity::{ActivityKind, ActivityVm};
use teams_model::reactions::reaction_key;
use teams_model::vm::rel_time;

use crate::avatar::{self, Face};
use crate::icons;
use crate::look::{self, Look};
use crate::media::Pic;
use crate::state::{Pane, Teams};

/// The widest the feed is drawn, down the middle of its view (the view
/// sets the column: `view.rs`).
pub const FEED_MAX_W: f32 = 760.0;
/// A feed row's height, unless its words get a second line (what was said
/// to you, too long for one).
pub const ROW_H: f32 = 52.0;
/// The column every row's picture sits in.
const AVATAR_W: f32 = 36.0;
/// A reaction's picture in a row's first line.
const FACE: f32 = 14.0;

/// The kit's type: who and what they did in `ui` (firm while unread), the
/// words under them in `text_small`, the time in `text_xsmall`.
const LINE: TextStyle = look::LABEL;
const LINE_UNREAD: TextStyle = look::LABEL_STRONG;
const WORDS: TextStyle = look::NOTE;
const TIME: TextStyle = look::XSMALL;

/// What the feed lists: a heading over each stretch of days, then the rows
/// (by their index in the feed) under it, a run of one person's reactions
/// folded into one.
#[derive(Clone, Debug, PartialEq)]
pub enum FeedItem {
    Heading(&'static str),
    Row(usize),
    Run(Vec<usize>),
}

/// The feed's rows, newest first, under "Today", "Yesterday" and "Earlier"
/// (a heading only where it has rows), `today` being the local day.
pub fn feed_items(feed: &[ActivityVm], today: chrono::NaiveDate) -> Vec<FeedItem> {
    let yesterday = today.pred_opt().unwrap_or(today);
    let mut items = Vec::with_capacity(feed.len() + 3);
    let mut last = None;
    for (ix, a) in feed.iter().enumerate() {
        let day = chrono::DateTime::from_timestamp_millis(a.when_ms).map(|t| t.with_timezone(&chrono::Local).date_naive());
        let heading = match day {
            Some(d) if d >= today => "Today",
            Some(d) if d == yesterday => "Yesterday",
            _ => "Earlier",
        };
        if last != Some(heading) {
            items.push(FeedItem::Heading(heading));
            last = Some(heading);
        }
        items.push(FeedItem::Row(ix));
    }
    items
}

/// Reactions from one person, one after another, fold into one row until
/// it is opened; `open` holds the id of each opened run's first row.
pub fn fold_reactions(items: Vec<FeedItem>, feed: &[ActivityVm], open: &std::collections::HashSet<String>) -> Vec<FeedItem> {
    let reactor = |ix: usize| feed.get(ix).filter(|a| matches!(a.kind, ActivityKind::Reaction { .. })).map(|a| a.actor_id.clone().unwrap_or_else(|| a.actor.clone()));
    let flush = |run: &mut Vec<usize>, out: &mut Vec<FeedItem>| {
        let rows = std::mem::take(run);
        let opened = rows.first().and_then(|ix| feed.get(*ix)).is_some_and(|a| open.contains(&a.id));
        if rows.len() > 1 && !opened {
            out.push(FeedItem::Run(rows));
        } else {
            out.extend(rows.into_iter().map(FeedItem::Row));
        }
    };
    let mut out = Vec::with_capacity(items.len());
    let mut run: Vec<usize> = Vec::new();
    for item in items {
        let by = match item {
            FeedItem::Row(ix) => reactor(ix),
            _ => None,
        };
        if by.is_none() || run.first().is_some_and(|first| reactor(*first) != by) {
            flush(&mut run, &mut out);
        }
        match (item, by) {
            (FeedItem::Row(ix), Some(_)) => run.push(ix),
            (item, _) => out.push(item),
        }
    }
    flush(&mut run, &mut out);
    out
}

/// A row's time as its day's heading has it: how long ago under Today, the
/// time of day under Yesterday, the date under Earlier.
pub fn feed_time(a: &ActivityVm, today: chrono::NaiveDate) -> Option<String> {
    let when = chrono::DateTime::from_timestamp_millis(a.when_ms)?.with_timezone(&chrono::Local);
    match (today - when.date_naive()).num_days() {
        0 => rel_time(&a.when),
        1 => Some(when.format("%-I:%M %p").to_string()),
        _ => Some(when.format("%b %-d").to_string()),
    }
}

/// A row's words as it draws them, all of them.
struct Line {
    /// What they did, in a word or two.
    verb: String,
    /// What asks something of you (a mention, a reply, an invitation) is
    /// named firmly; a reaction, which asks nothing, stands back.
    asks: bool,
    /// What was said to you: its words have a second line where they need it.
    to_you: bool,
    /// Where it was (or "Meeting"), heading the second line, with its dot.
    lead: String,
    /// The words it is about.
    words: String,
    /// A message that was a picture alone.
    picture: bool,
}

impl Teams {
    /// A feed row's first line in parts: the event in a word or two, and
    /// where it happened (the chat's own name, a 1:1's the person's; none
    /// when the event names it), so every row says where (the GPUI app's
    /// `activity_line`).
    pub fn activity_line(&self, a: &ActivityVm) -> (String, Option<String>) {
        let place = self.activity_place(a);
        match &a.kind {
            ActivityKind::Mention { subtype } if subtype == "channel" || subtype == "team" => (format!("mentioned {place}"), None),
            ActivityKind::Mention { subtype } if subtype == "everyone" => ("mentioned everyone".into(), Some(place)),
            ActivityKind::Mention { .. } => ("mentioned you".into(), Some(place)),
            ActivityKind::Reaction { .. } => ("reacted".into(), Some(place)),
            ActivityKind::Reply => ("replied".into(), Some(place)),
            // A notice from an app (the Calendar's mostly) reads as the
            // rest do: what happened, then the app as its place. Short:
            // the line under it names the meeting.
            ActivityKind::App { app, subtype } => (
                match subtype.as_str() {
                    "privateMeetingCreated" => "invited you",
                    "privateMeetingUpdated" | "delegateMeetingUpdated" => "updated a meeting",
                    "privateMeetingCanceled" => "canceled",
                    _ => "sent a notice",
                }
                .into(),
                Some(app.clone()),
            ),
            ActivityKind::Other(_) => (self.activity_verb(a).0, None),
        }
    }

    /// Where a row happened, as its second line's head says it: a chat
    /// with the person, whose name is on the row, is "Chat with you".
    fn said_place(&self, a: &ActivityVm) -> String {
        let named = a.place(self.m.read().sidebar.title_of(&a.thread_id));
        if named.eq_ignore_ascii_case(&a.actor) { "Chat with you".to_owned() } else { self.activity_place(a) }
    }

    /// Where a row happened, for the head of its words: none on a row with
    /// no words, nor on a notice from the calendar, which says so with its
    /// picture and its verb.
    fn row_place(&self, a: &ActivityVm) -> Option<String> {
        (!a.preview.is_empty() && !matches!(a.kind, ActivityKind::App { .. })).then(|| self.said_place(a))
    }

    fn feed_line(&self, a: &ActivityVm) -> Line {
        let (verb, place) = self.activity_line(a);
        let to_you = matches!(a.kind, ActivityKind::Mention { .. } | ActivityKind::Reply);
        // The words the row is about: what was said, or what a reaction
        // was to (the place, as a heading would have it, where there are
        // none). A cancellation's verb has said "canceled" already.
        let words = match a.preview.strip_prefix("Canceled: ") {
            Some(rest) if verb == "canceled" => rest.to_owned(),
            _ if a.preview.is_empty() => place.map(capitalized).unwrap_or_default(),
            _ => a.preview.clone(),
        };
        // "Mentioned you" has said your name: the words start at what was
        // said to you.
        let me = self.m.read().me.name.clone();
        let words = match (&a.kind, words.strip_prefix(me.as_str()).filter(|_| !me.is_empty())) {
            (ActivityKind::Mention { .. }, Some(rest)) if !rest.trim().is_empty() => rest.trim_start_matches([' ', ',', ':', '/']).to_owned(),
            _ => words,
        };
        // Every second line is where, then what: a notice from the
        // calendar is of a meeting.
        let lead = self.row_place(a).map(|place| format!("{place} · ")).or_else(|| a.meeting.is_some().then(|| "Meeting · ".to_owned())).unwrap_or_default();
        Line { asks: to_you || verb == "invited you", verb, to_you, lead, words, picture: a.preview.eq_ignore_ascii_case("image") }
    }

    /// The person whose picture a row shows: the actor's id, or (a notice
    /// from the calendar names its sender without one) the person of that
    /// name the window knows.
    pub(super) fn feed_actor_id(&self, a: &ActivityVm) -> String {
        a.actor_id.clone().or_else(|| self.m.read().sidebar.names.iter().find(|(_, name)| **name == a.actor).map(|(id, _)| id.clone())).unwrap_or_default()
    }

    /// The feed as it lists now: its rows under their days' headings, the
    /// runs folded that haven't been opened.
    pub fn feed_list(&self) -> Vec<FeedItem> {
        let m = self.m.read();
        fold_reactions(feed_items(&m.activity.rows, today()), &m.activity.rows, &self.ui.activity.runs_open)
    }
}

/// The local day the feed's headings go by.
fn today() -> chrono::NaiveDate {
    chrono::Local::now().date_naive()
}

/// `place` with its first letter capital, as a heading would be.
fn capitalized(place: String) -> String {
    let mut chars = place.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// A line across the view's middle, for a list with nothing in it.
fn empty(key: &str, line: &str, t: &Look) -> El {
    col().key(key).w_full().grow(1.0).min_h(0.0).center().px(24.0).child(text(line).font(look::NOTE).color(t.tertiary).wrap())
}

/// The feed: a row per activity (or run of reactions), newest first, under
/// its day's heading.
pub fn feed(s: &Teams, t: &Look) -> El {
    if s.m.read().activity.rows.is_empty() {
        let line = if !s.svc.online() {
            "The activity feed isn't cached: this window is offline, showing teams-client's cache."
        } else if s.m.read().activity.fetch != crate::sync::Fetch::Idle {
            "Loading activity…"
        } else {
            "Nothing here yet: mentions, reactions and replies to you will show up here."
        };
        return empty("activity", line, t);
    }
    let items = Rc::new(s.feed_list());
    let (keyed, built, seen) = (items.clone(), items.clone(), items.clone());
    let list = col()
        .key("activity-rows")
        .w_full()
        .py(6.0)
        .growth(GrowthSpec::default())
        .virtual_rows(items.len(), ROW_H, move |s: &Teams, i| Cow::Owned(item_key(s, keyed.get(i))), move |s: &Teams, i| item_row(s, built.get(i)))
        .virtual_rows_version((s.m.read().activity.rev, s.ui.activity.runs_open.len(), today()))
        .on_visible_rows(move |s: &mut Teams, rows| {
            let shown = seen.get(rows.start.saturating_sub(4)..(rows.end + 4).min(seen.len())).unwrap_or_default();
            s.on_feed_items(shown)
        });
    let scroller = col().key("activity").role("list").label("Activity").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(list);
    let surface = crate::scrollbar::Surface::Activity;
    let scroller = crate::scrollbar::framed(s, surface, col().w_full().grow(1.0).min_h(0.0), crate::autoscroll::on_middle(s, surface, scroller));
    col().key("activity-view").w_full().grow(1.0).min_h(0.0).child(scroller)
}

fn item_key(s: &Teams, item: Option<&FeedItem>) -> String {
    let id = |ix: &usize| s.m.read().activity.rows.get(*ix).map(|a| a.id.clone()).unwrap_or_default();
    match item {
        Some(FeedItem::Heading(label)) => format!("feed-day-{}", label.to_lowercase()),
        Some(FeedItem::Row(ix)) => format!("activity-{}", id(ix)),
        Some(FeedItem::Run(rows)) => format!("activity-run-{}", rows.first().map(id).unwrap_or_default()),
        // Past the end: the count and the items come from the same state.
        None => "feed-gone".to_owned(),
    }
}

fn item_row(s: &Teams, item: Option<&FeedItem>) -> El {
    let key = item_key(s, item);
    let t = Look::current();
    match item {
        Some(FeedItem::Heading(label)) => row().key(key).w_full().h(34.0).px(20.0).pt(10.0).items_center().child(text(*label).font(look::XSMALL_MEDIUM).color(t.tertiary)),
        Some(FeedItem::Row(ix)) => activity_row(s, *ix, key, &t),
        Some(FeedItem::Run(rows)) => run_row(s, rows, key, &t),
        None => col().key(key).h(ROW_H),
    }
}

/// The 8 pt unread dot in the row's gutter, level with its first line, or
/// its room.
fn dot(lit: bool, t: &Look) -> El {
    let d = col().key(if lit { "activity-unread-dot" } else { "activity-read" }).size(8.0, 8.0).radius(4.0).mt(14.0).shrink_by(0.0);
    if lit { d.fill(t.accent) } else { d }
}

/// What a row is, at a glance: a small badge on the picture's corner. A
/// mention asks something of you, so it alone is in the accent; the rest
/// on a quiet disc. A reaction asks nothing: its face is in its line.
fn badge(a: &ActivityVm, t: &Look) -> Option<El> {
    let quiet = t.canvas.mix(t.text, 0.22);
    let (glyph, fill, ink) = match &a.kind {
        ActivityKind::Mention { .. } => (&icons::AT_SIGN, t.accent, t.on_accent),
        ActivityKind::Reply => (&icons::REPLY, quiet, t.text),
        ActivityKind::App { .. } => (&icons::CALENDAR, quiet, t.text),
        ActivityKind::Reaction { .. } | ActivityKind::Other(_) => return None,
    };
    Some(el().key("activity-badge").size(22.0, 22.0).radius(11.0).fill(fill).border(2.0, t.canvas).center().pin(None, None, Some(-3.0), Some(-3.0)).child(icon(glyph, 12.0).color(ink)))
}

/// A row's shell: the plate lit under the pointer and pressed with
/// `press`, the dot in its gutter, the picture's column and the words
/// beside it, the face beside the row's first line whatever lines follow.
fn shell(key: String, said: String, unread: bool, picture: El, words: El, t: &Look, press: impl Fn(&mut Teams, &mut rune::Tx) + 'static) -> El {
    // Keep the unread dot and picture in the title. The leading slot
    // would centre them against the full height of a wrapped preview.
    let content = row().w_full().gap(10.0).items_start()
        .child(dot(unread, t))
        .child(el().w(AVATAR_W).h(AVATAR_W).shrink_by(0.0).child(picture))
        .child(words);
    let plate = ListRow::new(said)
        .key("activity-press")
        .title_with(move |_, _| content)
        .on_press(press)
        .build(&t.kit);
    col().key(key).w_full().min_h(ROW_H).px(8.0).py(2.0).child(plate)
}

/// A row's first line: who (firm and bright while unread), what they did,
/// a reaction's faces, and when at the row's trailing edge, one column of
/// times down the list.
fn first_line(actor: El, verb: El, faces: Vec<El>, time: Option<String>, unread: bool, t: &Look) -> El {
    row()
        .gap(4.0)
        .items_center()
        .min_w(0.0)
        .child(actor.shrink_by(0.0))
        .child(verb.truncate().shrink().min_w(0.0))
        .children(faces)
        .child(el().grow(1.0).min_w(4.0))
        .children(time.map(|time| text(time).key("activity-time").font(TIME).color(if unread { t.secondary } else { t.tertiary }).shrink_by(0.0)))
}

/// One feed row: who did what and when, over where and the words.
fn activity_row(s: &Teams, ix: usize, key: String, t: &Look) -> El {
    let m = s.m.read();
    let Some(a) = m.activity.rows.get(ix) else { return col().key(key).h(ROW_H) };
    let actor_id = s.feed_actor_id(a);
    let picture = m.media.picture(&Pic::Avatar(actor_id.clone()));
    let line = s.feed_line(a);
    // A reaction is drawn in Teams' own art, the picture its message's
    // chip shows, so whether that art has come is part of the row.
    let reaction = match &a.kind {
        ActivityKind::Reaction { key } => Some(reaction_key(key)),
        _ => None,
    };
    let art = reaction.as_deref().is_some_and(|k| m.media.picture(&crate::reactions::reaction_pic(k)).is_some());
    let time = feed_time(a, today());
    let known = s.known_names(Pane::Main);
    let unread = !a.read;
    let version = ((&a.id, a.read, &a.actor, &a.preview), (&line.verb, &line.lead, &line.words), (&reaction, art, m.emoji.rev), &time, (picture.is_some(), &actor_id), (t.rev, known.len()));
    memo(key.clone(), version, || {
        let face = reaction.as_deref().map(|k| crate::reactions::chips::face(k, FACE, &m.emoji, &m.media));
        let actor = t.name(&a.actor).font(if unread { LINE_UNREAD } else { LINE }).color(if line.asks || unread { t.text } else { t.secondary });
        // Bold is unread, as a chat's row is; what asks something of you
        // is in the text's colour, read or not, and has its badge.
        let verb = text(&line.verb).font(if unread { LINE_UNREAD } else { LINE }).color(if line.asks { t.text } else if reaction.is_some() { t.tertiary } else { t.secondary });
        let first = first_line(actor, verb, face.into_iter().collect(), time.clone(), unread, t);
        // Where it was heads the words, quietly, and runs on into them;
        // words said to you have a second line where the two need one. A
        // message that was a picture alone comes as the bare word
        // "image": said as what it was, with its glyph.
        // ListRow's custom title is decorative to assistive technology,
        // so include the same scrubbed preview in its accessible name.
        let preview = if line.picture { "A picture".to_owned() } else { format!("{}{}", line.lead, t.scrubbed(&known, &line.words)) };
        let said = format!("{}{} {}. {preview}", if unread { "Unread. " } else { "" }, t.shown(&a.actor), line.verb);
        let second = if line.picture {
            row().key("activity-words").gap(6.0).items_center().child(icon(&icons::IMAGE, 13.0).color(t.secondary)).child(text(preview).font(WORDS).color(t.secondary))
        } else {
            let whole = text(preview).key("activity-words").font(WORDS).color(if line.asks { t.text } else { t.secondary });
            // (Where it was is a step under what was said.)
            let whole = if line.lead.is_empty() { whole } else { whole.spans(vec![Span::new(0, line.lead.len()).color(t.tertiary)]) };
            if line.to_you { whole.max_lines(2) } else { whole.truncate() }
        };
        // Whoever did it, in every row: a meeting's notice from nobody the
        // window knows is the meeting's own disc.
        let face = if a.meeting.is_some() && actor_id.is_empty() { Face::Meeting.el(AVATAR_W) } else { avatar::person(&a.actor, &actor_id, picture.as_ref(), AVATAR_W) };
        let picture = el().size(AVATAR_W, AVATAR_W).child(face).children(badge(a, t));
        let words = col().grow(1.0).min_w(0.0).gap(1.0).child(first).child(second);
        let id = a.id.clone();
        shell(key.clone(), said, unread, picture, words, t, move |s: &mut Teams, tx| s.open_activity(&id, tx))
    })
}

/// A run of one person's reactions as one row, in a row's own shape: who
/// reacted how many times, with the faces given, and when; then where the
/// latest was and its message. A press opens it into its rows.
fn run_row(s: &Teams, rows: &[usize], key: String, t: &Look) -> El {
    let m = s.m.read();
    let acts: Vec<&ActivityVm> = rows.iter().filter_map(|ix| m.activity.rows.get(*ix)).collect();
    let Some(first) = acts.first().copied() else { return col().key(key).h(ROW_H) };
    let unread = acts.iter().any(|a| !a.read);
    // The faces given, each once, newest first.
    let mut keys: Vec<String> = Vec::new();
    for a in &acts {
        if let ActivityKind::Reaction { key } = &a.kind {
            let key = reaction_key(key);
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
    }
    let actor_id = s.feed_actor_id(first);
    let picture = m.media.picture(&Pic::Avatar(actor_id.clone()));
    let faces = keys.iter().take(3).map(|k| crate::reactions::chips::face(k, FACE, &m.emoji, &m.media)).collect();
    let actor = t.name(&first.actor).font(if unread { LINE_UNREAD } else { LINE }).color(if unread { t.text } else { t.secondary });
    let verb = text(format!("reacted ×{}", acts.len())).font(if unread { LINE_UNREAD } else { LINE }).color(t.tertiary);
    let line = first_line(actor, verb, faces, feed_time(first, today()), unread, t);
    // Where the latest of them was, then its message's words.
    let lead = format!("{} · ", s.said_place(first));
    let latest = if first.preview.eq_ignore_ascii_case("image") { "A picture".to_owned() } else { t.scrubbed(&s.known_names(Pane::Main), &first.preview).into_owned() };
    let second = text(format!("{lead}{latest}")).key("activity-words").font(WORDS).color(t.secondary).spans(vec![Span::new(0, lead.len()).color(t.tertiary)]).truncate();
    let words = col().grow(1.0).min_w(0.0).gap(1.0).child(line).child(second);
    let picture = el().size(AVATAR_W, AVATAR_W).child(avatar::person(&first.actor, &actor_id, picture.as_ref(), AVATAR_W));
    let run = first.id.clone();
    let said = format!("{}{} reacted {} times. {lead}{latest}", if unread { "Unread. " } else { "" }, t.shown(&first.actor), acts.len());
    shell(key, said, unread, picture, words, t, move |s: &mut Teams, tx| {
        // The hand's change: the rows are there at once.
        tx.instant();
        s.ui.activity.runs_open.insert(run.clone());
    })
}

impl Teams {
    /// The feed shows `items`: their actors' faces are wanted, and the
    /// reactions' art.
    fn on_feed_items(&mut self, items: &[FeedItem]) -> bool {
        let pics: Vec<Pic> = {
            let m = self.m.read();
            let near: Vec<&ActivityVm> = items
                .iter()
                .flat_map(|item| match item {
                    FeedItem::Row(ix) => std::slice::from_ref(ix),
                    FeedItem::Run(rows) => rows.as_slice(),
                    FeedItem::Heading(_) => &[],
                })
                .filter_map(|ix| m.activity.rows.get(*ix))
                .collect();
            let faces = near.iter().map(|a| self.feed_actor_id(a)).filter(|id| !id.is_empty()).map(Pic::Avatar);
            let reactions = near.iter().filter_map(|a| match &a.kind {
                ActivityKind::Reaction { key } => Some(crate::reactions::reaction_pic(&reaction_key(key))),
                _ => None,
            });
            faces.chain(reactions).collect()
        };
        self.show_activity_faces(pics);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use teams_core::api::models::Message;
    use teams_model::activity::build_activity_list;

    fn feed_message(id: &str, activity: serde_json::Value) -> Message {
        Message { id: id.into(), properties: Some(serde_json::json!({ "activity": activity })), ..Message::default() }
    }

    /// Noon of the local day `ago` days back, so the test is the same at
    /// any hour.
    fn noon(ago: i64) -> chrono::DateTime<chrono::Local> {
        let when = chrono::Local::now() - chrono::Duration::days(ago);
        when.date_naive().and_hms_opt(12, 0, 0).and_then(|n| n.and_local_timezone(chrono::Local).single()).unwrap_or(when)
    }

    fn at(ago: i64, kind: &str, who: &str) -> Message {
        let when = noon(ago) + chrono::Duration::seconds(who.len() as i64);
        feed_message(
            &when.timestamp_millis().to_string(),
            serde_json::json!({
                "activityType": kind, "activitySubtype": "like", "activityTimestamp": when.to_rfc3339(),
                "sourceThreadId": "19:a@thread.v2", "sourceMessageId": "1", "sourceUserId": format!("8:orgid:{who}"), "sourceUserImDisplayName": who
            }),
        )
    }

    #[test]
    fn feed_rows_are_grouped_under_today_yesterday_and_earlier() {
        let rows = build_activity_list(vec![at(9, "reply", "k"), at(0, "reply", "k"), at(1, "reply", "k"), at(3, "reply", "k")]);
        assert_eq!(
            feed_items(&rows, today()),
            vec![FeedItem::Heading("Today"), FeedItem::Row(0), FeedItem::Heading("Yesterday"), FeedItem::Row(1), FeedItem::Heading("Earlier"), FeedItem::Row(2), FeedItem::Row(3)]
        );
        assert_eq!(feed_time(&rows[1], today()).as_deref(), Some("12:00 PM"));
        assert_eq!(feed_time(&rows[3], today()), Some(noon(9).format("%b %-d").to_string()));
    }

    #[test]
    fn one_person_s_reactions_in_a_row_fold_until_opened() {
        // Newest first: two of Tessa's reactions, a reply, then one each
        // of Tessa's and Lee's.
        let mut feed = vec![at(1, "reaction", "kay"), at(1, "reaction", "kay"), at(1, "reply", "kay"), at(1, "reaction", "kay"), at(1, "reaction", "lee")];
        for (n, m) in feed.iter_mut().enumerate() {
            let when = noon(1) - chrono::Duration::minutes(n as i64);
            m.id = when.timestamp_millis().to_string();
            if let Some(a) = m.properties.as_mut().and_then(|p| p.get_mut("activity")) {
                a["activityTimestamp"] = serde_json::Value::from(when.to_rfc3339());
            }
        }
        let rows = build_activity_list(feed);
        let items = feed_items(&rows, today());
        let mut open = std::collections::HashSet::new();
        assert_eq!(
            fold_reactions(items.clone(), &rows, &open),
            vec![FeedItem::Heading("Yesterday"), FeedItem::Run(vec![0, 1]), FeedItem::Row(2), FeedItem::Row(3), FeedItem::Row(4)],
            "a run is one person's, two or more, with nothing between"
        );
        open.insert(rows[0].id.clone());
        assert_eq!(fold_reactions(items.clone(), &rows, &open), items, "opened, it is its rows");
    }
}
