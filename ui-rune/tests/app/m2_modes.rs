//! Which copy the window is, as its status line says: an observer (and
//! why it isn't live when it was asked to be); the live copy has none. The
//! decision itself is unit-tested in `mode.rs` over injected inputs; no
//! test here runs online.

use rune::Runtime;
use teams_rune::testing::{self, element, fixtures, settle};
use teams_rune::{Link, Status, Teams};

fn status_text(rt: &Runtime<Teams>) -> String {
    element(rt, "status-text").text.unwrap_or_default()
}

#[test]
fn the_status_line_says_which_copy_this_is_and_why_it_isnt_live() {
    let mut rt = testing::runtime(fixtures());
    assert!(rt.find("status").is_none(), "offline there is no line");

    let refused = "teams-client is running (process 7, /x/teams-client)".to_owned();
    rt.update(move |s, _| s.m.write().status = Status::Observer(Link { live_refused: Some(refused), ..Link::default() }));
    settle(&mut rt);
    assert_eq!(status_text(&rt), "Observer, read-only · connecting · not live: teams-client is running (process 7, /x/teams-client)");

    rt.update(|s, _| s.m.write().status = Status::Observer(Link::default()));
    settle(&mut rt);
    assert_eq!(status_text(&rt), "Observer, read-only · connecting", "not asked for live, nothing about it");

    // The live copy is the GPUI app's own window, which has no bar.
    rt.update(|s, _| {
        s.m.write().status = Status::Live(Link::default());
        s.m.write().status.pushes_on();
    });
    settle(&mut rt);
    assert!(rt.find("status").is_none(), "no bar in the live copy");
}
