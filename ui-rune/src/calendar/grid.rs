//! The Day, Work week and Week views, as the GPUI app's `render_time_grid`
//! draws them: the days across the top (today's cell tinted under a bar
//! in the accent, its date a filled circle, the dates of days gone by
//! dimmed), the all-day band under them (its bars in lanes, folding past
//! six into a "+N" per day until expanded), and the hours down a
//! scrolling body, its labels on their lines, today's column tinted, the
//! hours outside the working week hatched, the events as cards side by
//! side where they overlap, the window being blocked out, and the now line
//! across the days with a pill on the axis and a dot on today.
//!
//! The day columns are one row ([`super::COLS`]) whose laid-out width
//! (`Cx::layout_size`) places the cards and turns a point into a day and a
//! minute, so a card carried to another day keeps its element.

use chrono::{Duration, NaiveDate};
use rune::{Cursor, Cx, Drag, El, Phase, ScrollSpec, Tx, col, el, icon, row, text};
use teams_model::calendar::{self as cal, ALLDAY_MAX_LANES, ALLDAY_ROW_H, GUTTER_W};

use super::card::Spot;
use super::{BODY, COLS, TODAY_TINT, conflict, ts};
use crate::icons;
use crate::look::Look;
use crate::state::Teams;

pub(crate) const DRAFT_SLOT: &str = "cal-draft-slot";

/// The time grid of `days` columns from `start`.
pub fn view(s: &Teams, start: NaiveDate, days: i64, cx: &mut Cx<Teams>) -> El {
    let t = Look::current();
    let today = s.ui.cal.today();
    let cols_w = cx.layout_size(COLS).map_or(0.0, |[w, _]| w);
    let body = col().key(BODY).w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(
        row().key("cal-grid").w_full().items_start().child(gutter(s, start, days, &t)).child(columns(s, start, days, cols_w, &t)),
    );
    // Middle-click autoscroll, as the other long lists have it (no
    // scrollbar, as the GPUI app's grid has none: its offset is watched).
    let surface = crate::scrollbar::Surface::CalendarGrid;
    let body = crate::scrollbar::watch(s, surface, crate::autoscroll::on_middle(s, surface, body));
    col().key("calendar").w_full().grow(1.0).min_h(0.0).child(header(start, days, today, &t)).children(all_day(s, start, days, &t)).child(body)
}

/// A hairline `w` × `h` at `(left, top)`.
fn line(left: f32, top: f32, w: f32, h: f32, color: rune::Color) -> El {
    el().pin(Some(left), Some(top), None, None).size(w, h).fill(color).inert()
}

/// The days' names and dates: today's cell tinted under a bar in the
/// accent, as the official client marks it, its name in the accent and its
/// date a filled circle; the dates of days gone by dimmed.
fn header(start: NaiveDate, days: i64, today: NaiveDate, t: &Look) -> El {
    let mut header = row().key("cal-days").w_full().child(el().w(GUTTER_W));
    for i in 0..days {
        let day = start + Duration::days(i);
        let is_today = day == today;
        let name = text(day.format("%a").to_string()).font(ts(11.0, if is_today { 600.0 } else { 400.0 })).color(if is_today { t.accent_text } else { t.tertiary });
        let ink = if is_today {
            t.on_accent
        } else if day < today {
            t.tertiary
        } else {
            t.text
        };
        let date = col().key(format!("cal-date-{i}")).size(30.0, 30.0).radius(15.0).center().child(text(day.format("%-d").to_string()).font(ts(16.0, 600.0)).color(ink));
        let mut cell = col().key(format!("cal-day-{i}")).grow(1.0).min_w(0.0).items_center().py(8.0).gap(1.0);
        cell = if is_today {
            cell.fill(t.accent.alpha(TODAY_TINT * 2.0))
                .child(el().key("cal-today-bar").pin(Some(0.0), Some(0.0), Some(0.0), None).h(3.0).fill(t.accent).inert())
                .child(name)
                .child(date.fill(t.accent))
        } else {
            cell.child(name).child(date)
        };
        header = header.child(cell);
    }
    col().w_full().child(header).child(el().w_full().h(1.0).fill(t.border))
}

/// The all-day band, when any all-day event falls in the days shown.
fn all_day(s: &Teams, start: NaiveDate, days: i64, t: &Look) -> Option<El> {
    let m = s.m.read();
    let (bars, lanes) = cal::all_day_bars(&m.calendar.events, start, days);
    if bars.is_empty() {
        return None;
    }
    let expanded = s.ui.cal.allday_expanded;
    let folded = cal::all_day_folded(lanes, expanded);
    let hidden = cal::all_day_hidden(&bars, days, folded);
    let mut band = col().key("allday-band").grow(1.0).min_w(0.0).h(cal::all_day_band_h(lanes, folded));
    // The columns' dividers, under the bars, today's strip tinted.
    let today = s.ui.cal.today();
    let mut dividers = row().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).inert();
    for i in 0..days {
        let strip = row().grow(1.0).h_full().justify_end().child(el().w(1.0).h_full().fill(t.border));
        dividers = dividers.child(if start + Duration::days(i) == today { strip.key("allday-today").fill(t.accent.alpha(TODAY_TINT)) } else { strip });
    }
    band = band.child(dividers);
    for bar in bars.iter().filter(|b| !folded || b.lane < ALLDAY_MAX_LANES) {
        let span = (bar.last - bar.first + 1) as f32 / days as f32;
        let key = format!("eva-{}-{}", bar.event.id, bar.first);
        let chip = super::card::all_day_chip(s, bar.event, bar.before, bar.after, &key, t);
        band = band.child(
            row()
                .pin(Some(0.0), Some(2.0 + bar.lane as f32 * ALLDAY_ROW_H), Some(0.0), None)
                .h(ALLDAY_ROW_H - 2.0)
                .child(el().w_frac(bar.first as f32 / days as f32))
                .child(col().w_frac(span).h_full().px(2.0).child(chip)),
        );
    }
    if folded {
        let mut more = row().pin(Some(0.0), Some(2.0 + ALLDAY_MAX_LANES as f32 * ALLDAY_ROW_H), Some(0.0), None).h(ALLDAY_ROW_H - 2.0);
        for (i, n) in hidden.iter().enumerate() {
            let cell = col().key(format!("allday-more-{i}")).grow(1.0).min_w(0.0).h_full().px(2.0);
            more = more.child(if *n > 0 {
                cell.cursor(Cursor::Pointer).on_press(|s: &mut Teams| s.ui.cal.allday_expanded = true).child(
                    col().w_full().h_full().radius(4.0).fill(t.sidebar_item).center().child(text(format!("+{n}")).font(ts(11.0, 400.0)).color(t.secondary)),
                )
            } else {
                cell
            });
        }
        band = band.child(more);
    }
    let can_fold = lanes > ALLDAY_MAX_LANES;
    let mut label = row().key("allday-gutter").w(GUTTER_W).py(4.0).pr(8.0).justify_end().items_center().gap(3.0);
    // A gutter that folds brightens its words under the pointer.
    let words = text("all day").font(ts(10.0, 400.0)).color(t.tertiary);
    let words = if can_fold {
        let chevron = if expanded { &icons::CHEVRON_DOWN } else { &icons::CHEVRON_RIGHT };
        label = label.hover_group().cursor(Cursor::Pointer).on_press(|s: &mut Teams| s.ui.cal.allday_expanded = !s.ui.cal.allday_expanded).child(icon(chevron, 10.0).color(t.tertiary));
        words.group_color(t.text)
    } else {
        words
    };
    label = label.child(words);
    Some(col().w_full().child(row().w_full().items_start().child(label).child(band)).child(el().w_full().h(1.0).fill(t.border)))
}

/// The hour labels down the left, each on its line (midnight's goes
/// without), and the time now as a pill where the now line crosses.
fn gutter(s: &Teams, start: NaiveDate, days: i64, t: &Look) -> El {
    let hour_h = s.hour_h();
    let mut gutter = col().key("cal-gutter").w(GUTTER_W).h(24.0 * hour_h);
    for h in 1..24u32 {
        gutter = gutter.child(text(cal::format_hour(h)).font(ts(10.0, 400.0)).color(t.tertiary).pin(None, Some(h as f32 * hour_h - 7.0), Some(8.0), None));
    }
    let now = s.ui.cal.now;
    if (0..days).any(|i| start + Duration::days(i) == now.date()) {
        let frac = cal::hour_of(now.time());
        gutter = gutter.child(
            row()
                .key("cal-now-pill")
                .pin(None, Some(frac * hour_h - 9.0), Some(4.0), None)
                .px(5.0)
                .h(18.0)
                .radius(4.0)
                .fill(t.inverse)
                .items_center()
                .child(text(now.format("%-I:%M %p").to_string()).font(ts(10.0, 600.0)).color(t.on_inverse)),
        );
    }
    gutter
}

/// The day columns: the hatching, the hour lines, the events, the window
/// being blocked out and the now line. A press on empty time begins
/// blocking out a window.
fn columns(s: &Teams, start: NaiveDate, days: i64, cols_w: f32, t: &Look) -> El {
    let hour_h = s.hour_h();
    let m = s.m.read();
    let colw = if days > 0 { cols_w / days as f32 } else { 0.0 };
    let mut cols = row().key(COLS).grow(1.0).min_w(0.0).h(24.0 * hour_h).on_drag(|s: &mut Teams, d: &mut Drag, tx: &mut Tx| s.drag_on_empty_time(d, tx.mods().alt));
    // Today's column, tinted.
    if let Some(i) = (0..days).find(|i| start + Duration::days(*i) == s.ui.cal.today()) {
        cols = cols.child(el().key("cal-today-col").pin(Some(i as f32 * colw), Some(0.0), None, None).size(colw, 24.0 * hour_h).fill(t.accent.alpha(TODAY_TINT)).inert());
    }
    // Outside the working week, hatched.
    if let Some(work) = &s.m.read().calendar.work {
        for i in 0..days {
            let day = start + Duration::days(i);
            for (n, (from, to)) in cal::off_hours(work, day).into_iter().enumerate() {
                let top = from as f32 / 60.0 * hour_h;
                cols = cols.child(super::hatch::stretch(t, format!("cal-off-{i}-{n}"), i as f32 * colw, top, colw, (to - from) as f32 / 60.0 * hour_h));
            }
        }
    }
    // Hour lines, a fainter one at each half hour, and the days' dividers.
    for h in 0..24 {
        cols = cols.child(line(0.0, h as f32 * hour_h, cols_w, 1.0, t.border));
        cols = cols.child(line(0.0, h as f32 * hour_h + hour_h / 2.0, cols_w, 1.0, t.border.alpha(t.border.a * 0.4)));
    }
    for i in 1..=days {
        cols = cols.child(line(i as f32 * colw - 1.0, 0.0, 1.0, 24.0 * hour_h, t.border));
    }
    // The now line, across today alone and under its cards: a card it
    // crosses draws it again over its own ground and under its words, so
    // a meeting that is on is crossed by it and its name is still read.
    // (The time on the axis says where it is from any other day.)
    let now = s.ui.cal.now;
    let today = (0..days).find(|i| start + Duration::days(*i) == now.date());
    let now_y = cal::hour_of(now.time()) * hour_h;
    if let Some(i) = today {
        cols = cols.child(el().key("cal-now").pin(Some(i as f32 * colw), Some(now_y), None, None).size(colw, 2.0).fill(t.accent).inert());
    }
    // An event being stretched or carried shows where it is going.
    let in_flight = s.ui.cal.drag.as_ref().and_then(|d| d.in_flight()).map(|(id, a, b)| (id.to_owned(), a, b));
    for i in 0..days {
        let day = start + Duration::days(i);
        let mut on_day = cal::events_on(&m.calendar.events, day);
        let moving = in_flight.as_ref().and_then(|(id, a, b)| {
            on_day.retain(|e| e.id != *id);
            (a.date() == day).then(|| m.calendar.events.iter().find(|e| e.id == *id)).flatten().map(|e| teams_model::EventVm {
                start: a.and_local_timezone(chrono::Local).single(),
                end: b.and_local_timezone(chrono::Local).single(),
                ..e.clone()
            })
        });
        on_day.extend(moving.iter());
        // (A cancelled meeting at the time of one still on takes no room
        // from it: that one's sheet names it.)
        let timed = conflict::set_aside_cancelled(cal::timed_hours(&on_day, day));
        let laid = cal::lay_out_lanes(&timed);
        // Meetings that overlap stand side by side where the column has
        // the width, each a card of its own; lanes too narrow to read
        // stack in one block, a conflict being one thing to settle. (Not
        // while a window is being drawn in the day.)
        let drawing = s.ui.cal.drag.as_ref().and_then(|d| d.blocked_out()).is_some_and(|(c, ..)| c == i as usize);
        let blocks = if !drawing && conflict::stacks(&laid, colw) { conflict::blocks(&laid) } else { Vec::new() };
        for (n, block) in blocks.iter().enumerate() {
            cols = cols.child(block.view(i as usize, n, colw, hour_h, t));
        }
        // (The card the keyboard is on, or whose sheet is open, is drawn
        // last: its ring stands over its neighbours.)
        let mut on_top: Vec<El> = Vec::new();
        let mut stacked = vec![0usize; blocks.len()];
        for &(lane, lanes, (sf, ef, e)) in &laid {
            let active = in_flight.as_ref().is_some_and(|(id, ..)| *id == e.id);
            let room = match (days >= 7, lanes) {
                // Side by side with room to read: a card as any other.
                (_, 2..) if colw / (lanes as f32) >= conflict::SIDE_BY_SIDE_MIN_W => cal::Room::Narrow,
                (_, 2..) => cal::Room::Cramped,
                (true, _) => cal::Room::Narrow,
                _ => cal::Room::Wide,
            };
            let picked = s.ui.cal.focus.as_deref() == Some(e.id.as_str()) || s.event_sheet_open(&e.id);
            let shares_time = !e.cancelled && laid.iter().any(|&(_, _, (from, to, other))| other.id != e.id && !other.cancelled && from < ef && sf < to);
            let slot = (lanes > 1).then(|| blocks.iter().position(|block| block.holds(sf))).flatten();
            let at = match slot {
                // A meeting in a conflict is a row of its block.
                Some(ix) => {
                    let nth = stacked[ix];
                    stacked[ix] += 1;
                    let (top, height, lines) = blocks[ix].row(nth, &laid, colw, hour_h);
                    Spot { top, height: height.max(14.0), lane: 0, lanes: 1, room: cal::Room::Cramped, width: colw, conflict: Some((lines, nth)), picked, shares_time: false }
                }
                None => Spot { top: sf * hour_h, height: ((ef - sf) * hour_h).max(cal::CARD_MIN_H), lane, lanes, room, width: colw / lanes.max(1) as f32, conflict: None, picked, shares_time },
            };
            let card = super::card::timed(s, e, at, i as usize, colw, active, t);
            if picked {
                on_top.push(card);
            } else {
                cols = cols.child(card);
            }
        }
        cols = cols.children(on_top);
        // The window being blocked out.
        if let Some((c, a, b)) = s.ui.cal.drag.as_ref().and_then(|d| d.blocked_out())
            && c == i as usize
        {
            let label = format!("{} – {}", cal::format_minute(a), cal::format_minute(b));
            cols = cols.child(
                col()
                    .key("cal-blocking")
                    .pin(Some(i as f32 * colw + 2.0), Some(a as f32 / 60.0 * hour_h), None, None)
                    .size((colw - 4.0).max(0.0), (b - a) as f32 / 60.0 * hour_h)
                    .radius(5.0)
                    .fill(t.accent.alpha(0.22))
                    .border(1.0, t.accent)
                    .px(4.0)
                    .py(1.0)
                    .inert()
                    .child(text(label).font(ts(11.0, 600.0)).color(t.text)),
            );
        }
    }
    if let Some((from, to)) = s.ui.layers.new_event_form.as_ref().and_then(|form| form.compact_at) {
        let day = from.date();
        let column = (day - start).num_days();
        if (0..days).contains(&column) {
            let top = cal::hour_of(from.time()) * hour_h;
            let hours = (to - from).num_minutes() as f32 / 60.0;
            let height = (hours * hour_h).clamp(0.0, 24.0 * hour_h - top);
            let label = format!("{} – {}", from.format("%-I:%M %p"), to.format("%-I:%M %p"));
            cols = cols.child(
                col().key(DRAFT_SLOT)
                    .pin(Some(column as f32 * colw + 2.0), Some(top), None, None)
                    .size((colw - 4.0).max(0.0), height)
                    .radius(5.0).fill(t.accent.alpha(0.22)).border(1.0, t.accent).px(4.0).py(1.0).inert()
                    .child(text(label).font(ts(11.0, 600.0)).color(t.text).truncate()),
            );
        }
    }
    // The now line's dot marks today's column, over its cards.
    if let Some(i) = today {
        cols = cols.child(el().key("cal-now-dot").pin(Some(i as f32 * colw - 3.0), Some(now_y - 3.0), None, None).size(8.0, 8.0).radius(4.0).fill(t.accent).inert());
    }
    cols
}

impl Teams {
    /// A gesture on empty time (the columns behind the events): a press
    /// starts blocking out a window from its quarter hour, the pointer
    /// stretches it, and the release opens the new event's form for it
    /// (half an hour at least). A second click opens the default half hour
    /// on release, so the opening click cannot dismiss the form.
    fn drag_on_empty_time(&mut self, d: &mut Drag, fine: bool) {
        let step = if fine { cal::DRAG_STEP_FINE } else { cal::DRAG_STEP };
        let (start, _) = self.ui.cal.range();
        let days = self.ui.cal.view.columns();
        if days <= 0 || d.w <= 0.0 {
            return;
        }
        let colw = d.w / days as f32;
        let hour_h = self.hour_h();
        match d.phase {
            Phase::Down if d.clicks <= 2 => {
                let col = ((d.x / colw).floor().max(0.0) as i64).min(days - 1);
                let day = start + Duration::days(col);
                self.ui.cal.drag = Some(cal::CalDrag::create(col as usize, day, cal::minute_at_h(d.y, hour_h)));
            }
            Phase::Down => {}
            Phase::Move => {
                if let Some(drag) = self.ui.cal.drag.as_mut() {
                    drag.follow_by(start, 0, cal::minute_at_step(d.y, hour_h, step), step);
                }
            }
            Phase::Up => {
                let Some(drag) = self.ui.cal.drag.take() else { return };
                let selected_range = matches!(&drag, cal::CalDrag::Create { anchor_min, cur_min, .. } if anchor_min != cur_min);
                if d.cancelled() || (!selected_range && d.clicks != 2) {
                    return;
                }
                if let cal::Released::NewEvent(a, b) = drag.release() {
                    self.open_compact_event(a, b);
                }
            }
        }
    }
}
