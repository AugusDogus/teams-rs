//! An event's layers, as the GPUI app's: its sheet, the one surface for a
//! meeting's details, which a press on the event opens beside its card
//! (the card stays in view, ringed), or centred where the grid shows no
//! card of it (the month, an all-day event, a find): which meeting it is
//! and when with Join, how you answered and the answers to give, who
//! called it and where, who else is invited as a line that unfolds to the
//! list, what it conflicts with, the invitation itself, and its chat and
//! link. One of the user's own events' menu (Open, Delete event), and the
//! Calendars menu (which shared calendars show). An answer or a delete
//! goes through the write gate; an observer's changes nothing and says so.
//! Join is the way to the pre-join screen; the meeting's link is never
//! handed to the browser.

use rune::{Align, Drag, El, Phase, ScrollSpec, Side, Tx, col, el, icon, row, text};
use anomaly_rune_ui::{Button, ButtonSize, ButtonTone, StatusPill, Tone};
use rune_kit::{Callout, Collapsible, ControlSize, DescriptionList, IconButton, IconButtonVariant, ListRow, MenuItem};
use teams_core::api::Change;
use teams_core::api::models::{GraphAttendee, GraphEvent};
use teams_model::EventVm;
use teams_model::calendar::{self as cal, ANSWERS};
use teams_model::vm::response_group;

use super::ts;
use crate::avatar;
use crate::chrome;
use crate::icons;
use crate::layers::Layer;
use crate::look::Look;
use crate::media::Pic;
use crate::menus::{self, Place};
use crate::state::Teams;

/// An event's sheet, while open.
#[derive(Clone, Debug)]
pub struct EventModal {
    pub event: EventVm,
    /// The others invited are listed out under their summary line.
    pub attendees_open: bool,
    pub(crate) link_copy: rune_kit::CopyButtonState,
    /// The press on its card that opened it: when, on the poll clock, and
    /// where in the window. A press beside the sheet within a double
    /// click's time and reach of that is the double click's second press,
    /// which leaves it open.
    pub pressed: Option<(f64, (f32, f32))>,
}

/// One of the user's own events' menu, at the secondary press that
/// opened it.
#[derive(Clone, Debug)]
pub struct EventMenu {
    pub event: EventVm,
    pub at: (f32, f32),
    /// Delete was pressed once: the next press does it.
    pub confirm: anomaly_rune_ui::ConfirmState,
}

/// The Calendars menu, while open: the window point the press on its
/// button went down on, which it opens 12 points under (the GPUI app's
/// `calendars_menu = Some(e.position)`, drawn at `pos + (0, 12)`), or none
/// when the keyboard pressed the button, and it hangs under the button.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CalendarsMenu {
    pub at: Option<(f32, f32)>,
}

/// How far under the press the Calendars menu opens.
const CALENDARS_MENU_DROP: f32 = 12.0;

/// How long after a press a second one on the same spot is a double
/// click's (rune's own interval), and how near the first it must land
/// (rune's own distance).
const DOUBLE_CLICK: f64 = 0.5;
const DOUBLE_CLICK_SLOP: f32 = 4.0;

impl Teams {
    /// The sheet for `e`, its details asked for. The one opened is the one
    /// the keyboard is on: closing its sheet leaves the arrows where they
    /// were.
    pub fn open_event(&mut self, e: EventVm) {
        self.ui.layers.event_menu = None;
        self.set_calendar_clock();
        self.ui.cal.focus = Some(e.id.clone());
        self.ensure_event_detail(&e.id);
        self.ui.layers.event_modal = Some(EventModal { event: e, attendees_open: false, link_copy: Default::default(), pressed: None });
    }

    /// [`Teams::open_event`] by a press on its card, which landed at `at`
    /// in the window.
    pub fn open_event_at(&mut self, e: EventVm, at: Option<(f32, f32)>) {
        self.open_event(e);
        let now = self.ui.clock.now();
        if let Some(m) = self.ui.layers.event_modal.as_mut() {
            m.pressed = at.map(|at| (now, at));
        }
    }

    /// Whether event `id`'s sheet is open beside its card, which is then
    /// ringed as the one the keyboard is on.
    pub fn event_sheet_open(&self, id: &str) -> bool {
        self.ui.layers.event_modal.as_ref().is_some_and(|m| m.event.id == id)
    }

    /// One of the user's own events' menu at `at`.
    pub fn open_event_menu(&mut self, e: EventVm, at: (f32, f32)) {
        // (Who is invited, for what removing it would do.)
        self.ensure_event_detail(&e.id);
        self.ui.layers.event_menu = Some(EventMenu { event: e, at, confirm: Default::default() });
    }

    pub fn open_calendars_menu(&mut self) {
        self.open_calendars_menu_at(None);
    }

    /// The Calendars menu at the press on its button (`at`), else under it.
    pub fn open_calendars_menu_at(&mut self, at: Option<(f32, f32)>) {
        self.ui.layers.calendars_menu = Some(CalendarsMenu { at });
    }

    /// A press coming down beside the sheet at `at` (window points) closes
    /// it, but for the second press of the double click that opened it.
    fn sheet_backdrop_down(&mut self, at: (f32, f32)) {
        let Some(m) = self.ui.layers.event_modal.as_ref() else { return };
        let now = self.ui.clock.now();
        let second = m.pressed.is_some_and(|(when, (x, y))| now - when <= DOUBLE_CLICK && (at.0 - x).abs() <= DOUBLE_CLICK_SLOP && (at.1 - y).abs() <= DOUBLE_CLICK_SLOP);
        if !second {
            self.close_layer(Layer::EventModal);
        }
    }

    /// Join from an event's sheet: it closes and the meeting's pre-join
    /// screen opens (the GPUI app's `start_call`, named for the event), or
    /// the notice says why this window doesn't join
    /// (`call::Teams::start_call`). The link is never handed to the
    /// browser, which would join on this desktop outside the window's gate
    /// (an observer's too).
    fn join_event(&mut self) {
        let join = self.ui.layers.event_modal.as_ref().and_then(|m| m.event.join_url.clone().map(|url| (url, m.event.subject.clone())));
        self.close_layer(Layer::EventModal);
        if let Some((url, subject)) = join {
            self.start_call(&url, Some(subject));
        }
    }

    /// Open the meeting's chat from an event.
    fn open_event_chat(&mut self, e: &EventVm, tx: &mut Tx) {
        let Some(cid) = e.chat_id.clone() else { return };
        self.ui.layers.event_modal = None;
        self.show_chat_titled(&cid, Some(e.subject.clone()), tx);
        self.return_keyboard();
    }

    /// Answer the invitation to event `id` with `answer` ("Accept",
    /// "Tentative", "Decline"), as the web client sends it: the event and
    /// its attendee list read the new answer once it has gone. An
    /// observer's sends nothing, and the notice says so.
    pub fn respond_to_event(&mut self, id: &str, answer: &'static str) {
        if self.m.read().calendar.responding.contains_key(id) {
            return;
        }
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            self.drop_held_ranges();
            self.answered(id, cal::response_after(answer));
            self.notify("Response saved in this demo only.");
            return;
        }
        let went = {
            let id = id.to_owned();
            let asked = id.clone();
            self.write("Answering an invitation", Change::Other, move |client| async move { client.respond_to_event(&asked, answer).await }, move |s: &mut Teams, result, _| {
                s.m.write().calendar.responding.remove(&id);
                if result.is_ok() {
                    s.answered(&id, cal::response_after(answer));
                }
                true
            })
        };
        if went {
            self.m.write().calendar.responding.insert(id.to_owned(), answer);
        }
    }

    /// Event `id` now reads `response`, and its attendees are read again.
    fn answered(&mut self, id: &str, response: &str) {
        if let Some(m) = self.ui.layers.event_modal.as_mut().filter(|m| m.event.id == id) {
            m.event.response = Some(response.to_owned());
        }
        for e in self.m.write().calendar.own.iter_mut().filter(|e| e.id == id) {
            e.response = Some(response.to_owned());
        }
        self.merge_events();
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            return;
        }
        // (A read already on its way was made before the answer.)
        self.m.write().calendar.details_asked.remove(id);
        self.m.write().calendar.details.remove(id);
        self.ensure_event_detail(id);
    }

    /// Whether `e` has people invited, so that taking it off the calendar
    /// cancels a meeting for them: by its attendees once they are read,
    /// else by its being a meeting online (the GPUI app's
    /// `event_has_people`).
    pub fn event_has_people(&self, e: &EventVm) -> bool {
        match self.m.read().calendar.details.get(&e.id) {
            Some(detail) => !detail.attendees.is_empty(),
            None => e.online || e.join_url.is_some(),
        }
    }

    /// Delete or Backspace on the focused event `e`: the first press says
    /// what a second would do, and the second, while that is still said,
    /// does it (the menu's Delete asks twice the same way). One that isn't
    /// ours says whose it is to delete.
    pub fn calendar_delete_key(&mut self, e: EventVm) {
        let ours = {
            let m = self.m.read();
            cal::event_is_ours(&e, &m.calendar.calendars, &m.me.name)
        };
        if !ours {
            self.ui.cal.delete_asked = None;
            self.notify_private(format!("\u{201c}{}\u{201d} isn't yours to delete: only its organizer can.", e.subject),
                "Only the organizer can delete this event.");
            return;
        }
        let asked = self.ui.cal.delete_asked.take();
        if asked.is_some_and(|(id, said)| id == e.id && self.notice_text() == Some(said.as_str())) {
            self.ui.menus.notice = None;
            self.ui.cal.focus = None;
            self.delete_event(&e.id);
            return;
        }
        self.ensure_event_detail(&e.id);
        let shared = self.event_has_people(&e);
        let message = |subject: &str| if cfg!(target_arch = "wasm32") {
            format!("Press Delete again to remove {subject} from this demo. No one will be notified.")
        } else if shared {
            format!("Press Delete again to cancel {subject} for everyone.\nEveryone invited is told, and it leaves every calendar. It can't be undone here.")
        } else {
            format!("Press Delete again to delete {subject}.\nIt is taken off your calendar. It can't be undone here.")
        };
        let said = message(&format!("“{}”", e.subject));
        self.ui.cal.delete_asked = Some((e.id, said.clone()));
        self.notify_private(said, message("this event"));
    }

    /// Take one of the user's events off the calendar (its invited are
    /// told): the live copy takes it off at once and the grid loads again
    /// after; an observer's stays, and the notice says so.
    pub fn delete_event(&mut self, id: &str) {
        let calendar_id = self.m.read().calendar.events.iter().find(|e| e.id == id).and_then(|e| e.calendar_id.clone());
        let card = self.m.read().reminders.alerts.get(id).cloned();
        if self.held(Change::Other).is_none() || (cfg!(target_arch = "wasm32") && !self.svc.online()) {
            let mut m = self.m.write();
            let c = &mut m.calendar;
            c.events.retain(|e| e.id != id);
            c.own.retain(|e| e.id != id);
            c.shared.retain(|e| e.id != id);
            // Its reminder too, card and all. (Back in `event_deleted` if
            // the event does not go after all.)
            let reminders = &mut m.reminders;
            reminders.list.retain(|r| r.event_id != id);
            reminders.alerts.alerts.retain(|a| a.event_id != id);
        }
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            self.m.write().calendar.details.remove(id);
            self.drop_held_ranges();
            self.notify("Removed from this demo only.");
            return;
        }
        let id = id.to_owned();
        self.write("Deleting an event", Change::Other, move |client| async move { client.delete_event(calendar_id.as_deref(), &id).await }, move |s: &mut Teams, result, _| s.event_deleted(card, result));
    }

    /// The answer to deleting an event, whose reminder's card was `card`.
    pub fn event_deleted(&mut self, card: Option<teams_model::reminders::MeetingAlert>, result: anyhow::Result<()>) -> bool {
        if let (Err(_), Some(card)) = (result, card) {
            self.m.write().reminders.alerts.put_back(card);
        }
        self.calendar_changed();
        self.load_reminders();
        true
    }
}

/// How you've answered `e`, said before its answers (the GPUI app's
/// event sheet): that it was canceled, whenever it was to be, before any
/// answer.
pub fn answer_words(e: &EventVm) -> &'static str {
    match e.response.as_deref() {
        _ if e.cancelled => "This meeting was canceled",
        Some("Accepted") => "You accepted",
        Some("TentativelyAccepted") => "You answered tentative",
        Some("Declined") => "You declined",
        _ => "Not answered",
    }
}

fn response_status(e: &EventVm, pending: Option<&str>, t: &Look) -> El {
    let mut status = row().key("ev-dlg-status").role("status").items_center().gap(5.0).min_w(108.0);
    if let Some(answer) = pending {
        return status.label(format!("Sending response: {answer}"));
    }
    if ANSWERS.iter().any(|(_, _, response)| e.response.as_deref() == Some(*response)) {
        status = status.child(icon(&icons::CHECK, 14.0).color(t.text).key("ev-dlg-confirmed").a11y_hidden());
    }
    let words = if e.response.as_deref() == Some("TentativelyAccepted") { "Tentative" } else { answer_words(e) };
    status.child(text(words).key("ev-dlg-answer").font(t.kit.ty.ui_medium).color(t.kit.c.text_base))
}

// These send a reply. Arrow navigation in a radio group would send one too.
fn response_actions(s: &Teams, e: &EventVm, pending: Option<&str>, t: &Look) -> El {
    let mut group = row().key("ev-dlg-rsvp").role("group").label("Respond to meeting")
        .gap(2.0).items_center().padding(2.0).radius(t.kit.radius.lg).fill(t.overlay).border(1.0, t.border);
    for (answer, label, reads) in ANSWERS {
        let id = e.id.clone();
        let current = e.response.as_deref() == Some(reads);
        let tone = if current { ButtonTone::Neutral } else { ButtonTone::Ghost };
        let button = Button::new(label).tone(tone).disabled(pending.is_some())
            .on_press(move |s: &mut Teams| {
                if !current {
                    s.respond_to_event(&id, answer);
                }
            })
            .build(t.paint());
        // Keep the label's layout while the spinner occupies its place.
        let button = if pending == Some(answer) {
            row().role("button").label(label).disabled(true)
                .child(button.opacity(0.0).a11y_hidden())
                .child(row().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).center()
                    .child(crate::sidebar::loader(s, "ev-dlg-sending", 16.0, t).a11y_hidden()))
        } else {
            button
        };
        group = group.child(button.key(format!("ev-dlg-rsvp-{answer}")));
    }
    group
}

/// The timed meetings of `events` that share `e`'s time: those still on
/// (what it conflicts with), and those canceled. None for an all-day
/// event or one that was itself canceled.
pub fn sharing_its_time<'a>(e: &EventVm, events: &'a [EventVm]) -> (Vec<&'a EventVm>, Vec<&'a EventVm>) {
    let (false, Some(start), Some(end)) = (e.all_day || e.cancelled, e.start, e.end) else { return (Vec::new(), Vec::new()) };
    let at_its_time = |o: &&EventVm| o.id != e.id && !o.all_day && o.start.zip(o.end).is_some_and(|(from, to)| from < end && to > start);
    events.iter().filter(at_its_time).partition(|o| !o.cancelled)
}

/// An event's sheet across.
const SHEET_W: f32 = 460.0;
/// The sheet's gap from its card's lane.
const SHEET_GAP: f32 = 6.0;

/// When an event is, as its sheet's head says it: "Tue, Nov 10 · 9:30 –
/// 10:30 AM", the year only when it isn't `today`'s, or its day and "all
/// day".
pub fn when_line(e: &EventVm, today: chrono::NaiveDate) -> String {
    use chrono::Datelike as _;
    let day = |s: &chrono::DateTime<chrono::Local>| s.format(if s.year() == today.year() { "%a, %b %-d" } else { "%a, %b %-d, %Y" }).to_string();
    if e.all_day {
        return e.start.map(|s| format!("{} · all day", day(&s))).unwrap_or_default();
    }
    match (e.start, e.end) {
        (Some(s), Some(en)) => {
            let same_half = s.format("%p").to_string() == en.format("%p").to_string();
            format!("{} · {} – {}", day(&s), s.format(if same_half { teams_core::clock::compact() } else { teams_core::clock::time() }), en.format(teams_core::clock::time()))
        }
        (Some(s), None) => format!("{} · {}", day(&s), s.format(teams_core::clock::time())),
        _ => String::new(),
    }
}

/// The answers' groups, in the order they are listed, and each one's word
/// in a tally.
const GROUPS: [(&str, &str); 4] = [("Accepted", "accepted"), ("Tentative", "tentative"), ("Declined", "declined"), ("Didn't respond", "not answered")];

/// Everyone else invited to an event whose answer is in `group`: not its
/// `organizer` (on the line of facts) nor the user (`me`, whose answer is
/// beside its buttons).
fn others<'a>(detail: &'a GraphEvent, group: &str, organizer: &str, me: &str) -> Vec<&'a GraphAttendee> {
    detail.attendees.iter().filter(|a| response_group(&a.status.response) == group).filter(|a| a.email_address.name != organizer && a.email_address.name != me).collect()
}

/// Who else answered how, in a line (the GPUI app's sheet): a few people
/// are named with their answers (`shown` is a name as it may be said),
/// more are counted, those who accepted first.
pub fn attendees_summary(detail: &GraphEvent, organizer: &str, me: &str, shown: impl Fn(&str) -> String) -> String {
    let count = |group: &str| others(detail, group, organizer, me).len();
    let invited: usize = GROUPS.iter().map(|(group, _)| count(group)).sum();
    match invited {
        0 => "No one else invited".to_string(),
        1..=3 => GROUPS
            .iter()
            .flat_map(|(group, word)| {
                let said = match *word {
                    "not answered" => "hasn't answered",
                    "tentative" => "is tentative",
                    word => word,
                };
                others(detail, group, organizer, me).into_iter().map(|a| format!("{} {said}", shown(&a.email_address.name))).collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
            .join(" · "),
        _ => {
            // (Of the others: your own answer is on the row above.)
            let mut parts = vec![match count("Accepted") {
                0 => format!("{invited} invited · none accepted yet"),
                accepted => format!("{accepted} of {invited} accepted"),
            }];
            parts.extend(GROUPS[1..3].iter().filter_map(|(group, word)| Some(count(group)).filter(|n| *n > 0).map(|n| format!("{n} {word}"))));
            parts.join(" · ")
        }
    }
}

/// No disclosure while the meeting is loading or has no other attendees.
fn attendee_list(s: &Teams, m: &EventModal, detail: Option<&GraphEvent>, me: &str, t: &Look) -> El {
    let e = &m.event;
    let Some(detail) = detail else {
        if s.m.read().calendar.details_asked.contains(&e.id) {
            return crate::sidebar::loader(s, "ev-dlg-attendees-loading", 14.0, t).label("Loading attendees");
        }
        let id = e.id.clone();
        return Button::new("Retry loading attendees").size(ButtonSize::Small)
            .on_press(move |s: &mut Teams| s.ensure_event_detail(&id)).build(t.paint()).key("ev-dlg-retry");
    };
    let invited: Vec<&GraphAttendee> = GROUPS.iter().flat_map(|(group, _)| others(detail, group, &e.organizer, me)).collect();
    let summary = attendees_summary(detail, &e.organizer, me, |name| t.shown(name).into_owned());
    if invited.is_empty() {
        return text(summary).key("ev-dlg-summary").font(t.kit.ty.ui).color(t.secondary);
    }
    let faces = invited.iter().take(6).map(|a| avatar::disc(&a.email_address.name, &a.email_address.address, 22.0));
    let open = m.attendees_open;
    let mut attendees = Collapsible::new(summary.clone(), open)
        .control_size(ControlSize::Regular)
        .arrow_always().arrow_end()
        .leading(row().key("ev-dlg-faces").gap(2.0).children(faces))
        .title_with(move |font, ink| text(summary).key("ev-dlg-summary").font(font).color(ink).truncate().min_w(0.0).shrink())
        .on_toggle(|s: &mut Teams| {
            if let Some(m) = s.ui.layers.event_modal.as_mut() {
                m.attendees_open = !m.attendees_open;
            }
        });
    if open {
        let mut list = col().w_full().px(12.0).pb(10.0).gap(6.0);
        for (group, _) in GROUPS {
            let members = others(detail, group, &e.organizer, me);
            if members.is_empty() {
                continue;
            }
            list = list.child(col().pt(4.0).child(text(format!("{group}: {}", members.len())).font(t.kit.ty.text_xsmall).color(t.secondary)));
            for a in members {
                let name = a.email_address.name.clone();
                let kind = if a.kind == "optional" { "Optional" } else { "Required" };
                let title = t.name(&name);
                list = list.child(ListRow::new(format!("{}, {kind}", t.shown(&name)))
                    .control_size(ControlSize::Small)
                    .leading(avatar::disc(&name, &a.email_address.address, 24.0))
                    .title_with(move |font, color| title.font(font).color(color).truncate().w_full())
                    .trailing_accessory(text(kind).font(t.kit.ty.small).color(t.tertiary))
                    .build(&t.kit));
            }
        }
        let surface = crate::scrollbar::Surface::EventTracking;
        let list = col().key("ev-dlg-tracking").w_full().max_h(220.0).scroll(ScrollSpec { stick_bottom: false }).child(list);
        attendees = attendees.child(crate::scrollbar::framed(s, surface, col().w_full(), crate::autoscroll::on_middle(s, surface, list)));
    }
    attendees.build(&t.kit).key("ev-dlg-attendees")
}

/// An event's location in its sheet: a link when it is one (a meeting
/// held elsewhere gives its address as the location), whose secondary
/// press offers to open or copy it; a name, as the GPUI app hides it, in
/// streamer mode.
fn location(e: &EventVm, key: &str, t: &Look) -> El {
    let font = ts(13.5, 400.0).lh(20.0);
    let loc = e.location.trim();
    if loc.is_empty() {
        return text("No location added").font(font).color(t.tertiary);
    }
    if t.streamer {
        return t.name(loc).key(key).font(font).color(t.text).truncate();
    }
    if loc.starts_with("https://") || loc.starts_with("http://") {
        // A link in the text, so the text stays selectable round it.
        return text(loc.to_owned())
            .key(key)
            .font(font)
            .color(t.accent_text)
            .wrap_anywhere()
            .w_full()
            // Underlined, as the GPUI app's text view draws a link.
            .decorations(vec![rune::Span::new(0, loc.len()).underline(t.accent_text)])
            .link(rune::Link::new(0..loc.len(), loc))
            .on_link(|s: &mut Teams, href: &str, tx: &mut Tx| s.open_link(href, tx))
            .on_link_secondary(|s: &mut Teams, href: &str, p: rune::PointerPress, _: &mut Tx| s.open_link_menu(href, (p.x, p.y)))
            .selectable(true);
    }
    text(loc.to_owned()).key(key).font(font).color(t.text).wrap().selectable(true)
}

/// Where an event's sheet opens when the grid is showing its card (the
/// GPUI app's `event_sheet_anchor`): which side of the card, and the box
/// beside which it is placed. Against the card's edge on the side of the
/// days after it, or before it where those haven't the room, in a window
/// `size`; level with the card's top (kept under the grid's own top and
/// clear of the window's foot), the box running on down to the window's
/// foot, so that a sheet too tall to start there is slid up to end at it.
/// None where there is no card to open beside (another view, the month,
/// an all-day event, a day not shown) or neither side has the room: the
/// sheet is then centred over a dimmed window.
fn sheet_place(s: &Teams, e: &EventVm, card: &str, size: [f32; 2]) -> Option<(Side, [f32; 4])> {
    if s.ui.shell.view != teams_model::AppView::Calendar || s.settings_open() || s.ui.cal.view == cal::CalView::Month || e.all_day {
        return None;
    }
    let [x, y, w, _] = rune::memo::window_layout(card)?;
    // (The card's lane: the card is inset three points in it.)
    let (left, right) = (x - 3.0, x + w + 3.0);
    let side = if right + SHEET_GAP + SHEET_W <= size[0] - 8.0 {
        Side::Right
    // (Over the sidebar if it must: the card it is about stays in view.)
    } else if left - SHEET_GAP - SHEET_W >= 8.0 {
        Side::Left
    } else {
        return None;
    };
    let grid_top = rune::memo::window_layout(super::BODY).map_or(0.0, |[_, y, ..]| y);
    let top = y.clamp(grid_top + 8.0, (size[1] - 120.0).max(grid_top + 8.0));
    Some((side, [left, top, right - left, (size[1] - 8.0 - top).max(1.0)]))
}

/// An event's sheet, ours on the dialog's surface (`chrome::overlay`):
/// its head (which meeting and when, Join, Close), your answer's row, and
/// under them its facts, what it conflicts with, the invitation and its
/// chat and link, as tall as what it says up to the window's height.
/// Beside its card where the grid shows one ([`sheet_place`], by rune's
/// own placing, `El::anchored`); else centred, as a dialog is.
pub fn modal_view(s: &Teams, m: &EventModal, size: [f32; 2]) -> El {
    let t = Look::current();
    let k = &t.kit;
    let e = &m.event;
    let now = s.ui.cal.now;
    let model = s.m.read();
    let detail = model.calendar.details.get(&e.id);

    // A meeting that is over asks nothing: no Join, no answer to give.
    // (Nor does one that was canceled, whenever it was to be.)
    let ended = e.cancelled || e.end.is_some_and(|end| end.naive_local() < now);
    // Join is the filled action when the meeting is on or about to be.
    let join_leads = !e.cancelled && e.start.zip(e.end).is_some_and(|(start, end)| now >= start.naive_local() - chrono::Duration::minutes(15) && now < end.naive_local());

    // Which meeting this is and when, before anything it asks of you: its
    // name whole, on the lines it needs (a card may have cut it).
    let title_font = ts(16.0, 600.0).lh(21.0);
    let title = if t.streamer { t.name(&e.subject).font(title_font).truncate() } else { text(e.subject.clone()).font(title_font).wrap().w_full() };
    let when_words = if e.cancelled {
        format!("Canceled · {}", when_line(e, now.date()))
    } else if ended {
        format!("Ended · {}", when_line(e, now.date()))
    } else {
        when_line(e, now.date())
    };
    let mut when = row().w_full().flex_wrap().gap(8.0).child(text(when_words).key("ev-dlg-when").wrap().shrink().min_w(0.0).font(k.ty.ui).color(t.secondary));
    if e.series {
        when = when.child(text("· Repeats").font(k.ty.ui).color(t.tertiary));
    }
    let mut head = row()
        .key("ev-dlg-head")
        .w_full()
        .min_h(62.0)
        .px(16.0)
        .py(11.0)
        .gap(12.0)
        .items_start()
        .child(col().grow(1.0).min_w(0.0).gap(2.0).child(title.key("ev-dlg-title").color(t.text)).child(when));
    // The meeting's own action heads the sheet beside its title. (No Join
    // on a meeting that is over, or was canceled.)
    if e.join_url.is_some() && !ended {
        let join = Button::new("Join").icon(&icons::VIDEO).tone(if join_leads { ButtonTone::Primary } else { ButtonTone::Ghost });
        head = head.child(join.on_press(|s: &mut Teams| s.join_event()).build(t.paint()).key("ev-dlg-join"));
    }
    // (Close has the keyboard as the sheet opens: Enter, which opened it
    // from the grid, never joins by a second press.)
    let close = IconButton::new(k.glyph.close)
        .variant(IconButtonVariant::Ghost)
        .control_size(ControlSize::Regular)
        .label("Close")
        .help("Close")
        .on_press(|s: &mut Teams| s.close_layer(Layer::EventModal))
        .build(k)
        .key("ev-dlg-close")
        .autofocus();
    head = head.child(close);

    // Your answer and its choices, the row under the meeting's own.
    let mut toolbar = row().key("ev-dlg-toolbar").w_full().flex_wrap().gap(8.0).items_center().px(16.0).py(10.0);
    if e.response.as_deref() == Some("Organizer") {
        toolbar = toolbar.child(StatusPill::new("Organizer").tone(Tone::Accent).dot(true).key("ev-dlg-organizer").build(t.paint()));
    } else {
        // How you've answered, then the answers, as the web client's event
        // view offers them; a press sends it to the organizer. A meeting
        // that is over, or was canceled, asks nothing: what you answered
        // is said, and there is nothing left to answer.
        if ended {
            toolbar = toolbar.child(text(answer_words(e)).key("ev-dlg-answer").font(k.ty.ui_medium).color(k.c.text_base));
        } else {
            let pending = model.calendar.responding.get(&e.id).copied();
            toolbar = toolbar.child(response_actions(s, e, pending, &t)).child(response_status(e, pending, &t));
        }
    }

    // Who called it, where, and who else is coming: a label and its value
    // to a line, the values down one column.
    let mut facts = DescriptionList::new().key("ev-dlg-facts").label("Meeting details").control_size(ControlSize::Small);
    if !e.organizer.is_empty() {
        // Their picture, as the attendees have theirs.
        let id = model.sidebar.names.iter().find_map(|(id, name)| (*name == e.organizer).then_some(id));
        let picture = id.filter(|_| !t.streamer).and_then(|id| model.media.picture(&Pic::Avatar(id.clone())));
        let face = avatar::person(&e.organizer, id.map_or(e.organizer.as_str(), String::as_str), picture.as_ref(), 20.0);
        let organizer = row().key("ev-dlg-organizer-fact").w_full().gap(8.0).items_center().child(face)
            .child(t.name(&e.organizer).font(k.ty.ui).color(t.text).truncate().shrink().min_w(0.0));
        facts = facts.item_el("Organizer", organizer);
    }
    // (Not a place that only says it is a Teams meeting: Join says so.)
    if !(e.join_url.is_some() && e.location.trim().eq_ignore_ascii_case("Microsoft Teams Meeting")) {
        facts = facts.item_el("Where", location(e, "ev-where-dlg", &t));
    }
    let attendees = attendee_list(s, m, detail, &model.me.name, &t);
    let facts = facts.item_el("Attendees", attendees).build(k);

    // One of a series: what an answer given here answers.
    let series_note = (e.series && !ended && e.response.as_deref() != Some("Organizer"))
        .then(|| text("This meeting repeats. Your answer here is for this occurrence.").key("ev-dlg-series-note").font(k.ty.text_xsmall.lh(17.0)).color(t.tertiary).wrap().w_full());
    // The meetings it shares its time with, as one block in the warning's
    // tone (its label, then each meeting with its time), and one canceled
    // at its time: each a way to that meeting.
    let (overlaps, called_off) = sharing_its_time(e, &model.calendar.events);
    let conflict = (!overlaps.is_empty()).then(|| {
        let heading = if overlaps.len() == 1 { "Conflicts with another meeting" } else { "Conflicts with other meetings" };
        let mut block = col().role("list").label("Conflicting meetings").w_full().gap(2.0);
        for (n, other) in overlaps.into_iter().enumerate() {
            let range = other.start.zip(other.end).map(|(from, to)| format!("{} – {}", from.format(teams_core::clock::compact()), to.format(teams_core::clock::time())));
            let open = other.clone();
            let subject = t.name(&other.subject);
            let mut meeting = ListRow::new(t.shown(&other.subject).into_owned())
                .key(format!("ev-dlg-overlap-{n}"))
                .control_size(ControlSize::Small)
                .title_with(move |font, ink| subject.font(font).color(ink).max_lines(2).w_full())
                .on_press(move |s: &mut Teams| s.open_event(open.clone()));
            if let Some(range) = range {
                meeting = meeting.description(range);
            }
            block = block.child(meeting.build(k));
        }
        Callout::warning().title(heading).child(block).build(k).key("ev-dlg-conflict")
    });
    let called_off = (!called_off.is_empty()).then(|| {
        col().role("list").label("Canceled meetings").w_full().gap(2.0).children(called_off.into_iter().enumerate().map(|(n, other)| {
            let name = other.subject.strip_prefix("Canceled: ").unwrap_or(&other.subject).to_owned();
            let shown = format!("Also at this time, canceled: {}", t.shown(&name));
            let open = other.clone();
            ListRow::new(shown)
                .key(format!("ev-dlg-called-off-{n}"))
                .control_size(ControlSize::Small)
                .leading(icon(&icons::CALENDAR_X, 13.0).color(k.c.icon_muted))
                .chevron()
                .on_press(move |s: &mut Teams| s.open_event(open.clone()))
                .build(k)
        }))
    });

    // The invitation is what the sheet is for reading: as tall as its
    // text, up to a height it scrolls within. Joining is the button's
    // above: the invitation doesn't repeat it.
    let mut body = col().w_full().pr(4.0).py(2.0).gap(6.0);
    match detail.and_then(|d| d.body.as_ref()).filter(|b| b.content_type.eq_ignore_ascii_case("html") && !b.content.trim().is_empty()) {
        // The whole invitation, as Graph hands it over. A secondary press
        // on one of its links offers to open or copy it.
        Some(b) => body = body.child(crate::html_view::piece(&b.content, &mut crate::html_view::Ctx::new(&t, t.secondary, "ev-body").link_menu().within(crate::scrollbar::Surface::EventBody))),
        None => {
            let lines = cal::body_lines(&e.body_preview);
            if lines.is_empty() {
                body = body.child(text("No details in the invitation.").key("ev-dlg-no-details").font(ts(13.5, 400.0)).color(t.tertiary));
            }
            let known = s.known_names(crate::state::Pane::Main);
            for (line, strong) in lines {
                let words = t.with_names(&known, &line, ts(13.5, if strong { 600.0 } else { 400.0 }), t.secondary, None).w_full();
                body = body.child(if strong { col().pt(6.0).w_full().child(words) } else { words });
            }
        }
    }
    // Middle-click autoscroll, the invitation a `text_column` so dragging
    // still selects.
    let surface = crate::scrollbar::Surface::EventBody;
    let body = col().key("ev-dlg-body").w_full().max_h(340.0).scroll(ScrollSpec { stick_bottom: false }).child(crate::autoscroll::text_column(body));
    let body = crate::scrollbar::framed(s, surface, col().w_full(), crate::autoscroll::on_middle(s, surface, body));

    // What else there is to do with it, labelled, in a quiet row under
    // its facts: Join has the head to itself.
    let mut secondary = row().key("ev-dlg-secondary").gap(8.0);
    let link = e.join_url.as_ref().filter(|_| !cfg!(target_arch = "wasm32"));
    let has_secondary = e.chat_id.is_some() || link.is_some();
    if e.chat_id.is_some() {
        let ev = e.clone();
        secondary = secondary.child(Button::new("Open chat").icon(&icons::MESSAGE_SQUARE).size(ButtonSize::Small)
            .on_press(move |s: &mut Teams, tx: &mut Tx| s.open_event_chat(&ev, tx)).build(t.paint()).key("ev-dlg-chat"));
    }
    if let Some(url) = link {
        let copy = crate::notice::copy_button(url, &m.link_copy, |s| s.ui.layers.event_modal.as_mut().map(|m| &mut m.link_copy))
            .show_label(true).label("Copy link").help("Copy link").icon(&icons::LINK).build(k).key("ev-dlg-copy");
        secondary = secondary.child(copy);
    }

    let rule = || rune_kit::Divider::horizontal().build(&t.kit);
    // (What is under the head and your answer scrolls where the window is
    // too short for it all.)
    let content = col()
        .key("ev-dlg-content")
        .w_full()
        .shrink()
        .min_h(0.0)
        .scroll(ScrollSpec { stick_bottom: false })
        .child(col().w_full().gap(14.0).px(16.0).pt(14.0).pb(16.0).children(series_note).children(conflict).child(facts).children(called_off).child(body).children(has_secondary.then_some(secondary)));
    // A sheet as tall as what it says: a short invitation makes a short
    // one, a long one scrolls within it. Its edge firmer than a dialog's:
    // it can lie over the sidebar, whose ground is close to its own.
    let label = t.shown(&e.subject).into_owned();
    let panel = chrome::overlay(&t, col().key("event-sheet").role("dialog").label(label).w(SHEET_W.min(size[0] - 32.0)).max_h((size[1] - 32.0).max(240.0)).radius(12.0).clip_rounded(12.0))
        .border(1.0, t.text.alpha(0.24))
        .child(head)
        .child(rule())
        .child(toolbar)
        .child(rule())
        .child(content)
        // A press on the sheet is its own.
        .on_press(|_: &mut Teams| {})
        .cursor(rune::Cursor::Default);

    // Beside its card where the grid shows one (the card stays in view,
    // ringed, the window a little dimmed); centred over a dimmed window
    // anywhere else.
    let card = format!("evb-{}", e.id);
    let place = sheet_place(s, e, &card, size);
    let scrim = el().key("event-scrim").absolute(0.0, 0.0).w_full().h_full().fill(match place {
        Some(_) => t.scrim.alpha(t.scrim.a * 0.55),
        None => t.scrim,
    });
    let scrim = if t.glass && place.is_none() { scrim.backdrop_blur(teams_model::theme::BACKDROP_BLUR) } else { scrim };
    let (anchor, placed) = match place {
        Some((side, [x, y, w, h])) => {
            // rune's own placing: beside the box, level with its top, and
            // where the sheet is too tall for that, with its foot.
            let anchor = el().key("event-anchor").absolute(x, y).size(w, h).inert();
            (Some(anchor), panel.anchored("event-anchor", side, Align::Start, SHEET_GAP))
        }
        None => (None, el().absolute(0.0, 0.0).w_full().h_full().padding(16.0).center().child(panel)),
    };
    col()
        .key("event-layer")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .transition(rune::Transition::opacity())
        .motion(k.motion.overlay)
        .modal(false, |s: &mut Teams| s.close_layer(Layer::EventModal))
        .modal_scope("interaction-scope")
        // A press beside the sheet closes it (the second press of the
        // double click that opened it leaves it).
        .on_drag(|s: &mut Teams, d: &mut Drag, _: &mut Tx| {
            if d.phase == Phase::Down {
                let [x, y] = d.window_point();
                s.sheet_backdrop_down((x, y));
            }
        })
        .on_press(|_: &mut Teams| {})
        .cursor(rune::Cursor::Default)
        .on_secondary_press(|s: &mut Teams, _, _| s.close_layer(Layer::EventModal))
        .child(scrim)
        .children(anchor)
        .child(placed)
}

/// Keep the menu open on the first delete so the user can review who is affected.
pub fn menu_view(s: &Teams, m: &EventMenu) -> El {
    let t = Look::current();
    let k = &t.kit;
    let (open, delete) = (m.event.clone(), m.event.id.clone());
    let shared = s.event_has_people(&m.event);
    let (label, armed, consequence) = if cfg!(target_arch = "wasm32") {
        ("Delete event", "Delete it? Click again", "Only this demo changes. No one will be notified.")
    } else if shared {
        ("Cancel meeting…", "Cancel it for everyone? Click again", "Everyone invited is told the meeting is canceled, and it leaves every calendar. It can't be undone here.")
    } else {
        ("Delete event", "Delete it? Click again", "It is taken off your calendar. It can't be undone here.")
    };
    let words = if m.confirm.is_armed() { armed } else { label };
    let open = MenuItem::new("Open").key("ev-menu-open").icon(&icons::CALENDAR).on_select(move |s: &mut Teams| {
        s.close_layer(Layer::EventMenu);
        s.open_event(open.clone());
    });
    let remove = MenuItem::new(words).key("ev-menu-delete").icon(&icons::X).danger(true).wrap(true)
        .on_select_tx(move |s: &mut Teams, tx| {
            let Some(menu) = s.ui.layers.event_menu.as_mut() else { return };
            if menu.event.id != delete || !menu.confirm.press(tx.clock(), tx) {
                return;
            }
            s.close_layer(Layer::EventMenu);
            s.delete_event(&delete);
        });
    menus::kit_menu("event", Place::At(m.at.0, m.at.1), Teams::dismiss_top_layer, |menu| {
        let menu = menu.min_width(250.0).max_width(250.0).item(open).separator().item(remove);
        if !m.confirm.is_armed() {
            return menu;
        }
        menu.custom(col().px(12.0).pt(2.0).pb(6.0)
            .child(text(consequence).key("ev-menu-consequence").font(k.ty.text_xsmall).color(k.c.text_faint).wrap().w_full()))
    })
}

/// The views are radio items. Kit's checked items are checkboxes that take
/// initial focus, which belongs to the first checked, editable calendar.
pub fn calendars_view(s: &Teams) -> El {
    let t = Look::current();
    let k = &t.kit;
    let model = s.m.read();
    // (A long list of colleagues' calendars scrolls in its own height:
    // the views over it and the sheet's row under it stay.)
    let mut calendars = col().key("cal-menu-calendars").w_full().max_h(264.0).scroll(rune::ScrollSpec { stick_bottom: false });
    for c in &model.calendar.calendars {
        let shown = cal::calendar_shown(c, &model.prefs.shown_calendars);
        let owner = c.owner.as_ref().map(|o| o.name.as_str()).unwrap_or_default();
        let two = !owner.is_empty() && owner != c.name;
        let ink = if c.is_default_calendar { k.c.text_faint } else { k.c.text_base };
        let mut names = col().grow(1.0).min_w(0.0).shrink().child(t.name(&c.name).font(k.ty.ui_compact).color(ink).truncate());
        if two {
            names = names.child(t.name(owner).font(k.ty.small).color(k.c.text_faint).truncate());
        }
        let key = format!("cal-pick-{}", c.id);
        let line = if c.is_default_calendar {
            // Not a control: always ticked, out of the keyboard's reach,
            // never lit.
            chrome::menu_row(&t, key).disabled(true)
        } else {
            let id = c.id.clone();
            chrome::menu_row(&t, key).on_press(move |s: &mut Teams| s.toggle_calendar(&id))
        };
        let line = line.role("menuitemcheckbox").checked(shown).label(t.shown(&c.name).into_owned()).h(if two { 40.0 } else { 28.0 }).child(names);
        calendars = calendars.child(chrome::menu_choice(&t, line, shown));
    }
    let at = s.ui.layers.calendars_menu.and_then(|m| m.at);
    let place = Place::at_or_under(at, (0.0, CALENDARS_MENU_DROP), "cal-list");
    menus::kit_menu("calendars", place, Teams::dismiss_top_layer, |menu| {
        let mut menu = menu.min_width(240.0).group_label("View");
        for (view, key) in cal::CalView::ALL.into_iter().zip(["D", "3", "X", "W", "M"]) {
            let line = chrome::menu_row(&t, format!("calendar-view-{}", view.label()))
                .role("menuitemradio").label(view.label()).checked(s.ui.cal.view == view)
                .child(text(view.label()).font(k.ty.ui_compact).color(t.text))
                .child(el().grow(1.0))
                .child(t.hint("view-key", &[key]))
                .on_press(move |s: &mut Teams| {
                    s.set_cal_view(view);
                    s.close_layer(Layer::CalendarsMenu);
                });
            menu = menu.custom(chrome::menu_choice(&t, line, s.ui.cal.view == view).focus_selected(false));
        }
        if !model.calendar.calendars.is_empty() {
            menu = menu.separator().group_label("Calendars").custom(calendars);
        }
        menu.separator().item(MenuItem::new("Shortcuts and legend").key("cal-menu-help").shortcut("?").on_select(|s: &mut Teams| {
            s.close_layer(Layer::CalendarsMenu);
            s.open_calendar_help();
        }))
    })
}

#[cfg(test)]
mod tests {
    use super::{attendees_summary, when_line};
    use teams_core::api::models::GraphEvent;
    use teams_model::EventVm;

    fn detail(attendees: &[(&str, &str)]) -> GraphEvent {
        let attendees: Vec<_> = attendees.iter().map(|(name, response)| serde_json::json!({ "type": "required", "status": { "response": response }, "emailAddress": { "name": name, "address": format!("{name}@example.com") } })).collect();
        serde_json::from_value(serde_json::json!({ "id": "e", "subject": "s", "attendees": attendees })).unwrap_or_default()
    }

    #[test]
    fn who_else_is_coming_is_named_for_a_few_and_counted_for_more() {
        let said = |d: &GraphEvent| attendees_summary(d, "Sloane Avery", "Theo Hartley", |name| name.to_owned());
        // The organizer and you are no part of it.
        assert_eq!(said(&detail(&[("Sloane Avery", "organizer"), ("Theo Hartley", "accepted")])), "No one else invited");
        // A few are named with their answers, those who accepted first.
        let few = detail(&[("Oliver Sterling", "none"), ("Camille Durand", "tentativelyAccepted"), ("Clara Whitmore", "accepted"), ("Theo Hartley", "declined")]);
        assert_eq!(said(&few), "Clara Whitmore accepted · Camille Durand is tentative · Oliver Sterling hasn't answered");
        // More are counted: how many of them accepted, then the tentative and the declined.
        let more = detail(&[("A", "accepted"), ("B", "accepted"), ("C", "tentativelyAccepted"), ("D", "declined"), ("E", "none")]);
        assert_eq!(said(&more), "2 of 5 accepted · 1 tentative · 1 declined");
        let none = detail(&[("A", "none"), ("B", "none"), ("C", "none"), ("D", "declined")]);
        assert_eq!(said(&none), "4 invited · none accepted yet · 1 declined");
    }

    #[test]
    fn a_sheet_says_when_with_the_year_only_when_it_isnt_this_one() {
        let at = |y: i32, h: u32, m: u32| chrono::NaiveDate::from_ymd_opt(y, 10, 29).and_then(|d| d.and_hms_opt(h, m, 0)).and_then(|t| t.and_local_timezone(chrono::Local).single());
        let today = chrono::NaiveDate::from_ymd_opt(2026, 10, 28).unwrap_or_default();
        let e = EventVm { start: at(2026, 15, 0), end: at(2026, 16, 0), ..EventVm::default() };
        assert_eq!(when_line(&e, today), "Thu, Oct 29 · 3:00 – 4:00 PM");
        let across = EventVm { start: at(2026, 11, 30), end: at(2026, 12, 30), ..EventVm::default() };
        assert_eq!(when_line(&across, today), "Thu, Oct 29 · 11:30 AM – 12:30 PM");
        let next = EventVm { start: at(2027, 9, 0), end: at(2027, 9, 30), ..EventVm::default() };
        assert_eq!(when_line(&next, today), "Fri, Oct 29, 2027 · 9:00 – 9:30 AM");
        let all_day = EventVm { start: at(2026, 0, 0), all_day: true, ..EventVm::default() };
        assert_eq!(when_line(&all_day, today), "Thu, Oct 29 · all day");
    }
}
