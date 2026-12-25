//! A video shared in a message, offline over the synthetic fixtures with a
//! fake player (its clock moved by hand): the card's tile with its poster,
//! a press playing it there (offline, the tile says nothing was fetched),
//! the controls (play and pause, the time following the player's clock,
//! seeking, mute, loudness kept as a setting is), Space, moving it over
//! the window and Escape closing it, a failed player saying why, the
//! video playing on where it can't be seen, and Download held where this
//! copy writes no files.

use std::time::Duration;

use rune::{Key, Mods, Runtime};
use teams_model::AppView;
use teams_model::call::PlaybackSpeed;
use teams_rune::rec_scenes::{VIDEO_MSG, VIDEO_URL, notes_with_media, video_file, video_inline_fake, video_source};
use teams_rune::testing::{self, element, press, settle, tap};
use teams_rune::video::{CardState, FakeClock, Phase};
use teams_rune::{Layer, Pane, Teams};

const CARD: &str = "file-1761751000000-0";

fn shown(state: Teams) -> Runtime<Teams> {
    let mut rt = testing::runtime(state);
    settle(&mut rt);
    rt
}

/// A few frames, a tenth of a second apart (the player's tick).
fn ticks(rt: &mut Runtime<Teams>, n: usize) {
    for _ in 0..n {
        rt.frame(0.1);
    }
}

fn time(rt: &Runtime<Teams>) -> String {
    element(rt, "video-time").text.unwrap_or_default()
}

fn playing(state: (Teams, FakeClock)) -> (Runtime<Teams>, FakeClock) {
    let (s, clock) = state;
    let mut rt = testing::runtime(s);
    ticks(&mut rt, 3);
    (rt, clock)
}

#[test]
fn a_video_file_shows_as_its_tile_and_a_press_plays_it_there() {
    let mut s = notes_with_media();
    s.focus_composer(Pane::Main);
    let mut rt = shown(s);
    assert!(element(&rt, "composer-input").focused);
    assert!(rt.find(CARD).is_some() && rt.find("video-tile").is_some(), "the card and its tile");
    assert!(rt.state.m.read().media.picture(&teams_rune::Pic::VideoPoster(VIDEO_URL.to_owned())).is_some(), "its poster drawn");
    assert_eq!(rt.state.video_card_state(&video_file()), CardState::Tile);
    let poster = element(&rt, "preview-open");
    assert_eq!((poster.role, poster.label.as_deref(), poster.focusable), ("button", Some("Play fixture-clip.mp4"), false));
    let [_, _, w, h] = element(&rt, "video-tile").rect;
    assert!((h - w * 212.0 / 376.0).abs() < 1.0, "{w} by {h}");
    tap(&mut rt, CARD);
    settle(&mut rt);
    // Offline, nothing is fetched: the tile says so over the poster.
    let status = element(&rt, "video-status");
    assert!(rt.find("video-status").is_some() && rt.find("video-tile").is_none());
    let line = rt.elements().into_iter().filter(|e| e.path.starts_with(&status.path)).filter_map(|e| e.text).collect::<String>();
    assert!(line.contains("offline") && line.contains("browser"), "{line}");
    assert!(matches!(rt.state.video_card_state(&video_file()), CardState::Failed(_)));
    // The player comes (as the file would): it plays in the card.
    let (player, clock) = teams_rune::video::Fake::with_clock(Duration::from_secs(3));
    clock.set(|c| c.playing = true);
    assert!(rt.update_if(|s, _| s.video_ready(&video_source(), Ok(player))));
    ticks(&mut rt, 2);
    assert!(rt.find("inline-video").is_some() && rt.find("video-controls").is_some() && rt.find("video-expand").is_some());
    let [_, pic_y, _, pic_h] = element(&rt, "inline-video-picture").rect;
    let [_, bar_y, _, bar_h] = element(&rt, "video-controls").rect;
    assert!(pic_y + pic_h <= bar_y + 0.5 && bar_h > 0.0, "controls sit below the video picture without overlapping its bottom corners");
    assert!(matches!(rt.state.video_card_state(&video_file()), CardState::Playing(s) if s.playing));
    assert!(rt.find("preview-open").is_none(), "the running player has its own controls");
    press(&mut rt, Key::Text(" ".into()), Mods::default());
    assert!(!clock.state().playing, "Space reaches the player after starting from the composer");
}

#[test]
fn the_time_follows_the_players_clock_and_the_controls_play_pause_seek_and_mute() {
    let (mut rt, clock) = playing(video_inline_fake(Duration::ZERO, false));
    assert_eq!(time(&rt), "0:00 / 0:03");
    tap(&mut rt, "video-play");
    assert!(clock.state().playing, "play");
    // The player's thread moves its clock; the controls follow it.
    clock.set(|c| c.position = Duration::from_millis(1_600));
    ticks(&mut rt, 1);
    assert_eq!(time(&rt), "0:01 / 0:03");
    assert_eq!(rt.state.ui.layers.video_player.as_ref().map(|v| v.shown.position_ms), Some(1_600));
    tap(&mut rt, "video-play");
    assert!(!clock.state().playing, "pause");
    // A press on the bar's middle seeks to its middle.
    tap(&mut rt, "video-scrub");
    let to = clock.state().seeks.last().copied().unwrap_or_default();
    assert!((to.as_millis() as i64 - 1_500).abs() <= 100, "sought to {to:?}");
    tap(&mut rt, "video-mute");
    assert!(clock.state().muted);
    tap(&mut rt, "video-mute");
    assert!(!clock.state().muted);
}

#[test]
fn the_loudness_is_set_along_its_slider_and_kept_as_a_setting_is() {
    let (mut rt, clock) = playing(video_inline_fake(Duration::ZERO, false));
    rt.update(|s, _| {
        if let Some(p) = s.ui.layers.video_player.as_mut().and_then(|v| v.playback()) {
            p.set_muted(true);
        }
    });
    tap(&mut rt, "video-volume");
    let level = clock.state().volume;
    assert!((level - 0.5).abs() < 0.05, "half way: {level}");
    assert!((rt.state.m.read().prefs.video_volume - level).abs() < f32::EPSILON, "in the window's prefs");
    assert!(!clock.state().muted, "turned up, it unmutes");
}

#[test]
fn scrubbing_previews_the_time_and_seeks_once_on_release() {
    let (mut rt, clock) = playing(video_inline_fake(Duration::ZERO, false));
    let [x, y, w, h] = element(&rt, "video-scrub").rect;
    let y = y + h * 0.5;
    for cancel in [true, false] {
        rt.pointer_move(x + w * 0.25, y);
        rt.pointer_down(x + w * 0.25, y);
        rt.pointer_move(x + w * 0.8, y);
        ticks(&mut rt, 2);
        assert_eq!(time(&rt), "0:02 / 0:03");
        assert!(clock.state().seeks.is_empty());
        if cancel {
            rt.cancel_pointer();
            ticks(&mut rt, 1);
            assert_eq!(time(&rt), "0:00 / 0:03");
        } else {
            rt.pointer_up(x + w * 0.8, y);
            ticks(&mut rt, 1);
            let seeks = clock.state().seeks;
            assert_eq!(seeks.len(), 1);
            assert!((seeks[0].as_millis() as i64 - 2400).abs() < 100);
        }
    }
}

#[test]
fn the_video_sliders_support_keyboard_seeking_and_volume_changes() {
    let (mut rt, clock) = playing(video_inline_fake(Duration::ZERO, false));
    rt.update(|_, tx| tx.focus("video-scrub", true));
    settle(&mut rt);
    press(&mut rt, Key::End, Mods::default());
    assert_eq!(clock.state().seeks.last(), Some(&Duration::from_secs(3)));
    rt.update(|_, tx| tx.focus("video-volume", true));
    settle(&mut rt);
    press(&mut rt, Key::Home, Mods::default());
    assert_eq!(clock.state().volume, 0.0);
    press(&mut rt, Key::Right, Mods::default());
    assert!((clock.state().volume - 0.05).abs() < 0.001);
}

#[test]
fn space_plays_and_pauses_the_video_pressed_last() {
    let (mut rt, clock) = playing(video_inline_fake(Duration::from_secs(1), false));
    press(&mut rt, Key::Text(" ".into()), Mods::default());
    assert!(clock.state().playing);
    press(&mut rt, Key::Text(" ".into()), Mods::default());
    assert!(!clock.state().playing);
}

#[test]
fn over_the_window_space_plays_and_pauses_whatever_button_was_pressed() {
    // The dialog's Close takes the keyboard as it opens: Space still goes
    // to the video, which stays open.
    let (mut rt, clock) = playing(video_inline_fake(Duration::from_secs(1), false));
    tap(&mut rt, "video-expand");
    ticks(&mut rt, 2);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::VideoPlayer));
    press(&mut rt, Key::Text(" ".into()), Mods::default());
    assert!(clock.state().playing, "Space plays it");
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::VideoPlayer), "and it stays open");
    // After a press on Mute, Space is the video's, not the button's again.
    tap(&mut rt, "video-mute");
    assert!(clock.state().muted);
    press(&mut rt, Key::Text(" ".into()), Mods::default());
    assert!(clock.state().muted && !clock.state().playing, "paused, still muted");
    for key in ["video-play", "video-mute", "video-open", "video-dl"] {
        assert!(!element(&rt, key).focusable, "{key} is kept from the keyboard");
    }
    // In its card, the file's Save to Downloads too.
    let rt = shown(notes_with_media());
    assert!(!element(&rt, "file-dl-1761751000000-0").focusable);
}

#[test]
fn holding_the_picture_speeds_up_until_release_or_cancel_without_toggling() {
    let (mut rt, clock) = playing(video_inline_fake(Duration::from_secs(1), true));
    for mode in ["inline", "dialog", "fullscreen"] {
        let key = match mode {
            "inline" => "inline-video-picture",
            "dialog" => {
                tap(&mut rt, "video-expand");
                "video-picture"
            }
            _ => {
                tap(&mut rt, "video-fullscreen");
                "video-picture"
            }
        };
        settle(&mut rt);
        let [x, y, w, h] = element(&rt, key).rect;
        let (x, y) = (x + w / 2.0, y + h / 2.0);
        rt.pointer_move(x, y);
        ticks(&mut rt, 6);
        assert!(rt.find("video-center").is_none(), "hover in {mode}");
        for cancel in [false, true] {
            rt.pointer_down(x, y);
            ticks(&mut rt, 2);
            assert!(clock.state().speed == PlaybackSpeed::Normal);
            ticks(&mut rt, 5);
            assert_eq!(clock.state().speed, PlaybackSpeed::Double, "{mode}");
            let speed = element(&rt, "video-speed");
            assert_eq!((speed.role, speed.label.as_deref()), ("status", Some("Playing at double speed")));
            let [left, top, width, height] = speed.rect;
            assert!((left + width / 2.0 - x).abs() <= 1.0 && top + height < y, "{mode}");
            if cancel {
                rt.cancel_pointer();
            } else {
                rt.pointer_up(x, y);
            }
            ticks(&mut rt, 1);
            assert!(clock.state().speed == PlaybackSpeed::Normal && clock.state().playing);
            assert!(rt.find("video-speed").is_none());
        }
        tap(&mut rt, key);
        ticks(&mut rt, 1);
        assert!(!clock.state().playing && rt.find("video-center").is_some());
        ticks(&mut rt, 5);
        assert!(rt.find("video-center").is_none());
        tap(&mut rt, key);
        assert!(clock.state().playing);
    }
}

#[test]
fn keyboard_speed_choice_keeps_playing_at_the_same_position() {
    let (mut rt, clock) = playing(video_inline_fake(Duration::from_secs(1), true));
    tap(&mut rt, "video-expand");
    settle(&mut rt);
    rt.update(|_, tx| tx.focus("video-rate-trigger", true));
    settle(&mut rt);
    press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    press(&mut rt, Key::Up, Mods::default());
    press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    assert_eq!(clock.state().speed, PlaybackSpeed::ThreeQuarters);
    assert_eq!(clock.state().position, Duration::from_secs(1));
    assert!(clock.state().playing);
    tap(&mut rt, "video-rate-trigger");
    settle(&mut rt);
    tap(&mut rt, "video-picture");
    settle(&mut rt);
    assert!(rt.find("video-rate-content").is_none());
    assert!(clock.state().playing, "outside press dismisses just the menu");
}

#[test]
fn speed_choice_survives_seeking_fullscreen_and_a_temporary_hold() {
    let (mut rt, clock) = playing(video_inline_fake(Duration::from_secs(1), false));
    tap(&mut rt, "video-expand");
    settle(&mut rt);
    tap(&mut rt, "video-rate-trigger");
    settle(&mut rt);
    testing::tap_label(&mut rt, "option", "1.5×");
    settle(&mut rt);
    assert_eq!(clock.state().speed, PlaybackSpeed::OneAndHalf);
    assert!(!clock.state().playing);
    press(&mut rt, Key::Text(" ".into()), Mods::default());
    assert!(clock.state().playing);
    tap(&mut rt, "video-scrub");
    tap(&mut rt, "video-fullscreen");
    settle(&mut rt);
    let [x, y, w, h] = element(&rt, "video-picture").rect;
    rt.pointer_down(x + w / 2.0, y + h / 2.0);
    ticks(&mut rt, 7);
    assert_eq!(clock.state().speed, PlaybackSpeed::Double);
    rt.cancel_pointer();
    settle(&mut rt);
    assert_eq!(clock.state().speed, PlaybackSpeed::OneAndHalf);
    tap(&mut rt, "video-rate-trigger");
    settle(&mut rt);
    press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);
    assert!(rt.find("video-fullscreen-panel").is_some());
    assert!(testing::find_label(&rt, "option", "1.5×").is_none());
    assert!(clock.state().playing);
}

#[test]
fn video_actions_and_full_screen_keep_the_same_player() {
    let (mut rt, clock) = playing(video_inline_fake(Duration::from_secs(1), false));
    tap(&mut rt, "video-expand");
    ticks(&mut rt, 3);
    tap(&mut rt, "video-rate-trigger");
    settle(&mut rt);
    testing::tap_label(&mut rt, "option", "1.75×");
    assert_eq!(clock.state().speed, PlaybackSpeed::OneAndThreeQuarters);
    for width in [360.0, 432.0, 1100.0] {
        rt.set_viewport((width, 580.0), 1.0);
        settle(&mut rt);
        let [_, top, _, height] = element(&rt, "video-picture").rect;
        let [left, _, bar_width, _] = element(&rt, "video-controls").rect;
        for key in ["video-rate-trigger", "video-open", "video-dl", "video-fullscreen"] {
            let [x, y, w, _] = element(&rt, key).rect;
            assert!(x >= left && x + w <= left + bar_width && y >= top + height - 0.5, "{key} below the picture at {width}");
        }
        for key in ["video-scrub", "video-volume"] {
            let [x, y, w, h] = element(&rt, key).rect;
            assert!(w >= 40.0, "{key} {w}");
            rt.pointer_move(x + w / 2.0, y + h / 2.0);
            assert_eq!(rt.cursor(), rune::Cursor::Pointer, "{key}");
        }
    }
    tap(&mut rt, "video-picture");
    assert!(clock.state().playing);
    tap(&mut rt, "video-fullscreen");
    settle(&mut rt);
    assert!(rt.find("video-dialog").is_none());
    assert_eq!(element(&rt, "video-picture").rect[2], 1100.0);
    assert!(clock.state().playing);
    tap(&mut rt, "video-picture");
    assert!(!clock.state().playing);
    press(&mut rt, Key::Escape, Mods::default());
    settle(&mut rt);
    assert!(rt.find("video-dialog").is_some());
    assert_eq!(clock.state().position, Duration::from_secs(1));
    press(&mut rt, Key::Escape, Mods::default());
    assert!(rt.state.ui.layers.video_player.is_none());
}

#[test]
fn a_short_window_keeps_the_video_and_playback_controls_on_screen() {
    let (mut rt, clock) = playing(video_inline_fake(Duration::ZERO, false));
    tap(&mut rt, "video-expand");
    rt.set_viewport((720.0, 480.0), 1.25);
    ticks(&mut rt, 3);
    for key in ["video-dialog", "video-actions", "video-picture", "video-controls"] {
        let [_, y, _, h] = element(&rt, key).rect;
        assert!(y >= 0.0 && h > 0.0 && y + h <= 480.5, "{key} at {y} + {h}");
    }
    tap(&mut rt, "video-play");
    assert!(clock.state().playing);
}

#[test]
fn it_moves_over_the_window_and_escape_closes_it() {
    let (mut rt, _clock) = playing(video_inline_fake(Duration::from_secs(1), false));
    tap(&mut rt, "video-expand");
    ticks(&mut rt, 2);
    assert_eq!(rt.state.ui.layers.top(), Some(Layer::VideoPlayer));
    assert!(rt.find("video-panel").is_some() && rt.find("video-open").is_some() && rt.find("video-dl").is_some());
    assert_eq!(rt.state.video_card_state(&video_file()), CardState::Over, "its card shows the tile again");
    press(&mut rt, Key::Escape, Mods::default());
    assert!(rt.state.ui.layers.video_player.is_none(), "closed");
    // Inline, Escape closes it too, after the layers.
    let (mut rt, _clock) = playing(video_inline_fake(Duration::from_secs(1), true));
    assert_eq!(rt.state.escape_target(), Some(teams_rune::Escape::InlineVideo));
    press(&mut rt, Key::Escape, Mods::default());
    assert!(rt.state.ui.layers.video_player.is_none());
}

#[test]
fn a_player_that_fails_says_why() {
    let (mut rt, clock) = playing(video_inline_fake(Duration::from_secs(1), true));
    clock.set(|c| c.error = Some("not a video file the player recognises".into()));
    ticks(&mut rt, 1);
    let failed = rt.state.ui.layers.video_player.as_ref().map(|v| matches!(&v.phase, Phase::Failed(why) if why.contains("recognises")));
    assert_eq!(failed, Some(true));
    assert!(rt.find("video-status").is_some());
    tap(&mut rt, "inline-video-picture");
    settle(&mut rt);
    assert!(matches!(rt.state.video_card_state(&video_file()), CardState::Failed(why) if why.contains("offline")),
        "a press on the failed picture retries the file");
}

#[test]
fn copying_a_video_error_leaves_the_failed_player_in_place() {
    let (mut rt, clock) = playing(video_inline_fake(Duration::from_secs(1), true));
    let why = "The decoder stopped before the end of the video. ".repeat(12);
    clock.set(|c| c.error = Some(why.clone()));
    let expected = format!("The video stopped: {why}");
    ticks(&mut rt, 2);
    let clipboard = rune::clipboard::memory();
    rt.use_clipboard(&clipboard);
    for expanded in [false, true] {
        if expanded {
            tap(&mut rt, "video-expand");
            settle(&mut rt);
        }
        let copy = element(&rt, "video-copy-error");
        assert!(!copy.focusable, "a press leaves Space with the player");
        assert!(copy.rect[1] + copy.rect[3] <= element(&rt, "video-controls").rect[1], "clear of the controls");
        clipboard.set_text("");
        tap(&mut rt, "video-copy-error");
        assert_eq!(clipboard.text().as_deref().map(String::as_str), Some(expected.as_str()));
        assert!(rt.find("video-status").is_some());
        assert_eq!(element(&rt, "video-copy-error").label.as_deref(), Some("Copied"));
        rt.update(|s, _| s.m.write().prefs.streamer_mode = true);
        settle(&mut rt);
        assert!(!rt.elements().iter().any(|e| e.text.as_deref().is_some_and(|text| text.contains("decoder stopped"))));
        tap(&mut rt, "video-copy-error");
        assert_eq!(clipboard.text().as_deref().map(String::as_str), Some("Video playback failed. Details hidden in streamer mode."));
        rt.update(|s, _| s.m.write().prefs.streamer_mode = false);
        settle(&mut rt);
    }
}

#[test]
fn a_video_plays_on_where_it_cant_be_seen_until_stopped() {
    // As the GPUI app's: only the user stops it (its pictures stop going
    // to a surface nobody draws, `video::player`; the sound goes on).
    // Another view over the chat.
    let (mut rt, clock) = playing(video_inline_fake(Duration::from_secs(1), true));
    rt.update(|s, _| s.show_view(AppView::Calendar));
    ticks(&mut rt, 1);
    assert!(clock.state().playing, "it plays on under the calendar");
    // Its row out of the transcript's view.
    let (mut rt, clock) = playing(video_inline_fake(Duration::from_secs(1), true));
    let at = rt.state.m.read().panes[Pane::Main.ix()].conv.as_ref().and_then(|c| c.messages().iter().position(|m| m.id == VIDEO_MSG)).unwrap_or(0);
    assert!(at > 0, "rows above it to look at instead");
    rt.update(|s, _| s.ui.transcript.rows[Pane::Main.ix()] = 0..at);
    ticks(&mut rt, 1);
    assert!(clock.state().playing, "and with its row out of view");
}

#[test]
fn download_is_held_where_this_copy_writes_no_files() {
    let mut rt = shown(notes_with_media());
    tap(&mut rt, "file-dl-1761751000000-0");
    let notice = rt.state.notice_text().unwrap_or_default().to_owned();
    assert!(notice.starts_with("fixture-clip.mp4 wasn't saved") && notice.contains("offline"), "{notice}");
    assert!(rt.state.ui.layers.video_player.is_none(), "the press was the button's, not the card's");
}

#[test]
fn enter_on_the_video_header_plays_in_the_card() {
    let mut rt = shown(notes_with_media());
    rt.update(|_, tx| tx.focus_in(CARD, "trigger", true));
    settle(&mut rt);
    press(&mut rt, Key::Enter, Mods::default());
    settle(&mut rt);
    assert!(rt.find("inline-video").is_some());
    assert!(rt.state.notice_text().is_none());
}

#[test]
fn a_late_answer_leaves_a_playing_video_alone() {
    let (mut rt, _clock) = playing(video_inline_fake(Duration::from_secs(1), true));
    assert!(!rt.update_if(|s, _| s.on_video_fetched(&video_source(), Err(anyhow::anyhow!("timed out")))));
    assert!(matches!(rt.state.ui.layers.video_player.as_ref().map(|v| &v.phase), Some(Phase::Ready(_))));
}
