//! Scenes and test states of recordings and video playback: the notes
//! chat with a message sharing a video (a synthetic clip, a test pattern
//! and a tone, `tests/fixtures/test-clip.mp4`) and one with a meeting's
//! recording; the Recordings view over invented recordings
//! (`recordings::write_fixture`, written under the temporary directory).

use std::time::Duration;

use teams_core::util::FileCard;
use teams_model::{AppView, MessageVm};

use crate::media::Pic;
use crate::state::{History, Pane, Teams};
use crate::video::{Fake, FakeClock, Source};

/// The fixture video's link (nothing serves it).
pub const VIDEO_URL: &str = "https://fx.sharepoint.com/:v:/r/sites/fx/Shared%20Documents/fixture-clip.mp4";
/// The message sharing it.
pub const VIDEO_MSG: &str = "1761751000000";
/// The meeting recording's message, and its link.
pub const RECORDING_MSG: &str = "1761752000000";
pub const RECORDING_URL: &str = "https://fx-my.sharepoint.com/personal/fx_me/Documents/Recordings/Fixture%20sync.mp4";
/// The synthetic clip: 3 s of a test pattern at 320x180 (H.264
/// baseline) with a 440 Hz tone (AAC), made by ffmpeg's testsrc2.
pub const CLIP: &[u8] = include_bytes!("../tests/fixtures/test-clip.mp4");

/// The fixture video's file card.
pub fn video_file() -> FileCard {
    FileCard { name: "fixture-clip.mp4".to_owned(), ext: "mp4".to_owned(), url: VIDEO_URL.to_owned() }
}

/// The fixture video's source in the player.
pub fn video_source() -> Source {
    Source::Share { url: VIDEO_URL.to_owned(), pane: Pane::Main, msg: VIDEO_MSG.to_owned() }
}

fn message(json: serde_json::Value) -> Option<MessageVm> {
    serde_json::from_value(json).ok()
}

/// The notes chat (its pictures come) with two messages more: ours
/// sharing the fixture video, and a meeting's recording (its thumbnail
/// and the video's poster come too).
pub fn notes_with_media() -> Teams {
    let mut s = crate::scenes::notes_shown();
    let added = [
        message(serde_json::json!({
            "id": RECORDING_MSG, "sender": "Harper Lane", "sender_id": "fx-mira", "html": "", "time": "Oct 29, 10:05 AM",
            "iso": "2025-10-29T15:05:00.000Z", "from_me": false, "reactions": [], "images": [],
            "recording": { "title": "Sync", "href": RECORDING_URL, "thumbnail_id": "fx-rec-thumb", "duration": "1:05" }
        })),
        message(serde_json::json!({
            "id": VIDEO_MSG, "sender": "Theo Hartley", "sender_id": "fx-me", "html": "<p>The clip from the demo.</p>", "time": "Oct 29, 10:20 AM",
            "iso": "2025-10-29T15:20:00.000Z", "from_me": true, "reactions": [], "images": [],
            "files": [{ "name": "fixture-clip.mp4", "ext": "mp4", "url": VIDEO_URL }]
        })),
    ];
    if let Some(conv) = s.m.write().panes[Pane::Main.ix()].conv.as_mut()
        && let History::Known(messages) = &mut conv.history
    {
        messages.extend(added.into_iter().flatten());
    }
    s.m.write().panes[Pane::Main.ix()].rev += 1;
    let art = crate::fixture_art::landscape;
    crate::scenes::with_pictures(s, vec![(Pic::VideoPoster(VIDEO_URL.to_owned()), art("fx-poster", 640, 360)), (Pic::RecordingThumb("fx-rec-thumb".to_owned()), art("fx-rec", 320, 180))])
}

/// [`notes_with_media`] with the fixture video playing in its card on a
/// fake player at `at` (playing or paused), and the player's clock.
pub fn video_inline_fake(at: Duration, playing: bool) -> (Teams, FakeClock) {
    let mut s = notes_with_media();
    s.open_video(Pane::Main, VIDEO_MSG, &video_file(), true);
    let (player, clock) = Fake::with_clock(Duration::from_secs(3));
    clock.set(|c| {
        c.position = at;
        c.playing = playing;
    });
    s.video_ready(&video_source(), Ok(player));
    (s, clock)
}

/// The fixture video playing in its card (over the window when not
/// `inline`): teams-call's player on the synthetic clip, its first picture
/// come; paused there unless `play`. Without the player (no `calls`
/// feature), a fake one paused a second in.
pub fn video_playing(s: &mut Teams, inline: bool, play: bool) {
    // A window's waker, kept: the video's pictures wake it.
    let wake = s.m.read().media.waker();
    *s = notes_with_media();
    s.open_video(Pane::Main, VIDEO_MSG, &video_file(), inline);
    if let Some(v) = s.ui.layers.video_player.as_ref() {
        v.surface.set_waker(wake);
    }
    let source = video_source();
    #[cfg(feature = "calls")]
    {
        let Some(v) = s.ui.layers.video_player.as_ref() else { return };
        let player = crate::video::player::open_bytes(CLIP.to_vec(), &v.surface, &v.pictured);
        s.video_ready(&source, player);
        let started = std::time::Instant::now();
        while s.ui.layers.video_player.as_ref().is_some_and(|v| v.pictured.last() == 0) && started.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(10));
        }
        if !play && let Some(p) = s.ui.layers.video_player.as_mut().and_then(|v| v.playback()) {
            p.pause();
        }
    }
    #[cfg(not(feature = "calls"))]
    {
        let (player, clock) = Fake::with_clock(Duration::from_secs(3));
        clock.set(|c| {
            c.position = Duration::from_secs(1);
            c.playing = play;
        });
        s.video_ready(&source, Ok(player));
    }
    if let Some(v) = s.ui.layers.video_player.as_mut() {
        v.focused = true;
    }
}

/// [`notes_with_media`] with the recording's recap open, its transcript
/// read.
pub fn recap() -> Teams {
    let mut s = notes_with_media();
    let card = s.m.read().panes[Pane::Main.ix()].conv.as_ref().and_then(|c| c.messages().iter().find(|m| m.id == RECORDING_MSG)?.recording.clone());
    if let Some(card) = card {
        s.open_recap(&card, "Oct 29, 10:05 AM");
        let vtt = "WEBVTT\n\n1\n00:00:03.000 --> 00:00:06.000\n<v Harper Lane>Morning, the build is green again.</v>\n\n2\n00:00:07.000 --> 00:00:09.000\n<v Theo Hartley>Then the release train can leave on Friday.</v>\n\n3\n00:00:12.000 --> 00:00:14.000\n<v Owen Hale>I'll write the notes for it.</v>\n";
        s.on_recap_transcript(RECORDING_URL, Ok(vtt.to_owned()));
    }
    s
}

/// The scenes.
pub fn scene_video_card(s: &mut Teams) {
    *s = notes_with_media();
}

pub fn scene_video_inline(s: &mut Teams) {
    video_playing(s, true, false);
}

pub fn scene_video_over(s: &mut Teams) {
    video_playing(s, false, false);
}

/// Playing, for a window's run (`--native --trace`).
pub fn scene_video_playing(s: &mut Teams) {
    video_playing(s, true, true);
}

pub fn scene_recap(s: &mut Teams) {
    *s = recap();
}

/// The Recordings view over the invented recordings.
#[cfg(feature = "calls")]
pub fn recordings() -> Teams {
    with_recordings(crate::scenes::fixtures())
}

#[cfg(feature = "calls")]
pub fn with_recordings(mut s: Teams) -> Teams {
    s.m.write().me = crate::testing::fixture_me();
    match crate::recordings::fixture_root("scene") {
        Ok(root) => s.ui.recordings.root = root,
        Err(e) => log::warn!("the fixture recordings weren't written: {e}"),
    }
    s.show_view(AppView::Recordings);
    s.m.read().media.wait_decoding();
    s.take_decoded_pictures();
    s
}

/// [`recordings`] with the design sync open, paused `at` into it on a fake
/// player: who talked when read, and the player's clock.
#[cfg(feature = "calls")]
pub fn recording_at(at: Duration) -> (Teams, FakeClock) {
    let mut s = recordings();
    let id = s.ui.recordings.entries.iter().find(|e| e.title == "Design sync").map(|e| e.id.clone()).unwrap_or_default();
    let (player, clock) = Fake::with_clock(Duration::from_secs(6));
    clock.set(|c| c.position = at);
    s.open_recording_with(&id, Ok(player));
    s.wait_talk(&id);
    (s, clock)
}

#[cfg(feature = "calls")]
pub fn scene_recordings(s: &mut Teams) {
    *s = with_recordings(notes_with_media());
    s.on_recap_transcript(RECORDING_URL, Ok("WEBVTT\n\n00:00:01.000 --> 00:00:02.000\n<v Clara Whitmore>Ready?</v>\n\n00:00:03.000 --> 00:00:04.000\n<v Sloane Avery>Yes.</v>\n".into()));
}

#[cfg(feature = "calls")]
pub fn scene_recording(s: &mut Teams) {
    *s = recording_at(Duration::from_millis(4_500)).0;
}

#[cfg(not(feature = "calls"))]
pub fn scene_recordings(s: &mut Teams) {
    *s = crate::scenes::fixtures();
    s.show_view(AppView::Recordings);
}

#[cfg(not(feature = "calls"))]
pub fn scene_recording(s: &mut Teams) {
    scene_recordings(s);
}
