//! The shell's motion in rune-kit's look (kit-plan §6.2, decision 5): what
//! the hand does at speed is instant, so a view the nav rows, the bell or
//! a shortcut switch to is presented whole on the next frame, nothing of
//! the one before left fading; the sidebar folds on the kit's disclosure
//! spring (`m3_shell`), and the notice rises (`p1_ui`).

use rune::{Key, Mods, Runtime};
use teams_model::AppView;
use teams_rune::Teams;
use teams_rune::testing::{self, element, fixtures, press, settle, tap};

const CTRL: Mods = Mods { shift: false, cmd: true, alt: false, ctrl: true, logo: false };

/// The view keyed `key` is drawn whole, and nothing is on its way out.
fn presented_whole(rt: &Runtime<Teams>, key: &str) -> bool {
    let e = element(rt, key);
    (e.opacity - 1.0).abs() < 0.01 && !e.inert && rt.elements().iter().all(|e| !e.exiting)
}

#[test]
fn a_view_switched_to_is_there_whole_on_the_next_frame() {
    let mut rt = testing::runtime(fixtures());
    settle(&mut rt);
    for (key, view, shown) in [("act-calendar", AppView::Calendar, "calendar"), ("open-activity", AppView::Activity, "activity"), ("act-calendar", AppView::Calendar, "calendar")] {
        tap(&mut rt, key);
        assert!(rt.state.ui.shell.view == view, "{key} shows its view");
        assert!(presented_whole(&rt, shown), "{key}: {shown} whole at once");
        settle(&mut rt);
    }
    // A shortcut back to the chat: its view is there at once too.
    press(&mut rt, Key::Command('2'), CTRL);
    assert!(rt.state.ui.shell.view == AppView::Chat);
    assert!(presented_whole(&rt, "chat-view"), "the chat at once");
}
