//! Quitting lets every video surface go first, its pumps stopped, so the
//! GPU has nothing of the app's video in flight as the process ends.

use rune::Runtime;
use teams_rune::Teams;
use teams_rune::testing::{self, calls, settle};

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

#[test]
fn quitting_lets_every_video_surface_go_and_stops_what_fed_them() {
    let (mut s, call) = calls::call_of(3);
    calls::synthetic_video(&mut s, &call, (320, 180));
    let mut rt = shown(s);
    assert_eq!(rt.surfaces.len(), 3, "the tiles draw video");
    let held = rt.state.video_surfaces();
    assert!(held.len() >= 3, "{} surfaces held", held.len());
    // rune's `App::on_quit`, as the app starts to quit.
    rt.update(teams_rune::quit::on_quit);
    assert!(rt.state.video_surfaces().is_empty(), "none held after");
    assert!(rt.state.m.read().call.call.as_ref().is_some_and(|c| c.video.is_none()), "the call's pump stopped, the call still up");
    rt.frame(1.0 / 60.0);
    settle(&mut rt);
    assert!(rt.surfaces.is_empty(), "no surface left in the tree");
    // Nothing was drawn on a GPU here: the wait is over at once.
    assert!(teams_rune::quit::settle());
}
