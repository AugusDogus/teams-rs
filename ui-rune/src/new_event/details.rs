//! The form's frame and its Details view, as the GPUI app's
//! `render_new_event`, `render_event_details` and `render_event_preview`:
//! the toolbar, the form beside the day's preview, and the description.

use chrono::Duration;
use rune::{Color, Cursor, El, Key, ScrollSpec, Tx, auto_grow, col, el, icon, row, text, text_input};
use teams_core::api::models::Person;
use teams_model::calendar::{format_hour, minutes_into};
use teams_model::new_event::{EventPicker, EventView, NewEventDraft, PREVIEW_SLOT_H, Repeat, Standing};

use super::{NewEventForm, PREVIEW};
use crate::avatar;
use crate::calendar::ts;
use crate::icons;
use crate::layers::Layer;
use crate::look::{self, Look};
use crate::media::Pic;
use crate::menu;
use crate::state::Teams;

/// The dialog: its title bar over the Details or Scheduler view, kept
/// open by a press on its backdrop (only its own close button and
/// Escape close it).
pub fn form(s: &Teams, form: &NewEventForm, size: [f32; 2]) -> El {
    let t = Look::current();
    let (w, h) = ((size[0] - 120.0).min(1180.0), (size[1] - 60.0).min(920.0));
    let title_bar = row()
        .w_full()
        .h(44.0)
        .pl(16.0)
        .pr(10.0)
        .items_center()
        .justify_between()
        .child(text("New event - Calendar").font(ts(13.5, 400.0)).color(t.text))
        .child(col().key("ev-close").padding(6.0).radius(6.0).hover(t.overlay).cursor(Cursor::Pointer).child(icon(&icons::X, 15.0).color(t.secondary)).on_press(|s: &mut Teams| s.close_layer(Layer::NewEventForm)));
    let body = match form.draft.view {
        EventView::Details => details(s, form, &t),
        EventView::Scheduler => super::scheduler::view(s, form, &t),
    };
    // A press anywhere in the dialog that nothing in it takes puts the
    // attendee suggestions away, as the GPUI app's panel does.
    let content = col().w_full().h_full().on_press(|s: &mut Teams| s.ui.layers.event_picker = None).child(title_bar).child(body);
    let panel = menu::dialog_glass(&t, col().key("new-event-dialog").role("dialog").w(w).h(h).radius(10.0).border(1.0, t.border_strong).clip_rounded(10.0)).child(content);
    menu::modal("new-event", panel, true)
}

/// A switch, `w` × `h`, on or off.
pub fn switch(on: bool, w: f32, h: f32, t: &Look) -> El {
    let knob = h - 4.0;
    col()
        .size(w, h)
        .radius(h / 2.0)
        .fill(if on { t.accent } else { t.overlay_strong })
        .child(el().pin(Some(if on { w - knob - 2.0 } else { 2.0 }), Some(2.0), None, None).size(knob, knob).radius(knob / 2.0).fill(Color::WHITE))
}

/// A toolbar button with a glyph, a label and a chevron, opening a picker.
pub fn menu_button(key: &str, glyph: &'static rune::Icon, label: Option<String>, which: EventPicker, t: &Look) -> El {
    let k = key.to_owned();
    row()
        .key(key)
        .h(30.0)
        .px(8.0)
        .gap(6.0)
        .items_center()
        .radius(6.0)
        .hover(t.overlay)
        .cursor(Cursor::Pointer)
        .child(icon(glyph, 15.0).color(t.secondary))
        .children(label.map(|l| text(l).font(ts(13.0, 400.0)).color(t.text)))
        .child(icon(&icons::CHEVRON_DOWN, 12.0).color(t.tertiary))
        .on_press(move |s: &mut Teams| s.open_event_picker(which, &k))
}

/// Send, or Save without anyone invited; "Sending…" while on its way.
pub fn primary_button(form: &NewEventForm, t: &Look) -> El {
    let invites = form.draft.invites();
    let label = if form.sending {
        "Sending…"
    } else if invites {
        "Send"
    } else {
        "Save"
    };
    row()
        .key("ev-send")
        .h(32.0)
        .px(16.0)
        .gap(8.0)
        .items_center()
        .radius(6.0)
        .fill(t.accent)
        .hover(look::faded(t.raised, 0.9))
        .opacity(if form.sending { 0.6 } else { 1.0 })
        .cursor(Cursor::Pointer)
        .child(icon(if invites { &icons::SEND } else { &icons::SAVE }, 15.0).color(Color::WHITE))
        .child(text(label).font(ts(13.5, 600.0)).color(Color::WHITE))
        .on_press(|s: &mut Teams| s.send_new_event())
}

/// One of the form's fields: Escape goes up the window's chain (a picker,
/// then the form), Up and Down are its own.
pub fn field(edit: &rune::TextEdit, key: &str, placeholder: &str, lens: fn(&mut Teams) -> &mut rune::TextEdit, size: f32, t: &Look) -> El {
    text_input(edit, ts(size, 400.0))
        .key(key)
        .single_line()
        .w_full()
        .color(t.text)
        .placeholder(placeholder, t.tertiary)
        .caret(t.text, t.selection)
        .on_edit(lens)
        .on_input_key(|s: &mut Teams, ev, tx: &mut Tx| ev.key == Key::Escape && s.escape(tx))
}

/// An attendee field: suggestions as typed, Enter takes the first.
pub fn attendee_field(s: &Teams, optional: bool, key: &str, t: &Look) -> El {
    let (edit, placeholder, lens): (&rune::TextEdit, &str, fn(&mut Teams) -> &mut rune::TextEdit) = if optional {
        (&s.ui.new_event.optional, "Invite optional attendees", |s| &mut s.ui.new_event.optional)
    } else {
        (&s.ui.new_event.attendee, "Invite required attendees", |s| &mut s.ui.new_event.attendee)
    };
    field(edit, key, placeholder, lens, 13.5, t).on_input_change(move |s: &mut Teams, _| s.attendee_query_changed(optional)).on_submit(|s: &mut Teams, _| s.pick_first_attendee())
}

/// A person's face, their picture when this window has it.
pub fn face(s: &Teams, name: &str, id: &str, size: f32) -> El {
    let picture = s.m.read().media.picture(&Pic::Avatar(id.to_owned()));
    avatar::person(name, id, picture.as_ref(), size)
}

/// How someone stands for the draft's time, as a word and its colour.
pub fn standing_label(standing: Standing, unknown: &'static str, t: &Look) -> (&'static str, Color) {
    match standing {
        Standing::Available => ("Available", t.success),
        Standing::Unavailable => ("Unavailable", t.danger),
        Standing::Unknown => (unknown, t.tertiary),
    }
}

/// The Details view.
fn details(s: &Teams, form: &NewEventForm, t: &Look) -> El {
    let draft = &form.draft;
    let series = draft.repeat != Repeat::Never;
    let rule = || el().w(1.0).h(20.0).fill(t.border);
    let event_seg = row()
        .key("ev-event")
        .h(28.0)
        .px(10.0)
        .gap(6.0)
        .items_center()
        .radius(5.0)
        .cursor(Cursor::Pointer)
        .child(icon(&icons::CALENDAR, 14.0).color(t.text))
        .child(text("Event").font(ts(13.0, 400.0)).color(t.text))
        .on_press(|s: &mut Teams| s.edit_draft(|d| d.repeat = Repeat::Never));
    let series_seg = row()
        .key("ev-series")
        .h(28.0)
        .px(10.0)
        .gap(6.0)
        .items_center()
        .radius(5.0)
        .cursor(Cursor::Pointer)
        .child(icon(&icons::REPEAT, 15.0).color(if series { t.text } else { t.secondary }))
        .child(text("Series").font(ts(13.0, 400.0)).color(t.text))
        .on_press(|s: &mut Teams| s.open_event_picker(EventPicker::Repeat, "ev-series"));
    let (event_seg, series_seg) = if series { (event_seg, series_seg.fill(t.overlay_strong)) } else { (event_seg.fill(t.overlay_strong), series_seg.hover(t.overlay)) };
    let toolbar = row()
        .w_full()
        .px(16.0)
        .h(48.0)
        .items_center()
        .gap(4.0)
        .child(row().padding(2.0).radius(7.0).border(1.0, t.border).child(event_seg).child(series_seg))
        .child(rule())
        .child(menu_button("ev-showas", &icons::CALENDAR_CHECK, Some(draft.show_as.label().to_owned()), EventPicker::ShowAs, t))
        .child(menu_button("ev-reminder", &icons::BELL, None, EventPicker::Reminder, t))
        .child(menu_button("ev-category", &icons::TAG, None, EventPicker::Category, t))
        .child(menu_button("ev-sensitivity", &icons::LOCK, None, EventPicker::Sensitivity, t))
        .child(el().grow(1.0))
        .child(primary_button(form, t));

    // A row: its glyph, then its content, on a rule.
    let line = |glyph: &'static rune::Icon, content: El, trailing: Option<El>| {
        row()
            .w_full()
            .px(16.0)
            .py(4.0)
            .items_center()
            .gap(14.0)
            .child(col().w(20.0).items_center().child(icon(glyph, 16.0).color(t.secondary)))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .child(row().w_full().min_h(40.0).items_center().child(col().grow(1.0).min_w(0.0).child(content)).children(trailing))
                    .child(el().w_full().h(1.0).fill(t.border)),
            )
    };
    let text_button = |key: &str, glyph: &'static rune::Icon, label: &str, which: EventPicker| {
        let k = key.to_owned();
        row()
            .key(key)
            .h(28.0)
            .px(8.0)
            .gap(6.0)
            .items_center()
            .radius(6.0)
            .hover(t.overlay)
            .cursor(Cursor::Pointer)
            .child(icon(glyph, 14.0).color(t.secondary))
            .child(text(label.to_owned()).font(ts(13.0, 400.0)).color(t.text))
            .child(icon(&icons::CHEVRON_DOWN, 12.0).color(t.tertiary))
            .on_press(move |s: &mut Teams| s.open_event_picker(which, &k))
    };

    // Which calendar.
    let cals = &s.m.read().calendar.calendars;
    let calendar_name = draft
        .calendar
        .as_ref()
        .and_then(|id| cals.iter().find(|c| &c.id == id))
        .or_else(|| cals.iter().find(|c| c.is_default_calendar))
        .map(|c| match c.owner.as_ref().map(|o| o.address.clone()).filter(|a| !a.is_empty()).or_else(|| s.m.read().calendar.my_email.clone()) {
            Some(addr) => format!("{} ({addr})", c.name),
            None => c.name.clone(),
        })
        .unwrap_or_else(|| "Calendar".into());
    let calendar = row()
        .px(16.0)
        .pt(10.0)
        .gap(14.0)
        .items_center()
        .child(col().w(20.0).items_center().child(el().size(10.0, 10.0).radius(5.0).fill(t.accent)))
        .child(
            col()
                .key("ev-calendar")
                .cursor(Cursor::Pointer)
                .on_press(|s: &mut Teams| s.open_event_picker(EventPicker::Calendar, "ev-calendar"))
                .child(row().h(30.0).px(4.0).gap(10.0).items_center().child(text(calendar_name).font(ts(13.5, 400.0)).color(t.text)).child(icon(&icons::CHEVRON_DOWN, 12.0).color(t.tertiary)))
                .child(el().w_full().h(1.0).fill(t.border)),
        );

    let title = line(
        &icons::PENCIL,
        field(&s.ui.new_event.title, "ev-title", "Add title", |s| &mut s.ui.new_event.title, 16.0, t),
        Some(text_button("ev-sens", &icons::SHIELD, if draft.private { "Private" } else { "Sensitivity" }, EventPicker::Sensitivity)),
    );

    let required = line(
        &icons::USERS,
        chips(s, draft, &draft.required, false, t),
        Some(
            row()
                .key("ev-attendance")
                .h(28.0)
                .px(6.0)
                .gap(4.0)
                .items_center()
                .radius(6.0)
                .hover(t.overlay)
                .cursor(Cursor::Pointer)
                .child(icon(&icons::USER_COG, 15.0).color(t.secondary))
                .child(icon(&icons::CHEVRON_DOWN, 12.0).color(t.tertiary))
                .on_press(|s: &mut Teams| s.open_event_picker(EventPicker::Attendance, "ev-attendance")),
        ),
    );
    let optional = (draft.show_optional || !draft.optional.is_empty()).then(|| line(&icons::USER_COG, chips(s, draft, &draft.optional, true, t), None));

    let when = teams_model::new_event::when_line(draft.start, draft.end, draft.all_day);
    let time = line(
        &icons::CLOCK,
        row()
            .key("ev-when")
            .h(30.0)
            .items_center()
            .cursor(Cursor::Pointer)
            .child(text(when).font(ts(13.5, 400.0)).color(t.text))
            .on_press(|s: &mut Teams| s.open_event_picker(EventPicker::StartTime, "ev-when")),
        Some(
            row().gap(4.0).items_center().child(col().padding(6.0).child(icon(&icons::GLOBE, 14.0).color(t.secondary))).child(
                row()
                    .key("ev-scheduler")
                    .h(28.0)
                    .px(8.0)
                    .gap(6.0)
                    .items_center()
                    .radius(6.0)
                    .hover(t.overlay)
                    .cursor(Cursor::Pointer)
                    .child(icon(&icons::CALENDAR_CHECK, 14.0).color(t.secondary))
                    .child(text("Scheduler").font(ts(13.0, 600.0)).color(t.text))
                    .on_press(|s: &mut Teams| s.set_event_view(EventView::Scheduler)),
            ),
        ),
    );
    let location = line(&icons::MAP_PIN, field(&s.ui.new_event.location, "ev-location", "Add a room or location", |s| &mut s.ui.new_event.location, 13.5, t), None);
    let teams = row()
        .px(16.0)
        .py(8.0)
        .items_center()
        .gap(14.0)
        .child(col().w(20.0).items_center().child(icon(&icons::VIDEO, 16.0).color(t.secondary)))
        .child(
            row()
                .key("ev-online")
                .gap(10.0)
                .items_center()
                .cursor(Cursor::Pointer)
                .child(switch(draft.online, 40.0, 20.0, t))
                .child(text("Teams meeting").font(ts(13.5, 400.0)).color(t.text))
                .on_press(|s: &mut Teams| s.edit_draft(|d| d.online = !d.online)),
        );
    let form_card = col().w_full().radius(8.0).fill(t.canvas).pb(6.0).child(calendar).child(title).child(required).children(optional).child(time).child(location).child(teams);
    let description = text_input(&s.ui.new_event.body, ts(14.0, 400.0))
        .key("ev-body")
        .w_full()
        .color(t.text)
        .placeholder("Type details for this new meeting", t.tertiary)
        .caret(t.text, t.selection)
        .on_edit(|s: &mut Teams| &mut s.ui.new_event.body)
        .on_input_key(|s: &mut Teams, ev, tx: &mut Tx| ev.key == Key::Escape && s.escape(tx));
    // Five lines, growing to twenty, then scrolling inside (the GPUI app's
    // `auto_grow(5, 20)`).
    let description = auto_grow(description, 5, 20);
    let details = row()
        .w_full()
        .radius(8.0)
        .fill(t.canvas)
        .items_start()
        .gap(14.0)
        .px(16.0)
        .py(12.0)
        .child(col().w(20.0).pt(6.0).items_center().child(icon(&icons::ALIGN_LEFT, 16.0).color(t.secondary)))
        .child(col().grow(1.0).min_w(0.0).min_h(200.0).px(12.0).py(8.0).radius(6.0).border(1.0, t.border).fill(t.canvas).child(description));
    let left = col().grow(1.0).min_w(0.0).gap(12.0).child(form_card).child(details);
    col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(toolbar)
        .child(col().key("ev-details-scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(row().w_full().px(16.0).pb(16.0).items_start().gap(14.0).child(left).child(preview(s, draft, t))))
}

/// The people invited in a field, each with how they stand, then the
/// field.
fn chips(s: &Teams, draft: &NewEventDraft<String>, people: &[Person], optional: bool, t: &Look) -> El {
    let mut line = row().w_full().flex_wrap().items_center().gap(6.0);
    for p in people {
        let (label, color) = standing_label(draft.standing(p.email.as_deref()), "", t);
        let id = p.object_id.clone();
        let mut who = col().child(t.name(&p.display_name).font(ts(12.5, 400.0)).color(t.text));
        if !label.is_empty() {
            who = who.child(text(label).font(ts(10.5, 400.0)).color(color));
        }
        line = line.child(
            row()
                .key(format!("ev-att-{}", p.object_id))
                .pl(3.0)
                .pr(6.0)
                .py(3.0)
                .gap(8.0)
                .items_center()
                .radius(8.0)
                .fill(t.inset)
                .border(1.0, t.border)
                .child(face(s, &p.display_name, &p.object_id, 28.0))
                .child(who)
                .child(
                    col()
                        .key(format!("ev-att-x-{}", p.object_id))
                        .padding(3.0)
                        .radius(8.0)
                        .hover(t.overlay)
                        .cursor(Cursor::Pointer)
                        .child(icon(&icons::X, 12.0).color(t.secondary))
                        .on_press(move |s: &mut Teams| s.remove_event_attendee(&id)),
                ),
        );
    }
    let key = if optional { "ev-opt-field" } else { "ev-att-field" };
    line.child(col().min_w(220.0).grow(1.0).child(attendee_field(s, optional, key, t)))
}

/// The day beside the form: its hours, what is on it, and the event where
/// it would go (red when someone invited isn't free), with the stretches
/// when someone is busy tinted. A press on a half hour moves the start
/// there.
fn preview(s: &Teams, draft: &NewEventDraft<String>, t: &Look) -> El {
    let day = draft.start.date();
    let nav = |key: &str, glyph: &'static rune::Icon, forward: bool| {
        col().key(key).padding(4.0).radius(6.0).hover(t.overlay).cursor(Cursor::Pointer).child(icon(glyph, 14.0).color(t.secondary)).on_press(move |s: &mut Teams| {
            let Some(start) = s.new_event_draft().map(|d| d.start + Duration::days(if forward { 1 } else { -1 })) else { return };
            s.move_event_start(start);
        })
    };
    let header = row()
        .h(40.0)
        .px(8.0)
        .items_center()
        .gap(4.0)
        .child(nav("ev-prev-day", &icons::CHEVRON_LEFT, false))
        .child(icon(&icons::CALENDAR, 14.0).color(t.secondary))
        .child(nav("ev-next-day", &icons::CHEVRON_RIGHT, true))
        .child(
            row()
                .key("ev-preview-day")
                .ml(8.0)
                .gap(6.0)
                .items_center()
                .cursor(Cursor::Pointer)
                .child(text(day.format("%a, %b %-d, %Y").to_string()).font(ts(14.0, 400.0)).color(t.text))
                .child(icon(&icons::CHEVRON_DOWN, 12.0).color(t.tertiary))
                .on_press(|s: &mut Teams| s.open_event_picker(EventPicker::StartDate, "ev-preview-day")),
        );
    let mut column = col().w_full().h(48.0 * PREVIEW_SLOT_H);
    for slot in 0..48usize {
        let top = slot as f32 * PREVIEW_SLOT_H;
        let at = day.and_hms_opt(slot as u32 / 2, (slot as u32 % 2) * 30, 0).unwrap_or(draft.start);
        let rule = if slot % 2 == 0 { t.border } else { t.border.alpha(t.border.a * 0.4) };
        let mut cell = col()
            .key(format!("ev-prev-{slot}"))
            .pin(Some(48.0), Some(top), Some(0.0), None)
            .h(PREVIEW_SLOT_H)
            .hover(t.overlay)
            .cursor(Cursor::Pointer)
            .child(el().w_full().h(1.0).fill(rule))
            .on_press(move |s: &mut Teams| s.move_event_start(at));
        if draft.unavailable_at(day, slot) > 0 {
            cell = cell.fill(t.danger.alpha(0.18));
        }
        column = column.child(cell);
        if slot % 2 == 0 {
            column = column.child(text(format_hour((slot / 2) as u32)).font(ts(10.5, 400.0)).color(t.tertiary).pin(Some(4.0), Some(top - 7.0), None, None));
        }
    }
    // What is on the day already.
    for e in s.events_on(day) {
        let (Some(start), Some(end)) = (e.start, e.end) else { continue };
        if e.all_day {
            continue;
        }
        let (start, end) = (start.naive_local(), end.naive_local());
        let top = minutes_into(day, start) as f32 / 30.0 * PREVIEW_SLOT_H;
        let height = ((end - start).num_minutes().max(15) as f32 / 30.0 * PREVIEW_SLOT_H).max(14.0);
        column = column.child(
            row()
                .pin(Some(50.0), Some(top), Some(4.0), None)
                .h(height)
                .radius(4.0)
                .fill(t.overlay_strong)
                .clip_rounded(4.0)
                .inert()
                .child(el().w(2.0).h_full().fill(t.tertiary))
                .child(col().px(6.0).child(t.name(&e.subject).font(ts(11.0, 400.0)).color(t.secondary).truncate())),
        );
    }
    // The event itself.
    let clash = draft.clash();
    if !draft.all_day {
        let top = minutes_into(day, draft.start) as f32 / 30.0 * PREVIEW_SLOT_H;
        let height = ((draft.end - draft.start).num_minutes().max(15) as f32 / 30.0 * PREVIEW_SLOT_H).max(18.0);
        let color = if clash > 0 { t.danger } else { t.success };
        let mut block = row()
            .key("ev-preview-event")
            .pin(Some(50.0), Some(top), Some(4.0), None)
            .h(height)
            .px(6.0)
            .gap(8.0)
            .items_start()
            .radius(4.0)
            .fill(color.alpha(0.85))
            .clip_rounded(4.0)
            .inert()
            .child(text(format!("{} - {}", draft.start.format("%-I:%M %p"), draft.end.format("%-I:%M %p"))).font(ts(12.0, 600.0)).color(Color::WHITE));
        if clash > 0 {
            block = block.child(text(format!("{clash} {} available", if clash == 1 { "person isn't" } else { "people aren't" })).font(ts(11.0, 400.0)).color(Color::WHITE));
        }
        column = column.child(block);
    }
    // Everyone invited, with how they stand.
    let me = s.m.read().calendar.my_email.as_ref().map(|e| (Some(e.clone()), s.m.read().me.id.clone(), s.m.read().me.name.clone()));
    let people: Vec<(Option<String>, String, String)> = me.into_iter().chain(draft.invited().map(|p| (p.email.clone(), p.object_id.clone(), p.display_name.clone()))).collect();
    let mut faces = row().items_center();
    for (i, (email, id, name)) in people.iter().enumerate() {
        let badge = match draft.standing(email.as_deref()) {
            Standing::Available => Some((&icons::CHECK, t.success)),
            Standing::Unavailable => Some((&icons::X, t.danger)),
            Standing::Unknown => None,
        };
        let mut f = col().ml(if i > 0 { -6.0 } else { 0.0 }).child(face(s, name, id, 32.0));
        if let Some((glyph, color)) = badge {
            f = f.child(col().pin(None, None, Some(-2.0), Some(-2.0)).size(14.0, 14.0).radius(7.0).fill(color).border(2.0, t.canvas).center().child(icon(glyph, 8.0).color(Color::WHITE)));
        }
        faces = faces.child(f);
    }
    let invited = draft.required.len() + draft.optional.len();
    let footer = row().w_full().h(56.0).items_center().justify_center().children((invited > 0).then(|| row().px(10.0).py(6.0).radius(28.0).fill(t.inset).border(1.0, t.border).child(faces)));
    col()
        .w(360.0)
        .radius(8.0)
        .fill(t.canvas)
        .child(header)
        .child(col().key(PREVIEW).w_full().h(470.0).scroll(ScrollSpec { stick_bottom: false }).child(column))
        .child(footer)
}
