//! The desktop Recordings library over a single bundled meeting. No disk,
//! attendance lookups or transcription jobs are needed for the demo.
use rune::{El, Tx, col};
use teams_core::{recordings::Entry, util::VttCue};

use super::{item::{Item, Tile}, view as library_view};
use crate::{Pic, Teams, look::Look, video};

const CUES: [(u64, &str, &str, &str); 3] = [
    (0, "fx-mira", "Sloane Avery", "The new sidebar looks good. Are we still shipping on Friday?"),
    (3282, "fx-me", "Theo Hartley", "Yeah, the last build passed. I just want one more look at mobile."),
    (7567, "fx-lena", "Clara Whitmore", "I can take that. I’ll post the screenshots in Design review."),
];

pub struct RecordingsUi {
    entry: Entry,
    cues: [VttCue; CUES.len()],
    followed: Option<usize>,
}

impl RecordingsUi {
    pub fn of(_: &crate::services::Cache) -> Self {
        let entry = Entry {
            id: "design-review".into(),
            title: "Design review".into(),
            started: (chrono::Utc::now() - chrono::Duration::minutes(15)).to_rfc3339(),
            seconds: 11,
            me: "Theo Hartley".into(),
            participants: CUES.iter().map(|(_, _, name, _)| (*name).into()).collect(),
            has_transcript: true,
            has_share: false,
            dir: "design-review".into(),
            thread: None,
            ended: None,
        };
        let cues = CUES.map(|(ms, _, name, words)| VttCue {
            start: format!("0:00:{:02}", ms / 1000),
            speaker: Some(name.into()),
            text: words.into(),
        });
        Self { entry, cues, followed: None }
    }

    pub fn wake_with(&mut self, _: rune::Waker) {}
}

// The bundled clip has its transcript already and never queries Teams.
pub(super) fn transcript_status(_: &Teams, _: &Entry, _: &Look, _: &mut String) -> Option<El> { None }

pub(super) fn shared_faces(_: &Teams, _: Item<'_>, _: &Look, _: &mut String, _: &mut String) -> Option<El> { None }

impl Item<'_> {
    pub(super) fn watch(self, el: El) -> El { el }
}

impl Teams {
    pub(crate) fn meeting_player(&self) -> Option<&video::VideoPlayer> {
        self.ui.layers.video_player.as_ref().filter(|v| matches!(v.source, video::Source::Recording(_)))
    }

    pub(crate) fn recording_is_open(&self) -> bool {
        self.meeting_player().is_some()
    }

    pub fn recordings_shown(&mut self) {
        if let Some(pic) = Item::Local(&self.ui.recordings.entry).thumbnail()
            && self.m.read().media.picture(&pic).is_none()
        {
            let bytes = include_bytes!("../review-cover.webp");
            self.m.write().media.fetched(&pic, Ok(Some(bytes.to_vec())), self.ui.clock.now());
        }
        for (_, id, _, _) in CUES {
            self.want_picture(&Pic::Avatar(id.into()));
        }
    }

    pub fn open_recording(&mut self, id: &str) {
        let entry = &self.ui.recordings.entry;
        if id == entry.id {
            self.sample_meeting(entry.id.clone(), entry.title.clone());
        }
    }

    pub fn close_recording(&mut self) {
        if self.recording_is_open() {
            self.ui.layers.video_player = None;
            self.ui.recordings.followed = None;
        }
    }

    pub fn recordings_poll(&mut self, tx: &mut Tx) -> bool {
        let Some(v) = self.meeting_player() else { return false };
        if self.ui.shell.view != teams_model::AppView::Recordings {
            self.close_recording();
            return true;
        }
        if !v.inline() || !v.shown.playing { return false }
        let n = active_cue(v.shown.position_ms);
        if self.ui.recordings.followed == Some(n) { return false }
        self.ui.recordings.followed = Some(n);
        self.ui.scrollbars.stop(crate::scrollbar::Surface::RecordingTranscript);
        tx.scroll_key_to(format!("rec-cue-{n}"), 0.0);
        true
    }
}

fn active_cue(ms: u64) -> usize {
    CUES.partition_point(|(at, ..)| *at <= ms).saturating_sub(1)
}

pub fn view(s: &Teams, width: f32) -> El {
    let t = Look::current();
    let r = &s.ui.recordings;
    let Some(v) = s.meeting_player() else {
        return library_view::library(s, width, std::slice::from_ref(&r.entry), &[], false, &t);
    };
    // Only the fullscreen layer draws the video and its controls while enlarged.
    if !v.inline() { return col().grow(1.0) }
    let (stacked, player_w, transcript_w) = library_view::pane_widths(width);
    let active = active_cue(v.controls_state().position_ms);
    let picture = col().w_full().grow(1.0).min_h(0.0).child(video::picture(v, &s.m.read().media, &t));
    // The clip already includes the speaker on small screens. Wider panes
    // have room for the same participant strip as a recorded screen share.
    let mut stage = col().key("rec-stage").w_full().grow(1.0).min_h(0.0).child(picture);
    if !stacked {
        let tiles = CUES.map(|(_, id, name, _)| Tile {
            name: name.into(),
            user_id: Some(id.into()),
            is_me: name == r.entry.me,
            ring: v.shown.playing && id == CUES[active].1,
        });
        stage = stage.padding(24.0).gap(16.0)
            .child(library_view::participants(s, &tiles, true, player_w - 48.0, &t));
    }
    let left = col().grow(1.0).min_w(0.0).min_h(if stacked { 214.0 } else { 0.0 })
        .child(stage).child(video::controls(v, player_w, s.m.read().prefs.video_volume, &t));
    let transcript = col().w_full().px(18.0).py(12.0).gap(4.0)
        .children(r.cues.iter().enumerate().map(|(n, cue)| {
            let (ms, id, name, _) = CUES[n];
            let face = crate::profile::avatar(s, name, id, None, 26.0, &t);
            library_view::cue_row(n, cue, Some(ms), face, n == active, &t)
        }));
    library_view::detail(s, library_view::header(&r.entry, &t), left, transcript, stacked, transcript_w, &t)
}
