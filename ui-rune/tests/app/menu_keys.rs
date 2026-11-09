//! The menus that are rune_kit's Menu (a text field's, a link's, a
//! picture's) from the keyboard, over the invented fixtures, offline. Each
//! is a `menu` focus group of focusable items, as gpui-component's menus
//! are in the GPUI app: the keyboard goes into one as it opens (its
//! checked item, else its first), Up and Down walk it, wrapping, Enter or
//! Space chooses, Escape closes it with the keyboard back where it was.
//! Items are reached by their role and label (a kit item's key is its
//! place, G1).

use rune::{ElementInfo, Key, Mods, Runtime};
use teams_rune::testing::{self, DESIGN_REVIEW, element, find_label, fixture_me, fixtures, settle, showcase};
use teams_rune::menus::field::Field;
use teams_rune::{Layer, Pane, Teams};

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

/// The fixtures signed in, the design review open, its people named.
fn chat() -> Teams {
    let mut s = fixtures();
    s.m.write().me = fixture_me();
    for (id, name) in [("fx-lena", "Lena Hoffmann"), ("fx-sam", "Sam Adeyemi"), ("fx-mira", "Mira Okafor")] {
        s.m.write().sidebar.names.insert(id.to_owned(), name.to_owned());
    }
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s
}

fn key(rt: &mut Runtime<Teams>, k: Key) {
    testing::press(rt, k, Mods::default());
    settle(rt);
}

fn space(rt: &mut Runtime<Teams>) {
    key(rt, Key::Text(" ".into()));
}

/// What has the keyboard.
fn focused(rt: &Runtime<Teams>) -> Option<ElementInfo> {
    rt.elements().into_iter().find(|e| e.focused && !e.exiting)
}

fn focused_label(rt: &Runtime<Teams>) -> Option<String> {
    focused(rt).and_then(|e| e.label)
}

/// The label of the row the keyboard is on, shown lit (its highlight
/// drawn), if it is.
fn lit(rt: &Runtime<Teams>) -> Option<String> {
    focused(rt).filter(|e| e.hover >= 1.0).and_then(|e| e.label)
}

fn secondary(rt: &mut Runtime<Teams>, x: f32, y: f32) {
    rt.pointer_move(x, y);
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    settle(rt);
}

fn press_off(rt: &mut Runtime<Teams>) {
    rt.pointer_move(4.0, 750.0);
    rt.pointer_down(4.0, 750.0);
    rt.pointer_up(4.0, 750.0);
    settle(rt);
}

#[test]
fn a_fields_menu_opened_by_shift_f10_is_used_from_the_keyboard_end_to_end() {
    let mut rt = shown(chat());
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    rt.update(|s, _| {
        s.focus_composer(Pane::Main);
        s.composer_mut(Pane::Main).edit.replace_text("hello world");
    });
    settle(&mut rt);
    let shift = Mods { shift: true, ..Mods::default() };
    testing::press(&mut rt, Key::Function(10), shift);
    settle(&mut rt);
    assert_eq!(rt.state.ui.menus.field_menu.map(|m| m.field), Some(Field::Composer(Pane::Main)));
    assert_eq!(element(&rt, "field-menu").role, "menu", "the kit's surface");
    // Nothing selected: Cut and Copy are the kit's disabled items, out of
    // the keyboard's reach; it starts on Paste, unlit until it moves.
    for label in ["Cut", "Copy"] {
        assert!(find_label(&rt, "menuitem", label).is_some_and(|e| !e.focusable), "{label} disabled");
    }
    assert_eq!(focused_label(&rt).as_deref(), Some("Paste"), "the keyboard in the menu");
    assert!(!rt.state.composer(Pane::Main).edit.focused);
    assert_eq!(lit(&rt), None, "nothing lit before a key moves");
    key(&mut rt, Key::Down);
    assert_eq!(lit(&rt).as_deref(), Some("Paste"), "Down shows where it is");
    key(&mut rt, Key::Down);
    assert_eq!(lit(&rt).as_deref(), Some("Select All"));
    key(&mut rt, Key::Down);
    assert_eq!(lit(&rt).as_deref(), Some("Paste"), "wrapping");
    key(&mut rt, Key::Up);
    assert_eq!(lit(&rt).as_deref(), Some("Select All"));
    key(&mut rt, Key::Enter);
    assert!(rt.state.ui.menus.field_menu.is_none(), "chosen, it closes");
    assert!(rt.state.composer(Pane::Main).edit.focused, "the composer has the keyboard back");
    assert_eq!(rt.state.composer(Pane::Main).edit.selected(), "hello world");

    // With the text selected, Cut is first; Space chooses as Enter does.
    // (The keyboard having moved, the row it is on shows lit at once.)
    testing::press(&mut rt, Key::Function(10), shift);
    settle(&mut rt);
    assert_eq!(lit(&rt).as_deref(), Some("Cut"));
    key(&mut rt, Key::Down);
    assert_eq!(lit(&rt).as_deref(), Some("Copy"));
    space(&mut rt);
    assert!(rt.state.ui.menus.field_menu.is_none());
    assert_eq!(clipboard.text().as_deref().map(String::as_str), Some("hello world"));
    assert!(rt.state.composer(Pane::Main).edit.focused);

    // Escape closes it, the composer keeping the keyboard; so does a press
    // of either button off it.
    testing::press(&mut rt, Key::ContextMenu, Mods::default());
    settle(&mut rt);
    assert!(rt.state.ui.menus.field_menu.is_some(), "the Menu key");
    key(&mut rt, Key::Escape);
    assert!(rt.state.ui.menus.field_menu.is_none() && rt.state.composer(Pane::Main).edit.focused, "Escape, the keyboard back");
    testing::press(&mut rt, Key::ContextMenu, Mods::default());
    settle(&mut rt);
    secondary(&mut rt, 4.0, 750.0);
    assert!(rt.state.ui.menus.field_menu.is_none(), "a secondary press off it");
}

#[test]
fn a_links_menu_is_the_kits_and_takes_the_keyboard() {
    let mut rt = shown(showcase());
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    let url = "https://example.com/build/42";
    rt.update(move |s, _| s.open_link_menu(url, (300.0, 300.0)));
    settle(&mut rt);
    assert_eq!(element(&rt, "link-menu").role, "menu");
    let menu = element(&rt, "link-menu").rect;
    assert!((menu[0] - 300.0).abs() < 0.5 && (menu[1] - 300.0).abs() < 0.5, "at the press: {menu:?}");
    assert_eq!(focused_label(&rt).as_deref(), Some("Open link"));
    key(&mut rt, Key::Up);
    assert_eq!(lit(&rt).as_deref(), Some("Copy link"), "Up from nothing lit is the last");
    key(&mut rt, Key::Enter);
    assert!(rt.state.ui.layers.link_menu.is_none());
    assert_eq!(clipboard.text().as_deref().map(String::as_str), Some(url));

    rt.update(move |s, _| s.open_link_menu(url, (300.0, 300.0)));
    settle(&mut rt);
    let _ = rt.take_url_requests();
    assert_eq!(lit(&rt).as_deref(), Some("Open link"), "lit at once, the keyboard having moved");
    key(&mut rt, Key::Enter);
    assert_eq!(rt.take_url_requests(), vec![url.to_owned()], "Open link from the keyboard");

    rt.update(move |s, _| s.open_link_menu(url, (300.0, 300.0)));
    settle(&mut rt);
    key(&mut rt, Key::Escape);
    assert!(rt.state.ui.layers.link_menu.is_none(), "Escape");
    rt.update(move |s, _| s.open_link_menu(url, (300.0, 300.0)));
    settle(&mut rt);
    press_off(&mut rt);
    assert!(rt.state.ui.layers.link_menu.is_none(), "a press off it");
}

#[test]
fn a_pictures_menu_copies_from_the_keyboard() {
    let mut rt = shown(testing::lightbox());
    let r = element(&rt, "lightbox-img").rect;
    secondary(&mut rt, r[0] + r[2] / 2.0, r[1] + r[3] / 2.0);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::ImageMenu));
    assert_eq!(element(&rt, "image-menu").role, "menu");
    assert_eq!(focused_label(&rt).as_deref(), Some("Copy image"));
    key(&mut rt, Key::Down);
    key(&mut rt, Key::Enter);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::Lightbox), "chosen, the menu closes over the lightbox");
    assert!(rt.state.notice_text().is_some_and(|t| t.contains("offline")), "offline with nothing cached, it says why");
}
