//! The form's Scheduler, as the GPUI app's `render_event_scheduler`: the
//! time controls, everyone's free/busy over the three days from the start
//! (the user's own and each invited person's, and all of them at once),
//! the meeting's window across them, a press on a half hour moving the
//! start there, Exchange's time suggestions to step through, and a legend.

use rune::{Color, Cursor, El, col, el, icon, row, text};
use teams_model::calendar::format_hour;
use teams_model::new_event::{Busy, EventPicker, EventView, NewEventDraft, SCHEDULE_DAYS, SCHEDULE_FIRST_HOUR, SCHEDULE_LAST_HOUR, SLOT_W};

use super::NewEventForm;
use super::details::{attendee_field, face, menu_button, primary_button, standing_label, switch};
use crate::calendar::ts;
use crate::icons;
use crate::look::{self, Look};
use crate::state::Teams;

/// The width of the people's column.
const LABEL_W: f32 = 290.0;

/// The colour busy time draws in, near the official client's magenta.
fn busy_color() -> Color {
    look::color(teams_model::theme::Rgba::hsla(0.86, 0.75, 0.55, 0.9))
}

/// What a free/busy digit fills its half hour with.
fn fill(busy: Busy, t: &Look) -> Option<Color> {
    let busy_c = busy_color();
    match busy {
        Busy::Free => None,
        Busy::Tentative => Some(busy_c.alpha(busy_c.a * 0.45)),
        Busy::Busy => Some(busy_c),
        Busy::Away => Some(t.favorite.alpha(0.8)),
        Busy::Elsewhere => Some(t.tertiary.alpha(0.35)),
        Busy::Unknown => Some(t.overlay_strong),
    }
}

pub fn view(s: &Teams, form: &NewEventForm, t: &Look) -> El {
    let draft = &form.draft;
    let toolbar = row()
        .w_full()
        .px(16.0)
        .h(48.0)
        .items_center()
        .gap(4.0)
        .child(
            row()
                .key("ev-back")
                .h(30.0)
                .px(8.0)
                .gap(6.0)
                .items_center()
                .radius(6.0)
                .hover(t.overlay)
                .cursor(Cursor::Pointer)
                .child(icon(&icons::ARROW_LEFT, 15.0).color(t.secondary))
                .child(text("Back").font(ts(13.0, 400.0)).color(t.text))
                .on_press(|s: &mut Teams| s.set_event_view(EventView::Details)),
        )
        .child(el().w(1.0).h(20.0).fill(t.border))
        .child(menu_button("ev-options", &icons::SLIDERS, Some("Options".to_owned()), EventPicker::Options, t))
        .child(el().grow(1.0))
        .child(primary_button(form, t));
    let field = |key: &str, label: String, which: EventPicker, glyph: &'static rune::Icon| {
        let k = key.to_owned();
        row()
            .key(key)
            .h(32.0)
            .px(10.0)
            .gap(8.0)
            .items_center()
            .radius(6.0)
            .hover(t.overlay)
            .cursor(Cursor::Pointer)
            .child(text(label).font(ts(13.5, 400.0)).color(t.text))
            .child(icon(glyph, 14.0).color(t.tertiary))
            .on_press(move |s: &mut Teams| s.open_event_picker(which, &k))
    };
    let mut controls = row().w_full().px(16.0).h(44.0).items_center().gap(8.0).child(field("ev-s-date", draft.start.format("%-m/%-d/%Y").to_string(), EventPicker::StartDate, &icons::CALENDAR));
    if !draft.all_day {
        controls = controls
            .child(field("ev-s-time", draft.start.format("%-I:%M %p").to_string(), EventPicker::StartTime, &icons::CHEVRON_DOWN))
            .child(text("to").font(ts(13.0, 400.0)).color(t.secondary))
            .child(field("ev-e-time", draft.end.format("%-I:%M %p").to_string(), EventPicker::EndTime, &icons::CHEVRON_DOWN));
    }
    controls = controls.child(col().padding(6.0).child(icon(&icons::GLOBE, 14.0).color(t.secondary))).child(
        row()
            .key("ev-s-allday")
            .ml(8.0)
            .gap(8.0)
            .items_center()
            .cursor(Cursor::Pointer)
            .child(text("All day").font(ts(13.0, 400.0)).color(t.text))
            .child(switch(draft.all_day, 34.0, 18.0, t))
            .on_press(|s: &mut Teams| s.edit_draft(|d| d.all_day = !d.all_day)),
    );

    let grid = col().key("ev-sched-scroll").w_full().grow(1.0).min_h(0.0).scroll_xy().child(sheet(s, draft, t));

    // Suggestions and the legend.
    let has = !draft.suggestions.is_empty();
    let arrow = |key: &str, glyph: &'static rune::Icon, forward: bool| {
        let a = col().key(key).padding(3.0).radius(5.0).child(icon(glyph, 12.0).color(if has { t.secondary } else { t.ghost }));
        if has { a.hover(t.overlay).cursor(Cursor::Pointer).on_press(move |s: &mut Teams| s.step_suggestion(forward)) } else { a }
    };
    let suggestion_text = match draft.suggestion_ix {
        Some(i) if has => format!("Time suggestions ({} of {})", i + 1, draft.suggestions.len()),
        _ if has => format!("Time suggestions ({})", draft.suggestions.len()),
        _ => "Time suggestions".into(),
    };
    let legend = |color: Color, label: &str| row().gap(6.0).items_center().child(el().size(6.0, 14.0).radius(2.0).fill(color)).child(text(label.to_owned()).font(ts(12.0, 400.0)).color(t.secondary));
    let busy_c = busy_color();
    let bottom = col()
        .w_full()
        .child(
            row().w_full().h(40.0).px(16.0).items_center().justify_end().child(
                row()
                    .key("ev-suggestions")
                    .px(10.0)
                    .py(5.0)
                    .gap(8.0)
                    .items_center()
                    .radius(6.0)
                    .fill(t.canvas)
                    .border(1.0, t.border)
                    .child(icon(&icons::CALENDAR, 13.0).color(t.secondary))
                    .child(text(suggestion_text).font(ts(12.5, 400.0)).color(t.text))
                    .child(arrow("ev-sug-prev", &icons::CHEVRON_LEFT, false))
                    .child(arrow("ev-sug-next", &icons::CHEVRON_RIGHT, true)),
            ),
        )
        .child(el().w_full().h(1.0).fill(t.border))
        .child(
            row()
                .w_full()
                .h(36.0)
                .px(16.0)
                .items_center()
                .gap(28.0)
                .child(legend(busy_c, "Busy"))
                .child(legend(busy_c.alpha(busy_c.a * 0.45), "Tentative"))
                .child(legend(t.favorite.alpha(0.8), "Out of office"))
                .child(legend(t.overlay_strong, "Unknown"))
                .child(legend(t.tertiary.alpha(0.35), "Working elsewhere")),
        );
    col().w_full().grow(1.0).min_h(0.0).child(toolbar).child(controls).child(grid).child(bottom)
}

/// The days and hours across, the people down, their free/busy in each
/// half hour, and the meeting's window over it all.
fn sheet(s: &Teams, draft: &NewEventDraft<String>, t: &Look) -> El {
    let model = s.m.read();
    let from = draft.start.date();
    let slots_per_day = ((SCHEDULE_LAST_HOUR - SCHEDULE_FIRST_HOUR) * 2) as usize;
    let day_w = slots_per_day as f32 * SLOT_W;
    let grid_w = day_w * SCHEDULE_DAYS as f32;
    let rule = || el().w_full().h(1.0).fill(t.border);
    // A person's (or everyone's) half hours, a press on one moving the
    // start there.
    let cells = |key: &str, view: Option<&str>, height: f32| {
        let mut track = col().w(grid_w).h(height);
        for day_ix in 0..SCHEDULE_DAYS {
            let day = from + chrono::Duration::days(day_ix);
            for slot in 0..slots_per_day {
                let x = day_ix as f32 * day_w + slot as f32 * SLOT_W;
                let at = day.and_hms_opt(SCHEDULE_FIRST_HOUR + slot as u32 / 2, (slot as u32 % 2) * 30, 0).unwrap_or(draft.start);
                let digit = view.filter(|_| draft.schedule_from == Some(from)).and_then(|v| v.chars().nth((day_ix * 48) as usize + (SCHEDULE_FIRST_HOUR as usize) * 2 + slot));
                let edge = if slot % 2 == 0 { t.border } else { t.border.alpha(t.border.a * 0.35) };
                let mut cell = col()
                    .key(format!("{key}-{day_ix}-{slot}"))
                    .pin(Some(x), Some(0.0), None, Some(0.0))
                    .w(SLOT_W)
                    .hover(t.overlay)
                    .cursor(Cursor::Pointer)
                    .child(el().pin(Some(0.0), Some(0.0), None, Some(0.0)).w(1.0).fill(edge))
                    .on_press(move |s: &mut Teams| s.move_event_start(at));
                if let Some(color) = fill(Busy::of(digit), t) {
                    cell = cell.fill(color);
                }
                track = track.child(cell);
            }
        }
        track
    };
    let line = |left: El, right: Option<El>, height: f32, strong: bool| {
        let r = row()
            .w(LABEL_W + grid_w)
            .h(height)
            .child(row().w(LABEL_W).h_full().px(12.0).items_center().child(left))
            .child(el().w(1.0).h_full().fill(t.border))
            .children(right);
        let r = if strong { r.fill(t.canvas) } else { r };
        col().child(r).child(rule())
    };
    let heading = |title: &str| {
        line(row().gap(8.0).items_center().child(icon(&icons::CHEVRON_DOWN, 12.0).color(t.secondary)).child(text(title.to_owned()).font(ts(13.0, 600.0)).color(t.text)), None, 34.0, true)
    };
    let person = |email: Option<&str>, id: &str, name: &str, removable: bool| {
        let (label, color) = standing_label(draft.standing(email), "Unknown", t);
        let rid = id.to_owned();
        let mut left = row()
            .w_full()
            .gap(10.0)
            .items_center()
            .child(face(s, name, id, 28.0))
            .child(col().grow(1.0).min_w(0.0).child(t.name(name).font(ts(13.0, 400.0)).color(t.text).truncate()).child(text(label).font(ts(11.0, 400.0)).color(color)));
        if removable {
            left = left.child(
                col()
                    .key(format!("ev-srm-{id}"))
                    .padding(4.0)
                    .radius(6.0)
                    .hover(t.overlay)
                    .cursor(Cursor::Pointer)
                    .child(icon(&icons::X, 13.0).color(t.secondary))
                    .on_press(move |s: &mut Teams| s.remove_event_attendee(&rid)),
            );
        }
        line(left, Some(cells(&format!("ev-cell-{id}"), draft.view_of(email), 44.0)), 44.0, false)
    };
    let adder = |key: &str, optional: bool| {
        line(
            row().key(key).gap(8.0).items_center().child(icon(&icons::CIRCLE_PLUS, 14.0).color(t.accent)).child(col().w(230.0).child(attendee_field(s, optional, &format!("{key}-field"), t))),
            None,
            40.0,
            false,
        )
    };

    // Days and hours across the top.
    let mut days = row().w(grid_w);
    let mut hours = row().w(grid_w);
    for day_ix in 0..SCHEDULE_DAYS {
        let d = from + chrono::Duration::days(day_ix);
        days = days.child(
            row()
                .w(day_w)
                .h(30.0)
                .items_center()
                .child(el().w(1.0).h_full().fill(t.border))
                .child(col().px(8.0).child(text(d.format("%A, %B %-d, %Y").to_string()).font(ts(13.0, 400.0)).color(if day_ix == 0 { t.accent } else { t.text }))),
        );
        for h in SCHEDULE_FIRST_HOUR..SCHEDULE_LAST_HOUR {
            hours = hours.child(row().w(SLOT_W * 2.0).h(26.0).pl(4.0).items_center().child(text(format_hour(h)).font(ts(11.0, 400.0)).color(t.tertiary)));
        }
    }
    let my_email = model.calendar.my_email.as_deref();
    let combined = draft.combined_view(my_email);
    let mut rows = col()
        .w(LABEL_W + grid_w)
        .child(line(text("Availability").font(ts(13.0, 600.0)).color(t.text), Some(cells("ev-cell-all", combined.as_deref(), 36.0)), 36.0, false))
        .child(heading("Required attendees"))
        .child(person(my_email, &model.me.id, &model.me.name, false));
    for p in &draft.required {
        rows = rows.child(person(p.email.as_deref(), &p.object_id, &p.display_name, true));
    }
    rows = rows.child(adder("ev-s-add-req", false)).child(heading("Optional attendees"));
    for p in &draft.optional {
        rows = rows.child(person(p.email.as_deref(), &p.object_id, &p.display_name, true));
    }
    rows = rows.child(adder("ev-s-add-opt", true));

    // The meeting's window, over the grid.
    let window_x = |at: chrono::NaiveDateTime| -> Option<f32> {
        let day_ix = (at.date() - from).num_days();
        if !(0..SCHEDULE_DAYS).contains(&day_ix) {
            return None;
        }
        let minutes = chrono::Timelike::num_seconds_from_midnight(&at.time()) as f32 / 60.0 - (SCHEDULE_FIRST_HOUR * 60) as f32;
        Some(day_ix as f32 * day_w + minutes / 30.0 * SLOT_W)
    };
    let selection = match (window_x(draft.start), draft.all_day) {
        (Some(x0), false) => {
            let x1 = window_x(draft.end).unwrap_or(x0 + day_w);
            Some(
                row()
                    .key("ev-sched-window")
                    .pin(Some(LABEL_W + x0), Some(0.0), None, Some(0.0))
                    .w((x1 - x0).max(SLOT_W / 2.0))
                    .fill(t.accent.alpha(0.12))
                    .justify_between()
                    .inert()
                    .child(el().w(2.0).h_full().fill(t.accent))
                    .child(el().w(2.0).h_full().fill(t.accent)),
            )
        }
        _ => None,
    };
    let head = row()
        .child(col().w(LABEL_W).h(56.0))
        .child(el().w(1.0).h(56.0).fill(t.border))
        .child(col().child(days).child(hours));
    col().w(LABEL_W + grid_w + 1.0).child(col().child(head).child(rule())).child(rows).children(selection)
}
