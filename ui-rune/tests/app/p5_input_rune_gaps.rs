//! Rune now starts an opted-in secondary drag on button-down. A context
//! menu using `on_secondary_press` still waits for the release.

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
            .on_press(|_: &mut Teams, tx: &mut rune::Tx| heard(format!("press {:?}", tx.button())))
            .on_secondary_press(|_: &mut Teams, _, _| heard("secondary press"))
            .on_hover_change(|_: &mut Teams, inside, _| heard(format!("hover {inside}")))
            .on_pointer_move_any(|_, _| heard("move")),
    )
}

#[test]
fn a_right_press_starts_a_drag_before_dispatching_the_context_menu() {
    let mut rt = testing::runtime_of(testing::fixtures(), view);
    rt.pointer_move(100.0, 100.0);
    rt.frame(1.0 / 60.0);
    take();
    rt.secondary_down(100.0, 100.0);
    rt.frame(1.0 / 60.0);
    assert_eq!(take(), ["drag Down"]);
    rt.secondary_up(100.0, 100.0);
    rt.frame(1.0 / 60.0);
    assert!(take().iter().any(|event| event == "secondary press"));
    rt.button_down(100.0, 100.0, PointerButton::Middle);
    rt.frame(1.0 / 60.0);
    assert_eq!(take(), ["drag Down"], "a middle press goes down at once");
    rt.button_up(100.0, 100.0, PointerButton::Middle);
    rt.frame(1.0 / 60.0);
    assert!(take().iter().any(|h| h == "press Middle"));
}
