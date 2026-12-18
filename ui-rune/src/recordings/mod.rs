//! The Recordings library lists local sessions and Teams meeting recaps.
//! Local playback follows the active speaker, share and transcript. Only
//! the live copy can queue transcription. Teams handles its own transcripts
//! and permissions through the same recap as the chat card.

mod fixture;
mod item;
mod library;
mod people;
mod view;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;

use rune::{Tx, Waker};
use teams_call::call::record::{self, Entry, Talk};
use teams_call::transcribe::{self, Progress};
use teams_core::api::Change;
use teams_core::util::{VttCue, parse_vtt};
use teams_model::AppView;

pub use fixture::{FIXTURE_ME, fixture_root, write_fixture};
pub(crate) use view::SWITCH_WIDTH;
pub use view::{card_key, layout_switch, short_duration, view};

use crate::media::{Pic, Region};
use crate::notice::Held;
use crate::state::Teams;
use crate::timers::Timer;
use crate::video::{Phase, Playback, Source, VideoPlayer};

/// How often the view reads the transcription queue, in seconds (the
/// GPUI app's tick).
pub const QUEUE_EVERY: f64 = 0.4;
/// How often it reads the listing again, in seconds.
pub const LISTING_EVERY: f64 = 5.0;

/// Where a recording's transcript is in a queue, read by its directory:
/// teams-call's ([`transcribe::progress`]), or a test's.
pub type QueueOf = Rc<dyn Fn(&Path) -> Option<Progress>>;

/// The view's state.
pub struct RecordingsUi {
    /// The directory of recordings: the data directory's, or a fixture's.
    pub root: PathBuf,
    /// Newest first, as last read.
    pub entries: Vec<Entry>,
    shared: library::Library,
    people: people::People,
    /// The recording open over the grid, by id.
    pub open: Option<String>,
    /// Transcripts read from disk, by id.
    pub transcripts: HashMap<String, Vec<VttCue>>,
    /// Who talked when, by id, read off this thread as each is opened.
    pub talk: HashMap<String, Talk>,
    /// The transcript line last brought to the top as it played.
    pub followed: Option<usize>,
    /// A recording that wouldn't open in the player: its id, and why.
    pub player_error: Option<(String, String)>,
    /// Where each recording's transcript is in the queue, by id.
    pub queue: HashMap<String, Progress>,
    pub queue_of: QueueOf,
    /// The queue's tick is armed.
    pub ticking: bool,
    /// When the listing is read next, on the poll clock.
    pub next_listing: f64,
    talk_tx: mpsc::Sender<(String, Talk)>,
    talk_rx: mpsc::Receiver<(String, Talk)>,
    /// Wakes the window when a read finishes off this thread.
    pub wake: Option<Waker>,
}

impl RecordingsUi {
    /// The view over the recordings beside `cache`: the data directory's
    /// for the GPUI app's cache on disk, none for fixtures (a scene or a
    /// test names its own).
    pub fn of(cache: &crate::services::Cache) -> RecordingsUi {
        let root = match cache {
            crate::services::Cache::Disk(_) => teams_core::store::data_root().join("recordings"),
            crate::services::Cache::Fixtures(_) => PathBuf::new(),
        };
        RecordingsUi { root, ..RecordingsUi::default() }
    }

    /// Wake the window with `wake` when a read finishes off its thread.
    pub fn wake_with(&mut self, wake: Waker) {
        self.wake = Some(wake);
    }
}

impl Default for RecordingsUi {
    fn default() -> RecordingsUi {
        let (talk_tx, talk_rx) = mpsc::channel();
        RecordingsUi {
            root: PathBuf::new(),
            entries: Vec::new(),
            shared: library::Library::default(),
            people: Default::default(),
            open: None,
            transcripts: HashMap::new(),
            talk: HashMap::new(),
            followed: None,
            player_error: None,
            queue: HashMap::new(),
            queue_of: Rc::new(transcribe::progress),
            ticking: false,
            next_listing: 0.0,
            talk_tx,
            talk_rx,
            wake: None,
        }
    }
}

/// A transcript line's start ("h:mm:ss") in ms.
pub fn cue_ms(start: &str) -> Option<u64> {
    start.split(':').try_fold(0u64, |acc, part| Some(acc * 60 + part.parse::<u64>().ok()?)).map(|s| s * 1000)
}

/// What a card or the open recording says of its transcript's progress.
pub fn progress_label(p: &Progress) -> String {
    match p {
        Progress::Queued => "Waiting to transcribe".into(),
        Progress::Downloading(got, all) => format!("Downloading the speech model, {} of {} MB", megabytes(*got), megabytes(*all)),
        Progress::Transcribing(pct) => format!("Transcribing, {pct}%"),
        Progress::Paused(pct) => format!("Paused for the call, {pct}%"),
        Progress::Failed(e) => format!("Failed: {e}"),
    }
}

/// Bytes as megabytes, to the nearest (the GPUI app's `megabytes`).
fn megabytes(bytes: u64) -> u64 {
    (bytes + 500_000) / 1_000_000
}

/// Whether the transcript is being made (waiting, the model coming, under
/// way).
pub fn running(p: Option<&Progress>) -> bool {
    matches!(p, Some(Progress::Queued | Progress::Downloading(..) | Progress::Transcribing(_) | Progress::Paused(_)))
}

/// One person of a recorded call as a tile, lit as the call lit them.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Tile {
    pub name: String,
    /// Their user object id, for their picture, when known.
    pub user_id: Option<String>,
    pub is_me: bool,
    pub ring: bool,
}

impl Teams {
    /// The view shown (the GPUI app's `show_recordings`): the listing and
    /// the queue read, the queue's tick running while it shows.
    pub fn recordings_shown(&mut self) {
        self.load_attendance();
        self.refresh_shared_recordings(true);
        self.list_recordings();
        self.read_queue();
        self.arm_recordings_tick();
        self.reopen_recording_player();
    }

    /// The open recording's player back, paused at its start, when
    /// leaving the view (or a shared video) took it, as the GPUI app's
    /// view puts it back as it draws (`ensure_recording_player`); not
    /// when it couldn't be opened.
    fn reopen_recording_player(&mut self) {
        let Some(id) = self.ui.recordings.open.clone() else { return };
        let source = Source::Recording(id.clone());
        let failed = self.ui.recordings.player_error.as_ref().is_some_and(|(e, _)| *e == id);
        if failed || self.ui.layers.video_player.as_ref().is_some_and(|v| v.source == source) {
            return;
        }
        self.open_recording(&id);
    }

    /// Read the listing again.
    pub fn list_recordings(&mut self) {
        let r = &mut self.ui.recordings;
        r.entries = record::entries_in(&r.root);
        r.next_listing = self.ui.clock.now() + LISTING_EVERY;
        self.lookup_people();
        self.recording_pictures();
    }

    pub(crate) fn recording_pictures(&mut self) {
        self.refresh_people();
        let r = &self.ui.recordings;
        let mut pics: Vec<Pic> = r.entries.iter().map(|e| e.dir.join("share.png")).map(|p| Pic::Local(p.to_string_lossy().into_owned())).collect();
        if self.ui.shell.view == AppView::Recordings && !self.m.read().prefs.streamer_mode {
            let model = self.m.read();
            for e in &r.shared.cards {
                if let Some(group) = r.people.get(&model.me.id, &e.card.href) {
                    pics.extend(group.people.iter().take(4).filter_map(|p| p.id.clone().map(Pic::Avatar)));
                }
            }
            pics.extend(r.shared.cards.iter().filter_map(|e| e.card.thumbnail_id.clone().map(Pic::RecordingThumb)));
        }
        for pic in &pics {
            self.want_picture(pic);
        }
        self.m.write().media.show(Region::Recordings, pics);
    }

    /// Where each recording's transcript is in the queue: whether that
    /// changed.
    fn read_queue(&mut self) -> bool {
        let r = &mut self.ui.recordings;
        let now: HashMap<String, Progress> = r.entries.iter().filter_map(|e| Some((e.id.clone(), (r.queue_of)(&e.dir)?))).collect();
        let changed = now != r.queue;
        r.queue = now;
        changed
    }

    fn arm_recordings_tick(&mut self) {
        if std::mem::replace(&mut self.ui.recordings.ticking, true) {
            return;
        }
        let at = self.ui.clock.now() + QUEUE_EVERY;
        self.ui.timers.arm(at, Timer::Recordings);
    }

    /// The queue's tick (its timer): the cards follow the queue, a
    /// transcript written is read, the listing is read again now and
    /// then. Away from the view it stops, and the recording playing stops
    /// with it, as the GPUI app's.
    pub fn tick_recordings(&mut self) -> bool {
        self.ui.recordings.ticking = false;
        if self.ui.shell.view != AppView::Recordings {
            return self.close_recording_player();
        }
        let mut changed = false;
        if self.read_queue() || self.ui.clock.now() >= self.ui.recordings.next_listing {
            self.refresh_shared_recordings(false);
            self.list_recordings();
            if let Some(id) = self.ui.recordings.open.clone() {
                self.load_local_transcript(&id);
            }
            changed = true;
        }
        self.arm_recordings_tick();
        changed
    }

    /// The recording `id`, from the listing.
    pub fn recording(&self, id: &str) -> Option<&Entry> {
        self.ui.recordings.entries.iter().find(|e| e.id == id)
    }

    /// Open recording `id` over the grid: its transcript read, who talked
    /// when read off this thread, and the player, paused at its start.
    pub fn open_recording(&mut self, id: &str) {
        let Some(dir) = self.recording(id).map(|e| e.dir.clone()) else { return };
        let source = Source::Recording(id.to_owned());
        if self.ui.layers.video_player.as_ref().is_some_and(|v| v.source == source) {
            return self.open_recording_with(id, Err(String::new()));
        }
        let player = VideoPlayer::new(source, String::new(), None, true);
        let opened = crate::video::player::open_recording(&dir, &player.surface, &player.pictured);
        self.ui.layers.video_player = Some(player);
        self.open_recording_with(id, opened);
    }

    /// [`Teams::open_recording`] with `player` for it (or why there is
    /// none; nothing, when it plays already): teams-call's, or a test's.
    pub fn open_recording_with(&mut self, id: &str, player: Result<Box<dyn Playback>, String>) {
        let Some(entry) = self.recording(id).cloned() else { return };
        let r = &mut self.ui.recordings;
        r.open = Some(id.to_owned());
        r.followed = None;
        r.player_error = None;
        self.load_local_transcript(id);
        if !self.ui.recordings.talk.contains_key(id) {
            let (tx, wake, dir, id) = (self.ui.recordings.talk_tx.clone(), self.ui.recordings.wake.clone(), entry.dir.clone(), id.to_owned());
            let spawned = rune::task::spawn("teams-rune-talk", move || {
                let talk = Talk::read(&dir);
                if tx.send((id, talk)).is_ok()
                    && let Some(wake) = wake
                {
                    wake();
                }
            });
            if let Err(e) = spawned {
                log::warn!("recording: who talked when wasn't read: {e}");
            }
        }
        // The people's pictures, for their tiles and the transcript.
        let mut pics: Vec<Pic> = entry.participants.iter().filter_map(|n| self.user_id_for_name(n)).map(Pic::Avatar).collect();
        if !self.m.read().me.id.is_empty() {
            pics.push(Pic::Avatar(self.m.read().me.id.clone()));
        }
        for pic in &pics {
            self.want_picture(pic);
        }
        self.m.write().media.show(Region::Recordings, pics);
        self.ensure_recording_player(&entry, player);
    }

    /// Wait for who talked when in recording `id` to be read (scenes and
    /// tests, which have no window to wake), at most two seconds.
    pub fn wait_talk(&mut self, id: &str) {
        let started = std::time::Instant::now();
        while !self.ui.recordings.talk.contains_key(id) && started.elapsed() < std::time::Duration::from_secs(2) {
            match self.ui.recordings.talk_rx.recv_timeout(std::time::Duration::from_millis(50)) {
                Ok((id, talk)) => {
                    self.ui.recordings.talk.insert(id, talk);
                }
                Err(_) => continue,
            }
        }
    }

    /// Back to the grid.
    pub fn close_recording(&mut self) {
        self.ui.recordings.open = None;
        self.close_recording_player();
    }

    /// A person's user id, from the names the window knows.
    pub fn user_id_for_name(&self, name: &str) -> Option<String> {
        self.m.read().sidebar.names.iter().find(|(_, v)| *v == name).map(|(k, _)| k.clone())
    }

    /// Put recording `e` in the player, paused at its start, unless it is
    /// there already (`player` is then dropped unused).
    fn ensure_recording_player(&mut self, e: &Entry, player: Result<Box<dyn Playback>, String>) {
        let source = Source::Recording(e.id.clone());
        if self.ui.layers.video_player.as_ref().is_some_and(|v| v.source == source && matches!(v.phase, Phase::Ready(_))) {
            return;
        }
        let mut slot = VideoPlayer::new(source.clone(), e.title.clone(), None, true);
        // The player's pictures go where it was opened onto.
        if let Some(v) = self.ui.layers.video_player.take().filter(|v| v.source == source) {
            slot.surface = v.surface;
            slot.pictured = v.pictured;
        }
        slot.surface.set_waker(self.m.read().media.waker());
        self.ui.layers.video_player = Some(slot);
        match player {
            Ok(p) => {
                self.video_ready(&source, Ok(p));
            }
            Err(why) => {
                self.ui.layers.video_player = None;
                self.ui.recordings.player_error = Some((e.id.clone(), why));
            }
        }
    }

    /// Stop a recording playing, when one is: whether one was.
    fn close_recording_player(&mut self) -> bool {
        let playing = self.ui.layers.video_player.as_ref().is_some_and(|v| matches!(v.source, Source::Recording(_)));
        if playing {
            self.ui.layers.video_player = None;
        }
        playing
    }

    fn load_local_transcript(&mut self, id: &str) {
        let Some(dir) = self.recording(id).map(|e| e.dir.clone()) else { return };
        if let Ok(text) = std::fs::read_to_string(transcribe::transcript_path(&dir)) {
            self.ui.recordings.transcripts.insert(id.to_owned(), parse_vtt(&text));
        }
    }

    /// Make the transcript of recording `id` again (or after a failure);
    /// the one there stays up until the new one is written. It writes
    /// into the recording, so only the live copy does it.
    pub fn transcribe_recording(&mut self, id: &str) {
        if !self.svc.live() {
            let why = self.held(Change::Other).unwrap_or(Held::Observer);
            log::info!("transcribing held ({why:?})");
            return self.notify(match why {
                Held::Offline => "Transcribing wasn't started: this window is offline and writes no files. Transcribe it in the live app.".to_owned(),
                _ => "Transcribing wasn't started: this copy is read-only and writes no files. Transcribe it in the live app.".to_owned(),
            });
        }
        let Some(dir) = self.recording(id).map(|e| e.dir.clone()) else { return };
        transcribe::transcribe(dir);
        self.read_queue();
    }

    /// The poll's part for the view: who talked when, read off this
    /// thread, is taken; while the open recording plays, the line being
    /// spoken is brought to the top as it is reached (one passed while
    /// paused, a seek's, when play starts). Whether the view changed.
    pub fn recordings_poll(&mut self, tx: &mut Tx) -> bool {
        let mut changed = false;
        while let Ok((id, talk)) = self.ui.recordings.talk_rx.try_recv() {
            self.ui.recordings.talk.insert(id, talk);
            changed = true;
        }
        let Some(id) = self.ui.recordings.open.clone() else { return changed };
        let playing = self.recording_player(&id).is_some_and(|v| v.shown.playing);
        let current = self.recording_cue(&id);
        if let (true, Some(n)) = (playing, current)
            && current != self.ui.recordings.followed
        {
            self.ui.scrollbars.stop(crate::scrollbar::Surface::RecordingTranscript);
            tx.scroll_key_to(format!("rec-cue-{n}"), 0.0);
            self.ui.recordings.followed = current;
            changed = true;
        }
        changed
    }

    /// The player, when it plays recording `id`.
    pub fn recording_player(&self, id: &str) -> Option<&VideoPlayer> {
        self.ui.layers.video_player.as_ref().filter(|v| matches!(&v.source, Source::Recording(r) if r == id) && matches!(v.phase, Phase::Ready(_)))
    }

    /// Where recording `id` is playing, in ms (0 before it plays).
    pub fn recording_at(&self, id: &str) -> u64 {
        self.recording_player(id).map_or(0, |v| v.shown.position_ms)
    }

    /// The transcript line being spoken where recording `id` is playing:
    /// the last to start by then, once playback has begun.
    pub fn recording_cue(&self, id: &str) -> Option<usize> {
        let shown = self.recording_player(id)?.shown;
        if shown.position_ms == 0 && !shown.playing {
            return None;
        }
        let cues = self.ui.recordings.transcripts.get(id)?;
        cues.iter().rposition(|c| cue_ms(&c.start).is_some_and(|ms| ms <= shown.position_ms))
    }

    /// Everyone in recorded call `e` as the call's tiles, us first, lit
    /// as the call lit them at `at`: us while our sound was active;
    /// another while they were the dominant speaker and the meeting's
    /// sound was active (with no dominant speaker named yet, the one other
    /// person).
    pub fn recording_tiles(&self, e: &Entry, at: u64) -> Vec<Tile> {
        let talk = self.ui.recordings.talk.get(&e.id);
        let dominant = talk.and_then(|t| t.dominant_at(at));
        let sounding = talk.is_some_and(|t| t.others_at(at));
        let others: Vec<&String> = e.participants.iter().filter(|n| **n != e.me).collect();
        let me = (!e.me.is_empty()).then(|| Tile {
            name: e.me.clone(),
            user_id: (!self.m.read().me.id.is_empty()).then(|| self.m.read().me.id.clone()),
            is_me: true,
            ring: talk.is_some_and(|t| t.me_at(at)),
        });
        let lone = others.len() == 1;
        me.into_iter()
            .chain(others.into_iter().map(|name| Tile {
                name: name.clone(),
                user_id: self.user_id_for_name(name),
                is_me: false,
                ring: sounding && dominant.map_or(lone, |d| d == name),
            }))
            .collect()
    }
}

impl Teams {
    /// The network started: the live copy recording calls transcribes
    /// what the GPUI app left untranscribed and fetches the speech model,
    /// off this thread, as the GPUI app does at its start.
    pub fn recordings_started(&mut self) {
        if !catches_up(self.svc.live(), self.m.read().prefs.local_recording(), std::env::var_os("TEAMS_NO_PERSIST").is_some()) {
            return;
        }
        if let Err(e) = rune::task::spawn_background("teams-rune-catch-up", transcribe::catch_up) {
            log::warn!("recordings: the catch-up didn't start: {e}");
        }
    }
}

impl Teams {
    /// Recording calls turned on in Settings: the live copy fetches the
    /// speech model now, not when the first call ends (the GPUI app's
    /// `toggle_record_calls_pref`); never a test copy.
    pub fn record_calls_turned_on(&mut self) {
        if catches_up(self.svc.live(), true, std::env::var_os("TEAMS_NO_PERSIST").is_some()) {
            transcribe::fetch_model();
        }
    }
}

/// Whether the live copy, recording calls, catches up at start: the
/// transcripts the GPUI app left unmade (it closed before one was), and the
/// speech model (the GPUI app's start). Never a test copy
/// (`TEAMS_NO_PERSIST`).
pub fn catches_up(live: bool, record_calls: bool, no_persist: bool) -> bool {
    live && record_calls && !no_persist
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lines_time_is_read_to_the_second() {
        assert_eq!(cue_ms("0:00:05"), Some(5_000));
        assert_eq!(cue_ms("1:02:03"), Some(3_723_000));
        assert_eq!(cue_ms("soon"), None);
    }

    #[test]
    fn only_the_live_copy_recording_calls_catches_up() {
        assert!(catches_up(true, true, false));
        assert!(!catches_up(false, true, false), "an observer writes no transcripts");
        assert!(!catches_up(true, false, false));
        assert!(!catches_up(true, true, true), "nor a test copy");
    }

    #[test]
    fn the_queue_reads_as_the_gpui_apps_cards() {
        assert_eq!(progress_label(&Progress::Downloading(3 << 20, 487 << 20)), "Downloading the speech model, 3 of 511 MB");
        assert_eq!(progress_label(&Progress::Paused(40)), "Paused for the call, 40%");
        assert_eq!(progress_label(&Progress::Failed("no audio".into())), "Failed: no audio");
        assert_eq!(progress_label(&Progress::Transcribing(42)), "Transcribing, 42%");
        assert!(running(Some(&Progress::Queued)) && !running(Some(&Progress::Failed("x".into()))) && !running(None));
    }
}
