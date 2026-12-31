//! The GPUI app's hover and press touches, offline on the fixtures: the
//! calendar's unselected views and its folding all-day gutter brighten
//! their words under the pointer; the settings tabs, Back and the
//! switches, and an Alerts row, dim while pressed; and a reminder's Snooze
//! menu opens where the press on its button landed.

use rune::Runtime;
use teams_model::calendar::CalView;
use teams_rune::testing::{self, calendar as fx, element, find_label, settle};
use teams_rune::{Layer, SettingsPage, Teams};

/// The fills drawn inside the element keyed `key` (its own and its
/// text's glyphs), in drawing order.
fn paint(rt: &Runtime<Teams>, key: &str) -> Vec<[f32; 4]> {
    let [x, y, w, h] = element(rt, key).rect;
    let inside = |r: [f32; 4]| r[0] >= x - 0.5 && r[1] >= y - 0.5 && r[0] + r[2] <= x + w + 0.5 && r[1] + r[3] <= y + h + 0.5;
    crate::window_paint(rt).filter(|i| inside(i.rect)).map(|i| i.fill).collect()
}

fn centre(rt: &Runtime<Teams>, key: &str) -> (f32, f32) {
    rt.find(key).unwrap_or_else(|| panic!("no element keyed {key}"))
}

/// The pointer onto `key`, and the frames after.
fn hover(rt: &mut Runtime<Teams>, key: &str) {
    let (x, y) = centre(rt, key);
    rt.pointer_move(x, y);
    settle(rt);
}

/// What `key` draws under the pointer, then while it is held down there.
fn hovered_then_pressed(rt: &mut Runtime<Teams>, key: &str) -> (Vec<[f32; 4]>, Vec<[f32; 4]>) {
    hover(rt, key);
    let hovered = paint(rt, key);
    let (x, y) = centre(rt, key);
    rt.pointer_down(x, y);
    settle(rt);
    let pressed = paint(rt, key);
    // Let go off it, so nothing is pressed.
    rt.pointer_move(2.0, 2.0);
    rt.pointer_up(2.0, 2.0);
    settle(rt);
    (hovered, pressed)
}

/// The calendar's view saying `label`: a segment of the kit's segmented
/// control, which keys its segments by place.
fn view_segment(rt: &Runtime<Teams>, label: &str) -> rune::ElementInfo {
    find_label(rt, "radio", label).unwrap_or_else(|| panic!("no {label} segment"))
}

#[test]
fn an_unselected_calendar_view_brightens_its_words_under_the_pointer() {
    // The views are rune-kit's segmented control now, whose unselected
    // segments light and brighten their words under the pointer as the
    // GPUI app's do.
    let mut rt = testing::runtime(fx::shown(CalView::WorkWeek));
    settle(&mut rt);
    let week = view_segment(&rt, "Week").rect;
    let rest = paint_in(&rt, week);
    rt.pointer_move(week[0] + week[2] / 2.0, week[1] + week[3] / 2.0);
    settle(&mut rt);
    assert!(view_segment(&rt, "Week").hover > 0.99, "Week answers the pointer");
    assert_ne!(paint_in(&rt, week), rest, "its words brighten");
    // The one shown doesn't change.
    let work_week = view_segment(&rt, "Work week").rect;
    let shown = paint_in(&rt, work_week);
    rt.pointer_move(work_week[0] + work_week[2] / 2.0, work_week[1] + work_week[3] / 2.0);
    settle(&mut rt);
    assert_eq!(paint_in(&rt, work_week), shown);
}

#[test]
fn the_all_day_gutter_brightens_under_the_pointer_when_it_folds() {
    let mut s = fx::shown(CalView::WorkWeek);
    fx::calendar_folded(&mut s);
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    let rest = paint(&rt, "allday-gutter");
    hover(&mut rt, "allday-gutter");
    assert!(element(&rt, "allday-gutter").hover > 0.99);
    assert_ne!(paint(&rt, "allday-gutter"), rest, "'all day' brightens");
}

#[test]
fn the_settings_tabs_close_and_switches_dim_while_pressed() {
    let mut rt = testing::runtime(testing::fixtures());
    rt.update(|s, _| s.open_settings_at(SettingsPage::General));
    settle(&mut rt);
    for key in ["settings-tab-appearance", "settings-close"] {
        let (hovered, pressed) = hovered_then_pressed(&mut rt, key);
        assert_ne!(hovered, pressed, "{key} dims while held");
        assert!(rt.state.ui.settings.page == Some(SettingsPage::General), "let go off {key}: nothing happened");
    }
    // The switch is rune-kit's now, which draws no press of its own (kit
    // controls bring their own hover and press: decision 5 of kit-plan's
    // decisions), so only the let-go is checked.
    let switch = "read-receipts-toggle";
    let was = rt.state.m.read().prefs.read_receipts;
    hovered_then_pressed(&mut rt, switch);
    assert_eq!(rt.state.m.read().prefs.read_receipts, was, "let go off it: not flipped");
}

#[test]
fn an_alerts_row_dims_while_pressed() {
    let mut s = fx::shown(CalView::WorkWeek);
    fx::activity_alerts(&mut s);
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    let (hovered, pressed) = hovered_then_pressed(&mut rt, "alert-fx-ev-pairing");
    assert_ne!(hovered, pressed);
}

/// Whether the Snooze menu hangs from (x, y): its left edge there (its
/// right, when there is no room right of it), its top there (its bottom,
/// when there is no room under it).
fn menu_from(rt: &Runtime<Teams>, x: f32, y: f32) -> bool {
    let [mx, my, mw, mh] = element(rt, "snooze-menu").rect;
    let hangs = (my - y).abs() < 1.0 || (my + mh - y).abs() < 1.0;
    let beside = (mx - x).abs() < 1.0 || (mx + mw - x).abs() < 1.0;
    beside && hangs
}

#[test]
fn the_snooze_menu_opens_where_its_button_was_pressed() {
    // The stack's card, pressed towards the button's right end.
    let mut rt = testing::runtime(fx::ringing());
    settle(&mut rt);
    let card = "activity-card-meeting:fx-ev-customer";
    for _ in 0..2 {
        let (x, y) = centre(&rt, card);
        rt.pointer_move(x, y);
        settle(&mut rt);
    }
    let button = "meeting-snooze-meeting:fx-ev-customer";
    let [bx, by, bw, bh] = element(&rt, button).rect;
    let (px, py) = (bx + bw - 6.0, by + bh / 2.0);
    rt.pointer_move(px, py);
    rt.pointer_down(px, py);
    rt.pointer_up(px, py);
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::SnoozeMenu));
    assert!(menu_from(&rt, px, py), "from the press");
    testing::tap_label(&mut rt, "menuitem", "5 minutes before start");
    settle(&mut rt);

    // An Alerts row's, pressed at its left end.
    let mut s = fx::shown(CalView::WorkWeek);
    fx::activity_alerts(&mut s);
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    let button = "alert-snooze-fx-ev-pairing";
    let [bx, by, _, bh] = element(&rt, button).rect;
    let (px, py) = (bx + 4.0, by + bh - 4.0);
    rt.pointer_move(px, py);
    rt.pointer_down(px, py);
    rt.pointer_up(px, py);
    settle(&mut rt);
    assert!(menu_from(&rt, px, py), "from the press");
    let [_, my, ..] = element(&rt, "snooze-menu").rect;
    assert!((my - py).abs() < 1.0, "room under it: its top at the press");
}

#[test]
fn a_snooze_menu_opened_without_a_press_hangs_under_its_button() {
    let mut s = fx::shown(CalView::WorkWeek);
    fx::snooze_menu(&mut s);
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    // Its button, low in the sidebar's stack: the menu over it, there
    // being no room under it, its left edge on the button's.
    let [bx, by, _, bh] = element(&rt, "meeting-snooze-meeting:fx-ev-customer").rect;
    let [mx, my, _, mh] = element(&rt, "snooze-menu").rect;
    assert!((mx - bx).abs() < 1.0, "on the button's left edge: {mx} and {bx}");
    assert!((my - (by + bh + 4.0)).abs() < 1.0 || (my + mh - (by - 4.0)).abs() < 1.0, "beside the button: {my}+{mh} and {by}+{bh}");
}

#[cfg(feature = "calls")]
#[test]
fn a_recorded_lines_time_turns_accent_under_the_pointer() {
    let (s, _clock) = teams_rune::rec_scenes::recording_at(std::time::Duration::from_secs(5));
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    let rest = paint(&rt, "rec-seek-0");
    hover(&mut rt, "rec-seek-0");
    assert!(element(&rt, "rec-seek-0").hover > 0.99, "the line's name and time answer the pointer");
    assert_ne!(paint(&rt, "rec-seek-0"), rest, "its time lit");
}

/// The fills drawn inside `rect`.
fn paint_in(rt: &Runtime<Teams>, [x, y, w, h]: [f32; 4]) -> Vec<[f32; 4]> {
    let inside = |r: [f32; 4]| r[0] >= x - 0.5 && r[1] >= y - 0.5 && r[0] + r[2] <= x + w + 0.5 && r[1] + r[3] <= y + h + 0.5;
    crate::window_paint(rt).filter(|i| inside(i.rect)).map(|i| i.fill).collect()
}

#[test]
fn new_brightens_its_words_under_the_pointer() {
    // Hovering New lights its Anomaly button, including the icon.
    let mut rt = testing::runtime(fx::shown(CalView::WorkWeek));
    settle(&mut rt);
    let button = element(&rt, "cal-new");
    let words = rt.elements().into_iter().find(|e| e.path.starts_with(&format!("{}/", button.path)) && e.text.as_deref() == Some("New")).map(|e| e.rect).unwrap_or_default();
    assert!(!paint_in(&rt, words).is_empty(), "its words drawn");
    let rest = paint(&rt, "cal-new");
    hover(&mut rt, "cal-new");
    assert!(element(&rt, "cal-new").hover > 0.99, "New answers the pointer");
    assert_ne!(paint(&rt, "cal-new"), rest, "lit under the pointer");
}

#[test]
fn send_and_join_fade_under_the_pointer() {
    let mut s = fx::shown(CalView::WorkWeek);
    fx::new_event(&mut s);
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    let rest = paint(&rt, "ev-send");
    hover(&mut rt, "ev-send");
    assert_ne!(paint(&rt, "ev-send"), rest, "Send fades under the pointer");

    let mut s = fx::shown(CalView::WorkWeek);
    fx::activity_alerts(&mut s);
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    let join = "alert-join-fx-ev-pairing";
    let rest = paint(&rt, join);
    hover(&mut rt, join);
    assert_ne!(paint(&rt, join), rest, "Join fades under the pointer");
}

#[test]
fn an_inline_message_link_paints_hover_then_pressed_while_held() {
    let mut s = testing::fixtures();
    s.svc.offline_mode = teams_core::api::Mode::Live;
    s.m.write().me = testing::fixture_me();
    s.open(teams_rune::Pane::Main, testing::DESIGN_REVIEW, None);
    s.focus_composer(teams_rune::Pane::Main);
    let mut rt = testing::runtime(s);
    settle(&mut rt);

    let url = "https://larkspur.example/design/checklist.pdf";
    let note = format!("First line\nSee [Design guidelines]({url})");
    rt.update(move |s, _| s.composer_mut(teams_rune::Pane::Main).set_text(&note));
    settle(&mut rt);
    testing::press(&mut rt, rune::Key::Enter, rune::Mods::default());
    settle(&mut rt);
    let pending = rt
        .state
        .m
        .read()
        .panes[teams_rune::Pane::Main.ix()]
        .conv
        .as_ref()
        .and_then(|c| c.messages().iter().rev().find(|m| m.pending).map(|m| m.id.clone()));
    if let Some(id) = pending {
        rt.update_if(move |s, _| s.on_sent(teams_rune::Pane::Main, &id, Ok(testing::DESIGN_REVIEW.to_owned())));
        settle(&mut rt);
    }

    let link = element(&rt, url);
    assert_eq!(link.role, "link");
    let [x, y, w, h] = link.rect;
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    // Include the 2 pt rounded background pad behind the inline link glyphs.
    let box_rect = [x - 3.0, y - 3.0, w + 6.0, h + 6.0];

    let rest = paint_in(&rt, box_rect);
    rt.pointer_move(cx, cy);
    settle(&mut rt);
    let hovered_el = element(&rt, url);
    assert!(hovered_el.hover > 0.99 && hovered_el.press == 0.0, "link is hovered, not pressed");
    let hovered = paint_in(&rt, box_rect);
    assert_ne!(hovered, rest, "hover paints the link highlight");

    rt.pointer_down(cx, cy);
    rt.frame(0.3);
    assert!(element(&rt, url).press > 0.99, "link stays pressed at 300 ms");
    let held_short = paint_in(&rt, box_rect);
    assert_ne!(held_short, hovered, "pressed link highlight differs from hover");
    rt.frame(1.2);
    assert!(element(&rt, url).press > 0.99, "link stays pressed at 1.5 s");
    let held_long = paint_in(&rt, box_rect);
    assert_eq!(held_long, held_short, "pressed highlight holds steady while held");

    // Dragging past click slop drops pressed state without activating the link.
    rt.pointer_move(cx + 12.0, cy);
    settle(&mut rt);
    assert_eq!(element(&rt, url).press, 0.0, "dragging drops pressed state");
    rt.pointer_up(cx + 12.0, cy);
    settle(&mut rt);
}

#[cfg(target_os = "linux")]
#[test]
fn raised_controls_keep_the_window_corners_only_where_their_clip_reaches_them() {
    use rune::{App, AppSpec, Color, Env, el, render::Kind};

    let size = (300.0, 180.0);
    for inset in [0.0, 24.0] {
        let app = App::new(AppSpec::new("Chat", size, || 0.0_f32, |top, _| {
            let bar = el().size(300.0, 64.0).fill(Color::WHITE).raise();
            let pane = el().absolute(0.0, *top).size(300.0, 48.0).clip_soft(0.0).child(bar);
            el().w_full().h_full().clip_rounded(12.0).child(pane)
        }));
        let mut rt = app.init(move || inset).headless_runtime(size, Env::new(true, 1.0));
        rt.frame(0.0);
        let mask = rt.instances.iter().any(|i| i.kind() == Some(Kind::Layer) && i.fade[3] != 0);
        assert_eq!(mask, inset == 0.0);
        assert!(rt.instances.iter().any(|i| i.kind() == Some(Kind::Rect) && i.clip == [0.0, inset, 300.0, inset + 48.0]));
    }
}
