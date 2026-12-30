//! Reactions, offline, over the synthetic fixtures: a message's hover bar
//! comes with the pointer and its buttons answer; a reaction toggles in
//! the notes chat, the one an observer may change, and elsewhere nothing
//! changes and the toast says why; resting on a chip others reacted with
//! lists who did; the emoji picker searches as typed, picks its first
//! match on Enter, closes on Escape or a press off it, and hands the
//! composer what it picks; the GIF picker searches once typing pauses,
//! drops a stale answer, and sends only where this copy may; a "smile"
//! from the service is the smiling face, not a heart.

use rune::{Key, Mods, Runtime};
use serde_json::json;
use teams_core::api::models::MessagesPage;
use teams_model::emoji::PickerRow;
use teams_rune::testing::{self, art, element, fixture_gifs, notes, press, reacted, settle, showcase, tap};
use teams_rune::composer::Context;
use teams_rune::{Layer, Pane, PickerFor, Pic, Teams};

/// The notes chat's reacted message, and its plain one.
const LIKED: &str = "1761750000000";
const PLAIN: &str = "1761750900000";
/// Clara's message at the showcase's top: 👍 from us and two others.
const FIRST: &str = "1761577200000";

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

fn reactions(rt: &Runtime<Teams>, id: &str) -> Vec<(String, usize, bool)> {
    rt.state.m.read().panes[0].conv.as_ref().and_then(|c| c.messages().iter().find(|m| m.id == id).map(|m| m.reactions.clone())).unwrap_or_default()
}

/// The pointer onto the first text of message `id`'s body.
fn hover(rt: &mut Runtime<Teams>, id: &str) {
    let row = element(rt, &format!("m-{id}")).path;
    let body = rt.elements().into_iter().find(|e| e.path.starts_with(&format!("{row}/")) && e.key.as_deref() == Some("b0.0")).map(|e| e.rect);
    let Some(r) = body else { panic!("no body text in m-{id}") };
    rt.pointer_move(r[0] + 4.0, r[1] + r[3] / 2.0);
    rt.frame(1.0 / 60.0);
    settle(rt);
}

/// The recent reactions, as the service tells them: 👍.
fn recent_like(rt: &mut Runtime<Teams>) {
    rt.update(|s, _| {
        s.on_user_properties(Ok(serde_json::json!({ "recentReactions": "[\"like\"]" })));
    });
}

fn late_pinned_party(rt: &mut Runtime<Teams>) {
    rt.update(|s, _| {
        s.m.write().prefs.quick_reactions_pinned = vec!["heart".into(), "laugh".into()];
        s.toggle_pinned_quick_reaction("party");
    });
    settle(rt);
}

fn quick_faces(rt: &Runtime<Teams>) -> Vec<String> {
    (0..3).map(|i| {
        let cell = element(rt, &format!("bar-rx{i}"));
        let label = cell.label.unwrap_or_default();
        let path = format!("{}/", cell.path);
        assert!(rt.elements().iter().any(|e| e.path.starts_with(&path) && e.role == "image"), "blank reaction {i}: {label}");
        label
    }).collect()
}

#[test]
fn late_recents_request_their_art_without_scrolling() {
    let mut rt = shown(notes());
    let party = Pic::Reaction("party".to_owned());
    assert!(!rt.state.m.read().media.holds(&party));
    late_pinned_party(&mut rt);
    assert!(rt.state.m.read().media.pending(&party));
}

#[test]
fn late_reaction_art_updates_the_open_bar_without_a_second_hover() {
    let mut rt = shown(notes());
    late_pinned_party(&mut rt);
    hover(&mut rt, PLAIN);
    let slot = element(&rt, "bar-rx2").rect;
    rt.update(|s, _| {
        s.on_picture(&Pic::Reaction("party".to_owned()), Ok(Some(art::emoji(40))));
        s.m.read().media.wait_decoding();
        s.take_decoded_pictures();
    });
    settle(&mut rt);
    assert_eq!(quick_faces(&rt), ["heart", "laugh", "party"]);
    assert_eq!(element(&rt, "bar-rx2").rect, slot);
    tap(&mut rt, "bar-rx2");
    assert_eq!(reactions(&rt, PLAIN), [("party".to_owned(), 1, true)]);
}

#[test]
fn unavailable_quick_reactions_use_the_same_visible_choices_in_both_menus() {
    let mut rt = shown(notes());
    late_pinned_party(&mut rt);
    hover(&mut rt, PLAIN);
    rt.update(|s, _| {
        s.on_picture(&Pic::Reaction("party".to_owned()), Err(anyhow::anyhow!("offline")));
        s.open_msg_menu(Pane::Main, PLAIN, (320.0, 300.0), None);
    });
    settle(&mut rt);
    assert_eq!(element(&rt, "bar-rx0").label.as_deref(), Some("heart"));
    assert_eq!(element(&rt, "bar-rx1").label.as_deref(), Some("laugh"));
    assert_eq!(element(&rt, "bar-rx2").label.as_deref(), Some("party"));
    assert!(rt.find("msg-menu-react-party").is_some(), "pinned reaction stays consistent in message menu");
    tap(&mut rt, "msg-menu-react-party");
    assert_eq!(reactions(&rt, PLAIN), [("party".to_owned(), 1, true)]);
}

fn typed(rt: &mut Runtime<Teams>, text: &str) {
    press(rt, Key::Text(text.to_owned()), Mods::default());
}

#[test]
fn the_hover_bar_comes_with_the_pointer_and_its_buttons_answer() {
    let mut rt = shown(notes());
    assert!(rt.find("bar-reply").is_none());
    hover(&mut rt, PLAIN);
    for key in ["bar-rx0", "bar-rx1", "bar-rx2", &format!("bar-react-{PLAIN}"), "bar-reply", "bar-forward", "bar-edit", &format!("bar-more-{PLAIN}")] {
        assert!(rt.find(key).is_some(), "the bar has {key}");
    }
    // Ours: it hangs from the bubble's right edge.
    let bar = element(&rt, &format!("bar-{PLAIN}")).rect;
    let row = element(&rt, &format!("m-{PLAIN}")).rect;
    assert!(bar[1] < row[1] + 14.0, "over the bubble's top: {bar:?} in {row:?}");
    // Reply is the composer's: the message is quoted over the box.
    tap(&mut rt, "bar-reply");
    assert!(matches!(&rt.state.composer(Pane::Main).context, Context::Reply(r) if r.id == PLAIN), "{:?}", rt.state.composer(Pane::Main).context);
    // Away from the message, after the grace, the bar goes.
    rt.pointer_move(5.0, 5.0);
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
    settle(&mut rt);
    assert!(rt.find("bar-reply").is_none(), "gone once the pointer has left for the grace");
}

#[test]
fn a_reaction_toggles_in_the_notes_chat_from_its_chip_and_the_hover_bar() {
    let mut rt = shown(notes());
    assert_eq!(reactions(&rt, LIKED), vec![("like".to_owned(), 1, true)]);
    let chip = element(&rt, &format!("rx-{LIKED}-like"));
    assert_eq!((chip.role, chip.label.as_deref()), ("button", Some("like, 1")));
    assert!(!chip.focusable, "leave the keyboard with the composer");
    tap(&mut rt, &format!("rx-{LIKED}-like"));
    assert_eq!(reactions(&rt, LIKED), Vec::new(), "ours taken back, and the chip with it");
    assert!(rt.find(&format!("rx-{LIKED}-like")).is_none());
    assert_eq!(rt.state.notice_text(), None, "nothing to say: it went");

    hover(&mut rt, PLAIN);
    let first = rt.state.m.read().emoji.top()[0].clone();
    tap(&mut rt, "bar-rx0");
    assert_eq!(reactions(&rt, PLAIN), vec![(first.clone(), 1, true)], "the bar's first reaction is ours");
    assert_eq!(rt.state.m.read().emoji.recent.first(), Some(&first), "and first among the recent");
    assert!(rt.find(&format!("rx-{PLAIN}-{first}")).is_some(), "its chip is drawn");
    rt.update(|s, _| s.open_msg_menu(Pane::Main, PLAIN, (320.0, 300.0), None));
    settle(&mut rt);
    tap(&mut rt, &format!("msg-menu-react-{first}"));
    assert!(rt.state.ui.layers.msg_menu.is_none());
    assert!(reactions(&rt, PLAIN).is_empty(), "the same reaction in the menu takes it back");
}

#[test]
fn elsewhere_a_reaction_changes_nothing_and_the_toast_says_why() {
    let mut s = showcase();
    s.jump_to_message(Pane::Main, FIRST);
    let mut rt = shown(s);
    let before = reactions(&rt, FIRST);
    tap(&mut rt, &format!("rx-{FIRST}-like"));
    assert_eq!(reactions(&rt, FIRST), before, "not taken back");
    let toast = rt.state.notice_text().unwrap_or_default().to_owned();
    assert!(toast.starts_with("Reaction not taken back") && toast.contains("only reads") && toast.contains("notes chat"), "{toast}");
    rt.update(|s, _| s.toggle_reaction(Pane::Main, FIRST, "heart", true));
    assert_eq!(reactions(&rt, FIRST), before, "nor reacted");
}

#[test]
fn resting_on_a_chip_others_reacted_with_lists_who_did() {
    let mut rt = shown(reacted());
    // The scene opens it already; start from the pointer away.
    rt.update(|s, _| s.ui.reacts.people = Default::default());
    settle(&mut rt);
    assert!(rt.find("reaction-people").is_none());
    let chip = element(&rt, &format!("rx-{FIRST}-like")).rect;
    rt.pointer_move(chip[0] + 4.0, chip[1] + chip[3] / 2.0);
    rt.frame(1.0 / 60.0);
    assert!(rt.find("reaction-people").is_none(), "a brush across opens nothing");
    for _ in 0..30 {
        rt.frame(1.0 / 60.0);
    }
    settle(&mut rt);
    let names: Vec<String> = rt.elements().into_iter().filter(|e| e.key.as_deref() == Some("reacted-name")).filter_map(|e| e.text).collect();
    assert_eq!(names, ["You", "Clara Whitmore", "Oliver Sterling"]);
    let list = element(&rt, "reaction-people").rect;
    assert!(list[1] + list[3] <= chip[1] + 0.5, "over the chip: {list:?} above {chip:?}");
    assert_eq!(rt.state.reacted(Pane::Main, FIRST, "heart"), vec![("fx-priya".to_owned(), "Camille Durand".to_owned())], "♥: Camille alone");
}

#[test]
fn the_emoji_picker_searches_and_enter_picks_its_first_match() {
    let mut rt = shown(notes());
    rt.update(|s, _| {
        s.on_user_properties(Ok(serde_json::json!({ "recentReactions": "[\"heart\",\"fire\"]" })));
    });
    hover(&mut rt, PLAIN);
    tap(&mut rt, &format!("bar-react-{PLAIN}"));
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::ReactionPicker));
    assert!(rt.state.ui.reacts.picker.search.focused, "the keyboard is in its search");
    let titles: Vec<String> = rt.state.picker_rows().iter().filter_map(|r| if let PickerRow::Header(t) = r { Some(t.clone()) } else { None }).collect();
    assert_eq!(titles, ["Recent", "Custom emoji", "Emoji"], "recent, custom, then Teams' table before any catalog");
    let picker = element(&rt, "reaction-picker").rect;
    let react = element(&rt, &format!("bar-react-{PLAIN}")).rect;
    assert!(picker[1] >= react[1] + react[3] || picker[1] + picker[3] <= react[1], "beside the button it came from: {picker:?} {react:?}");
    assert!(rt.find("emoji-heart").is_some(), "the recent reactions' cells");

    typed(&mut rt, "laugh");
    settle(&mut rt);
    let first = rt.state.picker_rows().iter().find_map(|r| if let PickerRow::Cells(k) = r { k.first().cloned() } else { None });
    assert_eq!(first.as_deref(), Some("laugh"));
    let cell = element(&rt, "emoji-laugh");
    assert_eq!((cell.role, cell.label.as_deref()), ("button", Some("laugh")));
    assert!(!cell.focusable && rt.state.ui.reacts.picker.search.focused);
    press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), None, "it closes");
    assert_eq!(reactions(&rt, PLAIN), vec![("laugh".to_owned(), 1, true)], "and the message has it");
}

#[test]
fn escape_or_a_press_off_it_closes_the_picker_and_a_cell_picks() {
    let mut rt = shown(notes());
    recent_like(&mut rt);
    rt.update(|s, _| s.open_reaction_picker(Pane::Main, PickerFor::Message(PLAIN.to_owned()), "sidebar-filter".to_owned()));
    settle(&mut rt);
    typed(&mut rt, "fire");
    press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), None, "Escape from its search closes it");

    rt.update(|s, _| s.open_reaction_picker(Pane::Main, PickerFor::Message(PLAIN.to_owned()), "sidebar-filter".to_owned()));
    settle(&mut rt);
    let panel = element(&rt, "reaction-picker").rect;
    let (x, y) = (panel[0] + panel[2] + 40.0, panel[1] + 10.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), None, "a press off it closes it");
    assert_eq!(reactions(&rt, PLAIN), Vec::new(), "and picks nothing");

    rt.update(|s, _| s.open_reaction_picker(Pane::Main, PickerFor::Message(PLAIN.to_owned()), "sidebar-filter".to_owned()));
    settle(&mut rt);
    // A press on the panel itself stays the panel's.
    let panel = element(&rt, "reaction-picker").rect;
    rt.pointer_move(panel[0] + 3.0, panel[1] + panel[3] - 3.0);
    rt.pointer_down(panel[0] + 3.0, panel[1] + panel[3] - 3.0);
    rt.pointer_up(panel[0] + 3.0, panel[1] + panel[3] - 3.0);
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::ReactionPicker));
    tap(&mut rt, "emoji-like");
    assert_eq!(rt.state.ui.layers.top(), None);
    assert_eq!(reactions(&rt, PLAIN), vec![("like".to_owned(), 1, true)]);
}

#[test]
fn the_picker_names_custom_emoji_without_their_media_ids() {
    let mut rt = shown(testing::emoji_chat());
    rt.update(|s, _| s.open_reaction_picker(Pane::Main, PickerFor::Composer, "sidebar-filter".to_owned()));
    settle(&mut rt);
    assert_eq!(element(&rt, "emoji-+custom").label.as_deref(), Some("Add custom emoji"));
    assert_eq!(element(&rt, &format!("emoji-{}", testing::FX_PARROT)).label.as_deref(), Some("fx_parrot"));
}

#[test]
fn the_composers_picker_hands_the_composer_what_is_picked() {
    let mut rt = shown(notes());
    recent_like(&mut rt);
    rt.update(|s, _| s.open_reaction_picker(Pane::Main, PickerFor::Composer, "sidebar-filter".to_owned()));
    settle(&mut rt);
    assert!(rt.state.m.read().emoji.typed("laugh") == "😆" && rt.state.m.read().emoji.typed("parrot;0-doc") == ":parrot:", "a glyph, or a custom emoji's shortcode");
    tap(&mut rt, "emoji-like");
    assert_eq!(rt.state.ui.layers.top(), None);
    let like = rt.state.m.read().emoji.typed("like");
    assert!(!like.is_empty());
    assert_eq!(rt.state.composer(Pane::Main).edit.text, rt.state.m.read().emoji.glyphs.marked(&like, "like"), "into the composer at its caret");
    assert_eq!(rt.state.notice_text(), None);
    assert!(reactions(&rt, PLAIN).is_empty(), "no message reacted to");
}

#[test]
fn the_gif_picker_searches_once_typing_pauses_and_drops_a_stale_answer() {
    let mut rt = shown(notes());
    rt.update(|s, _| s.open_gif_picker(Pane::Main, "sidebar-filter".to_owned()));
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::GifPicker));
    assert!(rt.find("gif-note").is_some(), "waiting for an answer");
    let trending = rt.state.ui.gifs.seq;
    typed(&mut rt, "c");
    rt.frame(0.1);
    typed(&mut rt, "a");
    rt.frame(0.2);
    assert_eq!(rt.state.ui.gifs.seq, trending + 2, "no search yet: typing hasn't paused");
    rt.frame(0.4);
    let searched = rt.state.ui.gifs.seq;
    assert_eq!(searched, trending + 3, "one search once it has");
    rt.update_if(move |s, _| s.on_gifs(trending, Ok(fixture_gifs(2))));
    settle(&mut rt);
    assert!(rt.state.ui.layers.gif_picker.as_ref().is_some_and(|p| p.gifs.is_empty()), "the older answer is dropped");
    rt.update_if(move |s, _| s.on_gifs(searched, Ok(fixture_gifs(5))));
    settle(&mut rt);
    for i in 0..5 {
        let tile = element(&rt, &format!("gif-{i}"));
        assert_eq!(tile.role, "button");
        assert_eq!(tile.label, Some(format!("Send GIF, Fixture GIF {i}")), "named before the preview loads");
        assert!(!tile.focusable && rt.state.ui.gifs.search.focused);
        assert_eq!(&tile.rect[2..], &[104.0, 104.0]);
    }
    // A tile's preview plays once its frames are in.
    rt.update(|s, _| s.ui.focused = true);
    let webp = Pic::Remote(fixture_gifs(1)[0].webp.clone());
    assert!(rt.state.m.read().media.holds(&webp), "its preview is asked for");
    let bytes = art::animated_gif("fx-tile", 120, 120, 3, 100);
    let fed = webp.clone();
    rt.update_if(move |s, _| s.on_picture(&fed, Ok(Some(bytes))));
    rt.state.m.read().media.wait_decoding();
    rt.frame(1.0 / 60.0);
    let at = rt.state.m.read().media.anims.frame(&webp);
    assert!(at.is_some());
    // A tenth of a second a frame: a sixth of a second on, the next one.
    for _ in 0..10 {
        rt.frame(1.0 / 60.0);
    }
    assert_ne!(rt.state.m.read().media.anims.frame(&webp), at, "it plays");
    // In the notes chat a tile is sent: the picker closes.
    tap(&mut rt, "gif-1");
    assert_eq!(rt.state.ui.layers.top(), None);
    assert_eq!(rt.state.notice_text(), None);
    assert!(!rt.state.m.read().media.anims.any_in_view(), "its tiles stop with it");
}

#[test]
fn a_search_after_the_trending_gifs_asks_for_its_own_previews() {
    // Augie, 2026-12-11: "gif search isn't working?", a grid of empty
    // tiles under "he's right you know". The grid asked for previews as
    // the rows on screen changed, and a search's answer over the trending
    // GIFs is the same rows of other GIFs.
    let mut rt = shown(notes());
    rt.update(|s, _| s.open_gif_picker(Pane::Main, "sidebar-filter".to_owned()));
    settle(&mut rt);
    let trending = rt.state.ui.gifs.seq;
    rt.update_if(move |s, _| s.on_gifs(trending, Ok(fixture_gifs(12))));
    settle(&mut rt);
    assert!(rt.state.m.read().media.holds(&Pic::Remote(fixture_gifs(1)[0].webp.clone())), "the trending previews are asked for");
    typed(&mut rt, "right");
    rt.frame(0.4);
    let searched = rt.state.ui.gifs.seq;
    let found: Vec<_> = fixture_gifs(12).into_iter().map(|mut gif| {
        gif.webp = gif.webp.replace("fx-", "found-");
        gif.url = gif.url.replace("fx-", "found-");
        gif
    }).collect();
    let first = Pic::Remote(found[0].webp.clone());
    rt.update_if(move |s, _| s.on_gifs(searched, Ok(found)));
    settle(&mut rt);
    assert!(rt.state.m.read().media.holds(&first), "and so are the search's");
}

#[test]
fn elsewhere_a_gif_isnt_sent_and_the_toast_says_why() {
    let mut rt = shown(showcase());
    rt.update(|s, _| s.open_gif_picker(Pane::Main, "sidebar-filter".to_owned()));
    let seq = rt.state.ui.gifs.seq;
    rt.update_if(move |s, _| s.on_gifs(seq, Ok(fixture_gifs(3))));
    settle(&mut rt);
    tap(&mut rt, "gif-0");
    assert_eq!(rt.state.ui.layers.top(), None);
    assert!(rt.state.notice_text().is_some_and(|t| t.starts_with("GIF not sent") && t.contains("Nothing was sent")), "{:?}", rt.state.notice_text());
}

#[test]
fn a_smile_reaction_is_the_smiling_face_not_a_heart() {
    // Teams' emoticon catalog's "smile", as the phone app sends it (the
    // GPUI app's ef79d74), on a message newer than the fixtures'.
    const MIRA: &str = "19:fx-me_fx-mira@unq.gbl.spaces";
    const SMILED: &str = "1793300000000";
    let mut state = testing::fixtures();
    state.m.write().me = testing::fixture_me();
    let mut rt = shown(state);
    tap(&mut rt, &format!("c-{MIRA}"));
    settle(&mut rt);
    let message = json!({
        "id": SMILED, "type": "Message", "messagetype": "RichText/Html",
        "from": "https://x/v1/users/ME/contacts/8:orgid:fx-mira", "imdisplayname": "Sloane Avery",
        "content": "<p>Shipped</p>", "composetime": "2026-10-29T10:00:00.000Z",
        "properties": {"emotions": [{"key": "smile", "users": [{"mri": "8:orgid:fx-me", "time": 1, "value": "1"}]}]}
    });
    let messages = serde_json::from_value(json!([message])).unwrap_or_else(|e| panic!("a message: {e}"));
    let page = MessagesPage { messages, sync_state: None, backward_link: None };
    rt.update_if(|s, _| s.on_page(Pane::Main, MIRA, false, Ok(page)));
    settle(&mut rt);
    assert_eq!(reactions(&rt, SMILED), vec![("smile".to_owned(), 1, true)]);
    let chip = format!("rx-{SMILED}-smile");
    assert!(rt.find(&chip).is_some(), "its chip");
    assert!(rt.find(&format!("rx-{SMILED}-heart")).is_none(), "not a heart's");
    let path = element(&rt, &chip).path;
    let faces: Vec<String> = rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{path}/"))).filter_map(|e| e.text).collect();
    assert!(faces.iter().any(|f| f == "🙂"), "the smiling face until its art comes: {faces:?}");
    assert!(rt.state.m.read().media.holds(&Pic::Reaction("smile".to_owned())), "its own art wanted from Teams' catalog");
}

#[test]
fn a_failed_gif_search_says_so() {
    let mut rt = shown(notes());
    rt.update(|s, _| s.open_gif_picker(Pane::Main, "sidebar-filter".to_owned()));
    let seq = rt.state.ui.gifs.seq;
    rt.update_if(move |s, _| s.on_gifs(seq, Err(anyhow::anyhow!("timed out"))));
    settle(&mut rt);
    let words: Vec<String> = rt.elements().into_iter().filter(|e| e.path.contains("gif-")).filter_map(|e| e.text).collect();
    assert!(!words.iter().any(|w| w.starts_with("Loading")), "{words:?}");
}

#[test]
fn pinned_quick_reactions_drag_replace_add_and_remove_in_settings_and_hover_bar() {
    let mut rt = shown(notes());
    // Default is the classic 6 pinned quick reactions.
    hover(&mut rt, PLAIN);
    for i in 0..6 {
        assert!(rt.find(&format!("bar-rx{i}")).is_some(), "default bar has slot {i}");
    }
    assert!(rt.find("bar-rx6").is_none());

    // Open Settings > General and verify the single Quick reactions dock.
    rt.update(|s, _| s.show_settings_page(teams_rune::SettingsPage::General));
    settle(&mut rt);
    assert!(rt.find("row-quick-reactions-list").is_some());
    assert!(rt.find("quick-react-add").is_some());
    rt.update(|_, tx| tx.scroll_into_view("quick-react-strip"));
    settle(&mut rt);

    // Inline + tile opens the emoji picker over Settings and appends a pinned reaction.
    tap(&mut rt, "quick-react-add");
    assert!(rt.find("reaction-picker").is_some(), "emoji picker opens over Settings");
    typed(&mut rt, "fire");
    press(&mut rt, Key::Enter, Mods::default());
    assert!(rt.find("reaction-picker").is_none(), "picker closes after pick");
    assert!(rt.state.settings_open(), "Settings stays open after picking");
    assert_eq!(rt.state.m.read().prefs.quick_reactions_pinned.len(), 7);

    // Start from 3 known pins for deterministic drag, replace, and remove checks.
    rt.update(|s, _| {
        s.m.write().prefs.quick_reactions_pinned = vec!["like".into(), "heart".into(), "laugh".into()];
    });
    settle(&mut rt);

    // Drag "laugh" (slot 2) left across 2 slots to slot 0.
    let start = element(&rt, "quick-react-pin-laugh").rect;
    let cx = start[0] + start[2] * 0.5;
    let cy = start[1] + start[3] * 0.5;
    rt.pointer_down(cx, cy);
    rt.frame(1.0 / 60.0);
    rt.pointer_move(cx - 92.0, cy);
    rt.frame(1.0 / 60.0);
    assert!(rt.find("quick-pin-drag-ghost").is_some(), "lifted drag ghost appears while dragging");
    rt.pointer_up(cx - 92.0, cy);
    settle(&mut rt);
    assert!(rt.find("quick-pin-drag-ghost").is_none(), "drag ghost clears on release");
    assert_eq!(
        rt.state.m.read().prefs.quick_reactions_pinned,
        vec!["laugh".to_owned(), "like".to_owned(), "heart".to_owned()],
        "drag-and-drop reorders pinned reactions live"
    );

    // Click slot 1 ("like") without dragging to replace it in place with "clappinghands".
    tap(&mut rt, "quick-react-pin-like");
    assert!(rt.find("reaction-picker").is_some(), "clicking a pinned tile opens picker to replace it");
    typed(&mut rt, "applause");
    press(&mut rt, Key::Enter, Mods::default());
    assert!(rt.find("reaction-picker").is_none());
    assert_eq!(
        rt.state.m.read().prefs.quick_reactions_pinned,
        vec!["laugh".to_owned(), "clappinghands".to_owned(), "heart".to_owned()],
        "picking from a slot replaces that slot in place"
    );

    // Hover slot 2 ("heart") to reveal its corner remove badge, then tap it.
    let heart = element(&rt, "quick-react-pin-heart").rect;
    rt.pointer_move(heart[0] + heart[2] * 0.5, heart[1] + heart[3] * 0.5);
    settle(&mut rt);
    assert!(rt.find("quick-react-remove-2").is_some(), "hovering a tile reveals its remove badge");
    tap(&mut rt, "quick-react-remove-2");
    assert_eq!(
        rt.state.m.read().prefs.quick_reactions_pinned,
        vec!["laugh".to_owned(), "clappinghands".to_owned()],
    );

    rt.update(|s, _| s.close_settings());
    settle(&mut rt);
    hover(&mut rt, PLAIN);
    assert_eq!(element(&rt, "bar-rx0").label.as_deref(), Some("laugh"));
    assert_eq!(element(&rt, "bar-rx1").label.as_deref(), Some("clappinghands"));
    assert!(rt.find("bar-rx2").is_none(), "hover bar shows only pinned reactions in fixed order");
}

#[test]
fn public_emoji_cache_dir_serves_fluent_reactions_without_reading_private_images() {
    let dir = std::env::temp_dir().join(format!("teams-emoji-cache-test-{}", std::process::id()));
    if dir.exists() {
        std::fs::remove_dir_all(&dir).unwrap_or_else(|e| panic!("clean emoji dir: {e}"));
    }
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("emoji dir: {e}"));
    let png = art::emoji(40);
    let react_pic = Pic::Reaction("fire".to_owned());
    let avatar_pic = Pic::Avatar("fx-private".to_owned());
    let custom_pic = Pic::CustomEmoji("custom;doc-1".to_owned());
    for pic in [&react_pic, &avatar_pic, &custom_pic] {
        let name = pic.cache_name().unwrap_or_default();
        let file = dir.join(teams_core::store::conv_key(&name));
        std::fs::write(&file, &png).unwrap_or_else(|e| panic!("write {name}: {e}"));
    }
    let mut media = teams_rune::Media::quiet(None, teams_rune::Limits::DEFAULT).with_emoji_dir(Some(dir.clone()));
    assert_eq!(media.want(&react_pic, 0.0), teams_rune::media::Want::Nothing, "public emoji decodes from emoji_dir");
    media.wait_decoding();
    let (changed, _) = media.take_decoded(0.0);
    assert!(changed && media.picture(&react_pic).is_some(), "public Fluent reaction loaded from emoji_dir");
    assert_eq!(media.want(&avatar_pic, 0.0), teams_rune::media::Want::Fetch, "private avatar never reads emoji_dir");
    assert_eq!(media.want(&custom_pic, 0.0), teams_rune::media::Want::Fetch, "tenant custom emoji never reads emoji_dir");
    std::fs::remove_dir_all(&dir).unwrap_or_else(|e| panic!("remove emoji dir: {e}"));
}
