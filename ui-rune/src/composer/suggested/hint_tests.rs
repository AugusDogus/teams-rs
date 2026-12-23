use rune::{Key, Mods, Runtime};
use teams_model::suggested::{DraftFile, Feed};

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

fn video_hint(size: (f32, f32)) -> Runtime<Teams> {
    let mut teams = fixtures();
    teams.open(Pane::Main, DESIGN_REVIEW, None);
    teams.focus_composer(Pane::Main);
    let mut feed = Feed::parse(include_str!("../../../tests/fixtures/drafts/design-review.json")).expect("design review fixture");
    feed.drafts[0].text = "Walkthrough video attached below.".into();
    feed.drafts[0].attachments = vec![DraftFile {
        name: "walkthrough.mp4".into(),
        url: "https://larkspur.example/files/walkthrough.mp4".into(),
        size: Some(4_500_000),
    }];
    teams.receive_draft_feed(feed);
    let mut rt = runtime_sized(teams, size);
    settle(&mut rt);
    rt
}

#[test]
fn video_attachment_appears_under_the_composer_hint_and_hides_in_streamer_mode() {
    let mut rt = video_hint((980.0, 680.0));
    let hint = element(&rt, "suggested-hint");
    let files = element(&rt, "suggested-hint-files");
    let card = element(&rt, "suggested-hint-files-0");
    assert!(files.rect[1] >= hint.rect[1] + hint.rect[3] - 1.0, "attachments should sit under the draft text: hint={:?} files={:?}", hint.rect, files.rect);
    assert!(card.visible[2] > 0.0 && card.visible[3] > 0.0, "video preview card should be visible: {:?}", card.visible);
    let elements = rt.elements();
    assert!(elements.iter().any(|e| e.path.starts_with(&format!("{}/", card.path)) && e.text.as_deref() == Some("walkthrough.mp4")));
    assert!(elements.iter().any(|e| e.path.starts_with(&format!("{}/", card.path)) && e.text.as_deref() == Some("Video · MP4 · 4.3 MB")));
    assert!(hint.label.as_deref().is_some_and(|l| l.contains("walkthrough.mp4")));

    // Expanding the formatted preview shows the same video card under suggested-files.
    tap(&mut rt, "suggestion-design-review-next-steps");
    settle(&mut rt);
    let expanded = element(&rt, "suggested-files-0");
    let elements = rt.elements();
    assert!(elements.iter().any(|e| e.path.starts_with(&format!("{}/", expanded.path)) && e.text.as_deref() == Some("walkthrough.mp4")));
    assert!(elements.iter().any(|e| e.path.starts_with(&format!("{}/", expanded.path)) && e.text.as_deref() == Some("Video · MP4 · 4.3 MB")));

    // Narrow pane stays within bounds with zero overflow or key warnings.
    let narrow = video_hint((420.0, 560.0));
    assert!(narrow.key_warnings().expect("key diagnostics").is_empty());
    assert!(narrow.overflow_warnings().is_empty(), "{:?}", narrow.overflow_warnings());
    let send = element(&narrow, "composer-send").rect;
    assert!(send[1] + send[3] <= 560.0, "Send fell outside narrow window: {send:?}");

    // Streamer mode hides private attachment names everywhere.
    rt.update(|s, _| s.m.write().prefs.streamer_mode = true);
    settle(&mut rt);
    assert!(rt.find("suggested-hint-files").is_none());
    assert!(rt.find("suggested-files").is_none());
    assert!(rt.elements().iter().all(|e| {
        e.text.as_deref().is_none_or(|t| !t.contains("walkthrough.mp4"))
            && e.label.as_deref().is_none_or(|l| !l.contains("walkthrough.mp4"))
    }));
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

#[test]
fn clicking_the_inline_tab_badge_inserts_one_line_and_multiline_drafts() {
    // One-line draft: clicking Tab directly inserts the draft even though it sits on line 1.
    let mut teams = fixtures();
    teams.open(Pane::Main, DESIGN_REVIEW, None);
    teams.focus_composer(Pane::Main);
    let mut feed = Feed::parse(include_str!("../../../tests/fixtures/drafts/design-review.json")).expect("design review fixture");
    feed.drafts[0].text = "Looks good to ship.".into();
    teams.receive_draft_feed(feed);
    let mut rt = runtime_sized(teams, (980.0, 680.0));
    settle(&mut rt);
    let tab = element(&rt, "insert-hint");
    assert_eq!(tab.role, "button");
    assert!(tab.visible[2] > 0.0 && tab.visible[3] > 0.0);
    assert!(
        rt.accessibility_tree().nodes.iter().any(|(_, n)| {
            n.role() == rune::rune_a11y::Role::Button && n.label() == Some("Insert suggested draft")
        }),
        "inline Tab badge should be exposed in the accessibility tree",
    );
    tap(&mut rt, "insert-hint");
    settle(&mut rt);
    assert_eq!(rt.state.composer(Pane::Main).text(), "Looks good to ship.");
    assert!(element(&rt, "composer-input").focused);

    // Multi-line draft: clicking ghost text away from Tab focuses without inserting; clicking Tab inserts.
    let (mut rt, words) = long_hint((1150.0, 920.0));
    let hint = element(&rt, "suggested-hint").rect;
    rt.pointer_move(hint[0] + 12.0, hint[1] + 8.0);
    rt.pointer_down(hint[0] + 12.0, hint[1] + 8.0);
    rt.pointer_up(hint[0] + 12.0, hint[1] + 8.0);
    settle(&mut rt);
    assert!(rt.state.composer(Pane::Main).text().is_empty(), "clicking ghost text should focus, not insert");
    assert!(element(&rt, "composer-input").focused);
    tap(&mut rt, "insert-hint");
    settle(&mut rt);
    assert_eq!(rt.state.composer(Pane::Main).text(), words);
    assert!(element(&rt, "composer-input").focused);

    // Draft with a video attachment: clicking Tab inserts the text immediately
    // while keeping the file owed until the background fetch completes.
    let mut rt = video_hint((980.0, 680.0));
    tap(&mut rt, "insert-hint");
    settle(&mut rt);
    assert_eq!(rt.state.composer(Pane::Main).text(), "Walkthrough video attached below.");
    assert!(rt.state.suggestion_files_owed(Pane::Main).is_some(), "attachment stays owed until fetched");
    rt.update(|s, _| s.composer_mut(Pane::Main).edit.insert(" "));
    rt.update(|s, _| s.give_suggestion_files(Pane::Main, vec![b"video-bytes".to_vec()]));
    settle(&mut rt);
    assert_eq!(rt.state.composer(Pane::Main).edit.text, "Walkthrough video attached below. ");
    assert_eq!(rt.state.composer(Pane::Main).staged.files.len(), 1);
    assert!(rt.state.suggestion_files_owed(Pane::Main).is_none());
}
