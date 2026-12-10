//! The sidebar's stack of unread activity, above its footer, as the GPUI
//! app's (`render_activity_stack` in `src/ui/sidebar.rs`): collapsed, the
//! newest card in front with the next two peeking out above it, inset;
//! under the pointer the stack fans out into a list of up to five, with
//! "N more in Activity" over them. A card opens what it is about; its
//! dismiss, on hover, marks it read (a change on the service, held with a
//! notice where this copy may not make it). Meetings about to start head
//! the stack, as the calendar's reminders give them (`reminders.rs`), with
//! Snooze and Join beside their dismiss.

use rune::{El, TextStyle, Tx, col, el, icon, row, text};
use teams_model::activity::{ActivityCard, CardKind};
use teams_model::vm::rel_time;

use super::Asked;
use crate::avatar;
use crate::icons;
use crate::look::{self, Look};
use crate::media::Pic;
use crate::reminders::{pill, snooze_pill};
use crate::state::{Pane, Teams};

const CARD_H: f32 = 54.0;
const GAP: f32 = 6.0;
const PEEK: f32 = 12.0;
const PEEK_INSET: f32 = 7.0;
const COLLAPSED_SHOWN: usize = 3;
const EXPANDED_SHOWN: usize = 5;

/// A card's line and preview: the kit's `text_xsmall` and its medium.
const LINE: TextStyle = look::SECTION;
const PREVIEW: TextStyle = look::SMALL;

impl Teams {
    /// The stack's first `n` cards, newest first: the meetings about to
    /// start, then the unread activities. Only those are made (each looks
    /// its chat up in the sidebar), however many the feed has unread.
    pub fn activity_cards(&self, n: usize) -> Vec<ActivityCard> {
        let mut cards = self.meeting_cards();
        cards.truncate(n);
        let room = n - cards.len();
        cards.extend(self.m.read().activity.rows.iter().filter(|a| !a.read).take(room).map(|a| {
            let one_on_one = self.m.read().sidebar.find(&a.thread_id).is_some_and(|c| c.user_id.is_some());
            a.card(one_on_one, &self.activity_place(a))
        }));
        cards
    }

    /// How many cards the stack holds: the meetings ringing and the unread
    /// activities.
    pub fn activity_card_count(&self) -> usize {
        self.ringing_alert_count() + self.activity_unread()
    }

    /// A card pressed: a meeting's reminder, or an activity opened (and so
    /// read).
    pub fn open_activity_card(&mut self, id: &str, tx: &mut Tx) {
        match id.strip_prefix("meeting:") {
            Some(event) => self.open_meeting_alert(event),
            None => self.open_activity(id, tx),
        }
    }

    /// A card's dismiss: a meeting's reminder put away, or an activity
    /// marked read, as the user asked.
    pub fn dismiss_activity_card(&mut self, id: &str) {
        match id.strip_prefix("meeting:") {
            Some(event) => self.dismiss_meeting_alert(event),
            None => {
                self.mark_activity_read(id, Asked::ByUser);
            }
        }
        if self.ui.activity.hovered_card.as_deref() == Some(id) {
            self.ui.activity.hovered_card = None;
        }
    }

    /// The faces the stack shows: its first cards' actors.
    pub(crate) fn stack_faces(&self) -> Vec<Pic> {
        self.activity_cards(EXPANDED_SHOWN).into_iter().filter(|c| c.kind == CardKind::Activity && !c.actor_id.is_empty()).map(|c| Pic::Avatar(c.actor_id)).collect()
    }
}

/// The stack, while any card is in it.
pub fn stack(s: &Teams, t: &Look) -> Option<El> {
    let count = s.activity_card_count();
    if count == 0 {
        return None;
    }
    let open = s.ui.activity.stack_open;
    let cards = s.activity_cards(if open { EXPANDED_SHOWN } else { COLLAPSED_SHOWN });
    let shown = cards.len();
    let more = count.saturating_sub(shown);
    let height = if open { shown as f32 * (CARD_H + GAP) - GAP + if more > 0 { 22.0 } else { 0.0 } } else { CARD_H + (shown as f32 - 1.0) * PEEK };
    let mut stack = el()
        .key("activity-stack")
        .w_full()
        .h(height)
        .on_hover_change(|s: &mut Teams, inside, _| {
            s.ui.activity.stack_open = inside;
            if !inside {
                s.ui.activity.hovered_card = None;
            }
        });
    // Back to front, so the newest paints on top.
    for (i, card) in cards.iter().enumerate().rev() {
        let (bottom, inset) = if open { (i as f32 * (CARD_H + GAP), 0.0) } else { (i as f32 * PEEK, i as f32 * PEEK_INSET) };
        stack = stack.child(card_el(s, card, open, t).pin(Some(inset), None, Some(inset), Some(bottom)));
    }
    if open && more > 0 {
        let line = text(format!("{more} more in Activity")).font(t.kit.ty.small).color(t.tertiary);
        stack = stack.child(
            row()
                .key("activity-stack-more")
                .h(18.0)
                .justify_center()
                .items_center()
                .child(line)
                .on_press(|s: &mut Teams| s.show_view(teams_model::AppView::Activity))
                .pin(Some(0.0), Some(0.0), Some(0.0), None),
        );
    }
    Some(col().w_full().px(10.0).pt(6.0).pb(8.0).child(stack))
}

/// The room a card's words leave its dismiss: the button and its inset,
/// less the card's own padding.
const DISMISS_ROOM: f32 = 30.0;

/// One card: the actor's face (a meeting's calendar mark), its line and
/// preview, how long ago; on hover in the open stack, its dismiss.
fn card_el(s: &Teams, card: &ActivityCard, open: bool, t: &Look) -> El {
    let hovered = s.ui.activity.hovered_card.as_deref() == Some(card.id.as_str());
    let meeting = card.kind == CardKind::Meeting;
    let face = if meeting {
        col().size(20.0, 20.0).radius(10.0).fill(t.accent.alpha(0.18)).center().child(icon(&icons::CALENDAR, 12.0).color(t.accent))
    } else {
        let picture = s.m.read().media.picture(&Pic::Avatar(card.actor_id.clone()));
        avatar::person(&card.actor, &card.actor_id, picture.as_ref(), 20.0)
    };
    // In streamer mode the actor leading the line, and a meeting's
    // subject, are names.
    let line = match card.line.strip_prefix(card.actor.as_str()) {
        _ if !t.streamer => text(&card.line),
        Some(rest) if !card.actor.is_empty() => row().min_w(0.0).child(t.name(&card.actor).font(LINE).color(t.text)).child(text(rest).font(LINE).color(t.text).truncate().shrink()),
        _ => t.name(&card.line),
    };
    let mut words = col().grow(1.0).min_w(0.0).gap(1.0).child(line.key(format!("activity-line-{}", card.id)).font(LINE).color(t.text).truncate());
    if !card.preview.is_empty() {
        words = words.child(text(t.scrubbed(&s.known_names(Pane::Main), &card.preview).into_owned()).font(PREVIEW).color(t.tertiary).truncate());
    }
    // The text ends before the card's buttons: a meeting card's three,
    // or the dismiss alone, which takes the age's place (the GPUI app's
    // words run on under its opaque dismiss and are cut by its edge).
    // Under the kit's neutral button they showed through (Augie,
    // 2026-12-10).
    if hovered && open {
        words = words.pr(if meeting { 150.0 } else { DISMISS_ROOM });
    }
    let age = (!hovered && !meeting).then(|| rel_time(&card.when)).flatten().map(|age| text(age).font(look::AGE).color(t.tertiary));
    let body = row().w_full().h_full().px(10.0).gap(8.0).items_center().child(face).child(words).children(age);
    let (opened, hover_id) = (card.id.clone(), card.id.clone());
    // A card on the kit's first layer, lit under the pointer as its rows
    // are (opaque, over the cards behind it).
    let k = &t.kit;
    let mut c = col()
        .key(format!("activity-card-{}", card.id))
        .h(CARD_H)
        .radius(k.radius.xl)
        .border(1.0, k.c.border_muted)
        .fill(if hovered { k.on(k.c.hover, k.c.layer_01) } else { k.c.layer_01 })
        .clip_rounded(k.radius.xl)
        .on_hover_change(move |s: &mut Teams, inside, _| {
            if inside {
                s.ui.activity.hovered_card = Some(hover_id.clone());
            } else if s.ui.activity.hovered_card.as_deref() == Some(hover_id.as_str()) {
                s.ui.activity.hovered_card = None;
            }
        })
        .on_press_tx(move |s: &mut Teams, tx| s.open_activity_card(&opened, tx))
        .child(body);
    // A meeting's Snooze and Join, beside its Dismiss.
    if hovered && open && meeting {
        let event_id = card.id.trim_start_matches("meeting:").to_owned();
        let snooze = snooze_pill(format!("meeting-snooze-{}", card.id), &event_id, t);
        let join = pill(format!("meeting-join-{}", card.id), "Join", &icons::VIDEO, true, t).on_press(move |s: &mut Teams| s.join_meeting_alert(&event_id));
        c = c.child(row().gap(4.0).child(snooze).child(join).pin(None, Some(15.0), Some(40.0), None));
    }
    if hovered && open {
        let id = card.id.clone();
        // The GPUI app's (`sidebar.rs`'s `render_activity_stack`): 26
        // points square, 6 round, on the card's own resting ground, opaque,
        // lit as a sidebar row is under the pointer. The kit's neutral
        // button here was a wash the card's words showed through.
        let dismiss = row()
            .key(format!("activity-dismiss-{}", card.id))
            .role("button")
            .label("Dismiss")
            .help("Dismiss")
            .size(26.0, 26.0)
            .radius(6.0)
            .center()
            .fill(k.c.layer_01)
            .hover(k.on(t.sidebar_item, k.c.layer_01))
            .child(icon(k.glyph.close, 13.0).color(t.secondary))
            .on_press(move |s: &mut Teams| s.dismiss_activity_card(&id))
            .pin(None, Some(13.0), Some(8.0), None);
        c = c.child(dismiss);
    }
    c
}
