//! Input as the GPUI app takes it, past `p5_input`: a suggestion list's
//! row picked as the press on it goes down, the pointer over a row only
//! lighting it; and New event's Series opening how it repeats as the press
//! goes down.

use rune::{Key, Mods, Runtime};
use teams_model::calendar::CalView;
use teams_model::new_event::EventPicker;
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
    for (id, name) in [("fx-lena", "Lena Hoffmann"), ("fx-sam", "Sam Adeyemi"), ("fx-mira", "Mira Okafor")] {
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
