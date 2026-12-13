//! Input as the GPUI app takes it, past `p5_input`: a suggestion list's
//! row picked as the press on it goes down, the pointer over a row only
//! lighting it; New event's Series opening how it repeats as the press
//! goes down; New event's calendars and an attendee's address drawn in the
//! clear in streamer mode, as the GPUI app draws them; and a picked
//! person's chip starting where its `@` does.

use rune::{Key, Mods, Runtime};
use teams_model::calendar::CalView;
use teams_model::new_event::EventPicker;
use teams_model::streamer::scramble;
use teams_rune::cal_scenes as fx;
use teams_rune::testing::{self, DESIGN_REVIEW, element, settle};
use teams_rune::{Pane, PickerItem, Teams};

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

/// The design review open, its box focused, "thanks @" typed: the mention
/// list up with everyone the chat knows.
fn mentioning() -> Runtime<Teams> {
    let mut s = testing::fixtures();
    for (id, name) in [("fx-lena", "Clara Whitmore"), ("fx-sam", "Felix Calder"), ("fx-mira", "Sloane Avery")] {
        s.m.write().sidebar.names.insert(id.to_owned(), name.to_owned());
    }
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s.focus_composer(Pane::Main);
    let mut rt = shown(s);
    for c in "thanks @".chars() {
        testing::press(&mut rt, Key::Text(c.to_string()), Mods::default());
    }
    settle(&mut rt);
    rt
}

fn people(rt: &Runtime<Teams>) -> Vec<String> {
    let items = rt.state.composer(Pane::Main).picker.as_ref().map(|p| p.items.clone()).unwrap_or_default();
    items
        .into_iter()
        .map(|item| match item {
            PickerItem::Person { id, .. } => id,
            PickerItem::Emoji { .. } => panic!("the mention picker returned an emoji"),
        })
        .collect()
}

fn row_key(id: &str) -> String {
    format!("{}-option-{id}", teams_rune::composer::mentions_key(Pane::Main))
}

#[test]
fn a_mention_row_is_picked_as_the_press_goes_down() {
    let mut rt = mentioning();
    let ids = people(&rt);
    assert!(ids.len() >= 2, "the list: {ids:?}");
    let (x, y) = rt.find(&row_key(&ids[1])).unwrap_or_else(|| panic!("the second row"));
    rt.pointer_move(x, y);
    rt.frame(1.0 / 60.0);
    rt.pointer_down(x, y);
    settle(&mut rt);
    let text = rt.state.composer(Pane::Main).edit.text.clone();
    assert!(text.starts_with("thanks @") && text.len() > "thanks @".len() + 2, "put in as the press went down: {text:?}");
    assert!(rt.state.composer(Pane::Main).picker.is_none(), "the list closed");
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert_eq!(rt.state.composer(Pane::Main).edit.text, text, "the release puts in nothing more");
    assert_eq!(rt.state.composer(Pane::Main).mentions.len(), 1);
}

#[test]
fn the_pointer_over_a_mention_row_lights_it_and_enter_still_puts_in_the_keyboards() {
    let mut rt = mentioning();
    let ids = people(&rt);
    assert!(ids.len() >= 3, "the list: {ids:?}");
    // The keyboard on the second row; the pointer over the third.
    testing::press(&mut rt, Key::Down, Mods::default());
    let (x, y) = rt.find(&row_key(&ids[2])).unwrap_or_else(|| panic!("the third row"));
    rt.pointer_move(x, y);
    settle(&mut rt);
    assert_eq!(rt.state.composer(Pane::Main).picker.as_ref().map(|p| p.selected), Some(1), "the pointer chooses nothing");
    let hovered = element(&rt, &row_key(&ids[2]));
    let chosen = element(&rt, &row_key(&ids[1]));
    assert!(hovered.hover > 0.0, "the pointer's row lit: {hovered:?}");
    assert!(chosen.fill.a > 0.0, "the keyboard's lit too: {chosen:?}");
    testing::press(&mut rt, Key::Enter, Mods::default());
    let picked = rt.state.composer(Pane::Main).mentions.first().map(|m| m.mri.clone());
    assert_eq!(picked, Some(format!("8:orgid:{}", ids[1])), "Enter put in the keyboard's row");
}

#[test]
fn an_attendee_suggestion_is_invited_as_the_press_goes_down() {
    let mut s = fx::shown(CalView::WorkWeek);
    fx::new_event_suggest(&mut s);
    let mut rt = shown(s);
    let (x, y) = rt.find("ev-sug-option-fx-lena").unwrap_or_else(|| panic!("suggested"));
    rt.pointer_move(x, y);
    rt.frame(1.0 / 60.0);
    rt.pointer_down(x, y);
    settle(&mut rt);
    let invited = |rt: &Runtime<Teams>| rt.state.new_event_draft().map(|d| d.required.iter().filter(|p| p.object_id == "fx-lena").count());
    assert_eq!(invited(&rt), Some(1), "invited as the press went down");
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert_eq!(invited(&rt), Some(1), "once");
}

#[test]
fn series_opens_how_it_repeats_as_the_press_goes_down_at_the_press() {
    let mut s = fx::shown(CalView::WorkWeek);
    s.open_new_event();
    let mut rt = shown(s);
    let [bx, by, bw, bh] = element(&rt, "ev-series").rect;
    let (px, py) = (bx + bw - 12.0, by + bh / 2.0 + 3.0);
    rt.pointer_move(px, py);
    rt.frame(1.0 / 60.0);
    rt.pointer_down(px, py);
    settle(&mut rt);
    let open = |rt: &Runtime<Teams>| rt.state.new_event_draft().and_then(|d| d.picker.as_ref().map(|p| p.0));
    assert_eq!(open(&rt), Some(EventPicker::Repeat), "open before the release");
    let [mx, my, mw, mh] = element(&rt, "event-picker-menu").rect;
    assert!(((mx - px).abs() < 1.0 || (mx + mw - px).abs() < 1.0) && ((my - py).abs() < 1.0 || (my + mh - py).abs() < 1.0), "at the press: {mx},{my}");
    rt.pointer_up(px, py);
    settle(&mut rt);
    assert_eq!(open(&rt), Some(EventPicker::Repeat), "the release changes nothing");
    // Event, as the GPUI app's, on the click.
    testing::press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);
    assert_eq!(open(&rt), None);
}

/// The scene `name` drawn in streamer mode.
fn streamed(name: &str, then: impl FnOnce(&mut Teams)) -> Runtime<Teams> {
    let (_, scene) = testing::scenes().iter().find(|(n, _)| *n == name).unwrap_or_else(|| panic!("no {name} scene"));
    let mut s = testing::fixtures();
    scene(&mut s);
    then(&mut s);
    s.m.write().prefs.streamer_mode = true;
    let mut rt = testing::runtime(s);
    for _ in 0..6 {
        rt.frame(1.0 / 60.0);
    }
    rt
}

/// Every element drawn under the one keyed `key`.
fn under(rt: &Runtime<Teams>, key: &str) -> Vec<rune::ElementInfo> {
    let path = element(rt, key).path;
    rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{path}/"))).collect()
}

/// `words` drawn under `key` with no blur.
fn clear(rt: &Runtime<Teams>, key: &str, words: &str) {
    let drawn = under(rt, key);
    let e = drawn.iter().find(|e| e.text.as_deref().is_some_and(|t| t.contains(words))).unwrap_or_else(|| panic!("{words:?} isn't drawn under {key}: {drawn:?}"));
    assert_eq!(e.blur, 0.0, "{words:?} under {key} in the clear: {e:?}");
}

#[test]
fn streamer_mode_draws_new_events_calendars_and_an_attendees_address_as_the_gpui_app_does() {
    // The calendar's button and list: in the clear, as the GPUI app draws
    // `calendar_name` and its list's items.
    let rt = streamed("new-event", |s| s.open_event_picker(EventPicker::Calendar, "ev-calendar"));
    clear(&rt, "event-picker-menu", "Holidays");
    let label = element(&rt, "ev-calendar").label.unwrap_or_default();
    assert!(!label.is_empty() && label != scramble(&label), "its label the calendar's own words: {label:?}");
    clear(&rt, "ev-calendar", &label);
    // An attendee suggestion: the name blurred, the address in the clear.
    let rt = streamed("new-event-suggest", |_| {});
    clear(&rt, "ev-sug-content", "lena@example.com");
    let name = under(&rt, "ev-sug-content").into_iter().find(|e| e.text.as_deref() == Some(scramble("Clara Whitmore").as_str())).unwrap_or_else(|| panic!("the name scrambled"));
    assert!(name.blur > 0.0, "the name still blurred: {name:?}");
}

#[test]
fn a_picked_persons_chip_starts_where_its_at_sign_does() {
    let mut s = testing::fixtures();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s.focus_composer(Pane::Main);
    let c = s.composer_mut(Pane::Main);
    c.mentions.push(teams_core::util::Mention::person("Felix Calder", "8:orgid:fx-sam"));
    c.set_text("thanks @Felix Calder for the review");
    s.restyle_composer(Pane::Main);
    let mut rt = testing::runtime(s);
    for _ in 0..6 {
        rt.frame(1.0 / 60.0);
    }
    let chip = element(&rt, "chip-0-0").rect;
    let field = element(&rt, "composer-input").path;
    let marks: Vec<rune::ElementInfo> = rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{field}#mark-"))).collect();
    let sam = marks.first().map(|e| e.rect).unwrap_or_else(|| panic!("the label's words: {marks:?}"));
    let lead = "pane-main-composer-chip-0-lead";
    let at = marks.iter().find(|e| e.key.as_deref() == Some(lead) || e.path.ends_with(lead)).map(|e| e.rect).unwrap_or_else(|| panic!("the `@`'s box: {marks:?}"));
    // The GPUI app's chip: half an em of padding, the 1.17 em face and a
    // third of an em, then the name: the chip's left edge 2 em before it.
    let em = teams_rune::look::BODY.size;
    assert!((sam[0] - chip[0] - 2.0 * em).abs() < 1.0, "2 em before the name: {chip:?}, {sam:?}");
    // And it starts where the pill does, as the GPUI app's chip takes the
    // `@`'s place: the `@` is rune's pill room (margin, padding, icon and
    // gap, rune 07c369b `text/span.rs` `PillMetrics`) past the chip's edge.
    let room = ((em * 0.12).max(1.5) + (em * 0.36).max(3.0) + (em * 0.95).round() + (em * 0.22).max(2.0)).round();
    assert!((at[0] - chip[0] - room).abs() < 1.0, "the chip from the pill's start: the `@` at {} and the chip at {}, the room {room}", at[0], chip[0]);
}

#[test]
fn with_struck_text_in_the_box_a_chips_at_sign_keeps_the_labels_size() {
    // rune draws a line's strike at its first glyph run's offset: a small
    // `@` leading the line would drop it to the baseline.
    let mut s = testing::fixtures();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s.focus_composer(Pane::Main);
    let c = s.composer_mut(Pane::Main);
    c.mentions.push(teams_core::util::Mention::person("Felix Calder", "8:orgid:fx-sam"));
    c.set_text("@Felix Calder drop ~~the old one~~");
    s.restyle_composer(Pane::Main);
    let mut rt = testing::runtime(s);
    for _ in 0..6 {
        rt.frame(1.0 / 60.0);
    }
    let field = element(&rt, "composer-input").path;
    let marks: Vec<rune::ElementInfo> = rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{field}#mark-"))).collect();
    let lead = "pane-main-composer-chip-0-lead";
    let at = marks.iter().find(|e| e.key.as_deref() == Some(lead) || e.path.ends_with(lead)).map(|e| e.rect).unwrap_or_else(|| panic!("the `@`'s box: {marks:?}"));
    let em = teams_rune::look::BODY.size;
    assert!(at[2] > 0.5 * em, "the `@` at the label's size: {} wide", at[2]);
    let (chip, sam) = (element(&rt, "chip-0-0").rect, marks[0].rect);
    assert!((sam[0] - chip[0] - 2.0 * em).abs() < 1.0, "the chip still 2 em before the name: {chip:?}, {sam:?}");
}
