//! What the live copy keeps of what it fetches, where the GPUI app keeps
//! it (`media::keep`): private pictures under `img/`, public Fluent emoji
//! under `emoji/`, the emoji catalog, the custom emoji and the reactions'
//! use counts; an observer, and an offline window on teams-core's store,
//! keep nothing. Judged as the live copy offline, into a keeper in memory.

use teams_rune::media::keep::Keeper;
use teams_rune::testing::{self, art, fixture_me, fixtures};
use teams_rune::{Pane, Pic};

#[test]
fn the_live_copy_keeps_what_it_fetches_and_an_observer_nothing() {
    let mut s = fixtures();
    s.m.write().media.keep = Keeper::memory();
    // Judged as an observer: nothing kept.
    s.on_picture(&Pic::Message("fx-kept".to_owned()), Ok(Some(art::landscape("fx-kept", 8, 4))));
    assert!(s.m.read().media.keep.kept("img/msgimg-fx-kept").is_none(), "an observer keeps nothing");
    s.svc.offline_mode = teams_core::api::Mode::Live;
    assert!(s.keeps_fetched());
    let png = art::landscape("fx-kept", 8, 4);
    for (pic, name) in [
        (Pic::Message("fx-kept".to_owned()), "img/msgimg-fx-kept"),
        (Pic::FullMessage("fx-kept".to_owned()), "img/msgimg-full-fx-kept"),
        (Pic::Avatar("fx-lena".to_owned()), "img/avatar-fx-lena"),
        (Pic::Reaction("fire".to_owned()), "emoji/reaction-fire"),
        (Pic::CustomEmoji("party;doc1".to_owned()), "img/reaction-party;doc1"),
        (Pic::RecordingThumb("fx-rec".to_owned()), "img/msgimg-fx-rec"),
    ] {
        s.on_picture(&pic, Ok(Some(png.clone())));
        assert_eq!(s.m.read().media.keep.kept(name), Some(png.clone()), "{name}");
    }
    assert_eq!(Pic::LinkThumb("https://example.com/x.png".to_owned()).cache_name(), None, "a link's picture is never kept");
    // The emoji files, as the GPUI app writes them.
    let catalog: teams_core::api::models::EmojiCatalog = serde_json::from_value(serde_json::json!({ "categories": [{ "id": "people", "title": "People", "emoticons": [] }] })).unwrap_or_default();
    s.on_emoji_catalog(Ok(catalog.clone()));
    assert!(s.m.read().media.keep.kept("emoji-catalog.json").is_some());
    s.on_custom_emoji(Ok(catalog));
    assert!(s.m.read().media.keep.kept("custom-emoji.json").is_some());
    s.m.write().me = fixture_me();
    s.open(Pane::Main, testing::NOTES, None);
    let mine = s.m.read().panes[0].conv.as_ref().and_then(|c| c.messages().first().map(|m| m.id.clone())).unwrap_or_default();
    s.toggle_reaction(Pane::Main, &mine, "fire", true);
    let usage: std::collections::HashMap<String, u32> = s.m.read().media.keep.kept("reaction-usage.json").and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    assert!(usage.get("fire").is_some_and(|n| *n >= 1), "{usage:?}");
    // The store, offline: nothing.
    s.m.write().media.keep = Keeper::Store;
    assert!(!s.keeps_fetched(), "only an online live copy writes the store");
}

#[test]
fn a_picture_of_ours_on_its_way_is_drawn_but_not_kept() {
    // Judged as the live copy, a picture staged in the box.
    let mut s = testing::composer();
    s.m.write().media.keep = Keeper::memory();
    assert!(s.keeps_fetched());
    assert!(s.send_now(Pane::Main), "it goes, shown pending");
    let pending = s.m.read().panes[0].conv.as_ref().and_then(|c| c.messages().iter().find(|m| m.pending).and_then(|m| m.images.first().map(|i| i.id.clone()))).unwrap_or_default();
    assert!(!pending.is_empty(), "its picture on the pending row");
    assert!(s.m.read().media.keep.kept(&format!("img/msgimg-{pending}")).is_none(), "not the service's, so not kept");
    s.m.read().media.wait_decoding();
    s.take_decoded_pictures();
    assert!(s.m.read().media.picture(&Pic::Message(pending)).is_some(), "but drawn");
}
