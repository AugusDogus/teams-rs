//! An event's layers, as the GPUI app's: the flyout a press opens beside
//! the event (its title, Join and Chat, when, where, who invited the user
//! and how the invited have answered, the calendar it is on, the user's own
//! answer, and a button to the full dialog), the dialog a double press
//! opens (the answers to send, Join, Chat, Copy link, the details, the
//! invitation itself, and who is coming), one of the user's own events'
//! menu (Open, Delete event), and the Calendars menu (which shared
//! calendars show). An answer or a delete goes through the write gate; an
//! observer's changes nothing and says so. Join is the GPUI app's way to
//! its pre-join screen, which this copy doesn't have yet: it says so, and
//! the meeting's link is never handed to the browser.

use rune::{Align, Cursor, Drag, El, Phase, ScrollSpec, Side, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant};
use teams_core::api::Change;
use teams_model::EventVm;
use teams_model::calendar::{self as cal, ANSWERS};
use teams_model::vm::{response_group, response_label};

use super::{menu_layer, ts};
use crate::avatar;
use crate::chrome::{self, Dialog};
use crate::icons;
use crate::layers::Layer;
use crate::look::Look;
use crate::menus::{self, Place};
use crate::state::Teams;

/// An event's flyout, while open: the event, the element it hangs beside,
/// and when it opened on the poll clock (a press on its backdrop within a
/// double click's time of that is the double click's second press).
#[derive(Clone, Debug)]
pub struct EventFlyout {
    pub event: EventVm,
    pub anchor: String,
    pub opened_at: f64,
}

/// An event's full dialog, while open.
#[derive(Clone, Debug)]
pub struct EventModal {
    pub event: EventVm,
}

/// One of the user's own events' menu, at the secondary press that
/// opened it.
#[derive(Clone, Debug)]
pub struct EventMenu {
    pub event: EventVm,
    pub at: (f32, f32),
    /// Delete was pressed once: the next press does it.
    pub armed: bool,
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
    /// The flyout for `e`, beside where the press on `key` landed (or the
    /// element itself), its details asked for.
    pub fn open_event_flyout(&mut self, e: EventVm, key: &str) {
        self.ensure_event_detail(&e.id);
        let anchor = match &self.ui.cal.press {
            Some(p) if p.key == key => format!("{key}-press"),
            _ => key.to_owned(),
        };
        self.ui.layers.event_flyout = Some(EventFlyout { event: e, anchor, opened_at: self.ui.clock.now() });
    }

    /// The full dialog for `e` (the flyout goes), its details asked for.
    pub fn open_event(&mut self, e: EventVm) {
        self.ui.layers.event_flyout = None;
        self.ui.layers.event_menu = None;
        self.ensure_event_detail(&e.id);
        self.ui.layers.event_modal = Some(EventModal { event: e });
    }

    /// Whether event `id`'s sheet is open beside its card, which is then
    /// ringed as the one the keyboard is on.
    pub fn event_sheet_open(&self, id: &str) -> bool {
        let l = &self.ui.layers;
        l.event_flyout.as_ref().is_some_and(|f| f.event.id == id) || l.event_modal.as_ref().is_some_and(|m| m.event.id == id)
    }

    /// One of the user's own events' menu at `at`.
    pub fn open_event_menu(&mut self, e: EventVm, at: (f32, f32)) {
        self.ui.layers.event_flyout = None;
        // (Who is invited, for what removing it would do.)
        self.ensure_event_detail(&e.id);
        self.ui.layers.event_menu = Some(EventMenu { event: e, at, armed: false });
    }

    pub fn open_calendars_menu(&mut self) {
        self.open_calendars_menu_at(None);
    }

    /// The Calendars menu at the press on its button (`at`), else under it.
    pub fn open_calendars_menu_at(&mut self, at: Option<(f32, f32)>) {
        self.ui.layers.calendars_menu = Some(CalendarsMenu { at });
    }

    /// A press coming down on the flyout's backdrop at `at` (window
    /// points): the second press of a double click on the event (within a
    /// double click's time of the press that opened the flyout, and near
    /// `first`, where that one landed) opens the full dialog, as the GPUI
    /// app's scrim takes it; any other just closes the flyout.
    fn flyout_backdrop_down(&mut self, at: (f32, f32), first: Option<(f32, f32)>) {
        let Some(f) = self.ui.layers.event_flyout.take() else { return };
        let soon = self.ui.clock.now() - f.opened_at <= DOUBLE_CLICK;
        let near = first.is_some_and(|(x, y)| (at.0 - x).abs() <= DOUBLE_CLICK_SLOP && (at.1 - y).abs() <= DOUBLE_CLICK_SLOP);
        if soon && near {
            self.open_event(f.event);
        }
    }

    /// A double press on the flyout's panel opens the full dialog.
    fn flyout_double_pressed(&mut self) {
        if let Some(f) = self.ui.layers.event_flyout.take() {
            self.open_event(f.event);
        }
    }

    /// Join from an event: the layer it was pressed in closes and the
    /// meeting's pre-join screen opens (the GPUI app's `start_call`, named
    /// for the event), or the notice says why this window doesn't join
    /// (`call::Teams::start_call`). The link is never handed to the
    /// browser, which would join on this desktop outside the window's gate
    /// (an observer's too).
    fn join_event(&mut self, from: Layer) {
        let event = match from {
            Layer::EventFlyout => self.ui.layers.event_flyout.as_ref().map(|f| &f.event),
            _ => self.ui.layers.event_modal.as_ref().map(|m| &m.event),
        };
        let join = event.and_then(|e| e.join_url.clone().map(|url| (url, e.subject.clone())));
        self.close_layer(from);
        if let Some((url, subject)) = join {
            self.start_call(&url, Some(subject));
        }
    }

    /// Open the meeting's chat from an event.
    fn open_event_chat(&mut self, e: &EventVm, tx: &mut Tx) {
        let Some(cid) = e.chat_id.clone() else { return };
        self.ui.layers.event_flyout = None;
        self.ui.layers.event_modal = None;
        self.show_chat_titled(&cid, Some(e.subject.clone()), tx);
        self.return_keyboard();
    }

    /// Answer the invitation to event `id` with `answer` ("Accept",
    /// "Tentative", "Decline"), as the web client sends it: the event and
    /// its attendee list read the new answer once it has gone. An
    /// observer's sends nothing, and the notice says so.
    pub fn respond_to_event(&mut self, id: &str, answer: &'static str) {
        if self.m.read().calendar.responding.is_some() {
            return;
        }
        let went = {
            let id = id.to_owned();
            let asked = id.clone();
            self.write("Answering an invitation", Change::Other, move |client| async move { client.respond_to_event(&asked, answer).await }, move |s: &mut Teams, result, _| {
                s.m.write().calendar.responding = None;
                if result.is_ok() {
                    s.answered(&id, cal::response_after(answer));
                }
                true
            })
        };
        if went {
            self.m.write().calendar.responding = Some(id.to_owned());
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
            self.notify(format!("\u{201c}{}\u{201d} isn't yours to delete: only its organizer can.", e.subject));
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
        let said = if self.event_has_people(&e) {
            format!("Press Delete again to cancel \u{201c}{}\u{201d} for everyone.\nEveryone invited is told, and it leaves every calendar. It can't be undone here.", e.subject)
        } else {
            format!("Press Delete again to delete \u{201c}{}\u{201d}.\nIt is taken off your calendar. It can't be undone here.", e.subject)
        };
        self.ui.cal.delete_asked = Some((e.id, said.clone()));
        self.notify(said);
    }

    /// Take one of the user's events off the calendar (its invited are
    /// told): the live copy takes it off at once and the grid loads again
    /// after; an observer's stays, and the notice says so.
    pub fn delete_event(&mut self, id: &str) {
        let calendar_id = self.m.read().calendar.events.iter().find(|e| e.id == id).and_then(|e| e.calendar_id.clone());
        if self.held(Change::Other).is_none() {
            let c = &mut self.m.write().calendar;
            c.events.retain(|e| e.id != id);
            c.own.retain(|e| e.id != id);
            c.shared.retain(|e| e.id != id);
        }
        let id = id.to_owned();
        self.write("Deleting an event", Change::Other, move |client| async move { client.delete_event(calendar_id.as_deref(), &id).await }, |s: &mut Teams, _, _| {
            s.calendar_changed();
            true
        });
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

/// The timed meetings of `events` that share `e`'s time: those still on
/// (what it conflicts with), and those canceled. None for an all-day
/// event or one that was itself canceled.
pub fn sharing_its_time<'a>(e: &EventVm, events: &'a [EventVm]) -> (Vec<&'a EventVm>, Vec<&'a EventVm>) {
    let (false, Some(start), Some(end)) = (e.all_day || e.cancelled, e.start, e.end) else { return (Vec::new(), Vec::new()) };
    let at_its_time = |o: &&EventVm| o.id != e.id && !o.all_day && o.start.zip(o.end).is_some_and(|(from, to)| from < end && to > start);
    events.iter().filter(at_its_time).partition(|o| !o.cancelled)
}

/// Join: the kit's submit button, as the plan maps the GPUI app's
/// accent-filled Join (rune-kit has no accent-filled button).
fn join_button() -> Button {
    Button::new("Join").icon(&icons::VIDEO).variant(ButtonVariant::Submit).control_size(ControlSize::Large)
}

/// A plain kit button (Chat, Copy link).
fn outlined(label: &str) -> Button {
    Button::new(label).variant(ButtonVariant::Neutral).control_size(ControlSize::Large)
}

/// An event's location, in the flyout and the dialog: a link when it is
/// one (a meeting held elsewhere gives its address as the location), whose
/// secondary press offers to open or copy it; a name, as the GPUI app
/// hides it, in streamer mode.
fn location(e: &EventVm, key: &str, t: &Look) -> El {
    let loc = e.location.trim();
    if loc.is_empty() {
        return text("No location added").font(ts(13.0, 400.0)).color(t.tertiary);
    }
    if t.streamer {
        return t.name(loc).key(key).font(ts(13.0, 400.0)).color(t.text).truncate();
    }
    if loc.starts_with("https://") || loc.starts_with("http://") {
        // A link in the text, so the text stays selectable round it.
        return text(loc.to_owned())
            .key(key)
            .font(ts(13.0, 400.0))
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
    text(loc.to_owned()).key(key).font(ts(13.0, 400.0)).color(t.text).wrap().selectable(true)
}

/// The flyout: ours on the kit's raised popover surface (glass while it
/// is on, `reactions::popup::surface`, as the person's card and the
/// pickers), placed and brought in as the kit's popovers are
/// (`chrome::raised_in`: rune-kit's Popover clamps to 320 points and
/// anchors only to a trigger it wraps, G6), its buttons kit buttons.
pub fn flyout_view(s: &Teams, f: &EventFlyout) -> El {
    let t = Look::current();
    let k = &t.kit;
    let e = &f.event;
    let (resp, resp_ok) = response_label(e.response.as_deref());
    let line = |glyph: &'static rune::Icon, body: El| row().gap(10.0).items_center().py(6.0).child(icon(glyph, 15.0).color(k.c.icon_muted)).child(col().grow(1.0).min_w(0.0).child(body));
    let ev = e.clone();
    let expand = IconButton::new(&icons::MAXIMIZE_2)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Regular)
        .label("Open the event")
        .help("Open the event")
        .on_press(move |s: &mut Teams| s.open_event(ev.clone()))
        .build(k)
        .key("ev-expand");
    let head = row().items_center().justify_between().child(text("Calendar").font(k.ty.small).color(k.c.text_faint)).child(expand);
    let mut panel = crate::reactions::popup::surface(&t, col().key("event-flyout").w(380.0).padding(16.0).gap(4.0), k.radius.xl)
        .child(head)
        .child(col().pt(4.0).pb(10.0).child(t.name(&e.subject).key("ev-fly-title").font(rune::TextStyle { size: 18.0, ..k.ty.ui_medium }.lh(24.0)).color(k.c.text_base).wrap().w_full()));
    if e.join_url.is_some() || e.chat_id.is_some() {
        let mut buttons = row().gap(8.0).pb(10.0);
        if e.join_url.is_some() {
            buttons = buttons.child(join_button().on_press(|s: &mut Teams| s.join_event(Layer::EventFlyout)).build(k).key("ev-fly-join"));
        }
        if e.chat_id.is_some() {
            let ev = e.clone();
            buttons = buttons.child(outlined("Chat").on_press_tx(move |s: &mut Teams, tx: &mut Tx| s.open_event_chat(&ev, tx)).build(k).key("ev-fly-chat"));
        }
        panel = panel.child(buttons);
    }
    let mut when = row().gap(8.0).child(text(cal::event_when(e)).key("ev-fly-when").font(k.ty.ui).color(k.c.text_base));
    if e.series {
        when = when.child(text("Series ↻").font(k.ty.ui).color(k.c.text_faint));
    }
    panel = panel.child(line(&icons::CLOCK, when)).child(line(&icons::MAP_PIN, location(e, "ev-where-fly", &t)));
    if !e.organizer.is_empty() {
        let mut who = col().gap(1.0).child(row().gap(4.0).child(t.name(&e.organizer).font(k.ty.ui).color(k.c.text_base)).child(text("invited you.").font(k.ty.ui).color(k.c.text_base)));
        if let Some(summary) = s.m.read().calendar.details.get(&e.id).and_then(cal::response_summary) {
            who = who.child(text(summary).key("ev-fly-summary").font(k.ty.text_xsmall).color(k.c.text_faint));
        }
        panel = panel.child(line(&icons::USERS, who));
    }
    if let Some(name) = &e.calendar {
        let calendar = row().child(text("Calendar: ").font(k.ty.ui).color(k.c.text_faint)).child(t.name(name).font(k.ty.ui).color(k.c.text_faint));
        panel = panel.child(line(&icons::MAP_PIN, calendar));
    }
    panel = panel.child(line(&icons::CHECK, text(resp).key("ev-fly-response").font(k.ty.ui).color(if resp_ok { t.accent_text } else { k.c.text_muted })));
    // The backdrop takes a double click's second press, which lands
    // beside the panel (it hangs off the first one), as it comes down;
    // where the first landed is the point the panel hangs from, less the
    // flyout's offset.
    let first = f
        .anchor
        .ends_with("-press")
        .then(|| rune::memo::window_layout(&f.anchor))
        .flatten()
        .map(|[x, y, ..]| (x - super::card::FLYOUT_OFFSET.0, y - super::card::FLYOUT_OFFSET.1));
    // The backdrop is there at once, so the panel brings itself in (a
    // child mounted under an entering parent rides its entrance).
    let panel = panel.on_press(|_: &mut Teams| {}).cursor(rune::Cursor::Default).on_double_press(|s: &mut Teams| s.flyout_double_pressed());
    col()
        .key("event-flyout-backdrop")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .transition(chrome::instant())
        .modal(false, Teams::dismiss_top_layer)
        .on_drag(move |s: &mut Teams, d: &mut Drag, _: &mut Tx| {
            if d.phase == Phase::Down {
                s.flyout_backdrop_down((d.x, d.y), first);
            }
        })
        .on_press(|_: &mut Teams| {}).cursor(rune::Cursor::Default)
        .on_secondary_press(|s: &mut Teams, _, _| s.dismiss_top_layer())
        .child(chrome::raised_in(k, panel, &f.anchor, Side::Bottom, Align::Start, 0.0))
}

/// The full dialog, as `chrome::Dialog` draws one: its title the event's
/// (its subject blurred in streamer mode, `Dialog::title_with`), the
/// answers and the meeting's buttons kit buttons, the details, the
/// invitation and who is coming in cards on the Kit's tokens under them,
/// at most 720 points tall, the invitation scrolling in its card.
pub fn modal_view(s: &Teams, m: &EventModal, height: f32) -> El {
    let t = Look::current();
    let k = &t.kit;
    let e = &m.event;
    let (resp, resp_ok) = response_label(e.response.as_deref());
    let model = s.m.read();
    let detail = model.calendar.details.get(&e.id);

    // A meeting that is over asks nothing: no Join, no answer to give.
    // (Nor does one that was canceled, whenever it was to be.)
    let ended = e.cancelled || e.end.is_some_and(|end| end.naive_local() < s.ui.cal.now);
    let mut toolbar = row().w_full().gap(8.0).items_center().px(16.0).py(10.0);
    if e.response.as_deref() == Some("Organizer") {
        let mut label = row().key("ev-dlg-organizer").gap(6.0).items_center().px(10.0).h(28.0).radius(k.radius.lg).border(1.0, k.c.border_muted);
        if resp_ok {
            label = label.child(icon(&icons::CHECK, 13.0).color(t.accent_text));
        }
        toolbar = toolbar.child(label.child(text(resp).font(k.ty.ui).color(if resp_ok { t.accent_text } else { k.c.text_muted })));
    } else {
        // How you've answered, then the answers, as the web client's event
        // view offers them: the one given lit and ticked; a press sends it
        // to the organizer. A meeting that is over, or was canceled, asks
        // nothing: what you answered is said, and there is nothing left to
        // answer.
        toolbar = toolbar.child(text(answer_words(e)).key("ev-dlg-answer").font(k.ty.ui_medium).color(k.c.text_base).mr(4.0));
        let pending = s.m.read().calendar.responding.as_deref() == Some(e.id.as_str());
        for (answer, label, reads) in ANSWERS.into_iter().filter(|_| !ended) {
            let current = e.response.as_deref() == Some(reads);
            let id = e.id.clone();
            let variant = if current { ButtonVariant::Neutral } else { ButtonVariant::Outline };
            let mut b = Button::new(label).variant(variant).control_size(ControlSize::Large).disabled(pending);
            if current {
                b = b.icon(&icons::CHECK);
            }
            let b = b
                .on_press(move |s: &mut Teams| {
                    if !current {
                        s.respond_to_event(&id, answer);
                    }
                })
                .build(k)
                .key(format!("ev-dlg-rsvp-{answer}"));
            toolbar = toolbar.child(b);
        }
    }
    toolbar = toolbar.child(el().grow(1.0));
    // (No Join on a meeting that is over, or was canceled.)
    if e.join_url.is_some() && !ended {
        toolbar = toolbar.child(join_button().on_press(|s: &mut Teams| s.join_event(Layer::EventModal)).build(k).key("ev-dlg-join"));
    }
    if e.chat_id.is_some() {
        let ev = e.clone();
        toolbar = toolbar.child(outlined("Open chat").on_press_tx(move |s: &mut Teams, tx: &mut Tx| s.open_event_chat(&ev, tx)).build(k).key("ev-dlg-chat"));
    }
    if let Some(url) = e.join_url.clone() {
        toolbar = toolbar.child(outlined("Copy link").on_press_tx(move |_: &mut Teams, tx: &mut Tx| tx.copy(url.clone())).build(k).key("ev-dlg-copy"));
    }

    let card = |e: El| e.radius(k.radius.lg).fill(k.c.bg_base).border(1.0, k.c.border_muted);
    let detail_row = |name: &str, body: El| {
        row()
            .gap(12.0)
            .items_start()
            .py(5.0)
            .child(col().w(96.0).child(text(name.to_owned()).font(k.ty.text_xsmall).color(k.c.text_faint)))
            .child(col().grow(1.0).min_w(0.0).child(body))
    };
    // When, and before it that it was canceled or has ended.
    let when_words = if e.cancelled {
        format!("Canceled · {}", cal::event_when(e))
    } else if ended {
        format!("Ended · {}", cal::event_when(e))
    } else {
        cal::event_when(e)
    };
    let mut when = row().gap(8.0).child(text(when_words).key("ev-dlg-when").font(k.ty.ui).color(k.c.text_base));
    if e.series {
        when = when.child(text("· Repeats").font(k.ty.ui).color(k.c.text_faint));
    }
    let mut details = card(col().key("ev-dlg-details").w_full().padding(16.0).gap(2.0))
        .child(col().pb(8.0).child(t.name(&e.subject).key("ev-dlg-title").font(rune::TextStyle { size: 20.0, ..k.ty.ui_medium }.lh(24.0)).color(k.c.text_base).wrap().w_full()));
    if !e.organizer.is_empty() {
        details = details.child(detail_row("Organizer", t.name(&e.organizer).font(k.ty.ui).color(k.c.text_base)));
    }
    details = details.child(detail_row("When", when));
    // (Not a place that only says it is a Teams meeting: Join says so.)
    if !(e.join_url.is_some() && e.location.trim().eq_ignore_ascii_case("Microsoft Teams Meeting")) {
        details = details.child(detail_row("Where", location(e, "ev-where-dlg", &t)));
    }
    // One of a series: what an answer given here answers.
    if e.series && !ended && e.response.as_deref() != Some("Organizer") {
        details = details.child(col().pt(6.0).child(text("This meeting repeats. Your answer here is for this occurrence.").key("ev-dlg-series-note").font(k.ty.text_xsmall).color(k.c.text_faint).wrap().w_full()));
    }
    // The meetings it shares its time with, and one canceled at its time:
    // each a way to that meeting.
    let (overlaps, called_off) = sharing_its_time(e, &model.calendar.events);
    if !overlaps.is_empty() {
        let mut block = col()
            .key("ev-dlg-conflict")
            .w_full()
            .mt(8.0)
            .px(10.0)
            .py(8.0)
            .gap(4.0)
            .radius(k.radius.md)
            .fill(t.warning.alpha(0.10))
            .child(text(if overlaps.len() == 1 { "Conflicts with another meeting" } else { "Conflicts with other meetings" }).font(k.ty.text_xsmall_medium).color(t.warning));
        for (n, other) in overlaps.into_iter().enumerate() {
            let range = other.start.zip(other.end).map(|(from, to)| format!("{} – {}", from.format("%-I:%M"), to.format("%-I:%M %p")));
            let open = other.clone();
            block = block.child(
                t.kit
                    .interactive(col().key(format!("ev-dlg-overlap-{n}")).role("button").label(t.shown(&other.subject).into_owned()).w_full().px(6.0).py(3.0).radius(k.radius.sm))
                    .child(t.name(&other.subject).font(k.ty.ui).color(k.c.text_base).max_lines(2).w_full())
                    .children(range.map(|range| text(range).font(k.ty.text_xsmall).color(k.c.text_faint)))
                    .on_press(move |s: &mut Teams| s.open_event(open.clone())),
            );
        }
        details = details.child(block);
    }
    for (n, other) in called_off.into_iter().enumerate() {
        let name = other.subject.strip_prefix("Canceled: ").unwrap_or(&other.subject).to_owned();
        let shown = format!("Also at this time, canceled: {}", t.shown(&name));
        let open = other.clone();
        details = details.child(
            t.kit
                .interactive(row().key(format!("ev-dlg-called-off-{n}")).role("button").label(shown.clone()).w_full().mt(6.0).h(28.0).px(8.0).gap(7.0).items_center().radius(k.radius.md).fill(k.c.layer_01))
                .child(icon(&icons::CALENDAR_X, 13.0).color(k.c.icon_muted))
                .child(text(shown).font(k.ty.text_xsmall).color(k.c.text_faint).truncate().grow(1.0).shrink().min_w(0.0))
                .child(icon(&icons::CHEVRON_RIGHT, 13.0).color(k.c.icon_muted))
                .on_press(move |s: &mut Teams| s.open_event(open.clone())),
        );
    }

    // The invitation's body scrolls in its card; the details stay put.
    let mut body = col().w_full().padding(16.0).gap(6.0);
    if e.online {
        body = body.child(text("Microsoft Teams").font(rune::TextStyle { size: 16.0, ..k.ty.ui_medium }.lh(22.0)).color(k.c.text_base));
        if e.join_url.is_some() {
            const JOIN_NOW: &str = "Join the meeting now";
            body = body.child(
                text(JOIN_NOW)
                    .key("ev-dlg-join-link")
                    .font(ts(13.5, 400.0))
                    .color(t.accent_text)
                    .decorations(vec![rune::Span::new(0, JOIN_NOW.len()).underline(t.accent_text)])
                    .cursor(Cursor::Pointer)
                    .on_press(|s: &mut Teams| s.join_event(Layer::EventModal)),
            );
        }
    }
    match detail.and_then(|d| d.body.as_ref()).filter(|b| b.content_type.eq_ignore_ascii_case("html") && !b.content.trim().is_empty()) {
        // The whole invitation, as Graph hands it over.
        // A secondary press on one of its links offers to open or copy it.
        Some(b) => body = body.child(crate::html_view::piece(&b.content, &mut crate::html_view::Ctx::new(&t, t.secondary, "ev-body").link_menu().within(crate::scrollbar::Surface::EventBody))),
        None => {
            let lines = cal::body_lines(&e.body_preview);
            if lines.is_empty() && !e.online {
                body = body.child(text("No details in the invitation.").font(ts(13.5, 400.0)).color(k.c.text_faint));
            }
            let known = s.known_names(crate::state::Pane::Main);
            for (line, strong) in lines {
                let words = t.with_names(&known, &line, ts(13.5, if strong { 600.0 } else { 400.0 }), t.secondary, None).w_full();
                body = body.child(if strong { col().pt(6.0).w_full().child(words) } else { words });
            }
        }
    }
    // As tall as the invitation while the dialog is being sized; once it
    // is, the rest of its column under the details (CSS's `flex: 1 1
    // auto`: a full height that gives way), scrolling when that is less.
    // Middle-click autoscroll, the invitation a `text_column` so dragging
    // still selects.
    let surface = crate::scrollbar::Surface::EventBody;
    let body = card(col().key("ev-dlg-body").w_full().h_full().shrink().min_h(0.0)).clip_rounded(k.radius.lg).scroll(ScrollSpec { stick_bottom: false }).child(crate::autoscroll::text_column(body));
    let body = crate::scrollbar::framed(s, surface, col().w_full().h_full().shrink().min_h(0.0), crate::autoscroll::on_middle(s, surface, body));

    // Who is coming, by their answer.
    let mut tracking = col().w_full().padding(16.0).gap(10.0).child(text("Tracking").font(rune::TextStyle { size: 15.0, ..k.ty.ui_medium }.lh(20.0)).color(k.c.text_base));
    if !e.organizer.is_empty() {
        tracking = tracking
            .child(text("Organizer").font(k.ty.text_xsmall).color(k.c.text_faint))
            .child(row().gap(8.0).items_center().child(avatar::disc(&e.organizer, &e.organizer, 28.0)).child(t.name(&e.organizer).font(k.ty.ui).color(k.c.text_base)));
    }
    tracking = tracking
        .child(col().pt(4.0).child(text("Attendees").font(k.ty.text_xsmall).color(k.c.text_faint)))
        .child(text(cal::my_response_line(e.response.as_deref())).key("ev-dlg-mine").font(k.ty.ui).color(k.c.text_base));
    match detail {
        None => tracking = tracking.child(text("Loading attendees…").key("ev-dlg-loading").font(k.ty.text_xsmall).color(k.c.text_faint)),
        Some(d) => {
            for group in ["Accepted", "Tentative", "Declined", "Didn't respond"] {
                let members: Vec<_> = d.attendees.iter().filter(|a| response_group(&a.status.response) == group).collect();
                if members.is_empty() {
                    continue;
                }
                tracking = tracking.child(col().pt(6.0).child(text(format!("{group}: {}", members.len())).font(k.ty.text_xsmall_medium).color(k.c.text_muted)));
                for a in members {
                    let name = a.email_address.name.clone();
                    let kind = if a.kind == "optional" { "Optional" } else { "Required" };
                    tracking = tracking.child(
                        row()
                            .gap(8.0)
                            .items_center()
                            .py(2.0)
                            .child(avatar::disc(&name, &a.email_address.address, 26.0))
                            .child(col().min_w(0.0).child(t.name(&name).font(k.ty.ui).color(k.c.text_base).truncate()).child(text(kind).font(k.ty.small).color(k.c.text_faint))),
                    );
                }
            }
        }
    }
    let tracking = card(col().key("ev-dlg-tracking").w(240.0).h_full()).clip_rounded(k.radius.lg).scroll(ScrollSpec { stick_bottom: false }).child(tracking);
    let surface = crate::scrollbar::Surface::EventTracking;
    let tracking = crate::scrollbar::framed(s, surface, col().w(240.0).h_full(), crate::autoscroll::on_middle(s, surface, tracking));

    let suffix = if e.series { " - Event instance - Calendar" } else { " - Event - Calendar" };
    let title = format!("{}{suffix}", t.shown(&e.subject));
    // The subject blurred in streamer mode, as the GPUI app's title bar
    // draws it (`name_el(&e.subject)` before the rest).
    let (subject, blur) = (t.shown(&e.subject).into_owned(), t.name_blur());
    let heading = move |font: rune::TextStyle, ink: rune::Color| -> El {
        if blur == 0.0 {
            return text(format!("{subject}{suffix}")).font(font).color(ink);
        }
        row().min_w(0.0).child(text(subject).blur(blur).font(font).color(ink).shrink().truncate()).child(text(suffix).font(font).color(ink))
    };
    let rule = || el().w_full().h(1.0).fill(k.c.border_muted);
    // As tall as the taller of its columns, until the cap: the dialog
    // takes the height of what it holds, as the GPUI app's. The cap is the
    // whole panel's, less the kit header over the body (16 points round
    // the title row, as tall as its 18 point Close button).
    let cap = (height - 48.0).min(720.0) - DIALOG_HEADER;
    let content = row().w_full().shrink().min_h(0.0).items_start().gap(12.0).padding(12.0).child(col().grow(1.0).min_w(0.0).h_full().gap(12.0).child(details).child(body)).child(tracking);
    let inner = col().w_full().max_h(cap).clip_rounded(0.0).child(rule()).child(toolbar).child(rule()).child(content);
    Dialog::new("event", title, Teams::dismiss_top_layer).title_with(heading).width(960.0).child(inner).build(&t)
}

/// The height `chrome::Dialog`'s header takes over a body when the title
/// has no description under it: 16 points of padding round the row, as
/// tall as its Close button (20 points, drawn 2 above the row's top).
const DIALOG_HEADER: f32 = 16.0 + 18.0 + 16.0;

/// One of the user's own events' menu, ours on the Kit's tokens
/// (`chrome::menu`, keyed `event-menu`): a kit `Menu` closes on a choice,
/// and deleting asks once more, the menu staying to say what it does (it
/// can't be taken back here as a move can). Open, then the danger row: a
/// meeting with people invited is canceled for them all ("Cancel
/// meeting…"), an appointment of one's own only taken off the calendar
/// ("Delete event"); armed, the row asks again and its consequence is
/// said under it (the GPUI app's `render_event_menu`).
pub fn menu_view(s: &Teams, m: &EventMenu) -> El {
    let t = Look::current();
    let k = &t.kit;
    let (open, delete) = (m.event.clone(), m.event.id.clone());
    let shared = s.event_has_people(&m.event);
    let (label, armed, consequence) = if shared {
        ("Cancel meeting…", "Cancel it for everyone? Click again", "Everyone invited is told the meeting is canceled, and it leaves every calendar. It can't be undone here.")
    } else {
        ("Delete event", "Delete it? Click again", "It is taken off your calendar. It can't be undone here.")
    };
    let words = if m.armed { armed } else { label };
    let open = chrome::menu_item(&t, "ev-menu-open", Some(&icons::CALENDAR), "Open").on_press(move |s: &mut Teams| {
        s.close_layer(Layer::EventMenu);
        s.open_event(open.clone());
    });
    let remove = chrome::menu_row(&t, "ev-menu-delete")
        .label(words)
        .child(icon(&icons::X, 14.0).color(k.c.danger.fg))
        .child(text(words).font(k.ty.ui_compact).color(k.c.danger.fg).truncate().grow(1.0).shrink())
        .on_press(move |s: &mut Teams| {
            let armed = s.ui.layers.event_menu.as_ref().is_some_and(|m| m.armed);
            if !armed {
                if let Some(m) = s.ui.layers.event_menu.as_mut() {
                    m.armed = true;
                }
                return;
            }
            s.close_layer(Layer::EventMenu);
            s.delete_event(&delete);
        });
    let mut panel = chrome::menu(&t).w(250.0).child(open).child(chrome::menu_separator(&t)).child(remove);
    if m.armed {
        panel = panel.child(col().px(12.0).pt(2.0).pb(6.0).child(text(consequence).key("ev-menu-consequence").font(k.ty.text_xsmall).color(k.c.text_faint).wrap().w_full()));
    }
    menus::popover("event-menu", Place::At(m.at.0, m.at.1), panel, None, Teams::dismiss_top_layer)
}

/// The Calendars menu, ours on the Kit's floating surface
/// (`chrome::menu`, keyed `calendars-menu`, under its button by
/// `menu_layer`) rather than the kit's Menu: a calendar's name and its
/// owner's are names, blurred in streamer mode as the GPUI app draws
/// them, and a kit item's label and description are Strings (G16). A
/// checkbox row per calendar (`cal-pick-ID`), its owner under its name,
/// the kit menu's tick at its end while it shows, ticked and unticked in
/// place with the keyboard staying on it; the default one always shows,
/// in the faint ink, and is no control.
pub fn calendars_view(s: &Teams) -> El {
    let t = Look::current();
    let k = &t.kit;
    let model = s.m.read();
    // The views, each with its key: this is 3 days' way by the pointer
    // where the bar has no button for it.
    let mut panel = chrome::menu(&t).min_w(240.0).child(chrome::menu_heading(&t, "View"));
    for (view, key) in cal::CalView::ALL.into_iter().zip(["D", "3", "X", "W", "M"]) {
        let line = chrome::menu_row(&t, format!("calendar-view-{}", view.label()))
            .role("menuitemradio").label(view.label()).checked(s.ui.cal.view == view)
            .child(text(view.label()).font(k.ty.ui_compact).color(t.text))
            .child(el().grow(1.0))
            .child(rune_kit::Keybind::new(&[key]).build(k))
            .on_press(move |s: &mut Teams| {
                s.set_cal_view(view);
                s.close_layer(Layer::CalendarsMenu);
            });
        panel = panel.child(chrome::menu_choice(&t, line, s.ui.cal.view == view).focus_selected(false));
    }
    if !model.calendar.calendars.is_empty() {
        panel = panel.child(chrome::menu_separator(&t)).child(chrome::menu_heading(&t, "Calendars"));
    }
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
    // The way to the sheet of keys and gestures.
    let help = chrome::menu_row(&t, "cal-menu-help")
        .label("Shortcuts and legend")
        .child(text("Shortcuts and legend").font(k.ty.ui_compact).color(t.text).truncate().grow(1.0).shrink().min_w(0.0))
        .child(rune_kit::Keybind::new(&["?"]).build(k))
        .on_press(|s: &mut Teams| {
            s.close_layer(Layer::CalendarsMenu);
            s.open_calendar_help();
        });
    panel = panel.child(calendars).child(chrome::menu_separator(&t)).child(help);
    let at = s.ui.layers.calendars_menu.and_then(|m| m.at);
    menu_layer("calendars-menu", Place::at_or_under(at, (0.0, CALENDARS_MENU_DROP), "cal-list"), panel, Teams::dismiss_top_layer)
}
