//! The Recordings view over invented recordings (written to a temporary
//! directory as the recorder writes calls) with a fake player whose clock
//! is moved by hand: the cards newest first with where each transcript
//! is; opening one (its stage, tiles and transcript) and Back; the
//! transcript and the tiles following the player's clock, a line's time
//! playing from there; the transcription queue's states on the cards and
//! the open recording; Transcribe held where this copy writes no files;
//! the player stopping when the view is left; teams-call's own players
//! (a recording's, and the synthetic clip's pictures as NV12).
#![cfg(feature = "calls")]

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use rune::Runtime;
use teams_call::transcribe::Progress;
use teams_model::AppView;
use teams_rune::rec_scenes::{CLIP, recording_at, recordings};
use teams_rune::recordings::card_key;
use teams_rune::testing::{self, element, keys, settle, tap, tap_label};
use teams_rune::video::{FakeClock, Source, VideoPlayer};
use teams_rune::{Pane, Teams};

const DESIGN: &str = "2026-10-28 09.30 Design sync";
const STANDUP: &str = "2026-10-27 14.00 Standup";
const ONE_ON_ONE: &str = "2026-10-21 11.15 Project check-in";

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

fn texts_in(rt: &Runtime<Teams>, key: &str) -> Vec<String> {
    let path = element(rt, key).path;
    rt.elements().into_iter().filter(|e| e.path.starts_with(&format!("{path}/"))).filter_map(|e| e.text).collect()
}

/// A card's status line.
fn status(rt: &Runtime<Teams>, id: &str) -> String {
    let card = element(rt, &card_key(id)).path;
    rt.elements().into_iter().find(|e| e.path.starts_with(&card) && e.key.as_deref() == Some("rec-status")).and_then(|e| e.label).unwrap_or_default()
}

fn ticks(rt: &mut Runtime<Teams>, n: usize) {
    for _ in 0..n {
        rt.frame(0.1);
    }
}

fn lit(rt: &Runtime<Teams>) -> Vec<String> {
    let Some(e) = rt.state.recording(DESIGN).cloned() else { return Vec::new() };
    rt.state.recording_tiles(&e, rt.state.recording_at(DESIGN)).into_iter().filter(|t| t.ring).map(|t| t.name).collect()
}

fn playing(at: Duration) -> (Runtime<Teams>, FakeClock) {
    let (s, clock) = recording_at(at);
    let mut rt = testing::runtime(s);
    ticks(&mut rt, 2);
    (rt, clock)
}

#[test]
fn a_recording_can_slow_down_without_moving_the_transcript() {
    let (mut rt, clock) = playing(Duration::from_secs(4));
    let cue = rt.state.recording_cue(DESIGN);
    tap(&mut rt, "video-rate-trigger");
    settle(&mut rt);
    tap_label(&mut rt, "option", "0.5×");
    settle(&mut rt);
    assert_eq!(clock.state().speed, teams_model::call::PlaybackSpeed::Half);
    assert_eq!(rt.state.recording_cue(DESIGN), cue);
}

#[test]
fn the_recording_controls_and_transcript_fit_together_on_resize() {
    let (mut rt, _clock) = playing(Duration::from_secs(4));
    for width in [720.0, 1100.0] {
        rt.set_viewport((width, 480.0), 1.0);
        settle(&mut rt);
        let controls = element(&rt, "video-controls").rect;
        let transcript = element(&rt, "rec-transcript").rect;
        let slider = element(&rt, "video-scrub").rect;
        let volume = element(&rt, "video-volume").rect;
        assert!(slider[2] > 16.0 && volume[0] + volume[2] <= controls[0] + controls[2]);
        assert!(transcript[3] > 100.0);
        if width == 720.0 {
            assert!(controls[1] + controls[3] <= transcript[1]);
        } else {
            assert!(controls[0] + controls[2] <= transcript[0]);
        }
    }
}

#[test]
fn a_narrow_recording_scrolls_to_the_last_participant() {
    let (mut rt, _clock) = playing(Duration::from_secs(4));
    rt.update(|s, _| {
        let e = s.ui.recordings.entries.iter_mut().find(|e| e.id == DESIGN).unwrap();
        e.participants.extend(["Felix Calder", "Julian Ashford", "Nora Ellison", "Henry Langford"].map(str::to_owned));
    });
    rt.set_viewport((720.0, 480.0), 1.0);
    settle(&mut rt);
    let last = element(&rt, "rec-tile-6");
    assert!(last.visible[2] < last.rect[2]);
    let [x, y, w, h] = element(&rt, "rec-strip").rect;
    let (x, y) = (x + w / 2.0, y + h / 2.0);
    rt.pointer_move(x, y);
    rt.wheel_event(rune::WheelEvent::new(-400.0, 0.0).at(x, y));
    settle(&mut rt);
    let last = element(&rt, "rec-tile-6");
    assert!((last.visible[2] - last.rect[2]).abs() < 0.5);
    let before = rt.state.recording_player(DESIGN).unwrap().shown.playing;
    tap(&mut rt, "overflow-start");
    settle(&mut rt);
    assert!(element(&rt, "rec-tile-6").rect[0] > last.rect[0]);
    assert_eq!(rt.state.recording_player(DESIGN).unwrap().shown.playing, before);
}

#[test]
fn the_recordings_default_to_a_list_and_can_switch_to_cards() {
    let mut rt = shown(recordings());
    assert!(rt.find("recordings-list").is_some());
    assert_eq!(keys(&rt, "rec-card-"), [card_key(DESIGN), card_key(STANDUP), card_key(ONE_ON_ONE)]);
    assert!(texts_in(&rt, &card_key(DESIGN)).iter().any(|line| line == "6 sec · With Harper, Owen"));
    assert!(status(&rt, DESIGN).is_empty());
    tap_label(&mut rt, "radio", "Grid");
    settle(&mut rt);
    assert!(rt.find("recordings-grid").is_some());
    assert_eq!(keys(&rt, "rec-card-"), [card_key(DESIGN), card_key(STANDUP), card_key(ONE_ON_ONE)]);
    let card = texts_in(&rt, &card_key(DESIGN));
    assert_eq!(card[0], "Design sync");
    assert!(card[1].ends_with("· 0:06 · 3 people"), "{card:?}");
    assert!(status(&rt, DESIGN).is_empty());
    assert_eq!(status(&rt, STANDUP), "No transcript");
    assert!(rt.state.m.read().media.picture(&teams_rune::Pic::Local(rt.state.ui.recordings.root.join(DESIGN).join("share.png").to_string_lossy().into_owned())).is_some(), "the share's picture drawn");
}

#[test]
fn a_shares_picture_written_after_the_listing_shows_at_a_later_one() {
    // A call being recorded lists before its share begins; the recorder
    // writes the share's picture at its first keyframe.
    let mut rt = shown(recordings());
    let root = rt.state.ui.recordings.root.clone();
    let pic = teams_rune::Pic::Local(root.join(STANDUP).join("share.png").to_string_lossy().into_owned());
    assert!(rt.state.m.read().media.picture(&pic).is_none(), "no share yet");
    std::fs::copy(root.join(DESIGN).join("share.png"), root.join(STANDUP).join("share.png")).unwrap_or_else(|e| panic!("{e}"));
    ticks(&mut rt, 60);
    rt.update(|s, _| s.m.read().media.wait_decoding());
    ticks(&mut rt, 1);
    assert!(rt.state.m.read().media.picture(&pic).is_some(), "drawn once it is there");
}

#[test]
fn a_card_opens_its_recording_and_back_goes_to_the_cards() {
    let mut rt = shown(recordings());
    tap(&mut rt, &card_key(DESIGN));
    rt.update(|s, _| s.wait_talk(DESIGN));
    settle(&mut rt);
    assert_eq!(rt.state.ui.recordings.open.as_deref(), Some(DESIGN));
    assert!(rt.find("recording").is_some() && rt.find("recordings-list").is_none());
    assert_eq!(keys(&rt, "rec-cue-"), ["rec-cue-0", "rec-cue-1", "rec-cue-2"]);
    assert_eq!(keys(&rt, "rec-tile-"), ["rec-tile-0", "rec-tile-1", "rec-tile-2"]);
    let named: Vec<String> = (0..3).flat_map(|n| texts_in(&rt, &format!("rec-tile-{n}"))).filter(|t| ["Theo Hartley", "Harper Lane", "Owen Hale"].contains(&t.as_str())).collect();
    assert_eq!(named, ["Theo Hartley", "Harper Lane", "Owen Hale"], "us first");
    // teams-call's player, paused at the start.
    let player = rt.state.recording_player(DESIGN).map(|v| v.shown);
    assert!(player.is_some_and(|s| !s.playing && s.duration_ms == 6_000), "{player:?}");
    assert_eq!(element(&rt, "video-time").text.as_deref(), Some("0:00 / 0:06"));
    tap(&mut rt, "rec-back");
    settle(&mut rt);
    assert!(rt.state.ui.recordings.open.is_none() && rt.find("recordings-list").is_some());
    assert!(rt.state.ui.layers.video_player.is_none(), "the player stopped");
    // One without a transcript, and one whose transcript has nothing.
    tap(&mut rt, &card_key(STANDUP));
    settle(&mut rt);
    assert!(texts_in(&rt, "rec-transcript").iter().any(|t| t.starts_with("No transcript yet.")));
    assert!(rt.find("rec-transcribe").is_some());
    tap(&mut rt, "rec-back");
    tap(&mut rt, &card_key(ONE_ON_ONE));
    settle(&mut rt);
    assert!(texts_in(&rt, "rec-transcript").contains(&"Nothing was said that the model could make out.".to_owned()));
}

#[test]
fn the_transcript_and_the_tiles_follow_the_players_clock() {
    let (mut rt, clock) = playing(Duration::ZERO);
    assert_eq!(rt.state.recording_cue(DESIGN), None, "nothing lit before it plays");
    clock.set(|c| {
        c.playing = true;
        c.position = Duration::from_millis(2_500);
    });
    ticks(&mut rt, 1);
    assert_eq!(rt.state.recording_cue(DESIGN), Some(1));
    assert_eq!(rt.state.ui.recordings.followed, Some(1), "brought to the top");
    assert_eq!(lit(&rt), ["Theo Hartley"], "we were talking");
    clock.set(|c| c.position = Duration::from_millis(4_600));
    ticks(&mut rt, 1);
    assert_eq!(rt.state.recording_cue(DESIGN), Some(2));
    assert_eq!(lit(&rt), ["Owen Hale"], "the dominant speaker, while the others' sound was on");
    assert_eq!(element(&rt, "video-time").text.as_deref(), Some("0:04 / 0:06"));
    clock.set(|c| c.position = Duration::from_millis(500));
    ticks(&mut rt, 1);
    assert_eq!(lit(&rt), ["Harper Lane"]);
    // A line's time plays from there.
    clock.set(|c| c.playing = false);
    let seek = element(&rt, "rec-seek-2");
    assert_eq!(seek.role, "button");
    assert!(seek.label.as_deref().unwrap().contains("Owen Hale"));
    rt.update(|_, tx| tx.focus("rec-seek-1", true));
    ticks(&mut rt, 2);
    testing::press(&mut rt, rune::Key::Enter, rune::Mods::default());
    assert_eq!(clock.state().seeks.last().copied(), Some(Duration::from_secs(2)));
    tap(&mut rt, "rec-seek-2");
    let state = clock.state();
    assert_eq!((state.seeks.last().copied(), state.playing), (Some(Duration::from_secs(4)), true));
}

#[test]
fn the_cards_and_the_open_recording_follow_the_transcription_queue() {
    let mut s = recordings();
    let queue: Rc<RefCell<HashMap<PathBuf, Progress>>> = Rc::default();
    let read = queue.clone();
    s.ui.recordings.queue_of = Rc::new(move |dir| read.borrow().get(dir).cloned());
    let dir = s.ui.recordings.root.join(STANDUP);
    let mut rt = shown(s);
    let set = |rt: &mut Runtime<Teams>, p: Option<Progress>| {
        match p {
            Some(p) => queue.borrow_mut().insert(dir.clone(), p),
            None => queue.borrow_mut().remove(&dir),
        };
        ticks(rt, 5);
    };
    set(&mut rt, Some(Progress::Queued));
    assert_eq!(status(&rt, STANDUP), "Waiting to transcribe");
    set(&mut rt, Some(Progress::Downloading(3 << 20, 487 << 20)));
    assert_eq!(status(&rt, STANDUP), "Downloading the speech model, 3 of 511 MB");
    set(&mut rt, Some(Progress::Transcribing(40)));
    assert_eq!(status(&rt, STANDUP), "Transcribing, 40%");
    // Open, the header says where it is in place of Transcribe.
    tap(&mut rt, &card_key(STANDUP));
    ticks(&mut rt, 2);
    // A kit Progress, which says what it is doing as its label.
    assert_eq!(element(&rt, "rec-progress").label.as_deref(), Some("Transcribing, 40%"));
    assert!(rt.find("rec-transcribe").is_none());
    assert!(texts_in(&rt, "rec-transcript").contains(&"The transcript shows here when it is made.".to_owned()));
    set(&mut rt, Some(Progress::Failed("the speech model didn't come".into())));
    assert!(texts_in(&rt, "rec-transcribe").contains(&"Try again".to_owned()));
    assert!(texts_in(&rt, "rec-transcript").contains(&"the speech model didn't come".to_owned()));
    assert_eq!(element(&rt, "rec-transcript-copy").role, "button");
    // Written: the transcript is read as the queue lets it go.
    let written = rt.state.ui.recordings.root.join(STANDUP).join("transcript.vtt");
    std::fs::write(&written, "WEBVTT\n\n1\n00:00:00.000 --> 00:00:01.000\n<v Harper Lane>Short one today.</v>\n").unwrap_or_else(|e| panic!("{e}"));
    set(&mut rt, None);
    assert_eq!(keys(&rt, "rec-cue-"), ["rec-cue-0"]);
    assert!(texts_in(&rt, "rec-transcribe").contains(&"Transcribe again".to_owned()));
    tap(&mut rt, "rec-back");
    ticks(&mut rt, 1);
    assert!(status(&rt, STANDUP).is_empty());
}

#[test]
fn transcribe_is_held_where_this_copy_writes_no_files() {
    let mut rt = shown(recordings());
    tap(&mut rt, &card_key(STANDUP));
    settle(&mut rt);
    tap(&mut rt, "rec-transcribe");
    let notice = rt.state.notice_text().unwrap_or_default().to_owned();
    assert!(notice.starts_with("Transcribing wasn't started") && notice.contains("writes no files"), "{notice}");
    assert!(rt.state.ui.recordings.queue.is_empty(), "nothing queued");
    assert!(!rt.state.ui.recordings.root.join(STANDUP).join("transcript.vtt").exists());
}

#[test]
fn leaving_the_view_stops_the_recording_playing() {
    let (mut rt, _clock) = playing(Duration::from_secs(1));
    assert!(rt.state.recording_player(DESIGN).is_some());
    rt.update(|s, _| s.show_view(AppView::Chat));
    ticks(&mut rt, 5);
    assert!(rt.state.ui.layers.video_player.is_none());
    assert!(!rt.state.ui.recordings.ticking, "its tick stopped too");
    // Back in the view, the recording still open plays again, paused at
    // its start, as the GPUI app's view puts its player back.
    rt.update(|s, _| s.show_view(AppView::Recordings));
    ticks(&mut rt, 2);
    assert_eq!(rt.state.ui.recordings.open.as_deref(), Some(DESIGN));
    let player = rt.state.recording_player(DESIGN).expect("its player, back");
    assert!(!player.shown.playing, "paused");
    assert_eq!(rt.state.recording_at(DESIGN), 0, "at its start");
    // A shared video taking the player, then the view shown again: the
    // same.
    rt.update(|s, _| {
        s.ui.layers.video_player = Some(VideoPlayer::new(Source::Share { url: "https://fx.invalid/clip.mp4".into(), pane: Pane::Main, msg: "fx".into() }, String::new(), None, true));
        s.show_view(AppView::Chat);
        s.show_view(AppView::Recordings);
    });
    ticks(&mut rt, 2);
    assert!(rt.state.recording_player(DESIGN).is_some(), "the recording's player again, not the shared video's");
}

#[test]
fn the_synthetic_clip_plays_its_pictures_to_the_surface_as_nv12() {
    let v = VideoPlayer::new(Source::Recording(String::new()), String::new(), None, true);
    let mut player = teams_rune::video::player::open_bytes(CLIP.to_vec(), &v.surface, &v.pictured).unwrap_or_else(|e| panic!("{e}"));
    player.set_muted(true);
    let started = std::time::Instant::now();
    while v.pictured.last() == 0 && started.elapsed() < Duration::from_secs(5) {
        assert_eq!(player.error(), None);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(v.pictured.last() > 0, "a picture reached the surface");
    assert_eq!(v.surface.last_error(), None);
    assert!((2_900..=3_100).contains(&(player.duration().as_millis() as u64)), "{:?}", player.duration());
    std::thread::sleep(Duration::from_millis(600));
    assert!(player.position() >= Duration::from_millis(300), "the clock moved: {:?}", player.position());

    // This undrawn surface is throttled by now. The one picture from a
    // paused seek still has to reach it, or it will keep the old frame.
    player.pause();
    let before = v.pictured.count();
    player.seek(Duration::from_millis(2150));
    let started = std::time::Instant::now();
    while v.pictured.count() == before && started.elapsed() < Duration::from_secs(3) {
        assert_eq!(player.error(), None);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(v.pictured.count() > before, "the paused preview reached the surface");
    assert!(!player.is_playing());
    assert_eq!(player.position(), Duration::from_millis(2150));
}

#[test]
fn long_playback_errors_keep_copy_and_the_transcript_in_reach() {
    let mut s = recordings();
    let why = "Could not decode the recording. ".repeat(50);
    s.open_recording_with(DESIGN, Err(why.clone()));
    let mut rt = testing::runtime_sized(s, (720.0, 480.0));
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    settle(&mut rt);
    let copy = element(&rt, "rec-error-copy");
    assert_eq!(copy.visible, copy.rect);
    assert!(element(&rt, "rec-transcript").visible[3] > 100.0);
    tap(&mut rt, "rec-error-copy");
    assert_eq!(element(&rt, "rec-error-copy").label.as_deref(), Some("Copied"));
    let expected = format!("Cannot play this recording: {why}");
    assert_eq!(clipboard.text().as_deref().map(String::as_str), Some(expected.as_str()));
}

#[test]
fn streamer_mode_hides_cached_screen_shares_in_both_recording_layouts() {
    let mut rt = shown(recordings());
    for layout in ["List", "Grid"] {
        tap_label(&mut rt, "radio", layout);
        for visible in [true, false, true] {
            rt.update(|s, _| s.m.write().prefs.streamer_mode = !visible);
            settle(&mut rt);
            let path = element(&rt, &card_key(DESIGN)).path;
            let share = rt.elements().iter().any(|e| e.path.starts_with(&path) && e.key.as_deref() == Some("rec-share-preview"));
            assert_eq!(share, visible, "{layout}");
        }
    }
}

#[test]
fn grid_tiles_announce_their_details_and_open_on_enter() {
    let mut rt = shown(recordings());
    tap_label(&mut rt, "radio", "Grid");
    settle(&mut rt);
    let key = card_key(STANDUP);
    let tile = element(&rt, &key);
    assert!(tile.focusable);
    let ready = element(&rt, &card_key(DESIGN));
    assert_eq!(tile.rect[3], ready.rect[3], "the status line keeps its place");
    let label = tile.label.unwrap_or_default();
    assert!(label.contains("Standup") && label.contains("No transcript"), "{label}");
    rt.update(|_, tx| tx.focus(key, true));
    settle(&mut rt);
    testing::press(&mut rt, rune::Key::Enter, rune::Mods::default());
    settle(&mut rt);
    assert_eq!(rt.state.ui.recordings.open.as_deref(), Some(STANDUP));
}

#[test]
fn narrow_recordings_keep_titles_and_the_layout_switch_inside_the_pane() {
    let mut rt = shown(recordings());
    rt.set_viewport((520.0, 660.0), 1.0);
    settle(&mut rt);
    let switch = element(&rt, "recordings-layout");
    assert!((switch.visible[2] - switch.rect[2]).abs() < 0.5);
    let title = rt.elements().into_iter().find(|e| e.text.as_deref() == Some("Design sync")).unwrap();
    assert!(title.visible[2] > 70.0 && title.visible[3] > 10.0, "{:?}", title.visible);
    assert_eq!(status(&rt, STANDUP), "No transcript");
    tap_label(&mut rt, "radio", "Grid");
    settle(&mut rt);
    let card = element(&rt, &card_key(DESIGN));
    assert!((card.visible[2] - card.rect[2]).abs() < 0.5);
}

#[test]
fn local_and_teams_recordings_share_both_layouts_and_open_the_right_player() {
    use teams_rune::rec_scenes::{RECORDING_URL, notes_with_media};

    let mut s = notes_with_media();
    // The same recording in an open chat and in cache is still one item.
    let rows = s.m.read().panes[Pane::Main.ix()].conv.as_ref().unwrap().messages().to_vec();
    s.svc.cache.save(&teams_rune::Cache::messages_file(testing::DESIGN_REVIEW), &rows).unwrap();
    let mut rt = shown(teams_rune::rec_scenes::with_recordings(s));
    let key = card_key(RECORDING_URL);
    for layout in ["List", "Grid"] {
        tap_label(&mut rt, "radio", layout);
        settle(&mut rt);
        let container = element(&rt, if layout == "List" { "recordings-list" } else { "recordings-grid" }).path;
        let cards: Vec<_> = rt.elements().into_iter().filter(|e| e.path.starts_with(&container))
            .filter_map(|e| e.key.filter(|k| k.starts_with("rec-card-"))).collect();
        assert_eq!(cards, [card_key(DESIGN), card_key(STANDUP), card_key(ONE_ON_ONE), key.clone()]);
        assert!(texts_in(&rt, &key).iter().any(|s| s == "Teams"));
        assert!(texts_in(&rt, &card_key(DESIGN)).iter().any(|s| s == "Local"));
        assert!(status(&rt, RECORDING_URL).is_empty());
        rt.update(|s, _| s.m.write().prefs.streamer_mode = true);
        settle(&mut rt);
        let item = element(&rt, &key);
        assert!(!item.label.unwrap().contains("Sync"));
        assert!(!rt.elements().iter().any(|e| e.path.starts_with(&item.path) && e.key.as_deref() == Some("rec-share-preview")));
        rt.update(|s, _| s.m.write().prefs.streamer_mode = false);
        settle(&mut rt);
        tap(&mut rt, &key);
        assert_eq!(rt.state.ui.layers.recap.as_ref().unwrap().card.href, RECORDING_URL);
        assert!(rt.state.ui.recordings.open.is_none());
        assert!(rt.find("recap-play").is_some());
        testing::press(&mut rt, rune::Key::Escape, rune::Mods::default());
        settle(&mut rt);
    }
}

#[test]
fn teams_recordings_label_transcript_speakers_and_hide_them_in_streamer_mode() {
    use teams_rune::rec_scenes::{RECORDING_URL, notes_with_media, with_recordings};
    let key = card_key(RECORDING_URL);
    for dark in [true, false] {
        let mut rt = testing::runtime_with(with_recordings(notes_with_media()), dark);
        settle(&mut rt);
        assert!(!element(&rt, &key).label.unwrap().contains("Speakers"));
        rt.update(|s, _| {
            let vtt = "WEBVTT\n\n00:00:01.000 --> 00:00:02.000\n<v Clara Whitmore>Hello</v>\n\n00:00:03.000 --> 00:00:04.000\n<v Theo Hartley>Hi</v>\n\n00:00:05.000 --> 00:00:06.000\n<v Clara Whitmore>Ready?</v>\n";
            s.on_recap_transcript(RECORDING_URL, Ok(vtt.into()));
        });
        for width in [1100.0, 432.0] {
            rt.set_viewport((width, 900.0), 1.0);
            settle(&mut rt);
            for layout in ["List", "Grid"] {
                tap_label(&mut rt, "radio", layout);
                settle(&mut rt);
                let card = element(&rt, &key);
                let label = card.label.unwrap();
                assert!(label.contains("Speakers: Clara Whitmore"), "{label}");
                assert!(!label.contains("Theo") && !label.contains("Attendees"));
                let faces = || rt.elements().into_iter().filter(|e| e.path.starts_with(&card.path)
                    && e.key.as_deref().is_some_and(|k| k.starts_with("rec-face-"))).count();
                assert_eq!(faces(), 1);
                rt.update(|s, _| s.m.write().prefs.streamer_mode = true);
                settle(&mut rt);
                assert!(!element(&rt, &key).label.unwrap().contains("Clara"));
                assert!(!rt.elements().iter().any(|e| e.path.starts_with(&card.path) && e.key.as_deref() == Some("rec-faces")));
                rt.update(|s, _| s.m.write().prefs.streamer_mode = false);
                settle(&mut rt);
            }
        }
    }
}

#[test]
fn a_namesake_never_lends_a_picture() {
    let mut s = testing::fixtures();
    s.m.write().sidebar.names.insert("fx-one".into(), "Harper Lane".into());
    assert_eq!(s.user_id_for_name("Harper Lane").as_deref(), Some("fx-one"));
    s.m.write().sidebar.names.insert("fx-two".into(), "Harper Lane".into());
    assert_eq!(s.user_id_for_name("Harper Lane"), None);
    // Nor on the calendar's cards.
    s.m.write().calendar.own = testing::calendar::own_events();
    s.merge_events();
    let organizer = s.m.read().calendar.events.iter().find(|e| !e.all_day && !e.organizer.is_empty()).map(|e| e.organizer.clone()).expect("an organizer");
    s.m.write().sidebar.names.retain(|_, name| *name != organizer);
    s.m.write().sidebar.names.insert("fx-one".into(), organizer.clone());
    s.merge_events();
    assert_eq!(s.m.read().calendar.organizer_ids.get(&organizer).map(String::as_str), Some("fx-one"));
    s.m.write().sidebar.names.insert("fx-two".into(), organizer.clone());
    s.merge_events();
    assert_eq!(s.m.read().calendar.organizer_ids.get(&organizer), None);
}
