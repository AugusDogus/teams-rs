//! A meeting's recording in the chat and its recap, offline over the
//! synthetic fixtures: the message's card with View recap, the Transcript
//! chip and the thumbnail; the recap over the window, its transcript read
//! from the service (offline, it says nothing was read; fed by hand, its
//! lines, searched by words or speaker); Play here over it, Escape closing
//! the video first; the downloads held where this copy writes no files.

use rune::{Key, Mods, Runtime};
use teams_rune::rec_scenes::{RECORDING_MSG, RECORDING_URL, notes_with_media, recap};
use teams_rune::recap::Load;
use teams_rune::testing::{self, element, keys, press, settle, tap};
use teams_rune::{Layer, Teams};

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

fn texts_in(rt: &Runtime<Teams>, key: &str) -> Vec<String> {
    let path = element(rt, key).path;
    rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{path}/"))).filter_map(|e| e.text).collect()
}

#[test]
fn the_card_opens_the_recap_whose_transcript_says_why_it_isnt_there_offline() {
    let mut rt = shown(notes_with_media());
    let card = format!("rec-card-{RECORDING_MSG}");
    assert!(rt.find(&card).is_some());
    let words = texts_in(&rt, &card);
    assert!(words.contains(&"Sync".to_owned()) && words.contains(&"View recap".to_owned()) && words.contains(&"Transcript".to_owned()), "{words:?}");
    assert!(words.iter().any(|w| w.ends_with("· 1:05")), "when and how long: {words:?}");
    // Each of its three opens the recap.
    for part in ["rec-recap-", "rec-chip-", "rec-tile-"] {
        tap(&mut rt, &format!("{part}{RECORDING_MSG}"));
        settle(&mut rt);
        assert_eq!(rt.state.ui.layers.top(), Some(Layer::Recap), "{part}");
        let r = rt.state.ui.layers.recap.clone().expect("open");
        assert_eq!(r.card.href, RECORDING_URL);
        assert_eq!(element(&rt, "recap-error-copy").role, "button");
        assert!(matches!(r.transcript, Load::Failed(ref why) if why.contains("offline")), "{:?}", r.transcript);
        press(&mut rt, Key::Escape, Mods::default());
        assert!(rt.state.ui.layers.recap.is_none());
    }
}

#[test]
fn narrow_recap_stacks_the_transcript_below_video_actions_and_scrolls_to_search() {
    let mut rt = testing::runtime_sized(recap(), (432.0, 480.0));
    settle(&mut rt);
    let [left, top, width, height] = element(&rt, "recap-body").rect;
    let [_, search, ..] = element(&rt, "recap-search").rect;
    for key in ["recap-player", "recap-play", "recap-watch", "recap-dl-video"] {
        let [x, y, w, h] = element(&rt, key).rect;
        assert!(h > 0.0 && x >= left && x + w <= left + width && y + h <= search, "{key}");
    }
    rt.update(|_, tx| tx.scroll_into_view("recap-search"));
    settle(&mut rt);
    let [_, y, _, h] = element(&rt, "recap-search").rect;
    assert!(y >= top && y + h <= top + height + 1.0);
}

#[test]
fn the_transcript_read_lists_its_lines_and_the_search_finds_words_or_a_speaker() {
    let mut rt = shown(recap());
    assert_eq!(keys(&rt, "recap-cue-"), ["recap-cue-0", "recap-cue-1", "recap-cue-2"]);
    let first = texts_in(&rt, "recap-cue-0");
    // Their initials (no picture of them is known), name, time and words.
    assert_eq!(first, ["HL", "Harper Lane", "0:00:03", "Morning, the build is green again."]);
    rt.update(|s, _| s.ui.recaps.search.replace_text("friday"));
    settle(&mut rt);
    assert_eq!(keys(&rt, "recap-cue-"), ["recap-cue-1"]);
    rt.update(|s, _| s.ui.recaps.search.replace_text("owen"));
    settle(&mut rt);
    assert_eq!(keys(&rt, "recap-cue-"), ["recap-cue-2"]);
    rt.update(|s, _| s.ui.recaps.search.replace_text("monday"));
    settle(&mut rt);
    assert!(keys(&rt, "recap-cue-").is_empty());
    assert!(texts_in(&rt, "recap-transcript").contains(&"Nothing matches.".to_owned()));
    // Read once: opened again, it isn't asked for again.
    press(&mut rt, Key::Escape, Mods::default());
    tap(&mut rt, &format!("rec-recap-{RECORDING_MSG}"));
    assert_eq!(rt.state.ui.layers.recap.as_ref().map(|r| r.transcript.clone()), Some(Load::Loaded));
    // And the search for one recording's words is not the next one's.
    settle(&mut rt);
    assert_eq!(keys(&rt, "recap-cue-").len(), 3);
}

#[test]
fn play_here_plays_it_over_the_recap_and_escape_closes_the_video_first() {
    let mut rt = shown(recap());
    tap(&mut rt, "recap-play");
    settle(&mut rt);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::VideoPlayer));
    assert!(rt.find("video-panel").is_some());
    press(&mut rt, Key::Escape, Mods::default());
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::Recap), "the video closed, the recap stays");
}

#[test]
fn tab_reaches_the_recap_actions_and_space_downloads_only_the_transcript() {
    let mut rt = shown(recap());
    rt.update(|_, tx| tx.focus("recap-play", true));
    settle(&mut rt);
    for key in ["recap-watch", "recap-dl-video", "recap-dl-vtt"] {
        press(&mut rt, Key::Tab, Mods::default());
        settle(&mut rt);
        assert!(element(&rt, key).focused, "{key}");
    }
    press(&mut rt, Key::Text(" ".into()), Mods::default());
    settle(&mut rt);
    assert!(rt.state.notice_text().is_some_and(|notice| notice.contains("Sync.vtt wasn't saved")));
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::Recap));
}

#[test]
fn downloads_are_held_where_this_copy_writes_no_files() {
    let mut rt = shown(recap());
    tap(&mut rt, "recap-dl-video");
    let notice = rt.state.notice_text().unwrap_or_default().to_owned();
    assert!(notice.contains("wasn't saved") && notice.contains("Sync.mp4"), "{notice}");
    tap(&mut rt, "recap-dl-vtt");
    let notice = rt.state.notice_text().unwrap_or_default().to_owned();
    assert!(notice.contains("Sync.vtt wasn't saved"), "{notice}");
}

#[test]
fn recap_keeps_video_actions_beside_the_transcript_in_a_small_window() {
    let mut rt = testing::runtime_sized(recap(), (720.0, 480.0));
    settle(&mut rt);
    let [_, top, _, height] = element(&rt, "recap-body").rect;
    let [transcript, ..] = element(&rt, "recap-search").rect;
    for key in ["recap-player", "recap-play", "recap-watch", "recap-dl-video"] {
        let [x, y, w, h] = element(&rt, key).rect;
        assert!(h > 0.0 && x + w <= transcript && y + h <= top + height, "{key}: {x},{y} {w}x{h}");
    }
}

#[test]
fn recap_masks_service_errors_before_display_and_copy() {
    let mut rt = shown(recap());
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    rt.update_if(|s, _| s.on_recap_transcript(RECORDING_URL, Err(anyhow::anyhow!("Private recording folder"))));
    settle(&mut rt);
    assert!(texts_in(&rt, "recap-transcript").iter().any(|line| line.contains("Private recording folder")));
    rt.update(|s, _| s.m.write().prefs.streamer_mode = true);
    settle(&mut rt);
    let masked = element(&rt, "recap-error").text.expect("masked error");
    assert!(masked.contains("hidden in streamer mode") && !masked.contains("Private recording folder"));
    tap(&mut rt, "recap-error-copy");
    assert_eq!(clipboard.text().as_deref(), Some(&masked));
}

#[test]
fn streamer_mode_hides_cached_thumbnails_in_the_message_and_open_recap() {
    let mut rt = shown(recap());
    let tile = format!("rec-tile-{RECORDING_MSG}");
    let has_image = |rt: &Runtime<Teams>, key: &str| {
        let path = element(rt, key).path;
        rt.elements().iter().any(|e| e.path.starts_with(&path) && e.role == "image")
    };
    for visible in [true, false, true] {
        rt.update(|s, _| s.m.write().prefs.streamer_mode = !visible);
        settle(&mut rt);
        for key in [tile.as_str(), "recap-player"] {
            assert_eq!(has_image(&rt, key), visible, "{key}");
        }
    }
}
