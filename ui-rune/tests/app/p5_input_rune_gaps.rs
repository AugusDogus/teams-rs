//! Where rune 07c369b keeps a right-click menu from opening as the button
//! goes down, as the GPUI app's do (`messages.rs`, `sidebar.rs`,
//! `calendar.rs`, `media.rs`: `on_mouse_down(MouseButton::Right)`), and the
//! ways round it tried here, each failing. They assert what rune does now,
//! so a bump that changes it fails here and the gap may be closed
//! (`docs/app.md`, Rune gaps).
//!
//! - `on_secondary_press` is queued on the release, and only when it ends
//!   on the element the press began on (`runtime/input/secondary.rs`
//!   38-56); the press itself only notes its target (27-36).
//! - The secondary button never reaches `on_press` or `on_drag`, whatever
//!   `El::pointer_buttons` asks: `button_down` hands it to `secondary_down`
//!   first (`runtime/input/gesture.rs` 172-176), and its bit is none
//!   (`input/canvas_input.rs` `PointerButton::bit`).
//! - Nothing else hears it go down: the window passes it straight to
//!   `secondary_down` (`window/events.rs` 516-520), which moves no hover
//!   and runs no handler, and `Runtime::pressing` is the primary capture
//!   alone (`runtime/input/pointer.rs` 351), so a frame hook can't see it.

use std::cell::RefCell;

use rune::{Drag, El, PointerButton, el};
use teams_rune::Teams;
use teams_rune::testing;

thread_local! {
    static HEARD: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn heard(what: impl Into<String>) {
    HEARD.with(|h| h.borrow_mut().push(what.into()));
}

fn take() -> Vec<String> {
    HEARD.with(|h| std::mem::take(&mut *h.borrow_mut()))
}

/// One element taking every way a press could reach it.
fn view(_: &Teams, _: &mut rune::Cx<Teams>) -> El {
    rune::col().size(1100.0, 760.0).child(
        el().key("target")
            .size(400.0, 200.0)
            .pointer_buttons([PointerButton::Secondary, PointerButton::Middle])
            .on_drag(|_: &mut Teams, d: &mut Drag, _| heard(format!("drag {:?}", d.phase)))
            .on_press_tx(|_: &mut Teams, tx| heard(format!("press {:?}", tx.button())))
            .on_secondary_press(|_: &mut Teams, _, _| heard("secondary press"))
            .on_hover_change(|_: &mut Teams, inside, _| heard(format!("hover {inside}")))
            .on_pointer_move_any(|_, _| heard("move")),
    )
}

#[test]
fn a_right_press_reaches_no_handler_until_its_release() {
    let mut rt = testing::runtime_of(testing::fixtures(), view);
    rt.pointer_move(100.0, 100.0);
    rt.frame(1.0 / 60.0);
    take();
    rt.secondary_down(100.0, 100.0);
    rt.frame(1.0 / 60.0);
    assert!(take().is_empty(), "nothing hears the button go down");
    assert!(!rt.pressing(), "and a frame hook can't see it held");
    rt.button_down(100.0, 100.0, PointerButton::Secondary);
    rt.frame(1.0 / 60.0);
    assert!(take().is_empty(), "nor through `pointer_buttons`");
    rt.secondary_up(100.0, 100.0);
    rt.frame(1.0 / 60.0);
    assert_eq!(take(), ["secondary press"], "the release alone");
    // The middle button, by contrast, is the element's from the press.
    rt.button_down(100.0, 100.0, PointerButton::Middle);
    rt.frame(1.0 / 60.0);
    assert_eq!(take(), ["drag Down"], "a middle press goes down at once");
    rt.button_up(100.0, 100.0, PointerButton::Middle);
    rt.frame(1.0 / 60.0);
    assert!(take().iter().any(|h| h == "press Middle"));
}
