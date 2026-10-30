//! The layer stack and Escape: one press closes the open layer nearest the
//! user (teams-model's order, the GPUI app's), whether rune hands Escape
//! to the lightbox's modal or to the window's keys, then the contexts that
//! aren't layers; with nothing open it closes nothing. Over the synthetic
//! showcase, offline.

use rune::{Key, Mods, Runtime};
use teams_rune::testing::{self, press, settle, showcase};
use teams_rune::{Escape, Layer, Pane, PickerFor, ReactionPicker, Teams, VideoPlayer};

fn shown() -> Runtime<Teams> {
    let mut rt = testing::runtime(showcase());
    settle(&mut rt);
    rt
}

fn escape(rt: &mut Runtime<Teams>) {
    press(rt, Key::Escape, Mods::default());
    settle(rt);
}

fn picker() -> ReactionPicker {
    ReactionPicker { pane: Pane::Main, target: PickerFor::Message("1761664800000".to_owned()), anchor: "react-btn".to_owned() }
}

#[test]
fn escape_closes_the_topmost_layer_first_then_the_next() {
    let mut rt = shown();
    rt.update(|s, _| {
        s.ui.layers.reaction_picker = Some(picker());
        s.open_lightbox("fx-img-2");
    });
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::Lightbox), "the lightbox is over the reaction picker");
    assert!(rt.find("lightbox").is_some());

    // The lightbox is a modal: rune hands it Escape.
    escape(&mut rt);
    assert!(rt.state.ui.layers.lightbox.is_none() && rt.find("lightbox").is_none(), "the lightbox goes first");
    assert!(rt.state.ui.layers.reaction_picker.is_some(), "the layer under it stays");

    // No modal now: the window's keys take Escape.
    escape(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), None, "then the picker");
    assert_eq!(rt.state.escape_target(), None);
    rt.update(|s, tx| assert!(!s.escape(tx), "with nothing open, Escape closes nothing and goes on"));
}

/// A video shared in a message, playing in its card (`inline`) or over
/// the window.
fn video(inline: bool) -> VideoPlayer {
    let source = teams_rune::video::Source::Share { url: "https://fx.sharepoint.com/fx-clip.mp4".into(), pane: Pane::Main, msg: "fx".into() };
    VideoPlayer::new(source, "fx-clip.mp4".into(), None, inline)
}

#[test]
fn a_layer_over_the_lightbox_closes_before_it() {
    let mut rt = shown();
    rt.update(|s, _| {
        s.open_lightbox("fx-img-2");
        s.ui.layers.video_player = Some(video(false));
    });
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::VideoPlayer));
    escape(&mut rt);
    assert!(rt.state.ui.layers.video_player.is_none(), "the player over the lightbox closes");
    assert!(rt.state.ui.layers.lightbox.is_some() && rt.find("lightbox").is_some(), "though the lightbox's modal had the key");
    escape(&mut rt);
    assert!(rt.state.ui.layers.lightbox.is_none());
}

#[test]
fn an_inline_video_isnt_a_layer_and_closes_after_the_layers() {
    let mut rt = shown();
    rt.update(|s, _| {
        s.ui.layers.video_player = Some(video(true));
        s.ui.layers.reaction_picker = Some(picker());
    });
    assert_eq!(rt.state.escape_target(), Some(Escape::Layer(Layer::ReactionPicker)));
    escape(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), None, "an inline player is no layer");
    assert_eq!(rt.state.escape_target(), Some(Escape::InlineVideo));
    escape(&mut rt);
    assert!(rt.state.ui.layers.video_player.is_none());
    assert_eq!(rt.state.escape_target(), None);
}

#[test]
fn escape_in_the_sidebar_filter_stays_the_filters() {
    let mut rt = shown();
    rt.update(|s, _| s.ui.layers.reaction_picker = Some(picker()));
    press(&mut rt, Key::Command('e'), Mods { shift: false, cmd: true, alt: false, ctrl: true, logo: false });
    press(&mut rt, Key::Text("re".to_owned()), Mods::default());
    assert_eq!(rt.state.ui.shell.filter.text, "re");
    escape(&mut rt);
    assert_eq!(rt.state.ui.shell.filter.text, "", "the focused filter clears first, as in the GPUI app");
    assert!(rt.state.ui.layers.reaction_picker.is_some());
}
