//! A new custom emoji from the emoji picker's `+` cell, as the GPUI app
//! makes one: a picture picked, the "New custom emoji" dialog with the
//! name made from its file's, the name and size checked, Add waiting on
//! the service, the list read again and "Added :name:" said; Cancel and a
//! press off the dialog close it. Only the live copy makes one: here it is
//! judged as the live copy offline, so nothing goes out, and the service's
//! answer is fed in by hand. An observer's `+` says why it made nothing.

use std::path::PathBuf;

use rune::{Key, Mods, Runtime};
use teams_rune::testing::{self, DESIGN_REVIEW, element, fixture_me, fixtures, settle, tap};
use teams_rune::{Pane, PickerFor, Teams};

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

/// The design review open, the composer's emoji picker over it; judged
/// as the live copy when `live`.
fn picker(live: bool) -> Runtime<Teams> {
    let mut s = fixtures();
    s.m.write().me = fixture_me();
    if live {
        s.svc.offline_mode = teams_core::api::Mode::Live;
    }
    s.open(Pane::Main, DESIGN_REVIEW, None);
    s.open_reaction_picker(Pane::Main, PickerFor::Composer, "composer-emoji".to_owned());
    shown(s)
}

/// A file of the test's own, under the system's temporary directory.
fn file(name: &str, bytes: &[u8]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("teams-rune-p2-emoji-{}", std::process::id()));
    let made = std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(dir.join(name), bytes));
    assert!(made.is_ok(), "{made:?}");
    dir.join(name)
}

fn name(rt: &Runtime<Teams>) -> String {
    rt.state.ui.reacts.new_emoji_name.text.clone()
}

fn error(rt: &Runtime<Teams>) -> Option<String> {
    let (root, part) = if rt.find("new-emoji-error").is_some() { ("new-emoji-error", "description") } else { ("new-emoji-field", "error") };
    let path = element(rt, root).path;
    rt.elements().into_iter().find(|e| e.path.starts_with(&format!("{path}/")) && e.key.as_deref() == Some(part))?.text
}

#[test]
fn the_plus_cell_makes_a_custom_emoji_from_a_picture_and_its_name() {
    let mut rt = picker(true);
    tap(&mut rt, "emoji-+custom");
    settle(&mut rt);
    assert!(rt.state.ui.layers.reaction_picker.is_none(), "the picker closed");
    assert!(rt.file_dialog().is_some(), "a picture is asked for");
    let picture = file("Party Parrot.png", &testing::art::landscape("fx-parrot", 32, 32));
    let answered = rt.resolve_file_dialog(Some(picture));
    assert!(answered.is_ok(), "{answered:?}");
    rt.frame(1.0 / 60.0);
    settle(&mut rt);
    assert!(rt.find("new-emoji-dialog").is_some(), "the dialog");
    assert_eq!(name(&rt), "party-parrot", "named from the file");
    let group = element(&rt, "new-emoji-field");
    assert_eq!((group.role, group.label.as_deref()), ("group", Some("Name")));
    let texts: Vec<String> = rt.elements().into_iter().filter_map(|e| e.text).collect();
    for line in ["New custom emoji", "Name", "Type :name: in a message.", "Everyone in the organization gets it, in their picker and reactions.", "Cancel", "Add"] {
        assert!(texts.iter().any(|t| t == line), "{line:?} in {texts:?}");
    }
    rt.state.m.read().media.wait_decoding();
    rt.update(|s, _| {
        s.take_decoded_pictures();
    });
    settle(&mut rt);
    assert_eq!(element(&rt, "new-emoji-picture").role, "image", "its picture beside its name");

    // Symbols alone leave no usable shortcut.
    tap(&mut rt, "new-emoji-name");
    testing::press(&mut rt, Key::Command('a'), super::PRIMARY);
    rt.paste("?!🤖");
    settle(&mut rt);
    assert_eq!(name(&rt), "");
    assert!(error(&rt).is_some(), "explain the disabled action before the click");
    tap(&mut rt, "new-emoji-add");
    settle(&mut rt);
    assert_eq!(error(&rt).as_deref(), Some("Use 1 to 50 lowercase letters, digits, hyphens or underscores."));
    assert!(rt.state.ui.reacts.new_emoji.as_ref().is_some_and(|n| !n.busy), "nothing went");
    let input = rt.elements().into_iter().find(|e| e.path.starts_with(&group.path) && e.key.as_deref() == Some("input")).expect("name input");
    assert_eq!(input.description, error(&rt), "the name error is announced on the field");

    // A good one goes: the dialog waits on the service and keeps a press
    // off it from closing it.
    tap(&mut rt, "new-emoji-name");
    rt.paste(" :Párty_Parrot! ");
    settle(&mut rt);
    assert_eq!(name(&rt), "party_parrot");
    assert_eq!(error(&rt), None);
    tap(&mut rt, "new-emoji-add");
    settle(&mut rt);
    assert!(rt.state.ui.reacts.new_emoji.as_ref().is_some_and(|n| n.busy && n.error.is_none()));
    assert!(rt.elements().into_iter().any(|e| e.text.as_deref() == Some("Adding…")));
    rt.pointer_move(4.0, 4.0);
    rt.pointer_down(4.0, 4.0);
    rt.pointer_up(4.0, 4.0);
    settle(&mut rt);
    assert!(rt.find("new-emoji-dialog").is_some(), "kept while it goes");

    // The service failed: it says so, and Add can go again.
    rt.update_if(|s, _| s.on_custom_emoji_made(Err(anyhow::anyhow!("custom emoji metadata returned 500"))));
    settle(&mut rt);
    assert_eq!(element(&rt, "new-emoji-error").role, "alert");
    assert!(error(&rt).is_some_and(|e| e.contains("returned 500")), "{:?}", error(&rt));
    assert!(rt.state.ui.reacts.new_emoji.as_ref().is_some_and(|n| !n.busy));

    // A long service response should leave the actions reachable.
    rt.set_viewport((720.0, 480.0), 1.0);
    let details = "The service did not accept the picture. ".repeat(30);
    rt.update_if(|s, _| s.on_custom_emoji_made(Err(anyhow::anyhow!("{details}"))));
    settle(&mut rt);
    assert!(error(&rt).is_some_and(|e| e.contains(details.trim())));
    let [_, top, _, height] = element(&rt, "new-emoji-dialog").rect;
    assert!(top >= 0.0 && top + height <= 480.0, "dialog at {top} with height {height}");

    // Made: the dialog closes, the list read again is the picker's, and
    // the notice names it.
    let catalog: teams_core::api::models::EmojiCatalog = serde_json::from_value(serde_json::json!({
        "categories": [{ "id": "customEmoji", "title": "Custom", "emoticons": [{ "id": "party_parrot;0-fx-doc", "description": "party_parrot", "shortcuts": ["party_parrot"] }] }]
    }))
    .unwrap_or_default();
    rt.update_if(move |s, _| s.on_custom_emoji_made(Ok(("party_parrot;0-fx-doc".to_owned(), catalog.clone()))));
    settle(&mut rt);
    assert!(rt.find("new-emoji-dialog").is_none(), "closed");
    assert_eq!(rt.state.notice_text(), Some("Added :party_parrot:"));
    assert!(rt.state.m.read().emoji.custom.iter().any(|e| e.id == "party_parrot;0-fx-doc"), "the picker's now");
}

#[test]
fn an_oversized_picture_is_refused_and_cancel_closes_the_dialog() {
    let mut rt = picker(true);
    let big = file("huge.png", &vec![0u8; 2_999_233]);
    rt.update(move |s, _| s.on_emoji_picture_picked(Ok(Some(big.clone()))));
    settle(&mut rt);
    tap(&mut rt, "new-emoji-add");
    settle(&mut rt);
    assert_eq!(error(&rt).as_deref(), Some("Choose an image between 1 and 2,999,232 bytes."));
    tap(&mut rt, "new-emoji-cancel");
    settle(&mut rt);
    assert!(rt.find("new-emoji-dialog").is_none() && rt.state.ui.reacts.new_emoji.is_none());
    // Escape and a press off it close it too, while nothing is on its way.
    let small = file("cat.png", &testing::art::landscape("fx-cat", 8, 8));
    rt.update(move |s, _| s.on_emoji_picture_picked(Ok(Some(small.clone()))));
    settle(&mut rt);
    testing::press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);
    assert!(rt.find("new-emoji-dialog").is_none(), "Escape");
}

#[test]
fn an_observers_plus_makes_nothing_and_says_why() {
    let mut rt = picker(false);
    tap(&mut rt, "emoji-+custom");
    settle(&mut rt);
    assert!(rt.file_dialog().is_none(), "no picture asked for");
    assert!(rt.find("new-emoji-dialog").is_none());
    assert!(rt.state.notice_text().is_some_and(|n| n.starts_with("Making a custom emoji wasn't sent")), "{:?}", rt.state.notice_text());
}
