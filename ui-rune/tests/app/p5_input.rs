//! Input as the GPUI app takes it, offline on the synthetic fixtures: a
//! text field's Paste dimmed while the clipboard holds nothing.

use rune::{ClipboardContent, Key, Mods, Runtime};
use teams_rune::testing::{self, DESIGN_REVIEW, find_label, settle};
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
