//! The camera, as the GPUI app's 0b4e495 and 00acaad have it: the call's
//! camera menu stays open across background picks, with the preview at
//! its top; Settings > Calls chooses the background and previews the
//! camera, started only when asked, stopped as the page goes or a call
//! wants the camera, and never in an observer. Over the stand-in dialer
//! that opens no camera (`call::link::FakeDialer`).

use std::sync::Arc;
use std::time::Duration;

use rune::Runtime;
use teams_model::call::Background;
use teams_rune::call::link::{Asked, FakeDialer, FakePreview};
use teams_rune::testing::calls::{self, MEETING_URL};
use teams_rune::testing::{self, element, settle, tap};
use teams_rune::{SettingsPage, Teams};

fn shown(s: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(s);
    settle(&mut rt);
    rt
}

fn camera_previews(d: &FakeDialer) -> Vec<Arc<FakePreview>> {
    d.camera_previews.lock().map(|p| p.clone()).unwrap_or_default()
}

/// The camera preview `d` opened last.
fn last_look(d: &FakeDialer) -> Arc<FakePreview> {
    camera_previews(d).last().cloned().unwrap_or_else(|| panic!("no camera preview opened"))
}

/// What the element keyed `key` is labelled.
fn label(rt: &Runtime<Teams>, key: &str) -> String {
    element(rt, key).label.unwrap_or_default()
}

/// Whether something besides the dialer's list and this test holds `p`.
fn held(p: &Arc<FakePreview>) -> bool {
    Arc::strong_count(p) > 2
}

/// The window's wake given, as the app's `AppSpec::setup` gives it: a
/// camera's picture started after it is pumped on a thread of its own.
fn in_a_window(rt: &mut Runtime<Teams>) {
    let wake: rune::Waker = Arc::new(|| {});
    rt.update(|s, _| s.window_setup(wake));
}

/// Frames, ten milliseconds apart, until the element keyed `key` is built
/// (the pump's thread took the picture and the view ran for it), for up
/// to two seconds: whether it was.
fn built_within(rt: &mut Runtime<Teams>, key: &str) -> bool {
    for _ in 0..200 {
        rt.frame(1.0 / 60.0);
        if rt.find(key).is_some() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

#[test]
fn camera_menu_keeps_thumbnails_only_while_open() {
    use teams_rune::{Limits, Media, Pic};

    let (mut s, _) = calls::call_of(2);
    let path = "/fixtures/backgrounds/Forest.jpg";
    s.m.write().prefs.camera_pictures.push("/fixtures/backgrounds/Studio.png".into());
    s.m.write().prefs.camera_pictures.push(path.into());
    s.m.write().media = Media::quiet(None, Limits { entries: 100, bytes: 32 * 1024 });
    let pic = Pic::Local(path.to_owned());
    let mut rt = shown(s);
    tap(&mut rt, "call-video-more");
    settle(&mut rt);
    rt.update_if(|s, _| s.on_picture(&pic, Ok(Some(testing::art::landscape("forest", 96, 54)))));
    rt.state.m.read().media.wait_decoding();
    settle(&mut rt);
    assert!(rt.state.m.read().media.picture(&pic).is_some());
    tap(&mut rt, "call-video-bg-remove-0");
    settle(&mut rt);
    assert_eq!(label(&rt, "call-video-bg-picture-0"), "Forest.jpg");
    rt.state.m.write_here().media.trim_at_rest();
    tap(&mut rt, "call-video-preview");
    settle(&mut rt);
    assert!(rt.find("call-video-bg-picture-0").is_some());
    assert!(rt.state.m.read().media.picture(&pic).is_some(), "the visible thumbnail survived");
    tap(&mut rt, "call-video-more");
    settle(&mut rt);
    rt.state.m.write_here().media.trim_at_rest();
    assert!(!rt.state.m.read().media.holds(&pic), "the closed menu released its thumbnail");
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

#[test]
fn settings_previews_the_camera_when_asked_and_lets_it_go_with_the_page() {
    let (mut s, dialer) = calls::calling(2);
    s.open_settings_at(SettingsPage::Calls);
    let mut rt = shown(s);
    // The page shows without opening the camera (it turns its light on).
    assert!(camera_previews(&dialer).is_empty(), "the page alone opens no camera");
    assert!(rt.find("settings-camera-picture").is_none());
    assert_eq!(label(&rt, "settings-camera-preview"), "Preview camera");
    tap(&mut rt, "settings-camera-preview");
    settle(&mut rt);
    let look = last_look(&dialer);
    assert!(held(&look), "the preview runs");
    assert_eq!(look.device, None, "through the first camera");
    assert_eq!(label(&rt, "settings-camera-preview"), "Stop preview");
    assert!(rt.find("settings-camera-starting").is_some(), "a word until the camera's first picture");
    // Its first picture comes.
    calls::feed_last_camera_preview(&dialer);
    settle(&mut rt);
    assert!(rt.find("settings-camera-video").is_some(), "the camera's picture");
    assert!(rt.find("settings-camera-starting").is_none());
    // A background chosen here goes on it, as it runs.
    tap(&mut rt, "settings-bg-blur");
    settle(&mut rt);
    assert_eq!(rt.state.m.read().prefs.camera_background, Background::Blur);
    assert_eq!(look.backgrounds.lock().map(|b| b.clone()).unwrap_or_default(), vec![Background::Blur], "the preview took it");
    assert!(held(&look) && camera_previews(&dialer).len() == 1, "the same preview, not reopened");
    // Stop preview lets the camera go.
    tap(&mut rt, "settings-camera-preview");
    settle(&mut rt);
    assert!(!held(&look), "stopped");
    assert!(rt.find("settings-camera-picture").is_none());

    // Another page stops it, and coming back doesn't start it again.
    tap(&mut rt, "settings-camera-preview");
    settle(&mut rt);
    let look = last_look(&dialer);
    assert!(held(&look));
    tap(&mut rt, "settings-tab-general");
    settle(&mut rt);
    assert!(!held(&look), "another page let the camera go");
    tap(&mut rt, "settings-tab-calls");
    settle(&mut rt);
    assert_eq!(camera_previews(&dialer).len(), 2, "not started again by the page");
    assert!(rt.find("settings-camera-picture").is_none());
    // Closing settings stops the preview.
    tap(&mut rt, "settings-camera-preview");
    settle(&mut rt);
    let look = last_look(&dialer);
    assert!(held(&look));
    tap(&mut rt, "settings-close");
    settle(&mut rt);
    assert!(!held(&look), "Close let the camera go");
}

#[test]
fn a_call_or_the_prejoin_screen_takes_the_camera_from_settings_preview() {
    let (mut s, dialer) = calls::calling(2);
    s.open_settings_at(SettingsPage::Calls);
    let mut rt = shown(s);
    tap(&mut rt, "settings-camera-preview");
    settle(&mut rt);
    let look = last_look(&dialer);
    assert!(held(&look));
    // A Join opens the pre-join screen, which may open the camera: the
    // preview gives it up first.
    rt.update(|s, _| s.start_call(MEETING_URL, Some("Stand-up".to_owned())));
    assert!(!held(&look), "the pre-join screen took the camera");
    // Back on the page with the screen up (or a call), the preview can't
    // start, and the page says why.
    rt.update(|s, _| s.open_settings_at(SettingsPage::Calls));
    settle(&mut rt);
    let row = element(&rt, "row-camera-preview").path;
    let words: Vec<String> = rt.elements().into_iter().filter(|e| e.path.starts_with(&row)).filter_map(|e| e.text).collect();
    assert!(words.iter().any(|w| w == "A call has the camera now: its camera menu has a preview."), "{words:?}");
    rt.update(|s, _| s.toggle_settings_camera());
    settle(&mut rt);
    assert_eq!(camera_previews(&dialer).len(), 1, "nothing opened while the pre-join screen is up");
    assert!(!rt.state.settings_camera_on());
    // Once it closes, the preview may start again; a call joined after
    // stops it (the poll's check, as the GPUI app's tick).
    rt.update(|s, _| s.cancel_prejoin());
    rt.update(|s, _| s.toggle_settings_camera());
    settle(&mut rt);
    let look = last_look(&dialer);
    assert!(held(&look), "allowed again");
    rt.update(|s, _| {
        s.on_incoming_call("fx-call-2".into(), "8:orgid:fx-mira".into(), "Sloane Avery".into(), false, teams_rune::call::link::FakeCall::new(teams_rune::call::link::CallStatus::Ringing, Vec::new(), None));
        s.accept_incoming();
    });
    settle(&mut rt);
    assert!(rt.state.m.read().call.call.is_some(), "in a call");
    assert!(!held(&look), "the call took the camera");
    assert!(!rt.state.settings_camera_on());
}

#[test]
fn an_observer_never_opens_the_camera_from_settings() {
    // An observer beside teams-client, a stand-in dialer in place: the
    // page shows the choice, and the preview never starts.
    let (with_dialer, dialer) = calls::calling(2);
    let (mut s, _runtime) = testing::as_observer(with_dialer);
    s.open_settings_at(SettingsPage::Calls);
    let mut rt = shown(s);
    assert!(rt.find("settings-bg-gallery").is_some(), "the background still shows");
    rt.update(|_, tx| tx.scroll_center_in_instant("settings-scroll", "row-camera-preview"));
    settle(&mut rt);
    let [_, y, _, h] = element(&rt, "settings-camera-preview").rect;
    let [_, top, _, height] = element(&rt, "settings-scroll").rect;
    assert!(y >= top && y + h <= top + height, "button {y}+{h}, viewport {top}+{height}");
    tap(&mut rt, "settings-camera-preview");
    settle(&mut rt);
    rt.update(|s, _| s.toggle_settings_camera());
    settle(&mut rt);
    assert!(camera_previews(&dialer).is_empty() && dialer.previews().is_empty(), "no camera opened");
    assert!(!rt.state.settings_camera_on());
    assert!(rt.find("settings-camera-picture").is_none());
    let row = element(&rt, "row-camera-preview").path;
    let words: Vec<String> = rt.elements().into_iter().filter(|e| e.path.starts_with(&row)).filter_map(|e| e.text).collect();
    assert!(words.iter().any(|w| w.starts_with("This copy cannot open the camera. Preview it in the live app.")), "{words:?}");
}

#[test]
fn in_a_window_the_camera_menus_private_look_is_drawn_once_its_thread_has_a_picture() {
    // In a window the pictures are pumped on threads of their own, whose
    // wake runs the poll and not the view: the first picture is drawn
    // anyway, in a quiet call with nothing else changing.
    let (s, dialer, _call) = calls::joined(2);
    let mut rt = shown(s);
    in_a_window(&mut rt);
    tap(&mut rt, "call-video-more");
    settle(&mut rt);
    tap(&mut rt, "call-video-preview");
    settle(&mut rt);
    assert!(rt.find("call-video-starting").is_some(), "a word until the camera's first picture");
    calls::feed_last_camera_preview(&dialer);
    assert!(built_within(&mut rt, "call-video-surface"), "the camera menu's private look drawn");
    assert!(rt.find("call-video-starting").is_none());
}

#[test]
fn in_a_window_the_prejoin_picture_is_drawn_once_its_thread_has_one() {
    let (s, dialer) = calls::prejoin();
    let mut rt = shown(s);
    in_a_window(&mut rt);
    tap(&mut rt, "prejoin-camera");
    settle(&mut rt);
    assert!(rt.find("prejoin-camera-picture").is_none(), "no picture yet");
    calls::feed_last_camera_preview(&dialer);
    assert!(built_within(&mut rt, "prejoin-camera-picture"), "the pre-join's picture drawn");
}

#[test]
fn in_a_window_settings_preview_is_drawn_once_its_thread_has_a_picture() {
    let (mut s, dialer) = calls::calling(2);
    s.open_settings_at(SettingsPage::Calls);
    let mut rt = shown(s);
    in_a_window(&mut rt);
    tap(&mut rt, "settings-camera-preview");
    settle(&mut rt);
    assert!(rt.find("settings-camera-starting").is_some());
    calls::feed_last_camera_preview(&dialer);
    assert!(built_within(&mut rt, "settings-camera-video"), "Settings' preview drawn");
}

#[test]
fn settings_keeps_the_picture_when_blur_is_selected_and_removes_it_on_request() {
    let (mut s, _dialer) = calls::calling(2);
    let picture = Background::Image("/fixtures/backgrounds/Blur".into());
    s.m.write().prefs.camera_background = picture.clone();
    s.open_settings_at(SettingsPage::Calls);
    let mut rt = shown(s);
    tap(&mut rt, "settings-bg-picture-0");
    settle(&mut rt);
    assert_eq!(rt.state.m.read().prefs.camera_background, picture, "the picture's own label keeps the picture");
    tap(&mut rt, "settings-bg-blur");
    settle(&mut rt);
    assert_eq!(rt.state.m.read().prefs.camera_background, Background::Blur, "and Blur is blur");
    assert!(rt.find("settings-bg-picture-0").is_some());
    tap(&mut rt, "settings-bg-picture-0");
    settle(&mut rt);
    tap(&mut rt, "settings-bg-remove-0");
    settle(&mut rt);
    assert!(rt.find("settings-bg-picture-0").is_none());
    assert_eq!(rt.state.m.read().prefs.camera_background, Background::Blur, "removing the active picture keeps the room hidden");
}

#[test]
fn streamer_mode_keeps_background_file_names_out_of_the_gallery_and_prejoin_options() {
    let path = std::path::PathBuf::from("/fixtures/backgrounds/Clara Whitmore.png");
    let private = |rt: &Runtime<Teams>| {
        for e in rt.elements() {
            for word in [e.text, e.key, e.label, e.help, e.accessible_name, e.description].into_iter().flatten() {
                assert!(!word.contains("Clara Whitmore") && !word.contains("/fixtures/backgrounds"), "{word}");
            }
        }
    };
    let (mut s, _) = calls::calling(2);
    s.m.write().prefs.camera_background = Background::Image(path.clone());
    s.open_settings_at(SettingsPage::Calls);
    let mut rt = shown(s);
    assert_eq!(label(&rt, "settings-bg-picture-0"), "Clara Whitmore.png");
    rt.update(|s, _| s.m.write().prefs.streamer_mode = true);
    settle(&mut rt);
    assert_eq!(label(&rt, "settings-bg-picture-0"), "Picture 1");
    assert_eq!(element(&rt, "settings-bg-remove-0").help.as_deref(), Some("Remove Picture 1"));
    private(&rt);

    let (mut s, _) = calls::prejoin();
    s.m.write().prefs.camera_pictures = vec![path.clone()];
    s.m.write().prefs.streamer_mode = true;
    let mut rt = shown(s);
    tap(&mut rt, "prejoin-dev-Background-trigger");
    settle(&mut rt);
    private(&rt);
    testing::tap_label(&mut rt, "option", "Picture 1");
    settle(&mut rt);
    private(&rt);
    assert_eq!(rt.state.m.read().prefs.camera_background, Background::Image(path));
}
