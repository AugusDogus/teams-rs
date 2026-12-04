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

use rune::{Color, Cursor, Drag, El, Phase, PointerPress, TextStyle, Tx, col, el, icon, row, text};
use teams_core::api::Change;
use teams_model::EventVm;
use teams_model::calendar::{self as cal, CalDrag, CardTint, Placement, Released, RsvpMark};

use super::{Press, ts};
use crate::avatar;
use crate::icons;
use crate::look::Look;
use crate::media::Pic;
use crate::state::Teams;

/// The point beside a press that the flyout's corner goes to, as the GPUI
/// app places it: right of the pointer and a little up, so the panel
/// doesn't take a double click's second press.
pub(super) const FLYOUT_OFFSET: (f32, f32) = (18.0, -12.0);

/// The zero-sized mark of where the last press on `key` landed, which the
/// flyout hangs from.
fn press_mark(s: &Teams, key: &str) -> Option<El> {
    let p = s.ui.cal.press.as_ref().filter(|p| p.key == key)?;
    Some(el().key(format!("{key}-press")).pin(Some(p.x + FLYOUT_OFFSET.0), Some(p.y + FLYOUT_OFFSET.1), None, None).size(0.0, 0.0).inert())
}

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

/// A line under a card's title (its time, its place).
fn detail(words: El, t: &Look) -> El {
    words.font(ts(10.5, 400.0)).color(t.secondary).truncate().shrink().min_w(0.0).pl(18.0)
}

/// The mark before an event's title.
fn rsvp_mark(e: &EventVm, hue: Color, t: &Look) -> El {
    let ring = col().size(13.0, 13.0).radius(6.5).center();
    match RsvpMark::of(e) {
        RsvpMark::Settled => ring.fill(hue).child(icon(&icons::CHECK, 9.0).color(t.canvas)),
        RsvpMark::Tentative => ring.border(1.0, hue).child(icon(&icons::CHECK, 9.0).color(hue)),
        RsvpMark::Waiting => ring.border(1.0, hue.alpha(hue.a * 0.8)),
    }
}

/// An event's card at `at` in day column `col` (`colw` points wide) of
/// the columns' row; `active` while it is carried or stretched.
pub fn timed(s: &Teams, e: &EventVm, at: Placement, day_col: usize, colw: f32, active: bool, t: &Look) -> El {
    let key = format!("evb-{}", e.id);
    let ours = s.event_is_ours(e);
    let hue = hue(e, t);
    let tint = CardTint::timed(e, active);
    let place = cal::card_place(e);
    let rows = at.rows(!place.is_empty());
    let mut title = row()
        .w_full()
        .min_w(0.0)
        .gap(5.0)
        .items_center()
        .child(rsvp_mark(e, hue, t))
        .child(title_text(e, ts(11.5, 600.0), t).key(format!("{key}-title")).truncate().grow(1.0).shrink().min_w(0.0));
    if rows.start_beside {
        title = title.child(text(e.start.map(|s| s.format("%-I:%M").to_string()).unwrap_or_default()).font(ts(10.5, 400.0)).color(t.secondary));
    }
    let mut card = col()
        .key(key.clone())
        .hover_group()
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .clip_rounded(5.0)
        .radius(5.0)
        .fill(hue.alpha(tint.fill))
        .hover(hover_over(hue, tint.fill, tint.hover))
        .cursor(Cursor::Pointer)
        .pl(8.0)
        .pr(5.0)
        .py(if rows.one_row { 2.0 } else { 4.0 })
        .gap(1.0)
        // The calendar's colour down the card's leading edge.
        .child(el().key(format!("{key}-edge")).pin(Some(0.0), Some(0.0), None, Some(0.0)).w(3.0).fill(hue.alpha(tint.bar)).inert())
        .child(title);
    if let Some(outline) = tint.outline {
        card = card.border(1.0, hue.alpha(outline));
    }
    if s.ui.cal.focus.as_deref() == Some(e.id.as_str()) {
        card = card.outline(2.0, -2.0, t.accent);
    }
    if rows.one_row {
        card = card.justify_center();
    }
    if rows.time {
        // A shared calendar's own events (the department's PTO) are
        // organized by the calendar itself: its picture says nothing.
        let avatar = at.shows_organizer(e).then(|| {
            let m = s.m.read();
            let id = m.calendar.organizer_ids.get(&e.organizer);
            let picture = id.and_then(|id| m.media.picture(&Pic::Avatar(id.clone())));
            avatar::person(&e.organizer, id.map_or(e.organizer.as_str(), String::as_str), picture.as_ref(), 16.0)
        });
        card = card.child(row().w_full().gap(4.0).items_center().child(detail(text(cal::card_range(e, at.room)), t).key(format!("{key}-time")).grow(1.0)).children(avatar));
    }
    if rows.place {
        card = card.child(detail(t.name(&place), t).key(format!("{key}-place")));
    }
    // Where the card sits in the columns' row: its lane's box, the card
    // inset in it so neighbours never touch.
    let (lane_left, lane_w) = at.lane_frac();
    let (left, top) = (colw * (day_col as f32 + lane_left), at.top + 1.0);
    let height = (at.height - 2.0).max(16.0);
    let ev = e.clone();
    card = card
        .on_drag(move |s: &mut Teams, d: &mut Drag, _: &mut Tx| s.drag_on_event(&ev, ours.then_some((left + 2.0, top, colw)), d))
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
                .on_drag(move |s: &mut Teams, d: &mut Drag, _: &mut Tx| s.stretch_event(&ev, day_col, top_edge, grip_top, d));
            if !top_edge {
                grip = grip.child(el().size(18.0, 3.0).radius(1.5).fill(t.secondary.alpha(0.7)).group_opacity(0.0, 1.0));
            }
            card = card.child(grip);
        }
    }
    card = card.children(press_mark(s, &key));
    row().pin(Some(left), Some(top), None, None).size(colw * lane_w, height).px(2.0).child(card)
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
    pressable(s, chip, e, key)
}

/// A row in a month's day, as Google's month reads (and the GPUI app's):
/// an all-day event a bar in its calendar's colour, a timed one its
/// colour's dot and start before the subject.
pub fn month_row(s: &Teams, e: &EventVm, key: &str, t: &Look) -> El {
    let hue = hue(e, t);
    let fill = if e.all_day { 0.18 } else { 0.0 };
    let mut chip = row().key(key).w_full().gap(4.0).items_center().px(4.0).radius(2.0).fill(hue.alpha(fill)).hover(hover_over(hue, fill, 0.26)).cursor(Cursor::Pointer);
    if !e.all_day {
        let start = e.start.map(|s| s.format("%-I:%M").to_string()).unwrap_or_default();
        let start = if e.cancelled { text(start.clone()).strike(0, start.len(), None) } else { text(start) };
        chip = chip.child(el().size(6.0, 6.0).radius(3.0).fill(hue)).child(start.font(ts(11.0, 400.0)).color(t.secondary));
    }
    chip = chip.child(title_text(e, ts(11.0, 400.0), t).truncate().shrink().min_w(0.0));
    pressable(s, chip, e, key)
}

/// `chip` (keyed `key`) opening `e`'s flyout on a press beside where it
/// landed, and its dialog on a double press.
fn pressable(s: &Teams, chip: El, e: &EventVm, key: &str) -> El {
    let (ev, ev2, k, k2) = (e.clone(), e.clone(), key.to_owned(), key.to_owned());
    let chip = if s.ui.cal.focus.as_deref() == Some(e.id.as_str()) {
        chip.outline(2.0, -2.0, Look::current().accent)
    } else {
        chip
    };
    chip.on_drag(move |s: &mut Teams, d: &mut Drag, _: &mut Tx| {
        if d.phase == Phase::Down {
            // A press of its own: whatever a gesture before it let go of
            // is no part of it.
            s.ui.cal.just_dragged = false;
            s.ui.cal.press = Some(Press { key: k.clone(), x: d.x, y: d.y });
        }
    })
    .on_press(move |s: &mut Teams| s.event_pressed(&ev, &k2))
    .on_double_press(move |s: &mut Teams| s.open_event(ev2.clone()))
    .children(press_mark(s, key))
}

impl Teams {
    /// A gesture on an event's card: the press is noted for its flyout;
    /// one of the user's own (`grab`: the card's corner in the columns'
    /// row, and a column's width) is picked up to carry, and moves once
    /// the pointer has, to the day and quarter hour under it.
    fn drag_on_event(&mut self, e: &EventVm, grab: Option<(f32, f32, f32)>, d: &mut Drag) {
        match d.phase {
            Phase::Down => {
                // A press of its own: a carry let go off the card before it
                // had no press after it to take its mark.
                self.ui.cal.just_dragged = false;
                self.ui.cal.press = Some(Press { key: format!("evb-{}", e.id), x: d.x, y: d.y });
                self.ui.cal.grab = None;
                if let Some((left, top, colw)) = grab
                    && d.clicks == 1
                {
                    self.ui.cal.grab = Some((left + d.x, top + d.y, colw));
                    self.ui.cal.drag = CalDrag::carry(e, cal::minute_at(top + d.y));
                }
            }
            Phase::Move => {
                let Some((x, y, colw)) = self.ui.cal.grab else { return };
                let (start, _) = self.ui.cal.range();
                let days = self.ui.cal.view.columns();
                let (px, py) = (x + d.dx, y + d.dy);
                if colw <= 0.0 || px < 0.0 || px >= colw * days as f32 {
                    return;
                }
                let col = ((px / colw).floor() as i64).clamp(0, days - 1) as usize;
                if let Some(drag) = self.ui.cal.drag.as_mut() {
                    drag.follow(start, col, cal::minute_at(py));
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
    /// edge follows the pointer by quarter hours.
    fn stretch_event(&mut self, e: &EventVm, col: usize, top: bool, grip_top: f32, d: &mut Drag) {
        match d.phase {
            Phase::Down => {
                d.data = grip_top + d.y;
                self.ui.cal.drag = CalDrag::resize(e, col, top);
            }
            Phase::Move => {
                let (start, _) = self.ui.cal.range();
                if let Some(drag) = self.ui.cal.drag.as_mut() {
                    drag.follow(start, col, cal::minute_at(d.data + d.dy));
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

    /// An event carried or stretched to `start`–`end`: the live copy shows
    /// it there at once and asks Exchange (quietly, as the official
    /// client's drag does), what is held dropped and the grid loading
    /// again after; anywhere else
    /// it stays where it was, and the notice says why.
    pub(super) fn move_event(&mut self, event_id: String, start: chrono::NaiveDateTime, end: chrono::NaiveDateTime, what: &'static str) {
        if self.held(Change::Other).is_none() {
            let c = &mut self.m.write().calendar;
            for e in c.events.iter_mut().chain(c.own.iter_mut()).chain(c.shared.iter_mut()).filter(|e| e.id == event_id) {
                e.start = start.and_local_timezone(chrono::Local).single();
                e.end = end.and_local_timezone(chrono::Local).single();
            }
        }
        self.write(what, Change::Other, move |client| async move { client.move_event_quietly(&event_id, start, end).await }, |s: &mut Teams, _, _| {
            s.calendar_changed();
            true
        });
    }

    /// A press on event `e`'s card or row (keyed `key`): its flyout opens
    /// beside where the press landed, its details asked for. The release
    /// that ended a carry on the card is no press (each gesture's Down
    /// clears the mark first, so it never outlives its own press).
    pub fn event_pressed(&mut self, e: &EventVm, key: &str) {
        if std::mem::take(&mut self.ui.cal.just_dragged) {
            return;
        }
        self.ui.cal.focus = Some(e.id.clone());
        self.open_event_flyout(e.clone(), key);
    }
}
