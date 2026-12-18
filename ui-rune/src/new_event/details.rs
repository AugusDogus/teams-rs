//! The form's frame and its Details view, as the GPUI app's
//! `render_new_event`, `render_event_details` and `render_event_preview`:
//! the toolbar, the form beside the day's preview, and the description.

use chrono::Duration;
use rune::{Color, Cursor, El, Key, ScrollSpec, Tx, col, el, icon, row, text};
use anomaly_rune_ui::{Button as Action, ButtonSize, ButtonTone};
use rune_kit::{Button, ButtonVariant, Callout, ControlSize, IconButton, IconButtonVariant, Placement, Switch, TextArea, TextInput};
use teams_core::api::models::Person;
use teams_model::calendar::{format_hour, minutes_into};
use teams_model::new_event::{EventPicker, EventView, NewEventDraft, PREVIEW_SLOT_H, Repeat, Standing};

use super::{NewEventForm, PREVIEW};
use crate::avatar;
use crate::calendar::ts;
use crate::chrome::Dialog;
use crate::icons;
use crate::look::Look;
use crate::media::Pic;
use crate::state::Teams;

pub(super) const COMPACT_WIDTH: f32 = 340.0;

pub(super) fn validation(s: &Teams, form: &NewEventForm, t: &Look) -> El {
    let error = form.validate.then(|| form.draft.check(&s.ui.new_event.title.text).err()).flatten();
    col().w_full().px(14.0).child(anomaly_rune_ui::field_error(t.paint(), "ev-error", error.map(|e| e.message())))
}

pub fn compact(s: &Teams, form: &NewEventForm, width: f32, anchor: &str, side: rune::Side) -> El {
    let t = Look::current();
    let k = &t.kit;
    let draft = &form.draft;
    let title = field(&s.ui.new_event.title, "Add title", |s| &mut s.ui.new_event.title, &t)
        .label("Event title")
        .plain()
        .text_style(rune::TextStyle { size: 14.0, weight: 600.0, ..k.ty.ui })
        .height(24.0)
        .disabled(form.sending)
        .on_submit(|s: &mut Teams, _| s.send_new_event())
        .build(k)
        .key("ev-title");
    let times = row().w_full().px(14.0).py(6.0).gap(6.0).items_center().flex_wrap()
        .child(quick_picker("quick-day", draft.start.format("%a, %b %-d").to_string(), EventPicker::StartDate, &t))
        .child(quick_picker("quick-start", draft.start.format(teams_core::clock::time()).to_string(), EventPicker::StartTime, &t))
        .child(text("to").font(k.ty.ui_compact).color(t.tertiary))
        .child(quick_picker("quick-end", draft.end.format(teams_core::clock::time()).to_string(), EventPicker::EndTime, &t));
    let online = switch("Teams meeting", draft.online, |d| d.online = !d.online)
        .disabled(form.sending).build(k).key("quick-online");
    let options = Action::new("More options").tone(ButtonTone::GhostMuted).size(ButtonSize::Small)
        .disabled(form.sending).on_press(|s: &mut Teams| s.expand_event_form())
        .build(t.paint()).key("ev-expand");
    let actions = row().w_full().px(10.0).py(8.0).gap(8.0).items_center()
        .child(options).child(el().grow(1.0)).child(primary_button(form, &t));
    let body = col().key("new-event-compact").w_full()
        .child(col().w_full().px(8.0).pt(12.0).pb(4.0).child(title))
        .child(times)
        .child(validation(s, form, &t))
        .children(quick_overlap(s, draft, &t))
        .child(row().w_full().px(14.0).h(36.0).items_center().child(online))
        .child(rune_kit::Divider::horizontal().build(k))
        .child(actions);
    let panel = col().key("new-event-dialog").role("dialog").label("New event")
        .w(width).radius(12.0).border(1.0, k.c.border_strong)
        .child(if form.sending { body.inert() } else { body });
    let panel = if form.sending {
        panel.modal_trap()
    } else {
        panel.modal(s.ui.new_event.title.text.trim().is_empty(), Teams::dismiss_top_layer)
    }.modal_scope("interaction-scope");
    let placement = if side == rune::Side::Right { Placement::RightStart } else { Placement::BottomStart };
    rune_kit::popover::anchored(k, crate::chrome::overlay(&t, panel), anchor, placement, 4.0)
}

fn quick_picker(key: &'static str, label: String, picker: EventPicker, t: &Look) -> El {
    let button = Action::new(label).size(ButtonSize::Small).key(key).build(t.paint());
    crate::menus::opens_on_press_down(
        button,
        move |s: &mut Teams, at| s.open_event_picker_at(picker, key, at),
        move |s: &Teams| s.new_event_draft().and_then(|d| d.picker.as_ref()).is_some_and(|(which, at)| *which == picker && at == key),
    )
}

fn quick_overlap(s: &Teams, draft: &NewEventDraft<String>, t: &Look) -> Option<El> {
    let model = s.m.read();
    let mut seen = std::collections::HashSet::new();
    let mut overlapping = model.calendar.events.iter()
        .filter(|e| !e.all_day && !e.cancelled && seen.insert(&e.id))
        .filter_map(|e| Some((&e.subject, e.start?.naive_local(), e.end?.naive_local())))
        .filter(|(_, start, end)| *start < draft.end && *end > draft.start);
    let (subject, start, end) = overlapping.next()?;
    let when = format!("{} – {}", start.format(teams_core::clock::compact()), end.format(teams_core::clock::time()));
    let more = overlapping.count();
    let when = if more == 0 { when } else { format!("{when}, and {more} more") };
    let title = format!("Overlaps {}", t.shown(subject));
    // Keep the compact form bounded even for a long meeting subject.
    let subject = text(title.clone()).font(t.kit.ty.ui_medium).color(t.kit.c.warning.fg).truncate().w_full();
    Some(Callout::warning().label(title).child(subject).child(text(when).font(t.kit.ty.ui).color(t.text).wrap())
        .build(&t.kit).key("quick-overlap"))
}

/// The dialog, as `chrome::Dialog` draws one: "New event - Calendar" and
/// its Close over the Details or Scheduler view, kept open by a press
/// beside it (only Close and Escape close it; Escape closes an open
/// picker first, a layer over it).
pub fn form(s: &Teams, form: &NewEventForm, size: [f32; 2]) -> El {
    let t = Look::current();
    let margin = (size[0] - 980.0).clamp(48.0, 120.0);
    let (w, h) = ((size[0] - margin).min(1180.0), (size[1] - 60.0).min(920.0));
    let body = match form.draft.view {
        EventView::Details => details(s, form, w, &t),
        EventView::Scheduler => super::scheduler::view(s, form, w, &t),
    };
    // A press anywhere in the dialog that nothing in it takes puts the
    // attendee suggestions away, as the GPUI app's panel does.
    let content = col().key("new-event").w_full().h(h - DIALOG_HEADER).on_press(|s: &mut Teams| s.ui.layers.event_picker = None).cursor(rune::Cursor::Default).child(rune_kit::Divider::horizontal().build(&t.kit)).child(body);
    let title = if cfg!(target_arch = "wasm32") { "New event · Demo only" } else { "New event - Calendar" };
    Dialog::new("new-event", title, Teams::dismiss_top_layer).width(w).keep().busy(form.sending).child(content).build(&t)
}

/// What `chrome::Dialog`'s header takes over its body (16 points round
/// a title row as tall as its Close button).
const DIALOG_HEADER: f32 = 16.0 + 18.0 + 16.0;

pub(super) fn switch(label: &str, on: bool, act: fn(&mut NewEventDraft<String>)) -> Switch {
    Switch::new(on).label(label).on_toggle(move |s: &mut Teams| s.edit_draft(act))
}

/// A button opening a picker under it: a kit button with its glyph
/// and its label, a chevron after the label, or with its glyph alone
/// (`label` none) named `name`; pressed in while its picker is open.
pub fn menu_button(s: &Teams, key: &str, glyph: Option<&'static rune::Icon>, label: Option<String>, name: &str, which: EventPicker, t: &Look) -> El {
    let open = s.new_event_draft().and_then(|d| d.picker.as_ref()).is_some_and(|(w, at)| *w == which && at == key);
    let built = match label {
        Some(read) => {
            let drawn = text(read.clone());
            let mut b = Button::new(read).variant(ButtonVariant::GhostMuted).control_size(ControlSize::Large).help(name).expanded(open);
            if let Some(g) = glyph {
                b = b.icon(g);
            }
            b.label_with(move |font, ink| row().gap(6.0).items_center().child(drawn.font(font).color(ink)).child(icon(&icons::CHEVRON_DOWN, 12.0).color(ink))).build(&t.kit)
        }
        None => IconButton::new(glyph.unwrap_or(&icons::CHEVRON_DOWN)).variant(IconButtonVariant::GhostMuted).control_size(ControlSize::Large).label(name).help(name).expanded(open).build(&t.kit),
    };
    // Open as the press goes down, at the press (the GPUI app's).
    let (k, shown) = (key.to_owned(), key.to_owned());
    let is_open = move |s: &Teams| s.new_event_draft().and_then(|d| d.picker.as_ref()).is_some_and(|(w, at)| *w == which && *at == shown);
    crate::menus::opens_on_press_down(built.key(key.to_owned()), move |s: &mut Teams, at| s.open_event_picker_at(which, &k, at), is_open)
}

/// The same Save or Send action in the compact form, details and scheduler.
pub fn primary_button(form: &NewEventForm, t: &Look) -> El {
    let invites = !cfg!(target_arch = "wasm32") && form.draft.invites();
    let label = if form.sending {
        if invites { "Sending…" } else { "Saving…" }
    } else if invites {
        "Send"
    } else {
        "Save"
    };
    let mut button = Action::new(label);
    if invites {
        button = button.icon(&icons::SEND);
    } else if form.compact_at.is_none() {
        button = button.icon(&icons::SAVE);
    }
    button
        .tone(ButtonTone::Primary)
        .disabled(form.sending)
        .rolling("ev-send-label")
        .on_press(|s: &mut Teams| s.send_new_event())
        .build(t.paint())
        .key("ev-send")
}

/// One of the form's fields, a kit text field: Escape goes up the
/// window's chain (a picker, then the form).
pub fn field(edit: &rune::TextEdit, placeholder: &str, lens: fn(&mut Teams) -> &mut rune::TextEdit, t: &Look) -> TextInput {
    TextInput::new(edit).label(placeholder).placeholder(placeholder).width(None).on_edit(lens).on_key(|s: &mut Teams, ev: &rune::KeyEvent, tx: &mut Tx| ev.key == Key::Escape && s.escape(tx)).text_style(t.kit.ty.ui)
}

/// An attendee field: suggestions as typed, Enter takes the first.
pub fn attendee_field(s: &Teams, optional: bool, key: &str, compact: bool, t: &Look) -> El {
    let (edit, placeholder, lens): (&rune::TextEdit, &str, fn(&mut Teams) -> &mut rune::TextEdit) = if optional {
        (&s.ui.new_event.optional, "Invite optional attendees", |s| &mut s.ui.new_event.optional)
    } else {
        (&s.ui.new_event.attendee, "Invite required attendees", |s| &mut s.ui.new_event.attendee)
    };
    field(edit, if compact { "Add attendee" } else { placeholder }, lens, t)
        .label(placeholder)
        .on_change(move |s: &mut Teams, _: &mut Tx| s.attendee_query_changed(optional))
        .on_submit(|s: &mut Teams, _: &mut Tx| s.pick_first_attendee())
        .build(&t.kit)
        .key(key.to_owned())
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

/// Event or Series as the kit's segmented control draws its segments
/// (rune-kit 07c369b `segmented.rs`, equal segments as wide as the widest
/// label, the raised indicator sliding between them), keyed `ev-series`:
/// Event picked as a press on it ends, as the GPUI app's `on_click`;
/// Series opening how it repeats as the press on it goes down, at the
/// press, as the GPUI app's `on_mouse_down` (`open_event_picker(Repeat,
/// e.position)`), under the control from the keyboard (Space, or the
/// arrows reaching it). The kit's control picks on the release only.
fn kind_control(series: bool, t: &Look) -> El {
    let k = &t.kit;
    let c = &k.c;
    let font = rune::TextStyle { line_height: 13.0, ..k.ty.ui };
    let selected = usize::from(series);
    let indicator = el()
        .key("indicator")
        .h(28.0)
        .radius(6.0)
        .fill(c.bg_base)
        .box_shadow(rune::Shadow { spread: 0.5, color: c.border_strong, ..Default::default() })
        .token_motion(k.motion.control)
        .a11y_hidden()
        .grid_cell(selected);
    let segment = |i: usize, label: &str| {
        let on = selected == i;
        let mut words = text(label.to_owned()).key("label").font(font).color(if on { c.text_base } else { c.text_muted }).truncate().a11y_hidden();
        if !on {
            words = words.group_color(c.text_base);
        }
        let seg = row()
            .key(format!("segment{i}"))
            .role("radio")
            .focusable(true)
            .focus_selected(on)
            .focus_ring(2.0, 1.0, c.border_focus)
            .label(label.to_owned())
            .position_in_set(i + 1, 2)
            .grow(1.0)
            .shrink()
            .h(28.0)
            .px(12.0)
            .center()
            .radius(6.0)
            .grid_cell(i)
            .child(words);
        if on { seg } else { k.interactive(seg) }
    };
    let event = segment(0, "Event").on_press(|s: &mut Teams| s.edit_draft(|d| d.repeat = Repeat::Never));
    let open = |s: &mut Teams, at: Option<(f32, f32)>| s.open_event_picker_at(EventPicker::Repeat, "ev-series", at);
    let is_open = |s: &Teams| s.new_event_draft().and_then(|d| d.picker.as_ref()).is_some_and(|(w, _)| *w == EventPicker::Repeat);
    let series_seg = crate::menus::opens_on_press_down(segment(1, "Series"), open, is_open);
    row()
        .key("ev-series")
        .role("radiogroup")
        .focus_group()
        .h(28.0)
        .center_y()
        .radius(6.0)
        .fill(c.layer_01)
        .box_shadow(rune::Shadow { spread: 0.5, color: c.border_base, ..Default::default() })
        .equal_columns(2)
        .child(indicator)
        .child(event)
        .child(series_seg)
}

/// The Details view.
fn details(s: &Teams, form: &NewEventForm, width: f32, t: &Look) -> El {
    let k = &t.kit;
    let draft = &form.draft;
    let series = draft.repeat != Repeat::Never;
    let rule = || rune_kit::Divider::vertical().build(k).h(20.0);
    let stack = width < 960.0;
    let narrow = width < 550.0;
    let toolbar = row()
        .w_full()
        .px(16.0)
        .min_h(48.0)
        .py(8.0)
        .items_center()
        .gap(4.0)
        .children((!narrow).then(|| kind_control(series, t)))
        .children((!narrow).then(rule))
        .child(menu_button(s, "ev-showas", Some(&icons::CALENDAR_CHECK), Some(draft.show_as.label().to_owned()), "Show as", EventPicker::ShowAs, t))
        .child(menu_button(s, "ev-reminder", Some(&icons::BELL), None, "Reminder", EventPicker::Reminder, t))
        .child(menu_button(s, "ev-category", Some(&icons::TAG), None, "Category", EventPicker::Category, t))
        .child(menu_button(s, "ev-sensitivity", Some(&icons::LOCK), None, "Sensitivity", EventPicker::Sensitivity, t))
        .child(el().key("ev-toolbar-space").grow(1.0).h(28.0))
        .child(primary_button(form, t));

    let toolbar = if narrow {
        col().w_full().child(row().px(16.0).pt(8.0).child(kind_control(series, t))).child(toolbar)
    } else { toolbar };

    // A row: its glyph, then its content.
    let line = |glyph: &'static rune::Icon, content: El, trailing: Option<El>| {
        let fields = if narrow {
            col().w_full().gap(4.0).items_start().child(content).children(trailing)
        } else {
            row().w_full().gap(8.0).items_center().child(col().grow(1.0).min_w(0.0).child(content)).children(trailing)
        };
        row()
            .w_full()
            .px(16.0)
            .py(4.0)
            .items_center()
            .gap(14.0)
            .child(col().w(20.0).items_center().child(icon(glyph, 16.0).color(k.c.icon_muted)))
            .child(col().grow(1.0).min_w(0.0).min_h(40.0).justify_center().child(fields))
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
        .child(menu_button(s, "ev-calendar", None, Some(t.shown(&calendar_name).into_owned()), "Calendar", EventPicker::Calendar, t));

    // A focused Rune text field takes its keys before the dialog. Keep
    // this shortcut on the title so attendee and description edits are safe.
    let title_input = field(&s.ui.new_event.title, "Add title", |s| &mut s.ui.new_event.title, t)
        .large()
        .on_key(|s: &mut Teams, ev: &rune::KeyEvent, tx: &mut Tx| {
            if ev.key == Key::Enter && ev.mods.cmd && !ev.mods.alt && !ev.mods.shift {
                s.send_new_event();
                return true;
            }
            ev.key == Key::Escape && s.escape(tx)
        })
        .build(k)
        .key("ev-title");
    let title = line(
        &icons::PENCIL,
        title_input,
        Some(menu_button(s, "ev-sens", Some(&icons::SHIELD), Some(if draft.private { "Private" } else { "Sensitivity" }.to_owned()), "Sensitivity", EventPicker::Sensitivity, t)),
    );

    let required = line(&icons::USERS, chips(s, draft, &draft.required, false, t), Some(menu_button(s, "ev-attendance", Some(&icons::USER_COG), None, "Attendance options", EventPicker::Attendance, t)));
    let optional = (draft.show_optional || !draft.optional.is_empty()).then(|| line(&icons::USER_COG, chips(s, draft, &draft.optional, true, t), None));

    let when = teams_model::new_event::when_line(draft.start, draft.end, draft.all_day);
    let scheduler = Action::new("Scheduler")
        .icon(&icons::CALENDAR_CHECK)
        .tone(ButtonTone::GhostMuted)
        .on_press(|s: &mut Teams| s.set_event_view(EventView::Scheduler))
        .build(t.paint())
        .key("ev-scheduler");
    let time = line(
        &icons::CLOCK,
        row().child(menu_button(s, "ev-when", None, Some(when), "Time", EventPicker::StartTime, t)),
        Some(row().gap(4.0).items_center().child(col().padding(6.0).child(icon(&icons::GLOBE, 14.0).color(k.c.icon_muted))).child(scheduler)),
    );
    let location = line(&icons::MAP_PIN, field(&s.ui.new_event.location, "Add a room or location", |s| &mut s.ui.new_event.location, t).build(k).key("ev-location"), None);
    let teams = line(
        &icons::VIDEO,
        switch("Teams meeting", draft.online, |d| d.online = !d.online).build(k).key("ev-online").self_start(),
        None,
    );
    let card = |e: El| e.radius(k.radius.lg).fill(k.c.bg_base).border(1.0, k.c.border_muted);
    let form_card = card(col().w_full().py(6.0)).child(calendar).child(title).child(required).children(optional).child(time).child(location).child(teams);
    // Five lines, growing to twenty, then scrolling inside (the GPUI app's
    // `auto_grow(5, 20)`).
    let description = TextArea::new(&s.ui.new_event.body)
        .label("Type details for this new meeting")
        .placeholder("Type details for this new meeting")
        .width(None)
        .auto_grow(5, 20)
        .on_edit(|s: &mut Teams| &mut s.ui.new_event.body)
        .on_key(|s: &mut Teams, ev: &rune::KeyEvent, tx: &mut Tx| ev.key == Key::Escape && s.escape(tx))
        .build(k)
        .key("ev-body");
    let details = card(row().w_full().items_start().gap(14.0).px(16.0).py(12.0))
        .child(col().w(20.0).pt(6.0).items_center().child(icon(&icons::ALIGN_LEFT, 16.0).color(k.c.icon_muted)))
        .child(col().grow(1.0).min_w(0.0).min_h(200.0).child(description));
    let left = col().min_w(0.0).gap(12.0).child(form_card).child(details);
    let preview = preview(s, draft, t);
    let panes = if stack {
        col().w_full().gap(14.0).child(left.w_full()).child(preview.w_full())
    } else {
        row().w_full().items_start().gap(14.0).child(left.grow(1.0)).child(preview)
    };
    col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(toolbar)
        .child(validation(s, form, t))
        .child(crate::scrollbar::watch(s, crate::scrollbar::Surface::Plain(crate::scrollbar::Plain::EventDetails), col().key("ev-details-scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(panes.px(16.0).pb(16.0))))
}

/// The people invited in a field, each with how they stand and a kit
/// button to take them off, then the field.
fn chips(s: &Teams, draft: &NewEventDraft<String>, people: &[Person], optional: bool, t: &Look) -> El {
    let k = &t.kit;
    let mut line = row().w_full().flex_wrap().items_center().gap(6.0);
    for p in people {
        let (label, color) = standing_label(draft.standing(p.email.as_deref()), "", t);
        let id = p.object_id.clone();
        let mut who = col().child(t.name(&p.display_name).font(k.ty.text_xsmall).color(k.c.text_base));
        if !label.is_empty() {
            who = who.child(text(label).font(k.ty.small).color(color));
        }
        let remove = IconButton::new(k.glyph.close)
            .variant(IconButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .label(format!("Remove {}", t.shown(&p.display_name)))
            .help("Remove")
            .on_press(move |s: &mut Teams| s.remove_event_attendee(&id))
            .build(k)
            .key(format!("ev-att-x-{}", p.object_id));
        line = line.child(
            row()
                .key(format!("ev-att-{}", p.object_id))
                .pl(3.0)
                .pr(4.0)
                .py(3.0)
                .gap(8.0)
                .items_center()
                .radius(k.radius.lg)
                .fill(k.c.layer_01)
                .border(1.0, k.c.border_muted)
                .child(face(s, &p.display_name, &p.object_id, 28.0))
                .child(who)
                .child(remove),
        );
    }
    let key = if optional { "ev-opt-field" } else { "ev-att-field" };
    line.child(col().min_w(220.0).grow(1.0).child(attendee_field(s, optional, key, false, t)))
}

/// The day beside the form: its hours, what is on it, and the event where
/// it would go (red when someone invited isn't free), with the stretches
/// when someone is busy tinted. A press on a half hour moves the start
/// there.
fn preview(s: &Teams, draft: &NewEventDraft<String>, t: &Look) -> El {
    let day = draft.start.date();
    let nav = |key: &str, glyph: &'static rune::Icon, label: &str, forward: bool| {
        IconButton::new(glyph)
            .variant(IconButtonVariant::GhostMuted)
            .control_size(ControlSize::Regular)
            .label(label)
            .help(label)
            .on_press(move |s: &mut Teams| {
                let Some(start) = s.new_event_draft().map(|d| d.start + Duration::days(if forward { 1 } else { -1 })) else { return };
                s.move_event_start(start);
            })
            .build(&t.kit)
            .key(key.to_owned())
    };
    let header = row()
        .h(40.0)
        .px(8.0)
        .items_center()
        .gap(4.0)
        .child(nav("ev-prev-day", &icons::CHEVRON_LEFT, "Previous day", false))
        .child(icon(&icons::CALENDAR, 14.0).color(t.kit.c.icon_muted))
        .child(nav("ev-next-day", &icons::CHEVRON_RIGHT, "Next day", true))
        .child(menu_button(s, "ev-preview-day", None, Some(day.format("%a, %b %-d, %Y").to_string()), "Day", EventPicker::StartDate, t).ml(4.0));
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
        // Its words in whichever of white and black reads on its colour
        // (OpenCode's dark state colours are light).
        let ink = crate::chrome::ink_on(&t.kit, color);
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
            .child(text(format!("{} - {}", draft.start.format(teams_core::clock::time()), draft.end.format(teams_core::clock::time()))).font(ts(12.0, 600.0)).color(ink));
        if clash > 0 {
            block = block.child(text(format!("{clash} {} available", if clash == 1 { "person isn't" } else { "people aren't" })).font(ts(11.0, 400.0)).color(ink));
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
            f = f.child(col().key(format!("ev-standing-{i}")).pin(None, None, Some(-2.0), Some(-2.0)).size(14.0, 14.0).radius(7.0).fill(color).border(2.0, t.canvas).center().child(icon(glyph, 8.0).color(crate::chrome::ink_on(&t.kit, color))));
        }
        faces = faces.child(f);
    }
    let invited = draft.required.len() + draft.optional.len();
    let footer = row().w_full().h(56.0).items_center().justify_center().children((invited > 0).then(|| row().px(10.0).py(6.0).radius(28.0).fill(t.kit.c.layer_01).border(1.0, t.kit.c.border_muted).child(faces)));
    col()
        .w(360.0)
        .radius(t.kit.radius.lg)
        .fill(t.kit.c.bg_base)
        .border(1.0, t.kit.c.border_muted)
        .clip_rounded(t.kit.radius.lg)
        .child(header)
        .child(crate::scrollbar::watch(s, crate::scrollbar::Surface::EventPreview, col().key(PREVIEW).w_full().h(470.0).scroll(ScrollSpec { stick_bottom: false }).child(column)))
        .child(footer)
}
