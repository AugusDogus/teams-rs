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
use teams_core::api::Change;
use teams_model::EventVm;
use teams_model::calendar::{self as cal, ANSWERS};
use teams_model::vm::{response_group, response_label};

use super::ts;
use crate::avatar;
use crate::icons;
use crate::layers::Layer;
use crate::look::Look;
use crate::menu::{self, Place};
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
}

/// The Calendars menu, while open (under its button).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CalendarsMenu;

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

    /// One of the user's own events' menu at `at`.
    pub fn open_event_menu(&mut self, e: EventVm, at: (f32, f32)) {
        self.ui.layers.event_flyout = None;
        self.ui.layers.event_menu = Some(EventMenu { event: e, at });
    }

    pub fn open_calendars_menu(&mut self) {
        self.ui.layers.calendars_menu = Some(CalendarsMenu);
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

/// A button on the accent (Join).
fn join_button(key: &str) -> El {
    let t = Look::current();
    row()
        .key(key)
        .gap(6.0)
        .items_center()
        .px(14.0)
        .py(6.0)
        .radius(7.0)
        .fill(t.accent)
        .cursor(Cursor::Pointer)
        .child(icon(&icons::VIDEO, 14.0).color(rune::Color::WHITE))
        .child(text("Join").font(ts(13.0, 600.0)).color(rune::Color::WHITE))
}

/// An outlined button (Chat, Copy link).
fn outlined(key: &str, label: &str, t: &Look) -> El {
    row().key(key).px(14.0).py(6.0).radius(7.0).border(1.0, t.border_strong).hover(t.overlay).cursor(Cursor::Pointer).child(text(label).font(ts(13.0, 400.0)).color(t.text))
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
            .color(t.accent)
            .wrap_anywhere()
            .w_full()
            // Underlined, as the GPUI app's text view draws a link.
            .decorations(vec![rune::Span::new(0, loc.len()).underline(t.accent)])
            .link(rune::Link::new(0..loc.len(), loc))
            .on_link(|s: &mut Teams, href: &str, tx: &mut Tx| s.open_link(href, tx))
            .on_link_secondary(|s: &mut Teams, href: &str, p: rune::PointerPress, _: &mut Tx| s.open_link_menu(href, (p.x, p.y)))
            .selectable(true);
    }
    text(loc.to_owned()).key(key).font(ts(13.0, 400.0)).color(t.text).wrap().selectable(true)
}

/// The flyout.
pub fn flyout_view(s: &Teams, f: &EventFlyout) -> El {
    let t = Look::current();
    let e = &f.event;
    let (resp, resp_ok) = response_label(e.response.as_deref());
    let line = |glyph: &'static rune::Icon, body: El| row().gap(10.0).items_center().py(6.0).child(icon(glyph, 15.0).color(t.tertiary)).child(col().grow(1.0).min_w(0.0).child(body));
    let ev = e.clone();
    let head = row()
        .items_center()
        .justify_between()
        .child(text("Calendar").font(ts(12.0, 400.0)).color(t.tertiary))
        .child(
            col()
                .key("ev-expand")
                .size(24.0, 24.0)
                .radius(6.0)
                .center()
                .hover(t.overlay)
                .cursor(Cursor::Pointer)
                .child(icon(&icons::MAXIMIZE_2, 13.0).color(t.secondary))
                .on_press(move |s: &mut Teams| s.open_event(ev.clone())),
        );
    let mut panel = menu::glass(&t, col().key("event-flyout").w(380.0).padding(16.0).gap(4.0).radius(10.0))
        .child(head)
        .child(col().pt(4.0).pb(10.0).child(t.name(&e.subject).key("ev-fly-title").font(ts(18.0, 600.0)).color(t.text).wrap().w_full()));
    if e.join_url.is_some() || e.chat_id.is_some() {
        let mut buttons = row().gap(8.0).pb(10.0);
        if e.join_url.is_some() {
            buttons = buttons.child(join_button("ev-fly-join").on_press(|s: &mut Teams| s.join_event(Layer::EventFlyout)));
        }
        if e.chat_id.is_some() {
            let ev = e.clone();
            buttons = buttons.child(outlined("ev-fly-chat", "Chat", &t).on_press_tx(move |s: &mut Teams, tx: &mut Tx| s.open_event_chat(&ev, tx)));
        }
        panel = panel.child(buttons);
    }
    let mut when = row().gap(8.0).child(text(cal::event_when(e)).key("ev-fly-when").font(ts(13.0, 400.0)).color(t.text));
    if e.series {
        when = when.child(text("Series ↻").font(ts(13.0, 400.0)).color(t.tertiary));
    }
    panel = panel.child(line(&icons::CLOCK, when)).child(line(&icons::MAP_PIN, location(e, "ev-where-fly", &t)));
    if !e.organizer.is_empty() {
        let mut who = col().gap(1.0).child(row().gap(4.0).child(t.name(&e.organizer).font(ts(13.0, 400.0)).color(t.text)).child(text("invited you.").font(ts(13.0, 400.0)).color(t.text)));
        if let Some(summary) = s.m.read().calendar.details.get(&e.id).and_then(cal::response_summary) {
            who = who.child(text(summary).key("ev-fly-summary").font(ts(12.0, 400.0)).color(t.tertiary));
        }
        panel = panel.child(line(&icons::USERS, who));
    }
    if let Some(name) = &e.calendar {
        let calendar = row().child(text("Calendar: ").font(ts(13.0, 400.0)).color(t.tertiary)).child(t.name(name).font(ts(13.0, 400.0)).color(t.tertiary));
        panel = panel.child(line(&icons::MAP_PIN, calendar));
    }
    panel = panel.child(line(&icons::CHECK, text(resp).key("ev-fly-response").font(ts(13.0, 400.0)).color(if resp_ok { t.accent } else { t.secondary })));
    // The backdrop takes a double click's second press, which lands
    // beside the panel (it hangs off the first one), as it comes down;
    // where the first landed is the point the panel hangs from, less the
    // flyout's offset.
    let first = f
        .anchor
        .ends_with("-press")
        .then(|| rune::memo::layout(&f.anchor))
        .flatten()
        .map(|[x, y, ..]| (x - super::card::FLYOUT_OFFSET.0, y - super::card::FLYOUT_OFFSET.1));
    // It arrives from the left, beside the pointer, as the GPUI app's
    // `event-flyout-in` (the transparent backdrop carries the panel in).
    col()
        .key("event-flyout-backdrop")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .transition(crate::motion::pop_in(-crate::motion::POP_TRAVEL, 0.0))
        .modal(false, Teams::dismiss_top_layer)
        .on_drag(move |s: &mut Teams, d: &mut Drag, _: &mut Tx| {
            if d.phase == Phase::Down {
                s.flyout_backdrop_down((d.x, d.y), first);
            }
        })
        .on_press(|_: &mut Teams| {})
        .on_secondary_press(|s: &mut Teams, _, _| s.dismiss_top_layer())
        .child(panel.on_press(|_: &mut Teams| {}).on_double_press(|s: &mut Teams| s.flyout_double_pressed()).anchored_fit(f.anchor.clone(), Side::Bottom, Align::Start, 0.0))
}

/// The full dialog.
pub fn modal_view(s: &Teams, m: &EventModal, height: f32) -> El {
    let t = Look::current();
    let e = &m.event;
    let (resp, resp_ok) = response_label(e.response.as_deref());
    let model = s.m.read();
    let detail = model.calendar.details.get(&e.id);

    let mut toolbar = row().w_full().gap(8.0).items_center().px(16.0).py(10.0);
    if e.response.as_deref() == Some("Organizer") {
        let mut label = row().key("ev-dlg-organizer").gap(6.0).items_center().px(10.0).py(5.0).radius(6.0).border(1.0, t.border);
        if resp_ok {
            label = label.child(icon(&icons::CHECK, 13.0).color(t.accent));
        }
        toolbar = toolbar.child(label.child(text(resp).font(ts(13.0, 400.0)).color(if resp_ok { t.accent } else { t.secondary })));
    } else {
        // The answers, as the web client's event view offers them: the one
        // given lit; a press sends it to the organizer.
        let pending = s.m.read().calendar.responding.as_deref() == Some(e.id.as_str());
        for (answer, label, reads) in ANSWERS {
            let current = e.response.as_deref() == Some(reads);
            let id = e.id.clone();
            let mut b = row()
                .key(format!("ev-dlg-rsvp-{answer}"))
                .gap(6.0)
                .items_center()
                .px(10.0)
                .py(5.0)
                .radius(6.0)
                .border(1.0, if current { t.accent } else { t.border });
            if pending {
                b = b.opacity(0.5);
            } else {
                b = b.hover(t.overlay).cursor(Cursor::Pointer);
            }
            if current {
                b = b.child(icon(&icons::CHECK, 13.0).color(t.accent));
            }
            b = b.child(text(label).font(ts(13.0, 400.0)).color(if current { t.accent } else { t.secondary })).on_press(move |s: &mut Teams| {
                if !current {
                    s.respond_to_event(&id, answer);
                }
            });
            toolbar = toolbar.child(b);
        }
    }
    toolbar = toolbar.child(el().grow(1.0));
    if e.join_url.is_some() {
        toolbar = toolbar.child(join_button("ev-dlg-join").on_press(|s: &mut Teams| s.join_event(Layer::EventModal)));
    }
    if e.chat_id.is_some() {
        let ev = e.clone();
        toolbar = toolbar.child(outlined("ev-dlg-chat", "Chat", &t).on_press_tx(move |s: &mut Teams, tx: &mut Tx| s.open_event_chat(&ev, tx)));
    }
    if let Some(url) = e.join_url.clone() {
        toolbar = toolbar.child(outlined("ev-dlg-copy", "Copy link", &t).on_press_tx(move |_: &mut Teams, tx: &mut Tx| tx.copy(url.clone())));
    }

    let detail_row = |name: &str, body: El| {
        row()
            .gap(12.0)
            .items_start()
            .py(5.0)
            .child(col().w(96.0).child(text(name.to_owned()).font(ts(12.0, 400.0)).color(t.tertiary)))
            .child(col().grow(1.0).min_w(0.0).child(body))
    };
    let mut when = row().gap(8.0).child(text(cal::event_when(e)).font(ts(13.5, 400.0)).color(t.text));
    if e.series {
        when = when.child(text("Series ↻").font(ts(13.5, 400.0)).color(t.tertiary));
    }
    let mut details = col()
        .key("ev-dlg-details")
        .w_full()
        .padding(16.0)
        .gap(2.0)
        .radius(8.0)
        .fill(t.canvas)
        .border(1.0, t.border)
        .child(col().pb(8.0).child(t.name(&e.subject).key("ev-dlg-title").font(ts(20.0, 600.0)).color(t.text).wrap().w_full()));
    if !e.organizer.is_empty() {
        details = details.child(detail_row("Organizer", t.name(&e.organizer).font(ts(13.5, 400.0)).color(t.text)));
    }
    details = details
        .child(detail_row("When", when))
        .child(detail_row("Where", location(e, "ev-where-dlg", &t)))
        .child(detail_row("Teams meeting", text(if e.online { "Yes" } else { "No" }).font(ts(13.5, 400.0)).color(if e.online { t.text } else { t.tertiary })));

    // The invitation's body scrolls in its card; the details stay put.
    let mut body = col().w_full().padding(16.0).gap(6.0);
    if e.online {
        body = body.child(text("Microsoft Teams").font(ts(16.0, 600.0)).color(t.text));
        if e.join_url.is_some() {
            const JOIN_NOW: &str = "Join the meeting now";
            body = body.child(
                text(JOIN_NOW)
                    .key("ev-dlg-join-link")
                    .font(ts(13.5, 400.0))
                    .color(t.accent)
                    .decorations(vec![rune::Span::new(0, JOIN_NOW.len()).underline(t.accent)])
                    .cursor(Cursor::Pointer)
                    .on_press(|s: &mut Teams| s.join_event(Layer::EventModal)),
            );
        }
    }
    match detail.and_then(|d| d.body.as_ref()).filter(|b| b.content_type.eq_ignore_ascii_case("html") && !b.content.trim().is_empty()) {
        // The whole invitation, as Graph hands it over.
        // A secondary press on one of its links offers to open or copy it.
        Some(b) => body = body.child(crate::html_view::piece(&b.content, &mut crate::html_view::Ctx::new(&t, t.secondary, "ev-body").link_menu())),
        None => {
            let lines = cal::body_lines(&e.body_preview);
            if lines.is_empty() && !e.online {
                body = body.child(text("No details in the invitation.").font(ts(13.5, 400.0)).color(t.tertiary));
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
    let body = col().key("ev-dlg-body").w_full().h_full().shrink().min_h(0.0).radius(8.0).fill(t.canvas).border(1.0, t.border).clip_rounded(8.0).scroll(ScrollSpec { stick_bottom: false }).child(body);
    let body = crate::scrollbar::framed(s, crate::scrollbar::Surface::EventBody, col().w_full().h_full().shrink().min_h(0.0), body);

    // Who is coming, by their answer.
    let mut tracking = col().w_full().padding(16.0).gap(10.0).child(text("Tracking").font(ts(15.0, 600.0)).color(t.text));
    if !e.organizer.is_empty() {
        tracking = tracking
            .child(text("Organizer").font(ts(12.0, 400.0)).color(t.tertiary))
            .child(row().gap(8.0).items_center().child(avatar::disc(&e.organizer, &e.organizer, 28.0)).child(t.name(&e.organizer).font(ts(13.0, 400.0)).color(t.text)));
    }
    tracking = tracking
        .child(col().pt(4.0).child(text("Attendees").font(ts(12.0, 400.0)).color(t.tertiary)))
        .child(text(cal::my_response_line(e.response.as_deref())).key("ev-dlg-mine").font(ts(13.0, 400.0)).color(t.text));
    match detail {
        None => tracking = tracking.child(text("Loading attendees…").key("ev-dlg-loading").font(ts(12.0, 400.0)).color(t.ghost)),
        Some(d) => {
            for group in ["Accepted", "Tentative", "Declined", "Didn't respond"] {
                let members: Vec<_> = d.attendees.iter().filter(|a| response_group(&a.status.response) == group).collect();
                if members.is_empty() {
                    continue;
                }
                tracking = tracking.child(col().pt(6.0).child(text(format!("{group}: {}", members.len())).font(ts(12.0, 400.0)).color(t.secondary)));
                for a in members {
                    let name = a.email_address.name.clone();
                    let kind = if a.kind == "optional" { "Optional" } else { "Required" };
                    tracking = tracking.child(
                        row()
                            .gap(8.0)
                            .items_center()
                            .py(2.0)
                            .child(avatar::disc(&name, &a.email_address.address, 26.0))
                            .child(col().min_w(0.0).child(t.name(&name).font(ts(13.0, 400.0)).color(t.text).truncate()).child(text(kind).font(ts(11.0, 400.0)).color(t.tertiary))),
                    );
                }
            }
        }
    }
    let tracking = col().key("ev-dlg-tracking").w(240.0).h_full().radius(8.0).fill(t.canvas).border(1.0, t.border).clip_rounded(8.0).scroll(ScrollSpec { stick_bottom: false }).child(tracking);
    let surface = crate::scrollbar::Surface::EventTracking;
    let tracking = crate::scrollbar::framed(s, surface, col().w(240.0).h_full(), crate::autoscroll::on_middle(s, surface, tracking));

    let suffix = if e.series { " - Event instance - Calendar" } else { " - Event - Calendar" };
    let bar = row()
        .w_full()
        .h(40.0)
        .px(16.0)
        .items_center()
        .justify_between()
        .child(row().min_w(0.0).shrink().gap(4.0).child(t.name(&e.subject).font(ts(13.0, 400.0)).color(t.secondary).truncate().shrink().min_w(0.0)).child(text(suffix).font(ts(13.0, 400.0)).color(t.secondary)))
        .child(
            col()
                .key("ev-dlg-close")
                .size(26.0, 26.0)
                .radius(6.0)
                .center()
                .hover(t.overlay)
                .cursor(Cursor::Pointer)
                .child(icon(&icons::X, 14.0).color(t.secondary))
                .on_press(|s: &mut Teams| s.close_layer(Layer::EventModal)),
        );
    let rule = || el().w_full().h(1.0).fill(t.border);
    // As tall as the taller of its columns, until the cap: the dialog
    // takes the height of what it holds, as the GPUI app's.
    let content = row().w_full().shrink().min_h(0.0).items_start().gap(12.0).padding(12.0).child(col().grow(1.0).min_w(0.0).h_full().gap(12.0).child(details).child(body)).child(tracking);
    let panel = menu::dialog_glass(&t, col().role("dialog").w_full().max_w(960.0).max_h((height - 48.0).min(720.0)).radius(12.0).border(1.0, t.border_strong).clip_rounded(12.0))
        .child(bar)
        .child(rule())
        .child(toolbar)
        .child(rule())
        .child(content);
    menu::modal("event-modal", panel, false)
}

/// One of the user's own events' menu.
pub fn menu_view(m: &EventMenu) -> El {
    let t = Look::current();
    let (open, delete) = (m.event.clone(), m.event.id.clone());
    let panel = menu::panel(&t)
        .w(180.0)
        .child(menu::icon_row(&t, "ev-menu-open", &icons::CALENDAR, "Open").on_press(move |s: &mut Teams| {
            s.close_layer(Layer::EventMenu);
            s.open_event(open.clone());
        }))
        .child(menu::danger_row(&t, "ev-menu-delete", Some(&icons::X), "Delete event").on_press(move |s: &mut Teams| {
            s.close_layer(Layer::EventMenu);
            s.delete_event(&delete);
        }));
    menu::popover("event-menu", Place::At(m.at.0, m.at.1), panel, None)
}

/// The Calendars menu: a tick per calendar, the default one always shown.
pub fn calendars_view(s: &Teams) -> El {
    let t = Look::current();
    let mut panel = menu::panel(&t).min_w(220.0);
    for c in &s.m.read().calendar.calendars {
        let shown = cal::calendar_shown(c, &s.m.read().prefs.shown_calendars);
        let owner = c.owner.as_ref().map(|o| o.name.clone()).unwrap_or_default();
        let mut tick = col().size(14.0, 14.0).radius(3.0).center().border(1.0, if shown { t.accent } else { t.border_strong });
        if shown {
            tick = tick.fill(t.accent).child(icon(&icons::CHECK, 10.0).color(rune::Color::WHITE));
        }
        let mut names = col().min_w(0.0).shrink().child(t.name(&c.name).font(ts(13.0, 400.0)).color(if c.is_default_calendar { t.tertiary } else { t.text }).truncate());
        if !owner.is_empty() && owner != c.name {
            names = names.child(t.name(&owner).font(ts(11.0, 400.0)).color(t.tertiary).truncate());
        }
        let line = row().key(format!("cal-pick-{}", c.id)).gap(8.0).items_center().px(10.0).py(5.0).radius(6.0).child(tick).child(names);
        panel = panel.child(if c.is_default_calendar {
            line
        } else {
            let id = c.id.clone();
            line.hover(t.overlay).cursor(Cursor::Pointer).on_press(move |s: &mut Teams| s.toggle_calendar(&id))
        });
    }
    menu::popover("calendars-menu", Place::By { key: "cal-list".to_owned(), side: Side::Bottom, align: Align::Start, gap: 4.0 }, panel, None)
}
