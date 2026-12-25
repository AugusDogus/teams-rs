//! The new event's form over the calendar's invented fixtures, offline:
//! where it opens, its checks before anything goes, its pickers, the
//! people looked up as typed, the Scheduler, Escape, and a save held as an
//! observer's is (the notice, the form as it was, nothing sent).

use chrono::{NaiveDate, NaiveDateTime};
use rune::{Key, Mods, Runtime, TextEdit};
use teams_model::calendar::CalView;
use teams_model::new_event::{EventPicker, EventView, Standing};
use teams_rune::testing::{self, calendar as fx, settle, tap, tap_label};
use teams_rune::{Held, Layer, Teams};

fn shown() -> Runtime<Teams> {
    let mut rt = testing::runtime(fx::shown(CalView::WorkWeek));
    settle(&mut rt);
    rt
}

fn at(d: u32, h: u32, m: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 10, d).and_then(|d| d.and_hms_opt(h, m, 0)).unwrap_or_default()
}

fn escape(rt: &mut Runtime<Teams>) {
    testing::press(rt, Key::Escape, Mods::default());
    settle(rt);
}

fn opened() -> Runtime<Teams> {
    let mut rt = shown();
    tap(&mut rt, "cal-new");
    settle(&mut rt);
    rt
}

#[test]
fn the_event_date_picker_can_pick_in_the_next_month() {
    let mut rt = shown();
    tap(&mut rt, "cal-new");
    settle(&mut rt);
    tap(&mut rt, "ev-preview-day");
    settle(&mut rt);
    tap(&mut rt, "ev-next-month");
    settle(&mut rt);
    tap(&mut rt, "ev-day-2026-11-30");
    settle(&mut rt);
    let draft = rt.state.new_event_draft().expect("the form");
    assert_eq!(draft.start.date(), NaiveDate::from_ymd_opt(2026, 11, 30).expect("valid date"));
    assert_eq!((draft.end - draft.start).num_minutes(), 30);
    assert!(draft.picker.is_none());
}

#[test]
fn new_opens_the_form_on_the_next_half_hour_its_title_taking_keys() {
    let rt = opened();
    let draft = rt.state.new_event_draft().expect("the form");
    assert_eq!((draft.start, draft.end), (at(28, 10, 30), at(28, 11, 0)), "10:20 now: the next half hour, for thirty minutes");
    assert!(draft.online && draft.reminder == Some(15));
    assert!(rt.state.ui.new_event.title.focused);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::NewEventForm));
    assert!(rt.find("ev-send").is_some());
    let texts: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
    assert!(texts.iter().any(|t| t == "Save"), "nobody invited: Save");
    assert!(texts.iter().any(|t| t == "Wed 10/28/2026 10:30 AM - 11:00 AM"), "{texts:?}");
}

#[test]
fn the_full_form_saves_from_its_title_only_with_the_primary_modifier() {
    let mut rt = opened();
    testing::press(&mut rt, Key::Enter, Mods::default());
    assert_eq!(rt.state.notice_text(), None);
    testing::press(&mut rt, Key::Enter, super::PRIMARY);
    assert_eq!(rt.state.notice_text(), Some("Give the event a title."));
    rt.update(|s, _| s.ui.menus.notice = None);
    testing::press(&mut rt, Key::Text("Kickoff".into()), Mods::default());
    testing::press(&mut rt, Key::Enter, super::PRIMARY);
    assert_eq!(rt.state.notice_text(), Some(Held::Offline.notice("Saving an event").as_str()));
    assert_eq!(rt.state.ui.new_event.title.text, "Kickoff");
    rt.update(|s, _| s.ui.menus.notice = None);
    tap(&mut rt, "ev-location");
    testing::press(&mut rt, Key::Enter, super::PRIMARY);
    assert_eq!(rt.state.notice_text(), None);
}

#[test]
fn save_needs_a_title_then_is_held_and_sends_nothing() {
    let mut rt = opened();
    tap(&mut rt, "ev-send");
    settle(&mut rt);
    assert_eq!(rt.state.notice_text(), Some("Give the event a title."));
    assert!(testing::find_label(&rt, "alert", "Give the event a title.").is_some());
    assert!(!testing::element(&rt, "notice-close").inert, "validation must be above the modal");
    tap(&mut rt, "notice-close");
    assert_eq!(rt.state.notice_text(), None);
    rt.update(|s, _| s.ui.new_event.title = TextEdit::new("Kickoff"));
    tap(&mut rt, "ev-send");
    settle(&mut rt);
    assert!(testing::find_label(&rt, "alert", "Give the event a title.").is_none());
    // Offline here; an observer's says it is read-only. Either way the
    // gate holds it before any request.
    assert_eq!(rt.state.notice_text(), Some(Held::Offline.notice("Saving an event").as_str()));
    let form = rt.state.ui.layers.new_event_form.as_ref().expect("still open");
    assert!(!form.sending, "nothing on its way");
    assert_eq!(rt.state.ui.new_event.title.text, "Kickoff", "the title kept");
    let held = Held::Observer.notice("Saving an event");
    assert!(held.contains("read-only") && held.contains("the live app"));
    // With people invited it is an invitation, held the same way.
    rt.update(|s, _| s.add_event_attendee(fx::people()[0].clone(), false));
    rt.update(|s, _| s.ui.menus.notice = None);
    tap(&mut rt, "ev-send");
    settle(&mut rt);
    assert_eq!(rt.state.notice_text(), Some(Held::Offline.notice("Sending an invitation").as_str()));
}

#[test]
fn an_end_before_its_start_is_refused_before_the_gate() {
    let mut rt = opened();
    rt.update(|s, _| {
        s.ui.new_event.title = TextEdit::new("Kickoff");
        s.edit_draft(|d| d.end = d.start);
    });
    tap(&mut rt, "ev-send");
    settle(&mut rt);
    assert_eq!(rt.state.notice_text(), Some("The event has to end after it starts."));
    assert!(testing::find_label(&rt, "alert", "The event has to end after it starts.").is_some());
}

#[test]
fn the_pickers_move_the_time_keeping_its_length() {
    let mut rt = opened();
    tap(&mut rt, "ev-when");
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::EventPicker));
    assert!(rt.find("ev-time-1400").is_some());
    rt.update(|_, tx| tx.scroll_into_view("ev-time-1400"));
    settle(&mut rt);
    tap(&mut rt, "ev-time-1400");
    settle(&mut rt);
    let draft = rt.state.new_event_draft().expect("the form");
    assert_eq!((draft.start, draft.end), (at(28, 14, 0), at(28, 14, 30)));
    assert!(draft.picker.is_none(), "the picker closed");
    tap(&mut rt, "ev-preview-day");
    settle(&mut rt);
    assert_eq!(rt.state.new_event_draft().and_then(|d| d.picker.as_ref().map(|p| p.0)), Some(EventPicker::StartDate));
    tap(&mut rt, "ev-day-2026-10-30");
    settle(&mut rt);
    let draft = rt.state.new_event_draft().expect("the form");
    assert_eq!((draft.start, draft.end), (at(30, 14, 0), at(30, 14, 30)));
    // A menu's choice.
    tap(&mut rt, "ev-showas");
    settle(&mut rt);
    tap_label(&mut rt, "menuitemcheckbox", "Free");
    settle(&mut rt);
    assert_eq!(rt.state.new_event_draft().map(|d| d.show_as.label()), Some("Free"));
}

#[test]
fn people_are_looked_up_once_typing_pauses_and_enter_invites_the_first() {
    let mut rt = opened();
    rt.update(|s, _| {
        // Typed into the field, which has the keyboard.
        s.ui.new_event.title.focused = false;
        s.ui.new_event.attendee = TextEdit::new("le");
        s.ui.new_event.attendee.focused = true;
        s.attendee_query_changed(false);
    });
    let seq = rt.state.ui.new_event.attendee_seq;
    rt.frame(0.1);
    // A lookup's answer for an older query is dropped.
    rt.update(move |s, _| {
        s.on_attendee_results(seq - 1, false, Ok(fx::people()));
    });
    settle(&mut rt);
    assert!(rt.state.ui.layers.event_picker.is_none());
    rt.update(move |s, _| {
        s.on_attendee_results(seq, false, Ok(fx::people()));
    });
    settle(&mut rt);
    // A kit popup list's row, keyed by the list and the person's id.
    assert!(rt.find("ev-sug-option-fx-lena").is_some(), "suggested under the field");
    tap(&mut rt, "ev-sug-option-fx-lena");
    settle(&mut rt);
    let draft = rt.state.new_event_draft().expect("the form");
    assert_eq!(draft.required.iter().map(|p| p.object_id.as_str()).collect::<Vec<_>>(), ["fx-lena"]);
    assert!(rt.state.ui.new_event.attendee.text.is_empty() && rt.state.ui.new_event.attendee.focused);
    assert!(rt.find("ev-att-fx-lena").is_some(), "her chip");
    let texts: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
    assert!(texts.iter().any(|t| t == "Send"), "someone invited: Send");
    // Enter takes the first suggestion of the next lookup.
    rt.update(|s, _| {
        s.ui.new_event.optional = TextEdit::new("le");
        let seq = s.ui.new_event.attendee_seq;
        s.on_attendee_results(seq, true, Ok(fx::people()));
        s.pick_first_attendee();
    });
    let draft = rt.state.new_event_draft().expect("the form");
    assert_eq!(draft.optional.iter().map(|p| p.object_id.as_str()).collect::<Vec<_>>(), ["fx-leo"], "Clara, invited already, isn't suggested again");
}

#[test]
fn escape_closes_the_picker_then_the_form() {
    let mut rt = opened();
    tap(&mut rt, "ev-reminder");
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::EventPicker));
    escape(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::NewEventForm));
    escape(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), None);
    assert!(!rt.state.ui.new_event.title.focused, "the fields let the keyboard go");
}

#[test]
fn the_scheduler_shows_how_each_person_stands() {
    let mut s = fx::shown(CalView::WorkWeek);
    fx::new_event_scheduler(&mut s);
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    let draft = rt.state.new_event_draft().expect("the form");
    assert_eq!(draft.view, EventView::Scheduler);
    assert_eq!(draft.standing(Some("lena@example.com")), Standing::Unavailable);
    assert_eq!(draft.standing(Some("leo@example.com")), Standing::Available);
    assert!(rt.find("ev-sched-window").is_some());
    assert!(rt.find("ev-cell-all-0-14").is_some(), "everyone's row");
    let texts: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
    assert!(texts.iter().any(|t| t == "Unavailable") && texts.iter().any(|t| t == "Available"));
    // A half hour pressed moves the start there.
    tap(&mut rt, "ev-cell-all-0-4");
    settle(&mut rt);
    assert_eq!(rt.state.new_event_draft().map(|d| d.start), Some(at(28, 9, 0)));
    tap(&mut rt, "ev-back");
    settle(&mut rt);
    assert_eq!(rt.state.new_event_draft().map(|d| d.view), Some(EventView::Details));
}

#[test]
fn the_days_preview_and_the_answer_badges_read_on_their_state_colours() {
    // OpenCode's dark state colours are light (a soft green, a salmon
    // red), its light ones dark: the words and glyphs on them take
    // whichever of white and black reads.
    let make = testing::scenes().iter().find(|(n, _)| *n == "new-event").map(|(_, f)| *f).unwrap_or_else(|| panic!("no new-event scene"));
    for dark in [true, false] {
        let mut s = testing::fixtures();
        make(&mut s);
        let mut rt = testing::runtime_with(s, dark);
        settle(&mut rt);
        let mut drawn = 0;
        for parent in ["ev-preview-event", "ev-standing-0", "ev-standing-1", "ev-standing-2", "ev-standing-3"] {
            let Some(at) = rt.elements().into_iter().find(|e| e.key.as_deref() == Some(parent)) else { continue };
            let fill = rune::Color { a: 1.0, ..at.fill };
            for e in rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{}/", at.path))) {
                let Some(ink) = e.text_color else { continue };
                drawn += 1;
                assert!(testing::contrast(ink, fill) >= 4.5, "{parent} in the {} theme: {:.2}:1", if dark { "dark" } else { "light" }, testing::contrast(ink, fill));
            }
        }
        assert!(drawn >= 2, "the preview's words and at least one badge's glyph: {drawn}");
    }
}

/// The views' green is the Kit's one success: under a T3 Code palette or
/// an imported theme T3 Code's emerald (`--success`, #10b981, which it
/// draws words and fills in under every theme), the day's preview of an
/// event no one clashes with included; OpenCode's own green otherwise.
#[test]
fn the_views_green_is_the_kits_one_success() {
    use teams_rune::look::{self, Look};
    let make = testing::scenes().iter().find(|(n, _)| *n == "new-event-picker").map(|(_, f)| *f).unwrap_or_else(|| panic!("no new-event-picker scene"));
    let imported = include_str!("../fixtures/themes/imported.json");
    let t3 = include_str!("../fixtures/themes/t3-chat.json");
    for (prefs_json, dark) in [(t3, true), (t3, false), (imported, true), (imported, false), ("{}", true), ("{}", false)] {
        let mut s = testing::fixtures();
        make(&mut s);
        s.m.write().prefs = serde_json::from_str(prefs_json).unwrap_or_else(|e| panic!("{e}"));
        let mut rt = testing::runtime_with(s, dark);
        settle(&mut rt);
        let t = Look::current();
        let case = format!("{prefs_json} dark={dark}");
        let want = if prefs_json == "{}" { rune_theme_opencode::kit(dark).c.success.fg } else { look::color(teams_model::theme::T3_SUCCESS) };
        assert_eq!((t.success, t.kit.c.success.fg), (want, want), "{case}: one green");
        let preview = rt.elements().into_iter().find(|e| e.key.as_deref() == Some("ev-preview-event")).unwrap_or_else(|| panic!("{case}: the day's preview"));
        assert_eq!(preview.fill, want.alpha(0.85), "{case}: the preview in it");
    }
}

#[test]
fn pressing_the_switch_labels_updates_the_event() {
    let mut rt = opened();
    tap(&mut rt, "ev-online/label");
    settle(&mut rt);
    assert!(!rt.state.new_event_draft().unwrap().online);
    tap(&mut rt, "ev-scheduler");
    settle(&mut rt);
    tap(&mut rt, "ev-s-allday/label");
    settle(&mut rt);
    assert!(rt.state.new_event_draft().unwrap().all_day);
    assert!(rt.find("ev-s-time").is_none());
}

#[test]
fn pending_event_cannot_be_changed_or_dismissed_until_the_request_returns() {
    for (compact, control) in [(true, "quick-day"), (false, "ev-showas"), (false, "ev-back")] {
        let mut rt = shown();
        rt.update(|s, _| {
            if compact {
                s.open_compact_event(at(28, 10, 30), at(28, 11, 0));
            } else {
                s.open_new_event();
                if control == "ev-back" { s.set_event_view(EventView::Scheduler); }
            }
            s.ui.new_event.title = TextEdit::new("Kickoff");
            s.ui.new_event.title.focused = true;
        });
        settle(&mut rt);
        rt.update(|s, _| s.ui.layers.new_event_form.as_mut().unwrap().sending = true);
        settle(&mut rt);
        assert!(testing::element(&rt, control).inert, "{control}");
        testing::press(&mut rt, Key::Text("changed".into()), Mods::default());
        tap(&mut rt, control);
        assert_eq!(rt.state.ui.layers.top(), Some(Layer::NewEventForm));
        escape(&mut rt);
        assert_eq!(rt.state.ui.layers.top(), Some(Layer::NewEventForm));
        assert_eq!(rt.state.ui.new_event.title.text, "Kickoff");
        rt.update(|s, _| s.ui.layers.new_event_form.as_mut().unwrap().sending = false);
        settle(&mut rt);
        assert!(!testing::element(&rt, control).inert);
        escape(&mut rt);
        assert!(rt.state.new_event_draft().is_none());
    }
}

#[test]
fn narrow_event_keeps_controls_in_the_dialog_and_preview_below_the_form() {
    for width in [432.0, 640.0] {
        let mut s = fx::shown(CalView::WorkWeek);
        fx::new_event(&mut s);
        let mut rt = testing::runtime_sized(s, (width, 640.0));
        settle(&mut rt);
        let [left, _, w, _] = testing::element(&rt, "new-event-dialog").rect;
        let inside = |rt: &Runtime<Teams>, key: &str| {
            let [x, _, width, _] = testing::element(rt, key).rect;
            assert!(width > 0.0 && x >= left && x + width <= left + w + 1.0, "{key}: {x} + {width} in {left} + {w}");
        };
        for key in ["ev-send", "ev-title", "ev-att-field", "ev-when", "ev-scheduler", "ev-preview-day"] {
            inside(&rt, key);
        }
        assert_eq!(testing::element(&rt, "ev-att-x-fx-lena").label.as_deref(), Some("Remove Clara Whitmore"));
        let [_, y, _, h] = testing::element(&rt, "ev-body").rect;
        assert!(testing::element(&rt, "ev-preview-day").rect[1] >= y + h);
        rt.update(|s, _| s.set_event_view(EventView::Scheduler));
        settle(&mut rt);
        for key in ["ev-back", "ev-send", "ev-s-date", "ev-s-time", "ev-e-time", "ev-s-allday", "ev-sug-next"] {
            inside(&rt, key);
        }
        assert!(testing::element(&rt, "ev-sched-scroll").rect[3] > 100.0);
        rt.update(|s, _| s.m.write().prefs.streamer_mode = true);
        settle(&mut rt);
        let label = testing::element(&rt, "ev-srm-fx-lena").label.expect("masked remove action");
        assert_eq!(label, format!("Remove {}", teams_model::streamer::scramble("Clara Whitmore")));
    }
}

#[test]
fn enter_does_not_take_a_suggestion_for_other_words() {
    let mut rt = opened();
    rt.update(|s, _| {
        s.ui.new_event.title.focused = false;
        s.ui.new_event.attendee = TextEdit::new("le");
        s.ui.new_event.attendee.focused = true;
        s.attendee_query_changed(false);
        let seq = s.ui.new_event.attendee_seq;
        s.on_attendee_results(seq, false, Ok(fx::people()));
        s.ui.new_event.attendee.replace_text("leo");
        s.attendee_query_changed(false);
        s.pick_first_attendee();
    });
    assert!(rt.state.new_event_draft().expect("form").required.is_empty());
}

#[test]
fn an_evening_meeting_is_not_drawn_on_the_next_morning() {
    let mut s = fx::shown(CalView::WorkWeek);
    s.open_new_event_at(Some((at(28, 20, 0), at(28, 21, 0))));
    s.set_event_view(EventView::Scheduler);
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    assert!(rt.find("ev-sched-window").is_none());
}
