//! More of the P1 parity gaps, over the synthetic fixtures: the live
//! copy's window without a status bar and its failed refreshes in the
//! notice, the notice over a call, the profile card's hover intent (the
//! instant window and the swap), the 1:1 header's tooltip, places kept
//! through other views and the settings, entrances (the lightbox, the
//! card, the call's menus) and backdrops closing on the press, and a text
//! field's menu. An online window here is given a runtime that is never
//! driven, so nothing goes out; the answers are fed in by hand.

use rune::{Key, Mods, Runtime};
use teams_model::AppView;
use teams_rune::testing::{self, DESIGN_REVIEW, element, fixture_me, fixtures, press, settle, tap, tap_label};
use teams_rune::menus::field::Field;
use teams_rune::{Pane, Role, Teams};

const MIRA: &str = "19:fx-me_fx-mira@unq.gbl.spaces";

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

fn signed_in() -> Teams {
    let mut s = fixtures();
    s.m.write().me = fixture_me();
    s
}

fn chat(id: &str) -> Teams {
    let mut s = signed_in();
    s.open(Pane::Main, id, None);
    s
}

fn wait(rt: &mut Runtime<Teams>, secs: f64) {
    let steps = (secs * 60.0).ceil() as usize;
    for _ in 0..steps {
        rt.frame(1.0 / 60.0);
    }
}

#[test]
fn the_live_copy_has_no_status_bar_and_says_a_failed_refresh_in_the_notice() {
    let (s, _net) = testing::online_as(chat(DESIGN_REVIEW), Role::Live);
    let mut rt = shown(s);
    assert!(rt.find("status").is_none(), "the GPUI app's window has no status bar");
    rt.update_if(|s, _| s.on_updates(false, Err(anyhow::anyhow!("updates request failed"))));
    settle(&mut rt);
    assert_eq!(rt.state.notice_text(), Some("Failed to load chats: updates request failed"), "a silent poll's too");
    assert!(rt.find("status").is_none());

    // An observer keeps its bar, which says it; no notice.
    let (s, _net) = testing::online_as(chat(DESIGN_REVIEW), Role::Observer { live_refused: None });
    let mut rt = shown(s);
    rt.update_if(|s, _| s.on_updates(false, Err(anyhow::anyhow!("updates request failed"))));
    settle(&mut rt);
    assert_eq!(rt.state.notice_text(), None);
    let line = element(&rt, "status-text").text.unwrap_or_default();
    assert!(line.starts_with("Observer, read-only · offline: updates request failed at "), "{line}");
}

#[test]
fn the_notice_shows_over_a_call_above_its_controls_and_over_the_pre_join_screen() {
    let (s, _call) = testing::calls::call_of(2);
    let mut rt = shown(s);
    rt.update(|s, _| s.notify("Saved /fx/Downloads/plan.txt"));
    settle(&mut rt);
    let notice = element(&rt, "notice");
    let surface = element(&rt, "call-surface").rect;
    let drawn = |key: &str| rt.elements().iter().position(|e| e.key.as_deref() == Some(key)).unwrap_or_else(|| panic!("no {key}"));
    assert!(drawn("notice") > drawn("call-surface"), "drawn over the call");
    assert!(!notice.inert, "it takes the pointer: its close works");
    let foot = surface[1] + surface[3] - teams_rune::call::view::BAR_H;
    assert!(notice.rect[1] + notice.rect[3] <= foot, "above the control bar: {:?} {surface:?}", notice.rect);
    let (x, y) = rt.find("notice-close").unwrap_or_else(|| panic!("its close"));
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert_eq!(rt.state.notice_text(), None, "closed from over the call");

    let (s, _dialer) = testing::calls::prejoin();
    let mut rt = shown(s);
    rt.update(|s, _| s.notify("Saved /fx/Downloads/plan.txt"));
    settle(&mut rt);
    assert!(!element(&rt, "notice").inert);
    let card = element(&rt, "prejoin-card").rect;
    let notice = element(&rt, "notice").rect;
    assert!(notice[1] >= card[1] + card[3], "under the pre-join card, at the window's foot: {notice:?} {card:?}");
}

#[test]
fn a_card_opens_at_once_just_after_another_closed_and_follows_the_pointer_between_avatars() {
    let mut rt = shown(chat(DESIGN_REVIEW));
    let (mira, tomas) = ("person-anchor-fx-mira", "person-anchor-fx-tomas");
    let at = |rt: &Runtime<Teams>, key: &str| rt.find(key).unwrap_or_else(|| panic!("no {key}"));
    let open = |rt: &Runtime<Teams>| rt.state.ui.layers.profile_card.as_ref().map(|c| c.user_id.clone());

    let (x, y) = at(&rt, mira);
    rt.pointer_move(x, y);
    wait(&mut rt, 0.3);
    assert_eq!(open(&rt), None, "a brush opens nothing");
    wait(&mut rt, 0.3);
    assert_eq!(open(&rt).as_deref(), Some("fx-mira"), "after 550 ms");
    assert_eq!(rt.state.ui.layers.profile_card.as_ref().map(|c| c.anchor.as_str()), Some(mira));

    // Straight onto Oliver's avatar: his card in hers' place, at once.
    let (x, y) = at(&rt, tomas);
    rt.pointer_move(x, y);
    rt.frame(1.0 / 60.0);
    assert_eq!(open(&rt).as_deref(), Some("fx-tomas"), "swapped at once");

    // Off both: it goes after the grace; back on Sloane's within 400 ms of
    // that, hers opens with no wait.
    rt.pointer_move(5.0, 700.0);
    wait(&mut rt, 0.2);
    assert_eq!(open(&rt).as_deref(), Some("fx-tomas"), "within the grace");
    wait(&mut rt, 0.1);
    assert_eq!(open(&rt), None, "gone");
    let (x, y) = at(&rt, mira);
    rt.pointer_move(x, y);
    rt.frame(1.0 / 60.0);
    assert_eq!(open(&rt).as_deref(), Some("fx-mira"), "in the instant window");

    // Past the window the wait is back.
    rt.pointer_move(5.0, 700.0);
    wait(&mut rt, 0.8);
    assert_eq!(open(&rt), None);
    let (x, y) = at(&rt, tomas);
    rt.pointer_move(x, y);
    wait(&mut rt, 0.3);
    assert_eq!(open(&rt), None, "the wait again");
    wait(&mut rt, 0.3);
    assert_eq!(open(&rt).as_deref(), Some("fx-tomas"));
}

#[test]
fn a_window_at_rest_is_woken_to_open_and_close_a_card() {
    // The pointer comes onto an avatar from inside its row, so nothing
    // moves: the window still wakes when the wait is over, and again when
    // the grace is.
    let mut rt = shown(chat(DESIGN_REVIEW));
    let open = |rt: &Runtime<Teams>| rt.state.ui.layers.profile_card.as_ref().map(|c| c.user_id.clone());
    let (x, y) = rt.find("person-anchor-fx-mira").unwrap_or_else(|| panic!("Sloane's row's avatar"));
    rt.pointer_move(x + 120.0, y);
    settle(&mut rt);
    rt.pointer_move(x, y);
    rt.frame(1.0 / 60.0);
    testing::at_rest(&mut rt, 1.0);
    assert_eq!(open(&rt).as_deref(), Some("fx-mira"), "opened once the pointer rested");
    settle(&mut rt);
    rt.pointer_move(5.0, y);
    rt.frame(1.0 / 60.0);
    testing::at_rest(&mut rt, 1.0);
    assert_eq!(open(&rt), None, "closed once the grace was over");
}

#[test]
fn a_one_to_one_headers_add_people_says_what_it_does() {
    let rt = shown(chat(MIRA));
    assert_eq!(element(&rt, "dm-add-people-btn").help.as_deref(), Some("Add people"));
}

/// Scroll the open chat's transcript a few screens up into its history;
/// where its rows then sit.
fn scrolled_up(rt: &mut Runtime<Teams>) -> f32 {
    let (x, y) = rt.find("transcript").unwrap_or_else(|| panic!("no transcript"));
    for _ in 0..6 {
        rt.wheel(x, y, 200.0);
        rt.frame(1.0 / 60.0);
    }
    settle(rt);
    let rows = element(rt, "messages").rect;
    let viewport = element(rt, "transcript").rect;
    assert!(rows[1] + rows[3] > viewport[1] + viewport[3] + 100.0, "scrolled up into the history");
    rows[1]
}

#[test]
fn the_sidebar_stays_mounted_and_keeps_its_place_under_the_settings() {
    // Settings is drawn over the window, the sidebar's pane laid out under
    // it, inert: rune forgets a scroll position whose element leaves the
    // tree, so the list is where the reader left it on the way back.
    let mut rt = shown(testing::sidebar_of(60));
    let (x, y) = rt.find("sidebar").unwrap_or_else(|| panic!("no sidebar list"));
    for _ in 0..4 {
        rt.wheel(x, y, -200.0);
        rt.frame(1.0 / 60.0);
    }
    settle(&mut rt);
    let before = element(&rt, "sidebar-rows").rect[1];
    assert!(before < element(&rt, "sidebar").rect[1] - 300.0, "scrolled down the list: {before}");
    rt.update(|s, _| s.open_settings());
    settle(&mut rt);
    let (filter, rows) = (element(&rt, "sidebar-filter"), element(&rt, "sidebar-rows"));
    assert!(filter.inert && rows.inert, "the list under the page, mounted and out of reach");
    assert_eq!(rows.rect[1], before, "and where it was");
    rt.update(|s, _| s.close_settings());
    settle(&mut rt);
    assert!(!element(&rt, "sidebar-rows").inert);
    assert_eq!(element(&rt, "sidebar-rows").rect[1], before, "the list's place kept through the settings");
}

#[test]
fn the_transcript_keeps_its_place_through_the_other_views_and_the_settings() {
    let mut rt = shown(signed_in());
    tap(&mut rt, &format!("c-{MIRA}"));
    settle(&mut rt);
    let before = scrolled_up(&mut rt);
    for (name, view) in [("Calendar", AppView::Calendar), ("Activity", AppView::Activity), ("Recordings", AppView::Recordings)] {
        rt.update(move |s, _| s.show_view(view));
        settle(&mut rt);
        let hidden = element(&rt, "transcript");
        assert!(hidden.inert, "{name}: laid out under it, out of reach");
        rt.update(|s, _| s.show_view(AppView::Chat));
        settle(&mut rt);
        assert_eq!(element(&rt, "messages").rect[1], before, "{name}: the reading position kept");
    }
    rt.update(|s, _| s.open_settings());
    settle(&mut rt);
    assert!(element(&rt, "sidebar-filter").inert && element(&rt, "transcript").inert, "the window under the page, out of reach");
    assert!(!element(&rt, "settings-search").inert);
    rt.update(|s, _| s.close_settings());
    settle(&mut rt);
    assert_eq!(element(&rt, "messages").rect[1], before, "the reading position kept through the settings");

    // The calendar's grid keeps its hour through the settings too.
    rt.update(|s, _| s.show_view(AppView::Calendar));
    settle(&mut rt);
    let (x, y) = rt.find("cal-body").unwrap_or_else(|| panic!("the grid"));
    for _ in 0..4 {
        rt.wheel(x, y, -200.0);
        rt.frame(1.0 / 60.0);
    }
    settle(&mut rt);
    let grid = element(&rt, "cal-grid").rect[1];
    rt.update(|s, _| s.open_settings());
    settle(&mut rt);
    rt.update(|s, _| s.close_settings());
    settle(&mut rt);
    assert_eq!(element(&rt, "cal-grid").rect[1], grid);
}

#[test]
fn a_popovers_backdrop_closes_it_on_the_press_itself() {
    let mut rt = shown(chat(DESIGN_REVIEW));
    let (x, y) = rt.find(&format!("c-{MIRA}")).unwrap_or_default();
    rt.pointer_move(x, y);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    settle(&mut rt);
    assert!(rt.state.ui.layers.sidebar_menu.is_some());
    rt.pointer_move(900.0, 600.0);
    rt.pointer_down(900.0, 600.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.state.ui.layers.sidebar_menu.is_none() && rt.find("sidebar-menu").is_none(), "closed before the release");
    rt.pointer_up(900.0, 600.0);
    rt.frame(1.0 / 60.0);
}

#[test]
fn the_lightbox_the_card_and_the_calls_menus_arrive_as_the_gpui_apps_do() {
    // The lightbox: the dark and the picture fade in where they rest, as
    // the kit's dialogs arrive (decision 5 retired the GPUI app's rise).
    let mut rt = shown(testing::pictures());
    rt.update(|_, tx| tx.scroll_into_view("m-1761664800000"));
    settle(&mut rt);
    let row = element(&rt, "m-1761664800000").path;
    let picture = rt.elements().into_iter().find(|e| e.path.starts_with(&row) && e.key.as_deref() == Some("pic0")).expect("picture");
    tap(&mut rt, &picture.path);
    let (backdrop, picture) = (element(&rt, "lightbox"), element(&rt, "lightbox-img"));
    assert!(backdrop.opacity < 1.0, "it fades in");
    assert!(picture.rect == picture.target, "where it rests, no rise: {:?} {:?}", picture.rect, picture.target);
    settle(&mut rt);
    let backdrop = element(&rt, "lightbox").rect;
    assert!(backdrop[1] <= 0.0 && backdrop[1] + backdrop[3] >= 759.0, "the whole window dark: {backdrop:?}");
    // Escape reaches the lightbox's modal, whose dismissal rune runs
    // with no commit of ours to make instant: the exit itself is.
    press(&mut rt, Key::Escape, Mods::default());
    assert!(rt.find("lightbox").is_none(), "it goes at once");
    rt.frame(1.0 / 60.0);
    assert!(rt.elements().iter().all(|e| !e.exiting), "nothing left fading by the next frame");

    // A person's card arrives as rune-kit's raised overlays do: fading in
    // from 0.96 of its size, held at the corner by its anchor.
    let mut rt = shown(chat(DESIGN_REVIEW));
    let (x, y) = rt.find("person-anchor-fx-mira").expect("avatar");
    rt.pointer_move(x, y);
    for _ in 0..40 {
        rt.frame(1.0 / 60.0);
        if rt.find("profile-card").is_some() {
            break;
        }
    }
    let card = element(&rt, "profile-card");
    let (r, at) = (card.rect, card.target);
    assert!(card.moving && card.opacity < 1.0, "it fades in, growing: {} {}", card.moving, card.opacity);
    assert!(r[2] < at[2] - 0.1 && (r[0] - at[0]).abs() < 0.5 && (r[1] - at[1]).abs() < 0.5, "from its anchor's corner: {r:?} {at:?}");

    // A call's menu comes up from its pill.
    let (s, _call) = testing::calls::call_of(2);
    let mut rt = shown(s);
    tap(&mut rt, "call-react");
    let menu = element(&rt, "call-reactions");
    assert!(menu.moving && menu.rect[1] > menu.target[1] + 0.1, "from below: {:?} {:?}", menu.rect, menu.target);
}

/// A right-click in the middle of the element keyed `key`, and the frame
/// after it.
fn right_click(rt: &mut Runtime<Teams>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element keyed {key}"));
    rt.pointer_move(x, y);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    settle(rt);
}

#[test]
fn a_text_fields_menu_cuts_copies_pastes_and_selects_all() {
    let mut rt = testing::runtime(chat(DESIGN_REVIEW));
    settle(&mut rt);
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    rt.update(|s, _| {
        let edit = &mut s.composer_mut(Pane::Main).edit;
        edit.replace_text("hello world");
        edit.set_selection(6, 11);
    });
    settle(&mut rt);
    right_click(&mut rt, "composer-input");
    assert!(rt.find("field-menu").is_some(), "at the pointer");
    let labels: Vec<String> = rt.elements().into_iter().filter(|e| e.path.contains("field-menu")).filter_map(|e| e.text).collect();
    assert_eq!(labels[..4], ["Cut", "Copy", "Paste", "Select All"], "gpui-component's menu, a separator before Select All");
    // And ours under it, in a message's box: Quote, with its keys.
    assert_eq!(labels[4..], ["Quote", super::shortcut("Ctrl+Shift+9", "⇧⌘9")], "{labels:?}");
    tap_label(&mut rt, "menuitem", "Copy");
    assert!(rt.find("field-menu").is_none(), "closed at once");
    // The row's key reaches the field once the menu has gone.
    settle(&mut rt);
    assert_eq!(clipboard.text().as_deref().map(String::as_str), Some("world"));

    right_click(&mut rt, "composer-input");
    tap_label(&mut rt, "menuitem", "Cut");
    settle(&mut rt);
    assert_eq!(rt.state.composer(Pane::Main).edit.text, "hello ");
    assert_eq!(clipboard.text().as_deref().map(String::as_str), Some("world"));

    // With nothing selected, Cut and Copy do nothing.
    right_click(&mut rt, "composer-input");
    tap_label(&mut rt, "menuitem", "Copy");
    assert!(rt.find("field-menu").is_some(), "a dim row keeps the menu");
    press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);
    assert!(rt.find("field-menu").is_none(), "Escape closes it");

    right_click(&mut rt, "composer-input");
    tap_label(&mut rt, "menuitem", "Select All");
    settle(&mut rt);
    assert_eq!(rt.state.composer(Pane::Main).edit.selected(), "hello ");

    // Paste into the sidebar's filter, which filters as typing would.
    clipboard.set_text("Sloane");
    let rows = testing::keys(&rt, "c-").len();
    right_click(&mut rt, "sidebar-filter");
    tap_label(&mut rt, "menuitem", "Paste");
    settle(&mut rt);
    assert_eq!(rt.state.ui.shell.filter.text, "Sloane");
    assert!(rt.find(&format!("c-{MIRA}")).is_some() && testing::keys(&rt, "c-").len() < rows, "the list filtered");
}

/// A choice from a field's menu is that field's own key (Ctrl+V, Ctrl+A,
/// sent to it as rune's `Tx::send_key` sends a key), so the field has the
/// keyboard after it, as after typing the key: the filter, its menu
/// opened while the composer had the keyboard, takes what is typed next,
/// and a paste drops the clipboard's line breaks as typing one into it
/// would.
#[test]
fn a_field_menus_choice_leaves_the_keyboard_in_its_field() {
    let mut rt = testing::runtime(chat(DESIGN_REVIEW));
    settle(&mut rt);
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    rt.update(|s, _| s.focus_composer(Pane::Main));
    settle(&mut rt);
    assert!(rt.state.composer(Pane::Main).edit.focused, "the composer has the keyboard");
    clipboard.set_text("Sloa\n");
    right_click(&mut rt, "sidebar-filter");
    tap_label(&mut rt, "menuitem", "Paste");
    settle(&mut rt);
    assert_eq!(rt.state.ui.shell.filter.text, "Sloa", "pasted as the field takes a paste");
    assert!(rt.state.ui.shell.filter.focused && !rt.state.composer(Pane::Main).edit.focused, "the filter has the keyboard");
    for c in ["n", "e"] {
        press(&mut rt, Key::Text(c.into()), Mods::default());
    }
    settle(&mut rt);
    assert_eq!(rt.state.ui.shell.filter.text, "Sloane", "typing goes on in it");
    assert!(rt.find(&format!("c-{MIRA}")).is_some());

    // Select All from the composer's menu, with the filter focused: the
    // composer has the keyboard, its text all selected.
    rt.update(|s, _| s.composer_mut(Pane::Main).edit.replace_text("hello"));
    settle(&mut rt);
    right_click(&mut rt, "composer-input");
    tap_label(&mut rt, "menuitem", "Select All");
    settle(&mut rt);
    assert!(rt.state.composer(Pane::Main).edit.focused && !rt.state.ui.shell.filter.focused, "the composer has the keyboard");
    assert_eq!(rt.state.composer(Pane::Main).edit.selected(), "hello");
}

/// Shift+F10 and the Menu key open the focused field's menu, as a
/// secondary press on it does (rune hands either key, when nothing takes
/// it first, to the focused element's `on_secondary_press`, at its lower
/// left): the composer's, the sidebar filter's and the search palette
/// field's. Escape closes it, the field keeping the keyboard. The chat
/// rows take no focus (they stay out of the Tab order), so no row's menu
/// opens from the keyboard.
#[test]
fn shift_f10_and_the_menu_key_open_the_focused_fields_menu() {
    const CTRL: Mods = super::PRIMARY;
    let shift = Mods { shift: true, ..Mods::default() };
    let menu = |rt: &Runtime<Teams>| rt.state.ui.menus.field_menu.map(|m| m.field);
    let mut rt = testing::runtime(chat(DESIGN_REVIEW));
    settle(&mut rt);
    rt.update(|s, _| s.focus_composer(Pane::Main));
    settle(&mut rt);
    press(&mut rt, Key::Function(10), shift);
    settle(&mut rt);
    assert_eq!(menu(&rt), Some(Field::Composer(Pane::Main)), "Shift+F10 in the composer");
    assert!(rt.find("field-menu").is_some(), "drawn");
    let input = element(&rt, "composer-input").rect;
    let at = rt.state.ui.menus.field_menu.map(|m| m.at).unwrap_or_default();
    assert!((at.0 - input[0]).abs() < 1.0 && (at.1 - (input[1] + input[3])).abs() < 1.0, "at the field's lower left: {at:?} {input:?}");
    press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);
    assert_eq!(menu(&rt), None, "Escape closes it");
    assert!(rt.state.composer(Pane::Main).edit.focused, "the composer keeps the keyboard");
    press(&mut rt, Key::ContextMenu, Mods::default());
    settle(&mut rt);
    assert_eq!(menu(&rt), Some(Field::Composer(Pane::Main)), "the Menu key in the composer");
    press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);

    press(&mut rt, Key::Command('e'), CTRL);
    settle(&mut rt);
    assert!(rt.state.ui.shell.filter.focused, "Ctrl+E: the filter has the keyboard");
    press(&mut rt, Key::ContextMenu, Mods::default());
    settle(&mut rt);
    assert_eq!(menu(&rt), Some(Field::Filter), "the Menu key in the filter");
    press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);
    assert_eq!(menu(&rt), None);
    press(&mut rt, Key::Function(10), shift);
    settle(&mut rt);
    assert_eq!(menu(&rt), Some(Field::Filter), "Shift+F10 in the filter");
    press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);
    assert!(rt.state.ui.shell.filter.focused, "the filter keeps the keyboard");

    press(&mut rt, Key::Command('k'), CTRL);
    settle(&mut rt);
    assert!(rt.state.ui.palette.field.focused, "Ctrl+K: the palette's field has the keyboard");
    press(&mut rt, Key::Function(10), shift);
    settle(&mut rt);
    assert_eq!(menu(&rt), Some(Field::Palette), "Shift+F10 in the palette");
    press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);
    assert_eq!(menu(&rt), None);
    assert!(rt.state.ui.palette.field.focused, "the palette's field keeps the keyboard, the palette open");
    press(&mut rt, Key::ContextMenu, Mods::default());
    settle(&mut rt);
    assert_eq!(menu(&rt), Some(Field::Palette), "the Menu key in the palette");
}
