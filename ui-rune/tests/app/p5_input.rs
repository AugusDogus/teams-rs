//! Input as the GPUI app takes it, offline on the synthetic fixtures: a
//! text field's Paste dimmed while the clipboard holds nothing; the
//! Calendars menu and New event's pickers opening as the press goes
//! down, at the press; New event's attendee suggestions put away as their
//! field lets the keyboard go, the press landing where it does; the names
//! in the suggestion lists, New event's calendars, the event dialog's
//! title and the Files path blurred in streamer mode; a picked person in
//! the box drawn as the GPUI app's chip, their face and name; a middle
//! click on a message's link opening it.

use rune::{ClipboardContent, ElementInfo, Key, Mods, PointerButton, Runtime};
use teams_model::calendar::CalView;
use teams_model::new_event::EventPicker;
use teams_model::streamer::scramble;
use teams_rune::cal_scenes as fx;
use teams_rune::testing::{self, DESIGN_REVIEW, element, find_label, settle, showcase, tap};
use teams_rune::{Pane, Teams};

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

/// The design review open, its box focused.
fn review() -> Runtime<Teams> {
    let mut s = testing::fixtures();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s.focus_composer(Pane::Main);
    shown(s)
}

/// A secondary press on the element keyed `key`, and the frames after it.
fn right_click(rt: &mut Runtime<Teams>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element keyed {key}"));
    rt.pointer_move(x, y);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    settle(rt);
}

/// Whether the field menu's Paste can be chosen (the kit's disabled item
/// is out of the keyboard's reach).
fn paste_enabled(rt: &Runtime<Teams>) -> bool {
    find_label(rt, "menuitem", "Paste").unwrap_or_else(|| panic!("no Paste")).focusable
}

#[test]
fn paste_is_dimmed_while_the_clipboard_holds_nothing() {
    let mut rt = review();
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    right_click(&mut rt, "composer-input");
    assert!(rt.find("field-menu").is_some(), "the menu");
    assert!(!paste_enabled(&rt), "an empty clipboard: Paste dimmed, as gpui-component's input menu has it");
    assert!(find_label(&rt, "menuitem", "Select All").is_some_and(|e| e.focusable), "Select All as ever");
    testing::press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);
    clipboard.set_content(ClipboardContent::new("pasted"));
    right_click(&mut rt, "composer-input");
    assert!(paste_enabled(&rt), "something on it: Paste lit");
    // A picture alone is something to paste too.
    testing::press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);
    let picture = rune::ClipboardImage::from_png(testing::art::landscape("fx-p5", 4, 4)).unwrap_or_else(|| panic!("the picture"));
    clipboard.set_content(ClipboardContent::new("").with_image(picture));
    right_click(&mut rt, "composer-input");
    assert!(paste_enabled(&rt), "a picture: Paste lit");
}

/// Whether the menu keyed `menu` hangs from (x, y): its left edge there (its
/// right, with no room right of it), its top there (its bottom, with no
/// room under it).
fn hangs_from(rt: &Runtime<Teams>, menu: &str, x: f32, y: f32) -> bool {
    let [mx, my, mw, mh] = element(rt, menu).rect;
    let hangs = (my - y).abs() < 1.0 || (my + mh - y).abs() < 1.0;
    let beside = (mx - x).abs() < 1.0 || (mx + mw - x).abs() < 1.0;
    beside && hangs
}

#[test]
fn the_calendars_menu_and_new_events_pickers_open_as_the_press_goes_down_at_the_press() {
    let mut rt = shown(fx::shown(CalView::WorkWeek));
    let [bx, by, bw, bh] = element(&rt, "cal-list").rect;
    let (px, py) = (bx + bw / 2.0 + 3.0, by + bh / 2.0 - 2.0);
    rt.pointer_move(px, py);
    rt.pointer_down(px, py);
    settle(&mut rt);
    assert!(rt.state.ui.layers.calendars_menu.is_some(), "open as the press goes down");
    assert!(hangs_from(&rt, "calendars-menu", px, py + 12.0), "12 points under the press, as the GPUI app's: {:?}", element(&rt, "calendars-menu").rect);
    rt.pointer_up(px, py);
    settle(&mut rt);
    assert!(rt.state.ui.layers.calendars_menu.is_some() && hangs_from(&rt, "calendars-menu", px, py + 12.0), "the release changes nothing");
    testing::press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);

    // New event's Show as, pressed off its middle.
    rt.update(|s, _| s.open_new_event());
    settle(&mut rt);
    let [bx, by, _, bh] = element(&rt, "ev-showas").rect;
    let (px, py) = (bx + 9.0, by + bh - 5.0);
    rt.pointer_move(px, py);
    rt.pointer_down(px, py);
    settle(&mut rt);
    assert_eq!(rt.state.new_event_draft().and_then(|d| d.picker.as_ref().map(|p| p.0)), Some(EventPicker::ShowAs), "open as the press goes down");
    assert!(hangs_from(&rt, "event-picker-menu", px, py), "at the press: {:?}", element(&rt, "event-picker-menu").rect);
    rt.pointer_up(px, py);
    settle(&mut rt);
    assert!(hangs_from(&rt, "event-picker-menu", px, py), "the release changes nothing");
    testing::press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);

    // Series, a kit segmented control: its Repeat list where it was pressed.
    let [bx, by, bw, bh] = element(&rt, "ev-series").rect;
    let (px, py) = (bx + bw - 12.0, by + bh / 2.0 + 3.0);
    rt.pointer_move(px, py);
    rt.frame(1.0 / 60.0);
    rt.pointer_down(px, py);
    rt.pointer_up(px, py);
    settle(&mut rt);
    assert_eq!(rt.state.new_event_draft().and_then(|d| d.picker.as_ref().map(|p| p.0)), Some(EventPicker::Repeat));
    assert!(hangs_from(&rt, "event-picker-menu", px, py), "at the press: {:?}", element(&rt, "event-picker-menu").rect);
    testing::press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);

    // From the keyboard: under its control.
    rt.update(|s, _| s.open_event_picker(EventPicker::ShowAs, "ev-showas"));
    settle(&mut rt);
    let [bx, by, _, bh] = element(&rt, "ev-showas").rect;
    let [mx, my, ..] = element(&rt, "event-picker-menu").rect;
    assert!((mx - bx).abs() < 1.0 && (my - (by + bh + 4.0)).abs() < 1.0, "under the button: {mx},{my} and {bx},{by}+{bh}");
}

#[test]
fn the_attendee_suggestions_go_as_their_field_lets_the_keyboard_go_the_press_landing() {
    let mut s = fx::shown(CalView::WorkWeek);
    fx::new_event_suggest(&mut s);
    let mut rt = shown(s);
    assert!(rt.find("ev-sug-option-fx-lena").is_some(), "suggested under the field");
    assert!(rt.find("ev-sug-scrim").is_none(), "nothing under the list");
    // A press on the title: it takes the keyboard, and the list goes, as a
    // press anywhere else in the GPUI app's form puts it away.
    tap(&mut rt, "ev-title");
    settle(&mut rt);
    assert!(rt.state.ui.new_event.title.focused, "the press reached the title");
    assert!(rt.state.ui.layers.event_picker.is_none() && rt.find("ev-sug-option-fx-lena").is_none(), "the suggestions went");
}

/// Every element drawn under the one keyed `key`.
fn under(rt: &Runtime<Teams>, key: &str) -> Vec<rune::ElementInfo> {
    let path = format!("{}/", element(rt, key).path);
    rt.elements().into_iter().filter(|e| e.path.starts_with(&path) || e.path == path.trim_end_matches('/')).collect()
}

/// The element under `key` drawing `name` scrambled: it must be blurred.
fn blurred(rt: &Runtime<Teams>, key: &str, name: &str) {
    let words = scramble(name);
    let drawn = under(rt, key);
    let e = drawn.iter().find(|e| e.text.as_deref().is_some_and(|t| t.contains(words.as_str()))).unwrap_or_else(|| panic!("{name} isn't drawn scrambled under {key}: {drawn:?}"));
    assert!(e.blur > 0.0, "{name} under {key} blurred: {e:?}");
}

/// The element keyed `key`'s label drawn under it, blurred: a name a kit
/// control's label holds, scrambled for assistive technology.
fn blurred_label(rt: &Runtime<Teams>, key: &str) {
    let label = element(rt, key).label.unwrap_or_else(|| panic!("{key} has no label"));
    let drawn = under(rt, key);
    let e = drawn.iter().find(|e| e.text.as_deref() == Some(label.as_str())).unwrap_or_else(|| panic!("{label:?} isn't drawn under {key}: {drawn:?}"));
    assert!(e.blur > 0.0, "{label:?} under {key} blurred: {e:?}");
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

#[test]
fn streamer_mode_blurs_the_names_kit_labels_held() {
    // The mention list and the attendee suggestions (the GPUI app's
    // `name_el` in each row).
    let rt = streamed("composer-picker", |_| {});
    blurred(&rt, &format!("{}-content", teams_rune::composer::mentions_key(Pane::Main)), "Lena Hoffmann");
    let rt = streamed("new-event-suggest", |_| {});
    blurred(&rt, "ev-sug-content", "Lena Hoffmann");
    // New event's calendar, on its button and in its list.
    let rt = streamed("new-event", |s| s.open_event_picker(EventPicker::Calendar, "ev-calendar"));
    blurred_label(&rt, "ev-calendar");
    blurred(&rt, "event-picker", "Fixture Holidays");
    // The event dialog's title: its subject.
    let rt = streamed("event-modal", |_| {});
    let subject = rt.state.ui.layers.event_modal.as_ref().map(|m| m.event.subject.clone()).unwrap_or_default();
    blurred(&rt, "dialog-title", &subject);
    // The Files path's channel, a button once a folder is open in it.
    let rt = streamed("files-folder", |_| {});
    blurred(&rt, "files-crumb-0", "Incidents");
}

/// The box with Sam picked into it, and the frames after.
fn with_sam(streamer: bool) -> Runtime<Teams> {
    let mut s = testing::fixtures();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s.focus_composer(Pane::Main);
    s.m.write().prefs.streamer_mode = streamer;
    let c = s.composer_mut(Pane::Main);
    c.mentions.push(teams_core::util::Mention { name: "Sam Adeyemi".into(), mri: "8:orgid:fx-sam".into() });
    c.set_text("thanks @Sam Adeyemi for the review");
    s.restyle_composer(Pane::Main);
    let mut rt = testing::runtime(s);
    for _ in 0..6 {
        rt.frame(1.0 / 60.0);
    }
    rt
}

#[test]
fn a_picked_person_is_a_chip_of_their_face_and_name_over_the_clear_pill() {
    let rt = with_sam(false);
    let look = teams_rune::look::Look::current();
    let chip = element(&rt, "chip-0-0");
    assert_eq!(chip.fill, look.accent.alpha(0.11), "the accent at 11%, as the GPUI app's chip");
    let inside = under(&rt, "chip-0-0");
    assert!(inside.iter().any(|e| e.role == "image" || e.rect[2] > 10.0 && e.text.is_none() && e.fill.a > 0.0), "a face first: {inside:?}");
    let label = inside.iter().find(|e| e.text.as_deref() == Some("Sam Adeyemi")).unwrap_or_else(|| panic!("the name: {inside:?}"));
    assert!(label.blur == 0.0);
    // The label over the pill's own words, which the field lays out at the
    // label's size and weight and draws clear: its room is the chip's.
    let field = element(&rt, "composer-input").path;
    let marks: Vec<ElementInfo> = rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{field}#mark-"))).collect();
    let (sam, adeyemi) = (&marks[0], &marks[1]);
    assert!((label.rect[0] - sam.rect[0]).abs() < 1.0, "the label where the field's words are: {:?} and {:?}", label.rect, sam.rect);
    assert!((label.rect[0] + label.rect[2] - (adeyemi.rect[0] + adeyemi.rect[2])).abs() < 1.5, "as wide: {:?} and {:?}", label.rect, adeyemi.rect);
    assert!(chip.rect[0] < sam.rect[0] - 20.0 && chip.rect[0] + chip.rect[2] > adeyemi.rect[0] + adeyemi.rect[2], "the chip round them: {:?}", chip.rect);

    // In streamer mode the name is scrambled and blurred, as names are.
    let rt = with_sam(true);
    let words = scramble("Sam Adeyemi");
    let label = under(&rt, "chip-0-0").into_iter().find(|e| e.text.as_deref() == Some(words.as_str())).unwrap_or_else(|| panic!("the scrambled name"));
    assert!(label.blur > 0.0, "blurred: {label:?}");
}

/// "Nice, merging it after the build passes.", its link on "the build".
const MINE_LINK: &str = "1761577800000";

#[test]
fn a_middle_click_on_a_messages_link_opens_it_and_nowhere_else_does() {
    let mut rt = shown(showcase());
    let key = format!("m-{MINE_LINK}");
    rt.update(move |_, tx| tx.scroll_into_view(key.clone()));
    settle(&mut rt);
    let row = element(&rt, &format!("m-{MINE_LINK}")).path;
    let body = rt.elements().into_iter().find(|e| e.path.starts_with(&format!("{row}/")) && e.key.as_deref() == Some("b0.0")).unwrap_or_else(|| panic!("the message's text"));
    let y = body.rect[1] + body.rect[3] / 2.0;
    let mut opened = Vec::new();
    let mut x = body.rect[0] + 2.0;
    while x < body.rect[0] + body.rect[2] {
        rt.pointer_move(x, y);
        rt.frame(1.0 / 60.0);
        rt.button_down(x, y, PointerButton::Middle);
        rt.button_up(x, y, PointerButton::Middle);
        rt.frame(1.0 / 60.0);
        opened.push(rt.take_url_requests());
        x += 4.0;
    }
    let hits: Vec<_> = opened.iter().filter(|o| !o.is_empty()).collect();
    assert!(!hits.is_empty(), "the link opened");
    assert!(hits.iter().all(|o| o.as_slice() == ["https://example.com/build/42".to_owned()]), "{hits:?}");
    assert!(hits.len() < opened.len() / 2, "and only over the link: {} of {}", hits.len(), opened.len());
    // A click beside the link leaves the transcript's autoscroll on,
    // sticky, as the GPUI app's list does, until the next press, which it
    // takes; one ends what the sweep's last click left.
    if rt.state.autoscrolling().is_some() {
        rt.button_down(x, y, PointerButton::Middle);
        rt.button_up(x, y, PointerButton::Middle);
        rt.frame(1.0 / 60.0);
    }
    assert!(rt.state.autoscrolling().is_none());
    // A primary press on its words still selects them.
    let start = body.rect[0] + 2.0;
    rt.pointer_move(start, y);
    rt.pointer_down(start, y);
    rt.pointer_move(start + 30.0, y);
    rt.pointer_up(start + 30.0, y);
    settle(&mut rt);
    assert!(rt.state.ui.layers.msg_menu.is_none());
    assert!(rt.selected_text().is_some_and(|s| !s.is_empty()), "a drag over the words selects them");
}
