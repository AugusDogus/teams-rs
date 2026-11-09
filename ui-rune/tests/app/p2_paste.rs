//! A picture pasted from the clipboard keeps its own format and is named
//! for it, as the GPUI app stages it (`clipboard_image`).

use rune::Runtime;
use teams_rune::testing::{self, DESIGN_REVIEW, fixture_me, fixtures, settle};
use teams_rune::{Pane, Teams};

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

fn composing() -> Runtime<Teams> {
    let mut s = fixtures();
    s.svc.offline_mode = teams_core::api::Mode::Live;
    s.m.write().me = fixture_me();
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s.focus_composer(Pane::Main);
    shown(s)
}

#[test]
fn a_pasted_picture_keeps_its_own_format_and_its_formats_name() {
    let mut rt = composing();
    let gif = teams_rune::fixture_art::animated_gif("fx-paste", 24, 16, 3, 60);
    let pasted = gif.clone();
    rt.update(move |s, _| {
        s.on_paste_probe(Pane::Main, Ok(Some((pasted, "gif"))));
    });
    settle(&mut rt);
    let c = rt.state.composer(Pane::Main);
    assert_eq!(c.staged.images.len(), 1);
    assert_eq!(&*c.staged.images[0].bytes, gif.as_slice(), "its own bytes, still a GIF");
    assert_eq!(c.staged.images[0].name.own, "image.gif", "named for its format, as the GPUI app names it");
    assert_eq!(c.edit.text, "[image 1]", "its token at the caret");
    // Nothing of ours on the clipboard: nothing staged.
    rt.update(|s, _| {
        s.on_paste_probe(Pane::Main, Ok(None));
    });
    assert_eq!(rt.state.composer(Pane::Main).staged.images.len(), 1);
}
