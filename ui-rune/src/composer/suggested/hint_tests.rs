use rune::{Key, Mods, Runtime};
use teams_model::suggested::Feed;

use crate::testing::{DESIGN_REVIEW, element, fixtures, press, runtime_sized, settle, tap};
use crate::{Pane, Teams};

fn long_hint(size: (f32, f32)) -> (Runtime<Teams>, String) {
    let mut teams = fixtures();
    teams.open(Pane::Main, DESIGN_REVIEW, None);
    teams.focus_composer(Pane::Main);
    let mut feed = Feed::parse(include_str!("../../../tests/fixtures/drafts/design-review.json")).expect("design review fixture");
    // The old paint clip ended exactly before the second section.
    let mut words = "Changes for review\n".to_owned();
    words.push_str(&"* Updated layout\n".repeat(15));
    words.push_str("\nStill open");
    words.push_str(&"\n* Check the narrow layout for this example".repeat(6));
    feed.drafts[0].text.clone_from(&words);
    teams.receive_draft_feed(feed);
    let mut rt = runtime_sized(teams, size);
    settle(&mut rt);
    (rt, words)
}

#[test]
fn expanding_the_formatted_preview_replaces_the_hint_and_keeps_tab() {
    let (mut rt, words) = long_hint((980.0, 680.0));
    let heading = "suggestion-design-review-next-steps";
    for open in [true, false, true] {
        tap(&mut rt, heading);
        settle(&mut rt);
        assert_eq!(rt.find("suggested-preview").is_some(), open);
        assert_eq!(rt.find("suggested-hint").is_none(), open);
        assert!(rt.state.composer(Pane::Main).text().is_empty());
    }
    press(&mut rt, Key::Tab, Mods::default());
    assert_eq!(rt.state.composer(Pane::Main).text(), words);
}

#[test]
fn a_hint_that_fits_paints_the_last_section_and_tab() {
    let (rt, _) = long_hint((1150.0, 920.0));
    let area = element(&rt, "composer-text-area");
    let hint = element(&rt, "suggested-hint");
    let tab = element(&rt, "insert-hint");
    assert!((area.rect[3] - hint.visible[3]).abs() < 1.0, "reserved {:?}, painted {:?}", area.rect, hint.visible);
    assert!(tab.visible[3] > 0.0 && tab.visible[3] == tab.rect[3]);
}

#[test]
fn a_wrapped_hint_scrolls_to_tab_without_moving_the_controls() {
    let (mut rt, words) = long_hint((560.0, 300.0));
    rt.update(|s, _| s.m.write().prefs.message_text_size = 22);
    settle(&mut rt);
    let send = element(&rt, "composer-send").rect;
    assert!(send[1] + send[3] <= 300.0, "Send fell outside the window: {send:?}");
    assert!(element(&rt, "suggestion-insert-design-review-next-steps").visible[3] > 0.0);
    assert_eq!(element(&rt, "insert-hint").visible[3], 0.0);
    let [x, y, w, h] = element(&rt, "composer-text-area").rect;
    let draft_height = element(&rt, "suggested-hint").rect[3];
    rt.wheel(x + w / 2.0, y + h / 2.0, -draft_height);
    settle(&mut rt);
    let tab = element(&rt, "insert-hint");
    assert!(tab.visible[3] > 0.0 && tab.visible[3] == tab.rect[3], "end of draft still clipped: {:?}", tab.visible);
    assert_eq!(element(&rt, "composer-send").rect, send);
    assert!(rt.state.composer(Pane::Main).text().is_empty());
    press(&mut rt, Key::Tab, Mods::default());
    assert_eq!(rt.state.composer(Pane::Main).text(), words);
}
