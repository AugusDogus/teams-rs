//! The desktop library and recap over a synthetic, session-only catalog.
//! No account, disk access, attendance lookups or transcription service.
use anomaly_rune_ui::{Button, ButtonTone, StatusPill, Tone};
use rune::{El, Tx, col, text};
use teams_core::{recordings::Entry, util::RecordingCard};

use super::{catalog::{Evidence, MEETINGS, Meeting, Source, meeting}, item::{Item, Shared, Tile}, view as library};
use crate::{Pic, Teams, look::Look, video};

pub struct RecordingsUi {
    local: Vec<Entry>,
    shared: Vec<Shared>,
    followed: Option<usize>,
}

impl RecordingsUi {
    pub fn of(_: &crate::services::Cache) -> Self {
        let mut local = Vec::new();
        let mut shared = Vec::new();
        let now = chrono::Utc::now();
        for m in MEETINGS {
            let at = now - chrono::Duration::minutes(m.minutes_ago);
            match m.source {
                Source::Local => local.push(Entry {
                    id: m.id.into(), title: m.title.into(), started: at.to_rfc3339(),
                    seconds: m.seconds, me: "Theo Hartley".into(),
                    participants: m.people.iter().map(|p| p.name.into()).collect(),
                    has_transcript: m.id != "standup", has_share: m.cover.is_some(),
                    dir: m.id.into(), thread: None, ended: None,
                }),
                Source::Teams(_) => shared.push(Shared {
                    when: at.to_rfc3339(),
                    card: RecordingCard {
                        title: m.title.into(), href: m.id.into(), thumbnail_id: Some(m.id.into()),
                        recorded_at: Some(at.timestamp_millis()),
                        duration: Some(format!("0:{:02}", m.seconds)), file_name: None,
                    },
                }),
            }
        }
        Self { local, shared, followed: None }
    }

    pub(crate) fn sample_card(&self, id: &str) -> Option<RecordingCard> {
        self.shared.iter().find(|entry| entry.card.href == id).map(|entry| entry.card.clone())
    }

    pub(crate) fn cover(id: &str) -> Option<&'static [u8]> {
        meeting(id)?.cover
    }

    pub fn wake_with(&mut self, _: rune::Waker) {}

    fn transcript_ready(&self, id: &str) -> bool {
        self.local.iter().find(|e| e.id == id).is_none_or(|e| e.has_transcript)
    }
}

pub(super) fn transcript_status(_: &Teams, entry: &Entry, t: &Look, label: &mut String) -> Option<El> {
    if entry.has_transcript { return None }
    label.push_str(", No transcript");
    Some(StatusPill::new("No transcript").key("rec-status").tone(Tone::Muted).compact(true).build(t.paint()))
}

pub(super) fn shared_faces(s: &Teams, item: Item<'_>, t: &Look, label: &mut String, details: &mut String) -> Option<El> {
    let Item::Teams(entry) = item else { return None };
    if t.streamer { return None }
    let m = meeting(&entry.card.href)?;
    let Source::Teams(source) = &m.source else { return None };
    let (heading, group) = match source {
        Evidence::Attendees => ("Attendees", "attendees"),
        Evidence::Observed => ("Seen in call", "seen in call"),
        Evidence::Speakers => ("Speakers", "speakers"),
    };
    let names = m.people.iter().map(|p| p.name).collect::<Vec<_>>().join(", ");
    let description = format!("{heading}: {names}");
    label.push_str(&format!(", {description}"));
    details.push_str(&format!(" · {} {group}", m.people.len()));
    let faces = m.people.iter().map(|p| crate::profile::avatar(s, p.name, p.id, None, 24.0, t));
    Some(library::face_stack(faces, m.people.len(), t).help(description))
}

impl Item<'_> {
    pub(super) fn watch(self, el: El) -> El { el }
}

impl Meeting {
    fn thumbnail(&self) -> Option<Pic> {
        self.cover.map(|_| match self.source {
            Source::Local => Pic::Local(format!("{}/share.png", self.id)),
            Source::Teams(_) => Pic::RecordingThumb(self.id.into()),
        })
    }
}

impl Teams {
    pub(crate) fn meeting_player(&self) -> Option<&video::VideoPlayer> {
        self.ui.layers.video_player.as_ref().filter(|v| matches!(v.source, video::Source::Recording(_)))
    }

    fn playing_meeting(&self) -> Option<(&'static Meeting, &video::VideoPlayer)> {
        let v = self.meeting_player()?;
        let video::Source::Recording(id) = &v.source else { return None };
        Some((meeting(id)?, v))
    }

    pub(crate) fn recording_is_open(&self) -> bool {
        self.meeting_player().is_some()
    }

    pub fn recordings_shown(&mut self) {
        for m in MEETINGS {
            if let (Some(pic), Some(bytes)) = (m.thumbnail(), m.cover)
                && self.m.read().media.picture(&pic).is_none()
            {
                self.m.write().media.fetched(&pic, Ok(Some(bytes.to_vec())), self.ui.clock.now());
            }
            for person in m.people {
                self.want_picture(&Pic::Avatar(person.id.into()));
            }
            if matches!(m.source, Source::Teams(_)) {
                self.ui.recaps.transcripts.entry(m.id.into()).or_insert_with(|| m.transcript().collect());
            }
        }
    }

    pub fn open_recording(&mut self, id: &str) {
        if let Some(m) = meeting(id) {
            self.sample_meeting(m.id, m.title, m.thumbnail());
        }
    }

    pub(crate) fn play_recap_here(&mut self, card: &RecordingCard) {
        self.close_layer(crate::layers::Layer::Recap);
        self.show_view(teams_model::AppView::Recordings);
        self.open_recording(&card.href);
        self.play_video_from(0);
    }

    pub(crate) fn download_recording(&mut self, card: &RecordingCard) {
        if let Some(m) = meeting(&card.href) {
            self.download_sample_video(m.id, m.title);
        }
    }

    pub(crate) fn download_transcript(&mut self, card: &RecordingCard) {
        if let Some(m) = meeting(&card.href) {
            crate::web::drive::download(&format!("{}.vtt", m.title), m.vtt().as_bytes());
        }
    }

    pub fn close_recording(&mut self) {
        if self.recording_is_open() {
            self.ui.layers.video_player = None;
            self.ui.recordings.followed = None;
        }
    }

    pub fn recordings_poll(&mut self, tx: &mut Tx) -> bool {
        let Some((m, v)) = self.playing_meeting() else { return false };
        if self.ui.shell.view != teams_model::AppView::Recordings {
            self.close_recording();
            return true;
        }
        if !v.inline() || !v.shown.playing || !self.ui.recordings.transcript_ready(m.id) { return false }
        let n = m.active(v.shown.position_ms);
        if self.ui.recordings.followed == Some(n) { return false }
        self.ui.recordings.followed = Some(n);
        self.ui.scrollbars.stop(crate::scrollbar::Surface::RecordingTranscript);
        tx.scroll_key_to(format!("rec-cue-{n}"), 0.0);
        true
    }
}

pub fn view(s: &Teams, width: f32) -> El {
    let t = Look::current();
    let r = &s.ui.recordings;
    let Some((m, v)) = s.playing_meeting() else {
        return library::library(s, width, &r.local, &r.shared, false, &t);
    };
    if !v.inline() { return col().grow(1.0) }
    let (stacked, player_w, transcript_w) = library::pane_widths(width);
    let active = m.active(v.controls_state().position_ms);
    let volume = s.m.read().prefs.video_volume;
    let mut stage = col().key("rec-stage").w_full().grow(1.0).min_h(0.0).center();
    let video = m.cover.is_some();
    if video {
        let picture = video::picture(v, &s.m.read().media, &t);
        stage = stage.child(col().w_full().grow(1.0).min_h(0.0).child(picture));
    }
    if !stacked || !video {
        let tiles: Vec<_> = m.people.iter().map(|p| Tile {
            name: p.name.into(), user_id: Some(p.id.into()), is_me: p.id == "fx-me",
            ring: v.shown.playing && p.id == m.cues[active].1.id,
        }).collect();
        let inset = if stacked { 8.0 } else { 24.0 };
        stage = stage.padding(inset).gap(16.0)
            .child(library::participants(s, &tiles, video || stacked, player_w - 2.0 * inset, &t));
    }
    let controls = if video {
        video::controls(v, player_w, volume, &t)
    } else {
        stage = video::playback_surface(stage, v, &t);
        video::audio_controls(v, player_w, volume, &t)
    };
    let left = col().grow(1.0).min_w(0.0).min_h(if stacked { 214.0 } else { 0.0 }).child(stage).child(controls);
    let mut header = library::header(m.title, &t);
    let mut transcript = col().w_full().px(18.0).py(12.0).gap(4.0);
    if r.transcript_ready(m.id) {
        transcript = transcript.children(m.transcript().enumerate().map(|(n, cue)| {
            let (ms, p, _) = m.cues[n];
            let face = crate::profile::avatar(s, p.name, p.id, None, 26.0, &t);
            library::cue_row(n, &cue, Some(ms), face, n == active, &t)
        }));
    } else {
        header = header.justify_between().child(Button::new("Transcribe").tone(ButtonTone::Primary)
            .on_press(move |s: &mut Teams| {
                if let Some(entry) = s.ui.recordings.local.iter_mut().find(|e| e.id == m.id) {
                    entry.has_transcript = true;
                }
            }).build(t.paint()).key("rec-transcribe"));
        transcript = transcript.child(text("Choose Transcribe to reveal the prepared transcript for this demo.")
            .font(crate::look::NOTE).color(t.secondary).wrap().w_full());
    }
    library::detail(s, header, left, transcript, stacked, transcript_w, &t)
}
