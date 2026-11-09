//! The camera, as the GPUI app's 0b4e495 and 00acaad have it: the call's
//! camera menu stays open across background picks, with the preview at
//! its top, over the stand-in dialer that opens no camera
//! (`call::link::FakeDialer`).

use std::sync::Arc;

use rune::Runtime;
use teams_model::call::Background;
use teams_rune::Teams;
use teams_rune::call::link::{Asked, FakeDialer, FakePreview};
use teams_rune::testing::calls;
use teams_rune::testing::{self, element, settle, tap};

fn shown(s: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    rt
}

fn camera_previews(d: &FakeDialer) -> Vec<Arc<FakePreview>> {
    d.camera_previews.lock().map(|p| p.clone()).unwrap_or_default()
}

/// Whether something besides the dialer's list and this test holds `p`.
fn held(p: &Arc<FakePreview>) -> bool {
    Arc::strong_count(p) > 2
}

#[test]
fn the_camera_menu_stays_open_across_background_picks_with_the_preview_inside_it() {
    let (s, dialer, call) = calls::joined(2);
    let mut rt = shown(s);
    tap(&mut rt, "call-video-more");
    settle(&mut rt);
    assert_eq!(rt.state.call_popover(), Some("camera"));
    // A pick leaves the menu open, so the change can be watched and
    // another tried.
    tap(&mut rt, "call-video-bg-blur");
    settle(&mut rt);
    assert_eq!(rt.state.call_popover(), Some("camera"), "picking a background keeps the menu open");
    assert_eq!(rt.state.m.read().prefs.camera_background, Background::Blur);
    assert!(call.asked().contains(&Asked::Background(Background::Blur)), "the call's camera told");
    tap(&mut rt, "call-video-bg-");
    settle(&mut rt);
    assert_eq!(rt.state.call_popover(), Some("camera"), "and again");
    assert_eq!(rt.state.m.read().prefs.camera_background, Background::Off);

    // Preview camera: the private look at the menu's top, over the
    // backgrounds, the menu still open.
    assert!(camera_previews(&dialer).is_empty(), "no camera opened yet");
    tap(&mut rt, "call-video-preview");
    settle(&mut rt);
    assert_eq!(rt.state.call_popover(), Some("camera"), "the preview opens in the menu");
    let (menu, panel) = (element(&rt, "call-camera-menu"), element(&rt, "call-video-panel"));
    assert!(panel.path.starts_with(&menu.path), "inside the menu: {} in {}", panel.path, menu.path);
    assert!(panel.rect[1] + panel.rect[3] <= element(&rt, "call-video-bg-blur").rect[1] + 0.5, "over the backgrounds");
    assert_eq!(element(&rt, "call-video-preview").label.as_deref(), Some("Hide preview"));
    let look = {
        let previews = camera_previews(&dialer);
        assert_eq!(previews.len(), 1, "one private look");
        previews[0].clone()
    };
    assert!(held(&look));
    // A pick with it showing goes on the look too, the menu and the
    // preview staying.
    tap(&mut rt, "call-video-bg-blur");
    settle(&mut rt);
    assert_eq!(rt.state.call_popover(), Some("camera"));
    assert!(rt.find("call-video-panel").is_some(), "the preview stays");
    assert_eq!(look.backgrounds.lock().map(|b| b.clone()).unwrap_or_default(), vec![Background::Blur], "the look took the change");
    assert!(held(&look) && camera_previews(&dialer).len() == 1, "the same look, not reopened");

    // The camera turned on from the preview: the look gives the camera
    // up for the call, and the preview shows what is sent.
    tap(&mut rt, "call-video-switch");
    settle(&mut rt);
    assert!(rt.state.m.read().call.call.as_ref().is_some_and(|c| c.camera), "the camera on");
    assert!(!held(&look), "the private look let go");
    assert_eq!(rt.state.call_popover(), Some("camera"));
    assert!(rt.find("call-video-panel").is_some(), "what is sent, in the menu");

    // Hide preview: the menu stays, the preview goes.
    tap(&mut rt, "call-video-preview");
    settle(&mut rt);
    assert_eq!(rt.state.call_popover(), Some("camera"), "hiding the preview keeps the menu");
    assert!(rt.find("call-video-panel").is_none());
    assert_eq!(element(&rt, "call-video-preview").label.as_deref(), Some("Preview camera"));

    // The preview closes with its menu, and doesn't come back with it.
    tap(&mut rt, "call-video-preview");
    settle(&mut rt);
    assert!(rt.find("call-video-panel").is_some());
    tap(&mut rt, "call-video-more");
    settle(&mut rt);
    assert_eq!(rt.state.call_popover(), None);
    tap(&mut rt, "call-video-more");
    settle(&mut rt);
    assert_eq!(rt.state.call_popover(), Some("camera"));
    assert!(rt.find("call-video-panel").is_none(), "reopened without the preview");
}
