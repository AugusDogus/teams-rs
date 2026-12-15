//! Meetings that share a time, as the GPUI app's grid settles them: a
//! cancelled one at the time of a meeting still on is set aside (the sheet
//! of the one still on names it); those still on stand side by side, each
//! a card of its own, where the column has the width, and where their
//! lanes would be too narrow to read they stack in one block headed by how
//! many they are and the time they take together, each a row with its own
//! time. And how many such groups a day holds, for the month's mark and
//! the toolbar's count.

use chrono::NaiveDate;
use rune::{El, col, el, row, text};
use teams_model::EventVm;
use teams_model::calendar as cal;

use super::card::{CONFLICT_HEAD_H, CONFLICT_LINE_H};
use super::ts;
use crate::look::Look;
use crate::state::Teams;

/// The narrowest a lane is for meetings to stand side by side as cards
/// with room to read.
pub const SIDE_BY_SIDE_MIN_W: f32 = 92.0;
/// The narrowest a lane is before a day's overlapping meetings are
/// stacked in one block instead: two side by side fit a Work week's
/// column, not a Week's.
pub const STACK_BELOW_W: f32 = 62.0;

/// A timed event as hours of its day: its start, its end, the event.
pub type Timed<'a> = (f32, f32, &'a EventVm);
/// One laid out: its lane, the lanes of its cluster, and the event.
pub type Laid<'a> = (usize, usize, Timed<'a>);

/// A day's timed meetings as the grid lays them: without the cancelled
/// ones at the time of a meeting still on, which take no room from it. (A
/// cancelled meeting with the time to itself keeps its card.)
pub fn set_aside_cancelled<'a>(timed: Vec<Timed<'a>>) -> Vec<Timed<'a>> {
    let aside = |&(sf, ef, e): &Timed<'_>| e.cancelled && timed.iter().any(|(from, to, other)| !other.cancelled && *from < ef && sf < *to);
    timed.iter().copied().filter(|at| !aside(at)).collect()
}

/// Whether a day's meetings stack in blocks: some overlap, and side by
/// side in a column `colw` wide their lanes would be too narrow to read.
pub fn stacks(laid: &[Laid<'_>], colw: f32) -> bool {
    laid.iter().map(|(_, lanes, _)| *lanes).max().is_some_and(|most| most > 1 && colw > 0.0 && colw / (most as f32) < STACK_BELOW_W)
}

/// A block of meetings that overlap: the hours it runs from and to, and
/// how many it holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Block {
    pub from: f32,
    pub to: f32,
    pub count: usize,
}

/// The blocks of a day whose overlapping meetings stack.
pub fn blocks(laid: &[Laid<'_>]) -> Vec<Block> {
    let mut blocks: Vec<Block> = Vec::new();
    for (_, _, (sf, ef, _)) in laid.iter().filter(|(_, lanes, _)| *lanes > 1) {
        match blocks.last_mut() {
            Some(block) if *sf < block.to => {
                block.to = block.to.max(*ef);
                block.count += 1;
            }
            _ => blocks.push(Block { from: *sf, to: *ef, count: 1 }),
        }
    }
    blocks
}

impl Block {
    /// Whether a meeting from hour `sf` that overlaps another is one of
    /// this block's.
    pub fn holds(&self, sf: f32) -> bool {
        sf >= self.from && sf < self.to
    }

    /// Its first line: how many meetings, over what time ("3 meetings ·
    /// 1 – 2:30 PM", or without the half of the day in a narrow column).
    pub fn words(&self, colw: f32) -> String {
        let clock = |hours: f32| {
            let minutes = (hours * 60.0).round() as i64;
            let (h, m) = (minutes / 60, minutes % 60);
            if teams_core::clock::is_24_hour() {
                return format!("{h:02}:{m:02}");
            }
            let h12 = if h % 12 == 0 { 12 } else { h % 12 };
            if m == 0 { format!("{h12}") } else { format!("{h12}:{m:02}") }
        };
        if colw > 190.0 && !teams_core::clock::is_24_hour() {
            format!("{} meetings · {} – {} {}", self.count, clock(self.from), clock(self.to), if self.to >= 12.0 { "PM" } else { "AM" })
        } else {
            format!("{} meetings · {}–{}", self.count, clock(self.from), clock(self.to))
        }
    }

    /// Where the block's `nth` row sits down the columns' row, how tall
    /// it is and the lines its name has: the rows share the block's height
    /// under its first line, one line to each name and those left over to
    /// the names that need more, a line at a time from the top; a name is
    /// whole or it is one line.
    pub fn row(&self, nth: usize, laid: &[Laid<'_>], colw: f32, hour_h: f32) -> (f32, f32, usize) {
        let room = (self.to - self.from) * hour_h - CONFLICT_HEAD_H - 2.0;
        // (Less the room each row's own time has at its end.)
        let need = |subject: &str| ((subject.chars().count() as f32 * 6.4) / (colw - 32.0 - 40.0).max(40.0)).ceil().max(1.0);
        let needs: Vec<f32> = laid.iter().filter(|(_, lanes, (sf, _, _))| *lanes > 1 && self.holds(*sf)).map(|(_, _, (_, _, e))| need(&e.subject)).collect();
        let top = self.from * hour_h + CONFLICT_HEAD_H;
        let holds = ((room - 3.0 * self.count as f32) / CONFLICT_LINE_H).floor();
        if holds < needs.len() as f32 {
            let each = room / self.count as f32;
            return (top + nth as f32 * each + 1.5, each - 3.0, 1);
        }
        let mut given: Vec<f32> = vec![1.0; needs.len()];
        let mut left = holds - given.len() as f32;
        while left >= 1.0 {
            let mut gave = false;
            for (have, need) in given.iter_mut().zip(&needs) {
                if left >= 1.0 && *have < *need {
                    *have += 1.0;
                    left -= 1.0;
                    gave = true;
                }
            }
            if !gave {
                break;
            }
        }
        for (have, need) in given.iter_mut().zip(&needs) {
            if *have < *need {
                *have = 1.0;
            }
        }
        let total: f32 = given.iter().sum::<f32>().max(1.0);
        let before: f32 = given.iter().take(nth).sum();
        let own = given.get(nth).copied().unwrap_or(1.0);
        (top + room * before / total + 1.5, room * own / total - 3.0, own as usize)
    }

    /// The block's ground in day column `day_col` (`colw` wide): one
    /// surface under its meetings, its edge in the conflict's tone and its
    /// first line saying what it is.
    pub fn view(&self, day_col: usize, n: usize, left: f32, colw: f32, hour_h: f32, t: &Look) -> El {
        col()
            .key(format!("cal-conflict-{day_col}-{n}"))
            .pin(Some(left + 1.0), Some(self.from * hour_h - 2.0), None, None)
            .size((colw - 2.0).max(0.0), (self.to - self.from) * hour_h + 4.0)
            .radius(6.0)
            .clip_rounded(6.0)
            .fill(t.text.alpha(0.06))
            .inert()
            .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(2.0).fill(t.warning.alpha(0.85)))
            .child(
                row().h(CONFLICT_HEAD_H).pl(8.0).pr(6.0).items_center().child(
                    text(self.words(colw)).key(format!("cal-conflict-{day_col}-{n}-head")).font(ts(11.5, 500.0)).color(t.warning.alpha(0.9)).truncate().shrink().min_w(0.0),
                ),
            )
    }
}

/// How many conflicts `day` holds among `events`: groups of timed
/// meetings still on that share a time (two at once are one conflict).
pub fn day_conflicts(events: &[EventVm], day: NaiveDate) -> usize {
    let mut timed: Vec<_> = cal::events_on(events, day).into_iter().filter(|e| !e.all_day && !e.cancelled).filter_map(|e| e.start.zip(e.end)).collect();
    timed.sort();
    let (mut groups, mut size, mut until) = (0, 0, None);
    for (start, end) in timed {
        match until {
            Some(busy) if start < busy => {
                size += 1;
                until = Some(busy.max(end));
            }
            _ => {
                groups += usize::from(size > 1);
                size = 1;
                until = Some(end);
            }
        }
    }
    groups + usize::from(size > 1)
}

impl Teams {
    /// How many conflicts the days shown hold (the GPUI app's
    /// `cal_conflicts`, which its top bar counts).
    pub fn calendar_conflicts(&self) -> usize {
        let (first, last) = self.ui.cal.range();
        let m = self.m.read();
        first.iter_days().take_while(|day| *day < last).map(|day| day_conflicts(&m.calendar.events, day)).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Local, NaiveDateTime};

    fn day() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 10, 28).unwrap_or_default()
    }

    fn event(id: &str, from: (u32, u32), to: (u32, u32), cancelled: bool) -> EventVm {
        let at = |(h, m): (u32, u32)| day().and_hms_opt(h, m, 0).and_then(|t: NaiveDateTime| t.and_local_timezone(Local).single());
        EventVm { id: id.to_owned(), subject: id.to_owned(), start: at(from), end: at(to), cancelled, ..EventVm::default() }
    }

    #[test]
    fn a_cancelled_meeting_is_set_aside_only_beside_one_still_on() {
        let (on, off, alone) = (event("on", (9, 0), (10, 0), false), event("off", (9, 30), (10, 0), true), event("alone", (13, 0), (14, 0), true));
        let kept = set_aside_cancelled(vec![(9.0, 10.0, &on), (9.5, 10.0, &off), (13.0, 14.0, &alone)]);
        assert_eq!(kept.iter().map(|(_, _, e)| e.id.as_str()).collect::<Vec<_>>(), ["on", "alone"]);
    }

    #[test]
    fn a_days_conflicts_are_its_groups_of_meetings_at_one_time() {
        let events = [
            event("a", (9, 0), (10, 0), false),
            event("b", (9, 30), (10, 30), false),
            event("c", (10, 15), (11, 0), false),
            event("d", (13, 0), (14, 0), false),
            event("off", (13, 0), (14, 0), true),
            event("e", (15, 0), (16, 0), false),
            event("f", (15, 30), (16, 0), false),
        ];
        assert_eq!(day_conflicts(&events, day()), 2, "a, b and c are one; d beside a cancelled one is none; e and f another");
        assert_eq!(day_conflicts(&events[3..5], day()), 0);
    }

    #[test]
    fn overlapping_meetings_stack_only_where_their_lanes_would_be_too_narrow() {
        let (a, b, c) = (event("a", (13, 0), (14, 0), false), event("b", (13, 30), (14, 30), false), event("c", (13, 45), (14, 15), false));
        let laid = cal::lay_out_lanes(&[(13.0, 14.0, &a), (13.5, 14.5, &b), (13.75, 14.25, &c)]);
        assert!(stacks(&laid, 150.0), "three in 150 points are 50 each");
        assert!(!stacks(&laid, 200.0));
        assert!(!stacks(&laid, 0.0), "a width not yet known stacks nothing");
        let blocks = blocks(&laid);
        assert_eq!(blocks, [Block { from: 13.0, to: 14.5, count: 3 }]);
        assert_eq!(blocks[0].words(150.0), "3 meetings · 1–2:30");
        assert_eq!(blocks[0].words(240.0), "3 meetings · 1 – 2:30 PM");
        // The rows share the block's height under its first line.
        let (top0, h0, lines0) = blocks[0].row(0, &laid, 150.0, 76.0);
        let (top1, ..) = blocks[0].row(1, &laid, 150.0, 76.0);
        assert!(top0 > 13.0 * 76.0 + CONFLICT_HEAD_H && top1 > top0 + h0, "{top0} {h0} {top1}");
        assert_eq!(lines0, 1);
    }
}
