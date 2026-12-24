//! A message row as the GPUI app draws one (`render_message_item_inner`,
//! `render_message`): a day's divider over its first message, the "New
//! messages" line over the first unread one from someone else, then the
//! message in a column at most 720 pt wide. Someone else's: their avatar,
//! name and time, then the message. Consecutive messages share that
//! header. Right-aligned bubbles show the time at the end of a run. Calls
//! and membership changes are a quiet line each. A secondary press on a
//! message's bubble opens its menu; a press on someone's avatar, their
//! card. The pointer on a message's content brings its hover bar
//! (`reactions::toolbar`); its reactions are chips under it
//! (`reactions::chips`), its link previews cards in its bubble
//! (`link_cards`), as are its shared text files and workbooks
//! (`viewers::card`).

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use chrono::Datelike;
use rune::{Color, El, TextStyle, col, el, icon, memo, row, text};
use anomaly_rune_ui::{Button, ButtonSize, ButtonTone};
use teams_core::api::models::Emoticon;
use teams_model::MessageVm;

use super::body::{self, image_only};
use super::parts::{self, NAME, TIME};
use super::receipts::{self, ReceiptIndex};
use crate::composer::MAX_W;
use crate::composer::suggested::reactions as suggested_reactions;
use crate::look::Look;
use crate::media::{Media, Pic, message_animations, message_pictures};
use crate::reactions::{Bar, chips, toolbar};
use crate::state::{Model, OpenConv, Pane, Teams};

/// The widest a bubble is drawn, and the width of a table or code block.
const BUBBLE_W: f32 = 560.0;
/// The time beside a name: its line as much taller than its text as
/// lines up its baseline with the name's.
const TIME_BY_NAME: TextStyle = TIME.lh(15.5);
/// How faint a message's words are while it is on its way with no receipt
/// to say so (the GPUI app's 0.55).
const FAINT: f32 = 0.55;
/// The room between a message's words and what is under them (the GPUI
/// app's `UNDER_WORDS`).
const UNDER_WORDS: f32 = 3.0;
/// The room between a bubble (or a message's words) and the reactions
/// under it, past its column's gap: under it, at its edge, never over its
/// foot (the GPUI app's `UNDER_BUBBLE`).
const UNDER_BUBBLE: f32 = 1.0;
const OWN_GAP: f32 = 2.0;
const COLUMN_GAP: f32 = 3.0;
const REACTIONS_PAD: f32 = 2.0;
const REACTIONS_H: f32 = chips::HEIGHT + 2.0 * REACTIONS_PAD;
/// A message that is one emoji, drawn large without a bubble.
const BIG_EMOJI: TextStyle = TextStyle::new(32.0, 400.0).lh(40.0);

/// Reserve a reaction row above the composer so the first reaction on
/// the last message doesn't move its words. Tabs need that space too.
pub(super) fn composer_gap(model: &Model, conv: &OpenConv, tab: bool) -> f32 {
    const AIR: f32 = 38.0;
    let Some(last) = conv.messages().last() else { return AIR };
    if tab || last.thread_root.as_deref() == Some(last.id.as_str()) {
        return AIR;
    }
    if last.reactions.is_empty() && model.compose.suggested.reactions_for(&conv.id, last).next().is_none() {
        return AIR;
    }
    let bubbles = model.prefs.own_bubbles.unwrap_or(false);
    AIR - REACTIONS_H - UNDER_BUBBLE - if bubbles && last.from_me { OWN_GAP } else { COLUMN_GAP }
}

/// The room a pane has for a message's pictures and cards (the GPUI app's
/// `picture_w` and `card_room`): the reading width, or in a narrow pane (a
/// thread beside its channel, a call's chat) what the pane has past its
/// gutters and the face beside the message, as last laid out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Room {
    pub picture: f32,
    pub card: f32,
}

impl Room {
    /// In a pane `pane_w` wide (0 before it is first laid out), bubbles on
    /// or off, for a message of pictures alone or in a post's card.
    fn of(pane_w: f32, bubbles: bool, image_only: bool, in_card: bool) -> Room {
        let pad = if bubbles { 2.0 * BUBBLE_PAD } else { 0.0 };
        let picture = if bubbles && !image_only { body::PICTURE_W - pad } else { body::PICTURE_W };
        if pane_w <= 0.0 {
            return Room { picture, card: f32::MAX };
        }
        let room = pane_w.min(MAX_W + 2.0 * crate::composer::SIDE_PAD) - 2.0 * crate::composer::SIDE_PAD - FACE - FACE_GAP - if in_card { 2.0 * POST_PAD } else { 0.0 };
        // (A picture among a bubble's words has the bubble's padding
        // either side of it too.)
        let in_bubble = if image_only { 0.0 } else { pad };
        Room { picture: picture.min((room - in_bubble).max(120.0)), card: (room - pad).max(120.0) }
    }
}

/// A sender's face beside their messages, and its distance from the words.
const FACE: f32 = 32.0;
const FACE_GAP: f32 = 10.0;
/// A bubble's padding either side of its words.
const BUBBLE_PAD: f32 = 12.0;
/// A channel post's card: its padding either side.
const POST_PAD: f32 = 16.0;

pub fn messages(s: &Teams, pane: Pane) -> std::cell::Ref<'_, [MessageVm]> {
    std::cell::Ref::map(s.m.read(), |m| m.panes[pane.ix()].conv.as_ref().map(|c| c.messages()).unwrap_or(&[]))
}

/// A message row's key: `m-` and its id.
pub fn message_key(s: &Teams, pane: Pane, i: usize) -> String {
    match messages(s, pane).get(i) {
        Some(m) => format!("m-{}", m.id),
        // Past the end: the count and the rows come from the same state, so
        // only a bug gets here.
        None => format!("gone-{i}"),
    }
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
enum Run {
    Starts,
    Continues,
    Later,
}

fn can_share_run(before: &MessageVm, after: &MessageVm) -> bool {
    let separates = |m: &MessageVm| m.call_event.is_some() || m.member_event.is_some()
        || m.thread_root.as_deref() == Some(m.id.as_str());
    !(separates(before)
        || separates(after)
        || before.from_me != after.from_me
        || (!after.from_me && (after.sender_id.is_none() || before.sender_id != after.sender_id)))
}

fn run_from_times(a: Option<chrono::DateTime<chrono::Local>>, b: Option<chrono::DateTime<chrono::Local>>) -> Run {
    match (a, b) {
        (Some(a), Some(b)) if a.date_naive() == b.date_naive() && b >= a => {
            let gap = b - a;
            if gap <= chrono::Duration::minutes(5) { Run::Continues }
            else if gap <= chrono::Duration::hours(1) { Run::Later }
            else { Run::Starts }
        }
        _ => Run::Starts,
    }
}

fn is_unread_boundary(messages: &[MessageVm], i: usize, after: i64) -> bool {
    let Some(m) = messages.get(i) else { return false };
    let id = |m: &MessageVm| m.id.parse::<i64>().unwrap_or(0);
    !m.from_me
        && id(m) > after
        && messages[..i]
            .iter()
            .rev()
            .find(|earlier| !earlier.from_me)
            .is_none_or(|earlier| id(earlier) <= after)
}

/// Format a message's local date identically to [`teams_model::vm::day_label`],
/// reusing a sampled `today` without re-parsing timestamps or formatting years.
fn day_label_for(sent: chrono::NaiveDate, today: chrono::NaiveDate) -> Rc<str> {
    if sent == today {
        Rc::from("Today")
    } else if sent == today.pred_opt().unwrap_or(today) {
        Rc::from("Yesterday")
    } else if sent.year() == today.year() {
        Rc::from(sent.format("%a, %b %-d").to_string())
    } else {
        Rc::from(sent.format("%b %-d, %Y").to_string())
    }
}

fn hash_pics(pics: &[Pic], media: &Media) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    pics.len().hash(&mut h);
    for p in pics {
        media.picture(p).hash(&mut h);
        media.missing(p).hash(&mut h);
        media.animation(p).is_some().hash(&mut h);
    }
    h.finish()
}

fn repliers_avatar_mask(replies: &[MessageVm], me: &crate::state::Me, media: &Media) -> (u8, u8) {
    if replies.is_empty() {
        return (0, 0);
    }
    let mut seen: [(&str, &str); 3] = [("", ""); 3];
    let mut len = 0usize;
    for m in replies.iter().rev() {
        let who = if m.from_me {
            (me.name.as_str(), me.id.as_str())
        } else {
            (m.sender.as_str(), m.sender_id.as_deref().unwrap_or(m.sender.as_str()))
        };
        if !seen[..len].contains(&who) {
            seen[len] = who;
            len += 1;
            if len == 3 {
                break;
            }
        }
    }
    let mut mask = 0u8;
    for (bit, (_, id)) in seen[..len].iter().enumerate() {
        if media.picture(&Pic::Avatar((*id).to_owned())).is_some() {
            mask |= 1 << bit;
        }
    }
    (len as u8, mask)
}

struct MsgKey {
    rev: u64,
    conv_id: String,
    unread_after: Option<i64>,
}

impl MsgKey {
    fn matches(&self, rev: u64, conv: &OpenConv) -> bool {
        self.rev == rev && self.unread_after == conv.unread_after && self.conv_id == conv.id
    }
}

struct CachedRow {
    key: String,
    memo_id: String,
    content_hash: u64,
    day_date: Option<chrono::NaiveDate>,
    unread: bool,
    run: Run,
    followed: bool,
    local_time: Option<chrono::DateTime<chrono::Local>>,
    pics: Vec<Pic>,
    anims: Vec<Pic>,
}

struct RowSnapshot {
    row: Rc<CachedRow>,
    day: Option<Rc<str>>,
    receipt_index: ReceiptIndex,
    ended_call_folded: bool,
}

/// Per-pane lazy cache of conversation and per-row metadata derived from
/// `OpenConv::messages`, so steady-state commits and scrolling avoid repeated
/// timestamp parsing, full-HTML hashing, emoji scanning and O(N) tail scans.
#[derive(Default)]
pub(super) struct PaneCache {
    key: Option<MsgKey>,
    catalog_rev: u64,
    times: HashMap<usize, Option<chrono::DateTime<chrono::Local>>>,
    rows: HashMap<usize, Rc<CachedRow>>,
    receipts: Option<(Option<i64>, ReceiptIndex)>,
    ended_calls: Option<HashSet<String>>,
    today: Option<(chrono::NaiveDate, f64)>,
    day_labels: HashMap<chrono::NaiveDate, Rc<str>>,
}

impl PaneCache {
    pub(super) fn discard_stale(&mut self, pane: &crate::state::PaneModel) {
        if let Some(key) = &self.key
            && !pane.conv.as_ref().is_some_and(|c| key.matches(pane.rev, c) && matches!(c.history, crate::state::History::Known(_)))
        {
            *self = Self::default();
        }
    }

    pub(super) fn ensure_conv(&mut self, rev: u64, conv: &OpenConv) {
        if !self.key.as_ref().is_some_and(|k| k.matches(rev, conv)) {
            *self = Self {
                key: Some(MsgKey { rev, conv_id: conv.id.clone(), unread_after: conv.unread_after }),
                ..Self::default()
            };
        }
    }

    pub(super) fn local_time(&mut self, messages: &[MessageVm], idx: usize) -> Option<chrono::DateTime<chrono::Local>> {
        *self.times.entry(idx).or_insert_with(|| {
            messages
                .get(idx)
                .and_then(|m| chrono::DateTime::parse_from_rfc3339(&m.iso).ok())
                .map(|at| at.with_timezone(&chrono::Local))
        })
    }

    fn today(&mut self, clock_now: f64) -> chrono::NaiveDate {
        if let Some((day, at)) = self.today
            && clock_now >= at
            && clock_now - at < 1.0
        {
            return day;
        }
        let now_day = chrono::Local::now().date_naive();
        if self.today.is_some_and(|(prev, _)| prev != now_day) {
            self.day_labels.clear();
        }
        self.today = Some((now_day, clock_now));
        now_day
    }

    pub(super) fn day_label(&mut self, sent: chrono::NaiveDate, clock_now: f64) -> Rc<str> {
        let today = self.today(clock_now);
        self.day_labels.entry(sent).or_insert_with(|| day_label_for(sent, today)).clone()
    }

    fn receipt_index(&mut self, messages: &[MessageVm], until: Option<i64>) -> ReceiptIndex {
        if let Some((cached_until, index)) = self.receipts
            && cached_until == until
        {
            return index;
        }
        let index = ReceiptIndex::new(messages, until);
        self.receipts = Some((until, index));
        index
    }

    fn is_call_ended(&mut self, messages: &[MessageVm], call_id: &str) -> bool {
        let ended = self.ended_calls.get_or_insert_with(|| {
            messages
                .iter()
                .filter_map(|x| x.call_event.as_ref().filter(|e| e.ended).map(|e| e.call_id.clone()))
                .collect()
        });
        ended.contains(call_id)
    }

    fn compute_row(
        &mut self,
        pane: Pane,
        messages: &[MessageVm],
        i: usize,
        unread_after: Option<i64>,
        custom_emoji: &[Emoticon],
    ) -> CachedRow {
        let m = &messages[i];
        let cur_time = self.local_time(messages, i);
        let prev_time = i.checked_sub(1).and_then(|p| self.local_time(messages, p));
        let cur_date = cur_time.map(|at| at.date_naive());
        let prev_date = prev_time.map(|at| at.date_naive());
        let day_date = cur_date.filter(|d| prev_date != Some(*d));
        let unread = unread_after.is_some_and(|after| is_unread_boundary(messages, i, after));
        let run = if day_date.is_some() || unread {
            Run::Starts
        } else if let Some(prev_i) = i.checked_sub(1) {
            if can_share_run(&messages[prev_i], m) {
                run_from_times(prev_time, cur_time)
            } else {
                Run::Starts
            }
        } else {
            Run::Starts
        };
        let followed = messages.get(i + 1).is_some_and(|after| {
            can_share_run(m, after) && {
                let next_time = self.local_time(messages, i + 1);
                run_from_times(cur_time, next_time) == Run::Continues
            }
        });
        let key = format!("m-{}", m.id);
        let memo_id = format!("{}-{key}", pane.key());
        CachedRow {
            key,
            memo_id,
            content_hash: content_hash(m),
            day_date,
            unread,
            run,
            followed,
            local_time: cur_time,
            pics: message_pictures(m, custom_emoji),
            anims: message_animations(m, custom_emoji),
        }
    }

    fn cached_row(&mut self, model: &Model, pane: Pane, i: usize) -> Option<Rc<CachedRow>> {
        let p = &model.panes[pane.ix()];
        let conv = p.conv.as_ref()?;
        let messages = conv.messages();
        messages.get(i)?;
        self.ensure_conv(p.rev, conv);
        if self.catalog_rev != model.emoji.catalog_rev {
            self.catalog_rev = model.emoji.catalog_rev;
            self.rows.clear();
        }
        if let Some(row) = self.rows.get(&i) {
            return Some(row.clone());
        }
        // Bound retained pictures, timestamps and keys even when scrolling a long history.
        if self.rows.len() >= 512 {
            self.rows.retain(|j, _| i.abs_diff(*j) <= 128);
            self.times.retain(|j, _| i.abs_diff(*j) <= 129);
            self.day_labels.clear();
        }
        let row = Rc::new(self.compute_row(pane, messages, i, conv.unread_after, &model.emoji.custom));
        self.rows.insert(i, row.clone());
        Some(row)
    }

    pub(super) fn row_pics(&mut self, model: &Model, pane: Pane, i: usize, out: &mut Vec<Pic>) {
        if let Some(row) = self.cached_row(model, pane, i) {
            out.extend(row.pics.iter().cloned());
        }
    }

    pub(super) fn row_anims(&mut self, model: &Model, pane: Pane, i: usize, out: &mut Vec<Pic>) {
        if let Some(row) = self.cached_row(model, pane, i) {
            out.extend(row.anims.iter().cloned());
        }
    }

    fn snapshot(&mut self, model: &Model, pane: Pane, i: usize, clock_now: impl FnOnce() -> f64) -> Option<RowSnapshot> {
        let row = self.cached_row(model, pane, i)?;
        let conv = model.panes[pane.ix()].conv.as_ref()?;
        let messages = conv.messages();
        let m = messages.get(i)?;
        let day = row.day_date.map(|d| self.day_label(d, clock_now()));
        let receipt_index = if m.from_me {
            self.receipt_index(messages, conv.reads.until)
        } else {
            ReceiptIndex::default()
        };
        let ended_call_folded = match &m.call_event {
            Some(call) if !call.ended => self.is_call_ended(messages, &call.call_id),
            _ => false,
        };
        Some(RowSnapshot { row, day, receipt_index, ended_call_folded })
    }
}

/// Teams describes opening a DM as adding both participants, including
/// the initiator. Keep the event as a scroll anchor for cached and live
/// history, but don't announce it as a change in membership.
fn direct_chat_setup(model: &Model, chat: &str, event: &teams_model::MemberEvent) -> bool {
    let [a, b] = event.targets.as_slice() else { return false };
    let me = &model.me.id;
    let other = if a == me { b } else if b == me { a } else { return false };
    event.added && !other.starts_with("28:") && event.initiator.as_ref().is_some_and(|id| id == me || id == other)
        && (chat == teams_model::vm::one_on_one_thread_id(me, other)
            || model.sidebar.find(chat).and_then(|c| c.user_id.as_ref()) == Some(other))
}

pub fn build(s: &Teams, pane: Pane, i: usize) -> El {
    let model = s.m.read();
    let p = &model.panes[pane.ix()];
    let Some(conv) = p.conv.as_ref() else {
        return col().key(format!("gone-{i}"));
    };
    let messages = conv.messages();
    let Some(m) = messages.get(i) else {
        return col().key(format!("gone-{i}"));
    };
    let media = &model.media;
    let snap = s.ui.transcript.row_cache.borrow_mut()[pane.ix()].snapshot(&model, pane, i, || s.ui.clock.now());
    let Some(RowSnapshot { row, day, receipt_index, ended_call_folded }) = snap else {
        return col().key(format!("gone-{i}"));
    };
    let CachedRow { content_hash, unread, run, followed, local_time, .. } = *row;
    let pics_hash = hash_pics(&row.pics, media);
    let replies: &[MessageVm] = conv.threads.get(&m.id).map_or(&[], Vec::as_slice);
    let in_channel = teams_model::is_channel(&conv.id);
    let setup = m.member_event.as_ref().is_some_and(|e| direct_chat_setup(&model, &conv.id, e));
    // A meeting's line: what it shows past its own event.
    let call = m.call_event.as_ref().map(|call| call_shown(s, pane, call, local_time, ended_call_folded));
    // The faces in a post's footer, as far as their pictures have come.
    let repliers = repliers_avatar_mask(replies, &model.me, media);
    let names = &model.sidebar.names;
    let t = Look::current();
    let flash = s.flash_of(pane, &m.id);
    let gap = conv.net.gaps.after(&m.id);
    // A missing stretch breaks a run even in a fast-moving conversation.
    let followed = followed && gap.is_none();
    let run = if run != Run::Starts && i > 0 && conv.net.gaps.after(&messages[i - 1].id).is_some() {
        Run::Starts
    } else {
        run
    };
    // The names a quote's, a subject's or a membership line's text is
    // scanned for in streamer mode (none otherwise).
    let known = model.prefs.streamer_mode.then(|| s.known_names(pane));
    let known_slice: &[String] = known.as_deref().map_or(&[], Vec::as_slice);
    let receipt = if m.from_me { s.receipt_shown(pane, i, receipt_index) } else { Default::default() };
    let bar = s.bar_for(pane, m);
    let proposed_reactions: Vec<_> = model.compose.suggested.reactions_for(&conv.id, m).collect();
    let proposal = if m.from_me && !m.pending { s.edit_proposal(pane, m) } else { None };
    // The pane's width as last laid out: its pictures and cards keep to it.
    let pane_w = rune::memo::layout_size(pane.key()).map_or(0.0, |[w, _]| w);
    let files_ver = if m.files.is_empty() {
        0u64
    } else {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let mut videos = 0usize;
        for f in &m.files {
            if crate::video::is_video(&f.ext) {
                videos += 1;
                let copied = s.ui.layers.video_player.as_ref().is_some_and(|v| v.error_copy.is_copied());
                (s.video_card_state(f), model.prefs.video_volume.to_bits(), copied).hash(&mut h);
            }
        }
        videos.hash(&mut h);
        if m.pending {
            for f in &m.files {
                s.upload_progress(pane, &m.id, &f.name).map(|p| (p * 100.0) as u32).hash(&mut h);
            }
        }
        h.finish()
    };
    // Everything the row draws comes from these, so they are its version
    // (the look's too: a theme changed redraws it).
    let version = (
        content_hash,
        day.as_deref(),
        unread,
        replies.len(),
        replies.last().map(|r| &r.time),
        names.len(),
        &model.me.id,
        t.rev,
        pics_hash,
        flash,
        &receipt,
        // The hover bar, and the emoji's characters, which reactions are
        // drawn with until their art comes; a post's pill, lit while its
        // thread is open; the names its text is scanned for; what its
        // files' cards show; its videos, playing or not, at the volume
        // their slider shows.
        (
            &bar,
            model.emoji.rev,
            s.thread_root().as_deref() == Some(m.id.as_str()),
            t.streamer.then_some((model.sidebar.rev, model.panes[pane.ix()].rev, known_slice.len())),
            crate::viewers::card::version(&model.previews, &m.files),
            files_ver,
            // A list of who reacted closed a moment ago: its chips' rest.
            !m.reactions.is_empty() && s.people_list_instant(),
            // Its pictures, lone emoji or card a selection lights.
            s.lit_stand_ins_hash(pane, &m.id),
            (&proposal, &proposed_reactions, s.ui.reacts.local.version(pane, &conv.id, &m.id)),
            (model.prefs.own_bubbles, model.prefs.message_spacing, run, followed, pane_w.to_bits()),
            (in_channel, &call, repliers, gap, setup),
        ),
    );
    // The same post can appear in both panes. Memo IDs are window-wide,
    // while scrolling and selection look up the row key within its pane.
    memo(row.memo_id.as_str(), version, || {
        let mut c = col().w_full().items_center().arrives_whole();
        if let Some(day) = day.as_deref() {
            // An instant scroll can cross the pin threshold without changing
            // visible rows. Refresh TopDay::pinned on that crossing even when
            // no hovered message asks for a second layout.
            let spec = rune::IntersectionSpec::new().root("transcript").root_margin([super::DAY_PIN, 0.0, 0.0, 0.0]).threshold(1.0);
            let key = row.key.clone();
            let divider = parts::day_divider(day, in_channel, &t).on_intersection(spec, move |s: &mut Teams, _, tx| {
                if s.ui.transcript.top_day[pane.ix()].as_ref().and_then(|day| day.divider.as_deref()) != Some(key.as_str()) {
                    tx.live_only();
                }
            });
            c = c.child(col().w_full().max_w(MAX_W).child(divider));
        }
        if unread {
            c = c.child(col().w_full().max_w(MAX_W).child(parts::divider("New messages", t.accent_text, "new-messages")));
        }
        if !setup {
            let author = if m.from_me { "You".into() } else { t.shown(&m.sender).into_owned() };
            let spoken = if t.streamer {
                let body = teams_core::util::html_to_text(&crate::streamer::redact_mentions(&m.html));
                crate::streamer::scramble_names(&body, known_slice)
            } else {
                teams_core::util::html_to_text(&m.html)
            };
            c = c.role("article").label(format!("{author}, {}. {spoken}", m.display_time()));
            let edit = proposal.as_ref().map(|proposal| crate::composer::suggested::edits::view(pane, m, proposal, &t));
            c = c.child(col().w_full().max_w(MAX_W)
                .child(message(s, pane, m, replies, flash, &receipt, bar.as_ref(), known_slice, &t, run, followed, local_time, edit, &proposed_reactions, pane_w, call.clone())));
        }
        if let Some((after, loading)) = gap {
            let more = Button::new(if loading { "Loading messages…" } else { "Load messages in between" })
                .size(ButtonSize::Small)
                .disabled(loading)
                .on_press(move |s: &mut Teams| s.fill_history_gap(pane, after))
                .build(t.paint()).key(format!("history-gap-{}-{after}", pane.key()));
            c = c.child(col().py(8.0).child(more));
        }
        c
    }).key(row.key.as_str())
}

/// The message itself, its bubble under a jump's `flash` (lit or fading)
/// when it has one, ours with its `receipt` beside its time, its hover
/// `bar` over it while it shows. A channel's post is a card in the feed
/// with everyone's (ours too, never a bubble on the right): a faint
/// ground under its author, its words and its replies' line.
#[allow(clippy::too_many_arguments)]
fn message(s: &Teams, pane: Pane, m: &MessageVm, replies: &[MessageVm], flash: Option<bool>, receipt: &receipts::Shown, bar: Option<&Bar>, known: &[String], t: &Look, run: Run, followed: bool, local_time: Option<chrono::DateTime<chrono::Local>>, edit: Option<El>, proposed: &[suggested_reactions::Proposal<'_>], pane_w: f32, call: Option<parts::CallLine>) -> El {
    let names = &s.m.read().sidebar.names;
    if let Some(event) = &m.call_event {
        return parts::call_line(m, event, call.unwrap_or_default(), &s.m.read().call.meeting_clock, t);
    }
    if let Some(event) = &m.member_event {
        return parts::member_line(m, event, names, &s.m.read().me.id, known, t);
    }
    let root = m.thread_root.as_deref() == Some(m.id.as_str());
    let bubbles = s.m.read().prefs.own_bubbles.unwrap_or(false) && (!root || pane != Pane::Main);
    let spacing = s.m.read().prefs.message_spacing;
    let own = m.from_me && bubbles;
    let mut content = col().gap(6.0);
    content = if own { content.items_end() } else { content.items_start() };
    let media = &s.m.read().media;
    // A bubble the width of the column (a table, code): the
    // column and what holds the bubble are given widths, so it takes 560
    // pt, or the column's width when that is narrower.
    let mut wide = false;
    let lit = s.lit_stand_ins(pane, &m.id);
    let room = Room::of(pane_w, s.m.read().prefs.own_bubbles.unwrap_or(false), image_only(m), root && pane != Pane::Thread);
    // What it forwards is drawn in a box of its own, headed by who it is
    // from; else that line heads the message.
    let boxed = body::forward_boxed(m);
    if image_only(m) {
        content = content.child(body::bare_pictures(m, media, t, &lit, room.picture));
    } else if !m.only_emoji.is_empty() {
        content = content.child(emoji_run(m, media, t, lit.iter().any(|k| k == "e")));
    } else {
        wide = crate::html_view::wide(&m.html) || boxed;
        // On its way with no line to say so (`receipts::receipt`): its
        // words are faint until the service has it.
        let faint = m.pending && receipt.receipt.is_none();
        content = content.child(bubble(s, pane, m, wide, flash, known, t, bubbles, faint, room, &lit));
    }
    // No wider than the bubble it holds, so the hover bar sits at the
    // bubble's corner, not at the column's far edge.
    if wide && !root {
        content = content.w_full().max_w(BUBBLE_W);
    }
    // A post's replies: a line under its words, on their left edge, the
    // card's width.
    if root {
        content = content.w_full().child(col().w_full().mt(-4.0).child(thread_pill(s, m, replies, t)));
    }
    // The menu opens from the bubble alone, as the GPUI app's right-click
    // on the bubble's wrapper: not the avatar, the name, the time, the
    // chips or the room beside them.
    let content = with_menu(toolbar::wrap(content, pane, &m.id, bar, &s.m.read().emoji, media, t), pane, &m.id);
    let preview = crate::reactions::local::chip(s, pane, &m.id, t);
    let reactions = (!m.reactions.is_empty() || !proposed.is_empty() || preview.is_some()).then(|| {
        // Wrap at chip boundaries, keeping both actions on each suggestion together.
        let line = format!("reaction-line-{}-{}", pane.key(), m.id);
        chips::view(pane, m, &s.m.read().me.id, &s.m.read().emoji, media, s.people_list_instant(), t)
            .key(&line).mt(UNDER_BUBBLE).py(REACTIONS_PAD)
            .children(proposed.iter().map(|r| suggested_reactions::view(s, pane, r, &line, t)))
            .children(preview)
    });
    let forwarded = m.forwarded.as_ref().filter(|_| !boxed).map(|f| parts::forwarded(f, names, media, t));
    if own {
        // Narrower than the bubble's cap in a narrow transcript, as the
        // GPUI app's column shrinks (`min_w_0`, `max_w_full`), rather than
        // running off the left edge.
        let mut c = col().pt(spacing.pad(if run == Run::Continues { 3.0 } else { 12.0 })).max_w(BUBBLE_W).shrink().items_end().gap(OWN_GAP);
        if wide || edit.is_some() {
            c = c.w(BUBBLE_W);
        }
        if let Some(f) = forwarded {
            c = c.child(f);
        }
        c = c.child(content).children(forced_color_note(pane, m, t)).children(edit).children(reactions);
        if !followed || receipt.receipt.is_some() || receipt.held {
            let time = if followed { el() } else { timestamp(m, local_time, t).key("hdr").font(TIME) };
            c = c.child(receipts::foot(time, receipt, pane, &m.id, media, t));
        }
        return row().w_full().justify_end().child(c);
    }
    let picture = m.sender_id.as_ref().and_then(|id| media.picture(&Pic::Avatar(id.clone())));
    let avatar = crate::avatar::person(&m.sender, m.sender_id.as_deref().unwrap_or(&m.sender), picture.as_ref(), FACE);
    // The pointer resting on their avatar opens their card, under it; it
    // is asked for as the pointer arrives, so it is usually in by then.
    let anchor = format!("pa-{}", m.id);
    let (who, name, under) = (m.sender_id.clone().unwrap_or_default(), m.sender.clone(), anchor.clone());
    let (ask, ask_name) = (who.clone(), name.clone());
    let avatar = avatar
        .key(anchor)
        .on_hover_change(move |s: &mut Teams, inside, tx| {
            s.note_avatar_hover(&who, &name, &under, inside);
            s.wake_for_timers(tx);
        });
    let avatar = col().child(avatar).on_hover_change(move |s: &mut Teams, inside, _| {
        if inside && !ask.is_empty() && ask != s.m.read().me.id {
            s.ensure_people_card(&ask, &ask_name);
        }
    });
    let author = if m.from_me { "You" } else { &m.sender };
    let top = spacing.pad(match (run, bubbles) {
        (Run::Starts, _) => 12.0,
        (Run::Continues, true) => 3.0,
        (Run::Continues, false) => 10.0,
        (Run::Later, true) => 8.0,
        (Run::Later, false) => 15.0,
    });
    let mut c = col().pt(top).items_start().gap(COLUMN_GAP).grow(1.0).shrink()
        .children((run == Run::Starts).then(|| header(author, m, local_time, t)));
    if let Some(f) = forwarded {
        c = c.child(f);
    }
    c = c.child(content).children(forced_color_note(pane, m, t)).children(edit).children(reactions);
    if m.from_me && (receipt.receipt.is_some() || receipt.held) {
        c = c.child(receipts::foot(el(), receipt, pane, &m.id, media, t));
    }
    let gutter = match run {
        Run::Starts => col().pt(spacing.pad(14.0)).child(avatar),
        _ => {
            let time = local_time.map(|at| at.format(teams_core::clock::compact()).to_string()).unwrap_or_default();
            // Shown while the pointer is on the message, whichever kind
            // of run it continues (the GPUI app's `group_hover`).
            let time = text(time).key("run-time").font(crate::look::CAPTION).color(t.tertiary).group_opacity(0.0, 1.0);
            col().w(FACE).shrink_by(0.0).pt(top).items_end().child(time)
        }
    };
    let line = row().hover_group().w_full().gap(FACE_GAP).items_start().child(gutter).child(c);
    // A post is a unit of its own: a faint ground under its author, its
    // words and its replies' line, as wide as the column it is in (the
    // message box's and the day's rule's), 16 inside it either side.
    if root { line.clip_x().px(POST_PAD).pb(10.0).mb(14.0).radius(10.0).fill(t.kit.c.layer_01) } else { line }
}

/// The footer under a channel's post, the way into its replies, which
/// opens its thread beside the channel (the GPUI app's
/// `render_thread_pill`).
fn thread_pill(s: &Teams, m: &MessageVm, replies: &[MessageVm], t: &Look) -> El {
    let id = m.id.clone();
    let open = s.thread_root().as_deref() == Some(m.id.as_str());
    let model = s.m.read();
    let faces = parts::repliers(replies, &model.me)
        .into_iter()
        .map(|(name, id)| crate::avatar::person(&name, &id, model.media.picture(&Pic::Avatar(id.clone())).as_ref(), 18.0))
        .collect();
    let pill = parts::thread_pill(replies, faces, open, t)
        .on_press(move |s: &mut Teams, tx: &mut rune::Tx| s.open_thread_from_pill(&id, tx))
        .build(&t.kit).key(format!("th-{}", m.id)).min_w(0.0).shrink();
    parts::thread_footer(pill, t)
}

/// What a meeting's line shows past its own event (the GPUI app's
/// `render_call_event`): a started line folded into its call's ended one;
/// for the call running now, that it is and the way in (the meeting's
/// link); for one ended, its recording on this computer.
fn call_shown(s: &Teams, pane: Pane, call: &teams_model::CallEvent, local_time: Option<chrono::DateTime<chrono::Local>>, ended_folded: bool) -> parts::CallLine {
    let model = s.m.read();
    let conv = model.panes[pane.ix()].conv.as_ref().map(|c| c.id.as_str());
    if call.ended {
        let span = local_time.zip(call.duration_secs).map(|(end, secs)| (end - chrono::Duration::seconds(secs as i64), end));
        let recording = span.zip(conv).and_then(|((start, end), conv)| s.call_recording(conv, start, end));
        return parts::CallLine { recording, ..Default::default() };
    }
    if ended_folded {
        return parts::CallLine { folded: true, ..Default::default() };
    }
    // The header's running meeting (the main pane's): its clock and Join
    // are this line's too, so the last thing in the transcript agrees
    // with the header.
    let live = model.call.live_meeting.as_ref().is_some_and(|live| live.call_id == call.call_id) && model.panes[Pane::Main.ix()].conv.as_ref().map(|c| c.id.as_str()) == conv;
    let join = conv.filter(|_| live).and_then(|id| model.sidebar.find(id)).and_then(|chat| chat.meeting_join_url.clone());
    parts::CallLine { folded: false, live, join, recording: None }
}

/// A message's bubble, whose secondary press opens its menu with the copy
/// of what was selected then.
fn with_menu(bubble: El, pane: Pane, id: &str) -> El {
    let id = id.to_owned();
    // Rune routes Menu and Shift+F10 through the same secondary handler.
    // Keep the wrapper unkeyed so selection paths stay relative to the row.
    bubble.focusable(true).keyboard_focus_only().role("group").label("Message actions")
        .on_secondary_press(move |s: &mut Teams, p, tx| s.press_msg_menu(pane, &id, p, None, tx))
}

/// Someone else's name and the time, side by side on one baseline (their
/// line heights put the two baselines the same height over the row's
/// foot).
fn header(name: &str, m: &MessageVm, local_time: Option<chrono::DateTime<chrono::Local>>, t: &Look) -> El {
    row()
        .gap(6.0)
        .items_end()
        .child(t.name(name).key("hdr").font(NAME).color(t.text).selectable(true).selection_color(t.selection))
        .child(timestamp(m, local_time, t).key("hdr.time").font(TIME_BY_NAME))
}

fn timestamp(m: &MessageVm, local_time: Option<chrono::DateTime<chrono::Local>>, t: &Look) -> El {
    let label = local_time
        .map(|time| time.format(if teams_core::clock::is_24_hour() { "%A, %B %-d, %Y at %H:%M" } else { "%A, %B %-d, %Y at %-I:%M %p" }).to_string())
        .unwrap_or_else(|| m.time.clone());
    text(m.display_time().into_owned()).help(label).color(t.ghost).selectable(true).selection_color(t.selection)
}

/// A message that is one emoji: its art in a 40 pt slot, playing once its
/// strip has come (the GPUI app's animated art), the CDN's still frame
/// until then, the slot blank before either and for good when neither can
/// be had (the GPUI app's picture has no stand-in). The character stays in
/// the slot, unseen, for a selection to copy; while one reaches it (`lit`)
/// the slot is lit whole, as the GPUI app's stand-in is.
fn emoji_run(m: &MessageVm, media: &Media, t: &Look, lit: bool) -> El {
    if let [key] = m.only_emoji.as_slice() {
        return lone_emoji(m, key, media, t, lit);
    }
    let face = teams_core::util::html_to_text(&m.html);
    let glyph = text(face).key("e").font(BIG_EMOJI).color(Color::TRANSPARENT).selectable(true).selection_color(super::stand_in::band(lit, t));
    let artwork = row().gap(4.0).children(m.only_emoji.iter().map(|key| {
        let pic = Pic::Emoji(key.clone());
        let slot = col().size(40.0, 40.0).center();
        match media.animation(&pic).or_else(|| media.picture(&pic).map(|art| art.pixels().clone())) {
            Some(pixels) => slot.key("emoji-art").role("image").pixels(&pixels),
            None => slot.key("emoji-slot"),
        }
    }));
    let slot = if m.only_emoji.len() == 1 { "emoji-art" } else { "emoji-run" };
    super::stand_in::lit(col().key(slot).child(artwork).child(glyph.pin(Some(0.0), Some(0.0), Some(0.0), None)), lit, t)
}

fn lone_emoji(m: &MessageVm, key: &str, media: &Media, t: &Look, lit: bool) -> El {
    let face = teams_core::util::html_to_text(&m.html);
    let glyph = text(face).key("e").font(BIG_EMOJI).color(Color::TRANSPARENT).selectable(true).selection_color(super::stand_in::band(lit, t));
    let slot = col().size(40.0, 40.0).center();
    let pic = Pic::Emoji(key.to_owned());
    let slot = match (media.animation(&pic), media.picture(&pic)) {
        (Some(frames), _) => slot.key("emoji-art").role("image").pixels(&frames).child(glyph),
        (None, Some(art)) => slot.key("emoji-art").role("image").pixels(art.pixels()).child(glyph),
        (None, None) => slot.key("emoji-slot").child(glyph),
    };
    super::stand_in::lit(slot, lit, t)
}

/// The bubble: the quoted reply, the subject, the body, files, link
/// previews. A `wide` one fills what holds it (at most 560 pt, as the GPUI
/// app's `w(560).max_w_full()`); the rest are as wide as their content, to
/// 560.
#[allow(clippy::too_many_arguments)]
fn bubble(s: &Teams, pane: Pane, m: &MessageVm, wide: bool, flash: Option<bool>, known: &[String], t: &Look, bubbles: bool, faint: bool, room: Room, lit: &[String]) -> El {
    let media = &s.m.read().media;
    let (fill, color): (Color, Color) = if m.from_me && bubbles { (t.message, t.message_text) } else { (t.raised, t.text) };
    // Unkeyed, so its texts' key paths stay the row's (`m-<id>/b0.0`).
    let mut b = col().radius(t.kit.radius.lg).max_w(BUBBLE_W);
    if wide {
        b = b.w_full();
    }
    if m.recording.is_none() && bubbles {
        b = b.fill(fill).px(BUBBLE_PAD).py(8.0);
    }
    if let Some(reply) = &m.reply {
        let mut card = parts::reply_card(reply, &s.m.read().me.name, known, crate::html_view::Art { media, custom: &s.m.read().emoji.custom }, t);
        // Keep the quote's variable height, wrapping and selectable text.
        if let Some(id) = teams_core::util::quoted_message_id(&reply.quote).filter(|id| *id > 0) {
            card = card.key(format!("quoted-{}", m.id)).role("button").label("Go to quoted message")
                .focusable(true).keyboard_focus_only().press_on_return().cursor(rune::Cursor::Pointer)
                .on_press(move |s: &mut Teams, tx: &mut rune::Tx| {
                    s.jump_to_message(pane, &id.to_string());
                    s.advance_jumps(tx);
                });
        }
        b = b.child(card);
    }
    if let Some(subject) = &m.subject {
        b = b.child(parts::subject(subject, known, t));
    }
    // A video plays in its card; any other file has a card (a text
    // file's, a workbook's or a picture's showing it); one still going up
    // has its upload's progress, and one with no link otherwise is a chip.
    // What was forwarded brings its files: in its box, under its words.
    let boxed = body::forward_boxed(m);
    let file_room = if boxed { (room.card - parts::FORWARD_BOX_INSET).max(120.0) } else { room.card };
    let files: Vec<El> = m
        .files
        .iter()
        .enumerate()
        .map(|(n, file)| {
            if m.pending && file.url.is_empty() {
                parts::uploading(file, s.upload_progress(pane, &m.id, &file.name), n, &m.id, file_room, t)
            } else if file.url.is_empty() {
                parts::file_chip(file, file_room, t)
            } else if crate::video::is_video(&file.ext) {
                crate::video::card(s, pane, &m.id, n, file, file_room, t)
            } else {
                crate::viewers::card::card(s, pane, file, n, &m.id, file_room, t)
            }
        })
        .collect();
    let (forward, files) = match m.forwarded.as_ref().filter(|_| boxed) {
        Some(fwd) => (Some(body::Forward { head: parts::forwarded(fwd, &s.m.read().sidebar.names, media, t), files }), Vec::new()),
        None => (None, files),
    };
    b = match &m.recording {
        Some(card) => {
            let on = lit.iter().any(|k| k == "r");
            b.child(super::stand_in::lit(crate::recap::card(m, card, media, known, t, super::stand_in::band(on, t)).w(room.card.min(440.0)), on, t))
        }
        None => {
            let root = m.thread_root.as_deref() == Some(m.id.as_str());
            let shape = body::Shape { lit, me: &s.m.read().me.name, known, picture_w: room.picture, post: root };
            let body = body::body_shaped(pane, m, crate::html_view::Art { media, custom: &s.m.read().emoji.custom }, t, color, shape, forward);
            b.child(if faint { body.opacity(FAINT) } else { body })
        }
    };
    b = b.children(files);
    b = b.children(super::link_cards::cards(pane, m, media, room.card, known, t));
    // Last, so it washes over what the bubble holds.
    if let Some(lit) = flash {
        b = b.child(super::jump::flash_overlay(lit, t));
    }
    b
}

/// The note under a message whose markup forces a colour (the GPUI app's
/// `render_forced_color_note`): the transcript draws no such colour, so
/// the message reads here as any other while a colleague may see
/// near-white words on a white page. Under the pointer it says what that
/// means; on one of ours that has gone, Remove sends it back without.
fn forced_color_note(pane: Pane, message: &MessageVm, t: &Look) -> Option<El> {
    let first = message.forced_colors.first()?;
    let colors = match message.forced_colors.len() {
        1 => first.clone(),
        n => format!("{first} and {} more", n - 1),
    };
    // (An edit of a message that names people tells them again.)
    let about = match (message.from_me, message.mentions.is_empty()) {
        (true, true) => "Others see this message in that colour, whatever their theme: near-white words are unreadable on a light one. Not drawn here. Remove edits the message to its words alone.",
        (true, false) => "Others see this message in that colour, whatever their theme: near-white words are unreadable on a light one. Not drawn here. Remove edits the message to its words alone, which notifies the people it mentions again.",
        (false, _) => "The sender gave this message that colour. It is not drawn here.",
    };
    let id = message.id.clone();
    let remove = (message.from_me && !message.pending).then(|| {
        let remove = Button::new("Remove").tone(ButtonTone::Ghost).size(ButtonSize::Small)
            .on_press(move |s: &mut Teams| s.remove_message_colors(pane, &id))
            .label("Remove forced colours").build(t.paint()).key("forced-colors-remove");
        crate::chrome::keeps_focus(remove)
    });
    // (In a narrow pane it breaks between its pieces.)
    Some(row().key("forced-colors").mt(UNDER_WORDS).gap(5.0).flex_wrap().items_center().help(about)
        .child(icon(&crate::icons::TRIANGLE_ALERT, 12.0).color(t.tertiary))
        .child(text(format!("Has a forced colour ({colors})")).font(crate::look::CAPTION).color(t.tertiary))
        .children(remove))
}

impl Teams {
    fn remove_message_colors(&mut self, pane: Pane, id: &str) {
        let Some(conversation) = self.open_id(pane) else { return };
        if !self.message_in(pane, id).is_some_and(|message| message.from_me && !message.forced_colors.is_empty()) {
            return;
        }
        let (destination, id) = (conversation.clone(), id.to_owned());
        self.write("Removing the forced colour", teams_core::api::Change::Message(&conversation),
            move |client| async move { client.remove_forced_colors(&destination, &id).await },
            move |s, result, _| {
                if result.is_ok() {
                    s.load_messages(pane, true);
                }
                true
            });
    }
}

/// A hash of everything about a message a row draws.
fn content_hash(m: &MessageVm) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (&m.id, &m.sender, &m.sender_id, &m.html, &m.time, &m.iso, m.from_me, &m.reactions).hash(&mut h);
    let mut reacted: Vec<_> = m.reaction_users.iter().collect();
    reacted.sort();
    reacted.hash(&mut h);
    for l in &m.links {
        (&l.url, &l.title, &l.description, &l.image_url).hash(&mut h);
    }
    (&m.subject, &m.only_emoji, &m.forced_colors, &m.thread_root, m.pending).hash(&mut h);
    for im in &m.images {
        (&im.id, im.w.map(f32::to_bits), im.h.map(f32::to_bits)).hash(&mut h);
    }
    for f in &m.files {
        (&f.name, &f.ext, &f.url).hash(&mut h);
    }
    m.reply.as_ref().map(|r| (&r.author, &r.preview, &r.quote)).hash(&mut h);
    m.forwarded.as_ref().map(|f| (&f.sender_id, &f.time, &f.thread_id, &f.message_id)).hash(&mut h);
    m.call_event.as_ref().map(|c| (c.ended, c.duration_secs)).hash(&mut h);
    m.member_event.as_ref().map(|e| (e.added, &e.initiator, &e.targets, e.history)).hash(&mut h);
    m.recording.as_ref().map(|r| (&r.title, &r.href, &r.duration)).hash(&mut h);
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn msg(id: &str, sender: &str, sender_id: &str, iso: &str, from_me: bool) -> MessageVm {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "sender": sender,
            "sender_id": sender_id,
            "html": "<p>Hello</p>",
            "time": "10:00 AM",
            "iso": iso,
            "from_me": from_me,
            "reactions": [],
            "images": [],
        }))
        .expect("fixture message")
    }

    #[test]
    fn day_label_for_matches_model_day_label() {
        let today = chrono::Local::now().date_naive();
        let yesterday = today.pred_opt().unwrap_or(today);
        let same_year = if today.month() == 6 && today.day() <= 16 {
            chrono::NaiveDate::from_ymd_opt(today.year(), 3, 15).expect("valid date")
        } else {
            chrono::NaiveDate::from_ymd_opt(today.year(), 6, 15).expect("valid date")
        };
        let older_year = chrono::NaiveDate::from_ymd_opt(today.year() - 1, 10, 28).expect("valid date");
        for date in [today, yesterday, same_year, older_year] {
            let noon = date.and_hms_opt(12, 0, 0).expect("noon");
            let iso = chrono::Local.from_local_datetime(&noon).earliest().expect("local").to_rfc3339();
            assert_eq!(Some(day_label_for(date, today).as_ref()), teams_model::vm::day_label(&iso).as_deref(), "date={date}");
        }
    }

    #[test]
    fn pane_cache_computes_runs_days_unread_calls_and_invalidates_cleanly() {
        let local_iso = |y: i32, m: u32, d: u32, h: u32, min: u32| {
            let dt = chrono::NaiveDate::from_ymd_opt(y, m, d).expect("valid date").and_hms_opt(h, min, 0).expect("valid time");
            chrono::Local.from_local_datetime(&dt).earliest().expect("local").to_rfc3339()
        };
        let mut messages = vec![
            msg("100", "Sloane Avery", "fx-mira", &local_iso(2025, 10, 27, 10, 0), false),
            msg("200", "Sloane Avery", "fx-mira", &local_iso(2025, 10, 27, 10, 3), false),
            msg("300", "Sloane Avery", "fx-mira", &local_iso(2025, 10, 27, 10, 25), false),
            msg("400", "Theo Hartley", "fx-me", &local_iso(2025, 10, 27, 10, 26), true),
            msg("500", "Clara Whitmore", "fx-lena", &local_iso(2025, 10, 28, 10, 0), false),
            serde_json::from_value(serde_json::json!({
                "id": "600", "sender": "System", "html": "", "time": "10:01 AM", "iso": local_iso(2025, 10, 28, 10, 1),
                "from_me": false, "reactions": [], "images": [],
                "call_event": { "call_id": "call-1", "ended": false }
            }))
            .expect("started call"),
            serde_json::from_value(serde_json::json!({
                "id": "700", "sender": "System", "html": "", "time": "10:15 AM", "iso": local_iso(2025, 10, 28, 10, 15),
                "from_me": false, "reactions": [], "images": [],
                "call_event": { "call_id": "call-1", "ended": true, "duration_secs": 840 }
            }))
            .expect("ended call"),
        ];
        let mut s = crate::testing::showcase();
        let mut cache = PaneCache::default();
        let mut snap = |cache: &mut PaneCache, msgs: &[MessageVm], rev: u64, i: usize, unread_after: Option<i64>, until: Option<i64>, emoji_rev: u64| {
            let mut model = s.m.write();
            model.emoji.catalog_rev = emoji_rev;
            let pane = &mut model.panes[Pane::Main.ix()];
            pane.rev = rev;
            let conv = pane.conv.as_mut().expect("fixture chat");
            conv.history = crate::state::History::Known(msgs.to_vec());
            conv.unread_after = unread_after;
            conv.reads.until = until;
            cache.snapshot(&model, Pane::Main, i, || 0.0).expect("row snapshot")
        };

        let s0 = snap(&mut cache, &messages, 1, 0, Some(250), Some(400), 1);
        assert!(s0.day.is_some());
        assert!(!s0.row.unread);
        assert_eq!(s0.row.run, Run::Starts);
        assert!(s0.row.followed);

        let s1 = snap(&mut cache, &messages, 1, 1, Some(250), Some(400), 1);
        assert!(s1.day.is_none());
        assert!(!s1.row.unread);
        assert_eq!(s1.row.run, Run::Continues);
        assert!(!s1.row.followed);

        let s2 = snap(&mut cache, &messages, 1, 2, Some(250), Some(400), 1);
        assert!(s2.day.is_none());
        assert!(s2.row.unread, "first message from someone else after unread_after");
        assert_eq!(s2.row.run, Run::Starts, "unread divider starts a new run");
        assert!(cache.ended_calls.is_none(), "ended_calls stays unbuilt until a started call event is seen");

        let s3 = snap(&mut cache, &messages, 1, 3, Some(250), Some(400), 1);
        assert_eq!(s3.receipt_index.receipt(&messages, 3, Some(400)), Some(receipts::Receipt::Seen));

        let s4 = snap(&mut cache, &messages, 1, 4, Some(250), Some(400), 1);
        assert!(s4.day.is_some(), "new calendar day gets a day divider");
        assert!(!s4.row.unread, "already passed unread boundary");

        let s5 = snap(&mut cache, &messages, 1, 5, Some(250), Some(400), 1);
        assert!(s5.ended_call_folded, "started call folds into its ended event");
        assert!(cache.ended_calls.is_some());

        // Steady-state hit reuses cached rows without rebuilding; updating reads.until
        // refreshes only the receipt index while keeping cached row entries.
        let cached_rows_before = cache.rows.len();
        let s3_updated = snap(&mut cache, &messages, 1, 3, Some(250), Some(350), 1);
        assert_eq!(cache.rows.len(), cached_rows_before);
        assert_eq!(s3_updated.receipt_index.receipt(&messages, 3, Some(350)), Some(receipts::Receipt::Sent));

        assert!(Rc::ptr_eq(&s3.row, &s3_updated.row));
        let changed = snap(&mut cache, &messages, 1, 3, Some(250), Some(350), 2);
        assert!(!Rc::ptr_eq(&s3.row, &changed.row));

        // Bumping rev invalidates row entries and picks up mutated message content.
        messages[0].html = "<p>Edited</p>".into();
        let s0_edited = snap(&mut cache, &messages, 2, 0, Some(250), Some(350), 1);
        assert_ne!(s0_edited.row.content_hash, s0.row.content_hash);
        assert_eq!(cache.rows.len(), 1);

        // Changing unread_after invalidates cleanly even without a rev bump.
        let s2_read = snap(&mut cache, &messages, 2, 2, None, Some(350), 1);
        assert!(!s2_read.row.unread);
        assert_eq!(s2_read.row.run, Run::Later, "22 minutes after previous message without unread divider");
    }
}
