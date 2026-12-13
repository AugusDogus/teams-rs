//! The sidebar's stack of meetings about to start, above its footer, as
//! the GPUI app's (`render_activity_stack` in `src/ui/sidebar.rs`, fed by
//! `meeting_cards`): collapsed, the soonest card in front with the next
//! two peeking out above it, inset; under the pointer the stack fans out
//! into a list of up to five, with "N more in Activity" over them. A card
//! opens its event; under the pointer it offers Snooze, Join and its
//! dismiss, which act as the press goes down. Only meetings are here,
//! which can't wait for a look at Activity: the rest of the activity is
//! there, the bell's dot saying when it's new, and what of it asks
//! something of you is listed over the chats (`waiting.rs`).

use rune::{El, TextStyle, Tx, col, el, icon, row, text};
use rune_kit::ControlSize;
use teams_model::activity::{ActivityCard, CardKind};

use crate::icons;
use crate::look::{self, Look};
use crate::reminders::{acts_on_press_down, pill_sized, snooze_pill_sized};
use crate::state::Teams;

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
    /// The stack's first `n` cards, soonest first: the meetings about to
    /// start.
    pub fn activity_cards(&self, n: usize) -> Vec<ActivityCard> {
        let mut cards = self.meeting_cards();
        cards.truncate(n);
        cards
    }

    /// How many cards the stack holds: the meetings ringing.
    pub fn activity_card_count(&self) -> usize {
        self.ringing_alert_count()
    }

    /// A card pressed: its meeting's reminder opens the event.
    pub fn open_activity_card(&mut self, id: &str, _tx: &mut Tx) {
        if let Some(event) = id.strip_prefix("meeting:") {
            self.open_meeting_alert(event);
        }
    }

    /// A card's dismiss: its meeting's reminder put away.
    pub fn dismiss_activity_card(&mut self, id: &str) {
        if let Some(event) = id.strip_prefix("meeting:") {
            self.dismiss_meeting_alert(event);
        }
        if self.ui.activity.hovered_card.as_deref() == Some(id) {
            self.ui.activity.hovered_card = None;
        }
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
        // (Its words brighten under the pointer, as the GPUI app's.)
        let line = text(format!("{more} more in Activity")).font(t.kit.ty.small).color(t.tertiary).group_color(t.text);
        stack = stack.child(
            row()
                .key("activity-stack-more")
                .role("button")
                .label(format!("{more} more in Activity"))
                .hover_group()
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

/// One card: the calendar's mark, the meeting's subject and when it
/// starts; on hover in the open stack, Snooze, Join and its dismiss.
fn card_el(s: &Teams, card: &ActivityCard, open: bool, t: &Look) -> El {
    let hovered = s.ui.activity.hovered_card.as_deref() == Some(card.id.as_str());
    debug_assert!(card.kind == CardKind::Meeting, "the stack holds meetings only");
    let face = col().size(20.0, 20.0).radius(10.0).fill(t.accent.alpha(0.18)).center().child(icon(&icons::CALENDAR, 12.0).color(t.accent));
    // A meeting's subject is a name in streamer mode.
    let line = t.name(&card.line);
    let mut words = col().grow(1.0).min_w(0.0).gap(1.0).child(line.key(format!("activity-line-{}", card.id)).font(LINE).color(t.text).truncate());
    if !card.preview.is_empty() {
        words = words.child(text(&card.preview).font(PREVIEW).color(t.tertiary).truncate());
    }
    // Under the pointer in the open stack, its buttons, in the row after
    // its words (which end before them at any width): Snooze and Join,
    // then the dismiss, an opaque chip (`chrome::chip`) as the GPUI app's
    // is. Pinned over the row they covered the words, and the kit's
    // neutral fill is a wash the words showed through (Augie,
    // 2026-12-10); the GPUI app's own are opaque and smaller.
    let k = &t.kit;
    let mut actions = Vec::new();
    if hovered && open {
        let event_id = card.id.trim_start_matches("meeting:").to_owned();
        actions.push(snooze_pill_sized(format!("meeting-snooze-{}", card.id), &event_id, ControlSize::Small, t));
        // Join and the dismiss act on the press, as Snooze opens on it.
        actions.push(acts_on_press_down(pill_sized(format!("meeting-join-{}", card.id), "Join", &icons::VIDEO, true, ControlSize::Small, t), move |s: &mut Teams| s.join_meeting_alert(&event_id)));
        let id = card.id.clone();
        actions.push(acts_on_press_down(crate::chrome::chip(t, k.glyph.close, 24.0, "Dismiss").key(format!("activity-dismiss-{}", card.id)), move |s: &mut Teams| s.dismiss_activity_card(&id)));
    }
    let actions = (!actions.is_empty()).then(|| row().gap(4.0).items_center().shrink_by(0.0).mr(-2.0).children(actions));
    let body = row().w_full().h_full().px(10.0).gap(8.0).items_center().child(face).child(words).children(actions);
    let (opened, hover_id) = (card.id.clone(), card.id.clone());
    // A card on the kit's first layer, lit under the pointer as its rows
    // are (opaque, over the cards behind it).
    col()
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
        .on_press(move |s: &mut Teams, tx: &mut rune::Tx| s.open_activity_card(&opened, tx))
        .child(body)
}
