//! A video playing, as the GPUI app's (`src/ui/app/media.rs`: `open_video`,
//! `render_inline_video`, `render_video_player`, `render_video_controls`):
//! a message's video file shows as a tile with its poster (OneDrive's
//! thumbnail) under a play mark; a press fetches the file and plays it in
//! the tile, compact controls along its foot (play and pause, the time, a
//! scrub bar, mute, loudness, and one that moves it over the window). Over
//! the window the file actions and full screen sit with the controls
//! below the picture. A call recorded on this
//! computer plays through the same slot in the Recordings view
//! (`recordings`), as the GPUI app's does.
//!
//! The decoding is teams-call's (`player.rs`, under the `calls` feature):
//! its thread decodes the H.264 and the sound, plays the sound through
//! cpal, keeps the clock on the sound, and hands each picture as it comes
//! due as NV12 to the tile's [`NativeSurface`], which draws it on the GPU
//! and wakes the window (no view runs for a picture: `player.rs` here).
//! While one plays the poll reads its clock ten times a second, and the
//! view runs when what it draws (the time, the bar, play or pause) moved.
//!
//! What is fetched: the file through the shares API (a read). An observer
//! keeps it in memory, reading the GPUI app's copy from its cache when that
//! has one; the live copy keeps it in the cache for the next time, as the
//! GPUI app does. Download writes to Downloads: only the live copy does it.
//!
//! A video plays on until the user stops or closes it, as the GPUI app's
//! does, its row scrolled away or another view over it: while nothing
//! draws its tile (that, or the window hidden or minimised), its pictures
//! stop going to the surface; the sound carries on, as a player's does.

#[cfg(feature = "calls")]
pub mod player;
mod view;

use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use rune::{NativeSurface, Tx};
use teams_core::api::TeamsClient;
use teams_core::util::FileCard;
use teams_model::call::PlaybackSpeed;

pub use view::{card, layer_view};
#[cfg(any(feature = "calls", target_arch = "wasm32"))]
pub(crate) use view::playback_surface;
#[cfg(any(feature = "calls", target_arch = "wasm32"))]
pub(crate) use view::controls;
#[cfg(target_arch = "wasm32")]
pub(crate) use view::{audio_controls, picture};

use crate::media::Pic;
use crate::state::{Pane, Teams};

/// How often the poll reads a playing video's clock, in seconds.
pub const TICK: f64 = 0.1;
/// How often the poll checks a playing video whose card is not drawn
/// (another view, another chat, or scrolled off screen): enough to notice
/// end or failure without waking the window ten times a second.
const HIDDEN_TICK: f64 = 0.5;

/// The kinds of file a card plays (the GPUI app's `PreviewKind::Video`).
pub const VIDEO: &[&str] = &["mp4", "m4v", "mov", "webm", "mkv", "avi"];

/// Whether a file with extension `ext` plays in its card.
pub fn is_video(ext: &str) -> bool {
    VIDEO.contains(&ext)
}

/// What the window reads and asks of a player: teams-call's, or a test's
/// ([`Fake`]).
pub trait Playback {
    #[cfg(target_arch = "wasm32")]
    fn pixels(&self) -> Option<&rune::Pixels> { None }
    fn position(&self) -> Duration;
    fn duration(&self) -> Duration;
    fn is_playing(&self) -> bool;
    fn has_ended(&self) -> bool;
    fn is_muted(&self) -> bool;
    /// Why it stopped, when it failed.
    fn error(&self) -> Option<String>;
    fn play(&mut self);
    fn pause(&mut self);
    fn seek(&mut self, to: Duration);
    fn set_speed(&mut self, speed: PlaybackSpeed);
    fn set_muted(&mut self, muted: bool);
    /// Loudness, 0 (silent) to 1.
    fn set_volume(&mut self, volume: f32);

    /// Play when paused (from the start again once ended), else pause.
    fn toggle(&mut self) {
        if self.is_playing() { self.pause() } else { self.play() }
    }
}

/// What plays.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    /// A file shared in a message: its link, and the message, in its pane.
    Share { url: String, pane: Pane, msg: String },
    /// A call recorded on this computer, by its id.
    Recording(String),
}

/// Where the video is.
pub enum Phase {
    /// The file is on its way.
    Fetching,
    Ready(Box<dyn Playback>),
    /// It didn't come or wouldn't play: why, as the tile says it.
    Failed(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Feedback {
    Toggle { paused: bool, until: Duration },
    DoubleSpeed,
}

/// What the controls draw of the player, as the poll last read it: the
/// view runs again when it changes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Shown {
    pub position_ms: u64,
    pub duration_ms: u64,
    pub playing: bool,
    pub ended: bool,
    pub muted: bool,
    /// A picture has reached the surface.
    pub pictured: bool,
    feedback: Option<Feedback>,
}

impl Shown {
    /// How far through it is, 0 to 1 (the end, once ended).
    pub fn fraction(&self) -> f32 {
        match (self.ended, self.duration_ms) {
            (true, _) => 1.0,
            (_, 0) => 0.0,
            (_, d) => (self.position_ms as f32 / d as f32).clamp(0.0, 1.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Presentation {
    Inline,
    Dialog,
    FullScreen { was_full_screen: bool },
}

/// The same decoder and surface stay alive across presentation changes.
pub struct VideoPlayer {
    pub source: Source,
    pub title: String,
    /// The card's poster, drawn faded until a picture comes.
    pub poster: Option<Pic>,
    presentation: Presentation,
    pub phase: Phase,
    pub(crate) error_copy: rune_kit::CopyButtonState,
    /// Where its pictures are drawn from: the player hands them here.
    pub surface: NativeSurface,
    /// What the player handed the surface.
    pub pictured: Handed,
    pub shown: Shown,
    speed: PlaybackSpeed,
    speed_menu: bool,
    /// Preview the drag without queueing a decoder seek for every pointer move.
    scrub_ms: Option<u64>,
    /// Space plays and pauses it: its picture or controls were pressed
    /// last (the GPUI app's `video_focus`).
    pub focused: bool,
}

impl std::fmt::Debug for VideoPlayer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let phase = match &self.phase {
            Phase::Fetching => "fetching".to_owned(),
            Phase::Ready(_) => "ready".to_owned(),
            Phase::Failed(why) => format!("failed: {why}"),
        };
        f.debug_struct("VideoPlayer").field("source", &self.source).field("presentation", &self.presentation).field("phase", &phase).field("shown", &self.shown).finish()
    }
}

impl VideoPlayer {
    pub fn new(source: Source, title: String, poster: Option<Pic>, inline: bool) -> VideoPlayer {
        crate::quit::note_video();
        VideoPlayer {
            source,
            title,
            poster,
            presentation: if inline { Presentation::Inline } else { Presentation::Dialog },
            phase: Phase::Fetching,
            error_copy: Default::default(),
            surface: NativeSurface::new(),
            pictured: Handed::default(),
            shown: Shown::default(),
            speed: PlaybackSpeed::Normal,
            speed_menu: false,
            scrub_ms: None,
            focused: true,
        }
    }

    pub fn inline(&self) -> bool {
        self.presentation == Presentation::Inline
    }

    /// The control strip and the transcript row cache must see the same preview.
    pub fn controls_state(&self) -> Shown {
        match self.scrub_ms {
            Some(position_ms) => Shown { position_ms, ended: false, ..self.shown },
            None => self.shown,
        }
    }

    /// The player, once ready.
    pub fn playback(&mut self) -> Option<&mut Box<dyn Playback>> {
        match &mut self.phase {
            Phase::Ready(p) => Some(p),
            _ => None,
        }
    }

    /// A file shared at `url` playing.
    pub fn plays(&self, url: &str) -> bool {
        matches!(&self.source, Source::Share { url: u, .. } if u == url)
    }

    /// What the controls draw, read from the player now.
    fn read(&self) -> Shown {
        let pictured = self.pictured.last() > 0;
        match &self.phase {
            Phase::Ready(p) => Shown {
                // To the tenth of a second the bar and the transcript move
                // by: the view runs no more often.
                position_ms: p.position().as_millis() as u64 / 100 * 100,
                duration_ms: p.duration().as_millis() as u64,
                playing: p.is_playing(),
                ended: p.has_ended(),
                muted: p.is_muted(),
                pictured,
                feedback: self.shown.feedback,
            },
            _ => Shown { pictured, ..Shown::default() },
        }
    }
}

/// What a player handed its surface, shared with the player's thread:
/// the last picture's number (0: none yet, or cleared) and how many went.
#[derive(Clone, Debug, Default)]
pub struct Handed {
    last: Arc<AtomicU64>,
    count: Arc<AtomicU64>,
}

impl Handed {
    pub fn last(&self) -> u64 {
        self.last.load(Ordering::Relaxed)
    }

    pub fn count(&self) -> u64 {
        self.count.load(Ordering::Relaxed)
    }

    /// Picture `seq` went to the surface.
    pub fn pushed(&self, seq: u64) {
        self.last.store(seq, Ordering::Relaxed);
        self.count.fetch_add(1, Ordering::Relaxed);
    }

    /// The surface was cleared.
    pub fn cleared(&self) {
        self.last.store(0, Ordering::Relaxed);
    }
}

/// What a video file's card in a message draws, for its row's version.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum CardState {
    /// Not playing: its tile.
    Tile,
    /// Playing here: on its way, failed, or as the controls show it.
    Fetching,
    Failed(String),
    Playing(Shown),
    /// Playing over the window: the tile again.
    Over,
}

impl Teams {
    /// What a message's video `file` draws in its card.
    pub fn video_card_state(&self, file: &FileCard) -> CardState {
        let Some(v) = self.ui.layers.video_player.as_ref().filter(|v| v.plays(&file.url)) else { return CardState::Tile };
        if !v.inline() {
            return CardState::Over;
        }
        match &v.phase {
            Phase::Fetching => CardState::Fetching,
            Phase::Failed(why) => CardState::Failed(why.clone()),
            Phase::Ready(_) => CardState::Playing(v.controls_state()),
        }
    }

    /// Play `file`, shared in message `msg` of `pane`, in its card
    /// (`inline`) or over the window: fetched (the GPUI app's copy in its
    /// cache when it has one), then handed to the player. Offline nothing
    /// is fetched and the tile says so.
    pub fn open_video(&mut self, pane: Pane, msg: &str, file: &FileCard, inline: bool) {
        if file.url.is_empty() {
            return;
        }
        let source = Source::Share { url: file.url.clone(), pane, msg: msg.to_owned() };
        let poster = Some(Pic::VideoPoster(file.url.clone()));
        let player = VideoPlayer::new(source.clone(), file.name.clone(), poster, inline);
        // Each picture wakes the window to draw it.
        player.surface.set_waker(self.m.read().media.waker());
        self.ui.layers.video_player = Some(player);
        // The composer lets the keyboard go, so Space plays and pauses.
        self.composer_mut(pane).edit.focused = false;
        let ext = if file.ext.is_empty() { "mp4".to_owned() } else { file.ext.clone() };
        let name = cache_name(&file.url, &ext);
        let (url, keep, fetched) = (file.url.clone(), self.svc.live(), source.clone());
        let went = self.svc.spawn(
            move |client| async move { fetch(&client, &url, &name, keep).await },
            move |s: &mut Teams, result, _| s.on_video_fetched(&fetched, result),
        );
        if !went {
            self.video_failed(&source, OFFLINE.to_owned());
        }
    }

    /// The file for `source` came (or didn't): it goes to the player. A
    /// video closed or replaced meanwhile drops it, and so does one that
    /// plays already (pressed again, it was asked for twice).
    pub fn on_video_fetched(&mut self, source: &Source, result: anyhow::Result<Vec<u8>>) -> bool {
        if self.ui.layers.video_player.as_ref().is_some_and(|v| v.source == *source && matches!(v.phase, Phase::Ready(_))) {
            return false;
        }
        match result {
            Ok(bytes) => {
                let Some(v) = self.ui.layers.video_player.as_ref().filter(|v| v.source == *source) else { return false };
                let player = open_bytes(bytes, &v.surface, &v.pictured);
                self.video_ready(source, player)
            }
            Err(e) => {
                log::warn!("video {source:?}: {e:#}");
                self.video_failed(source, format!("Couldn't fetch the video: {}. Nothing changed; press the tile to try again.", crate::status::whole(&e)))
            }
        }
    }

    /// The player for `source`, or why there is none. The loudness is the
    /// one last set; `TEAMS_MUTE_VIDEO` keeps it silent (test runs).
    pub fn video_ready(&mut self, source: &Source, player: Result<Box<dyn Playback>, String>) -> bool {
        let volume = self.m.read().prefs.video_volume;
        let Some(v) = self.ui.layers.video_player.as_mut().filter(|v| v.source == *source) else { return false };
        match player {
            Ok(mut p) => {
                p.set_volume(volume);
                if std::env::var_os("TEAMS_MUTE_VIDEO").is_some() {
                    p.set_muted(true);
                }
                v.phase = Phase::Ready(p);
                v.shown = v.read();
            }
            Err(why) => v.phase = Phase::Failed(why),
        }
        true
    }

    fn video_failed(&mut self, source: &Source, why: String) -> bool {
        let Some(v) = self.ui.layers.video_player.as_mut().filter(|v| v.source == *source) else { return false };
        v.phase = Phase::Failed(why);
        true
    }

    /// A press on a video's picture or its play button: play or pause it,
    /// the keyboard's Space doing the same from now on.
    pub fn toggle_video(&mut self) {
        let Some(v) = self.ui.layers.video_player.as_mut() else { return };
        v.focused = true;
        let speed = v.speed;
        if let Some(p) = v.playback() {
            let paused = p.is_playing();
            p.set_speed(speed);
            p.toggle();
            v.shown.feedback = Some(Feedback::Toggle { paused, until: Duration::from_secs_f64(self.ui.clock.now() + 0.4) });
        }
        self.refresh_video();
    }

    fn choose_video_speed(&mut self, speed: PlaybackSpeed) {
        let Some(v) = self.ui.layers.video_player.as_mut() else { return };
        v.speed_menu = false;
        v.speed = speed;
        v.focused = true;
        if v.shown.feedback != Some(Feedback::DoubleSpeed) && let Some(p) = v.playback() {
            p.set_speed(speed);
        }
    }

    fn hold_video(&mut self, held: bool) {
        let Some(v) = self.ui.layers.video_player.as_mut() else { return };
        if !held && v.shown.feedback != Some(Feedback::DoubleSpeed) {
            return;
        }
        let speed = v.speed;
        if let Some(p) = v.playback() {
            let fast = held && p.is_playing();
            p.set_speed(if fast { PlaybackSpeed::Double } else { speed });
            v.shown.feedback = fast.then_some(Feedback::DoubleSpeed);
            v.focused = true;
        }
    }

    /// Seek to `fraction` of the way through (a press on the scrub bar).
    pub fn seek_video(&mut self, fraction: f32) {
        let Some(v) = self.ui.layers.video_player.as_mut() else { return };
        v.focused = true;
        if let Some(p) = v.playback() {
            let to = p.duration().mul_f32(fraction.clamp(0.0, 1.0));
            p.seek(to);
        }
        self.refresh_video();
    }

    /// Seek to `ms` and play (a transcript line's time).
    pub fn play_video_from(&mut self, ms: u64) {
        if let Some(p) = self.ui.layers.video_player.as_mut().and_then(|v| v.playback()) {
            p.seek(Duration::from_millis(ms));
            p.play();
        }
        self.refresh_video();
    }

    /// Mute or unmute.
    pub fn toggle_video_mute(&mut self) {
        if let Some(p) = self.ui.layers.video_player.as_mut().and_then(|v| v.playback()) {
            let muted = p.is_muted();
            p.set_muted(!muted);
        }
        self.refresh_video();
    }

    /// The loudness from the slider (0 to 1), kept as a setting is: a
    /// sound turned up unmutes.
    pub fn set_video_volume(&mut self, volume: f32) {
        let volume = volume.clamp(0.0, 1.0);
        self.m.write().prefs.video_volume = volume;
        self.prefs_changed();
        if let Some(p) = self.ui.layers.video_player.as_mut().and_then(|v| v.playback()) {
            p.set_volume(volume);
            if volume > 0.0 && p.is_muted() {
                p.set_muted(false);
            }
        }
        self.refresh_video();
    }

    /// The card's expand: the same playback carries on over the window.
    pub fn expand_video(&mut self) {
        if let Some(v) = self.ui.layers.video_player.as_mut() {
            v.presentation = Presentation::Dialog;
            v.focused = true;
        }
    }

    #[cfg(target_arch = "wasm32")]
    pub(crate) fn return_to_recording(&mut self) -> bool {
        let Some(v) = self.ui.layers.video_player.as_mut() else { return false };
        if v.inline() || !matches!(v.source, Source::Recording(_)) { return false; }
        v.speed_menu = false;
        v.presentation = Presentation::Inline;
        true
    }

    fn toggle_video_full_screen(&mut self, was_full_screen: bool, tx: &mut Tx) {
        let Some(v) = self.ui.layers.video_player.as_mut() else { return };
        // The website owns browser fullscreen. Skip the file dialog and
        // keep the same decoder when the recording fills the demo.
        #[cfg(target_arch = "wasm32")]
        if matches!(v.source, Source::Recording(_)) {
            if v.inline() {
                v.presentation = Presentation::FullScreen { was_full_screen: false };
                v.focused = true;
            } else {
                self.return_to_recording();
            }
            tx.instant();
            return;
        }
        match v.presentation {
            Presentation::Dialog => {
                v.presentation = Presentation::FullScreen { was_full_screen };
                tx.set_full_screen(true);
            }
            Presentation::FullScreen { was_full_screen } => {
                v.presentation = Presentation::Dialog;
                tx.set_full_screen(was_full_screen);
            }
            Presentation::Inline => return,
        }
        tx.instant();
    }

    /// Space, with no field taking it: the video pressed last plays or
    /// pauses. Whether it was the video's.
    pub fn video_key(&mut self) -> bool {
        if !self.ui.layers.video_player.as_ref().is_some_and(|v| v.focused && matches!(v.phase, Phase::Ready(_))) {
            return false;
        }
        self.toggle_video();
        true
    }

    /// Read the player into what the controls draw now (after a press,
    /// rather than at the next tick).
    fn refresh_video(&mut self) {
        if let Some(v) = self.ui.layers.video_player.as_mut() {
            v.shown = v.read();
        }
    }

    /// Whether the active video player is currently drawn in this window:
    /// expanded over the window, an open recording in Recordings, or an
    /// inline video whose message row is in view in a drawn transcript.
    fn video_drawn(&self) -> bool {
        let Some(v) = self.ui.layers.video_player.as_ref() else { return false };
        if !v.inline() {
            return true;
        }
        match &v.source {
            Source::Recording(_id) => {
                #[cfg(feature = "calls")]
                {
                    !self.call_drawn_here()
                        && self.ui.settings.page.is_none()
                        && self.ui.shell.view == teams_model::AppView::Recordings
                        && self.ui.recordings.open.as_deref() == Some(_id.as_str())
                }
                #[cfg(target_arch = "wasm32")]
                {
                    self.ui.shell.view == teams_model::AppView::Recordings
                }
                #[cfg(not(any(feature = "calls", target_arch = "wasm32")))]
                {
                    false
                }
            }
            Source::Share { pane, msg, .. } => {
                if *pane != Pane::Meeting && self.call_drawn_here() {
                    return false;
                }
                if !self.transcript_drawn(*pane) {
                    return false;
                }
                let m = self.m.read();
                let Some(conv) = m.panes[pane.ix()].conv.as_ref() else { return false };
                let messages = conv.messages();
                let rows = &self.ui.transcript.rows[pane.ix()];
                // Before the list reports its visible rows, keep updating while
                // the message belongs to the open conversation.
                if rows.is_empty() {
                    messages.iter().any(|m| m.id == *msg)
                } else {
                    let shown = rows.start.min(messages.len())..rows.end.min(messages.len());
                    messages.get(shown).unwrap_or_default().iter().any(|m| m.id == *msg)
                }
            }
        }
    }

    /// The poll's part: what a video's controls draw follows its player,
    /// read ten times a second while it plays; a player that failed says
    /// why. When the video's card is not drawn (another view, another chat,
    /// or scrolled off screen), playback state still updates without
    /// triggering full-window redraws ten times a second. Whether the view
    /// changed.
    pub fn video_poll(&mut self, tx: &mut Tx) -> bool {
        let Some(v) = self.ui.layers.video_player.as_mut() else { return false };
        let mut changed = false;
        if let Phase::Ready(p) = &v.phase
            && let Some(why) = p.error()
        {
            v.phase = Phase::Failed(format!("The video stopped: {why}"));
            changed = true;
        }
        let mut now = v.read();
        match now.feedback {
            Some(Feedback::Toggle { until, .. }) => {
                let remaining = until.saturating_sub(Duration::from_secs_f64(self.ui.clock.now()));
                if remaining.is_zero() {
                    now.feedback = None;
                } else {
                    tx.wake_after(remaining);
                }
            }
            Some(Feedback::DoubleSpeed) if !now.playing => {
                let speed = v.speed;
                if let Some(p) = v.playback() {
                    p.set_speed(speed);
                }
                now.feedback = None;
            }
            _ => {}
        }
        changed |= now != v.shown;
        if now.ended && !v.shown.ended {
            log::info!(
                "video played to its end: {} pictures to the surface (the last numbered {}), the surface drawn {} times",
                v.pictured.count(),
                v.pictured.last(),
                v.surface.counts().0
            );
        }
        v.shown = now;
        let drawn = self.video_drawn();
        if now.playing {
            tx.wake_after(Duration::from_secs_f64(if drawn { TICK } else { HIDDEN_TICK }));
        }
        changed && drawn
    }

}

/// What a tile says offline, where nothing is fetched.
const OFFLINE: &str = "This window is offline. Open the video in your browser.";

/// The name the GPUI app keeps a shared video under in its cache
/// (`store::video_path`): the link hashed, with the file's extension.
pub fn cache_name(url: &str, ext: &str) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    url.hash(&mut hasher);
    format!("{:016x}.{ext}", hasher.finish())
}

/// The video shared at `url`: the GPUI app's copy in its cache (`name`
/// under `video/`, read only) when it has one, else fetched through the
/// shares API; `keep` (the live copy) keeps it there for the next time, as
/// the GPUI app does, and an observer reads it into one buffer of its
/// size. No error carries the download link.
#[cfg(target_arch = "wasm32")]
async fn fetch(_: &TeamsClient, _: &str, _: &str, _: bool) -> anyhow::Result<Vec<u8>> {
    anyhow::bail!(OFFLINE)
}

#[cfg(not(target_arch = "wasm32"))]
async fn fetch(client: &TeamsClient, url: &str, name: &str, keep: bool) -> anyhow::Result<Vec<u8>> {
    let cached = teams_core::store::cache_root().join("video").join(name);
    if let Ok(bytes) = tokio::fs::read(&cached).await
        && !bytes.is_empty()
    {
        return Ok(bytes);
    }
    let (_, _, info) = client.share_link_item(url).await?;
    if keep {
        let path = teams_core::store::video_path(name);
        download_whole(client, &info.download_url, &path).await?;
        return Ok(tokio::fs::read(&path).await?);
    }
    client.fetch_download(&info.download_url, &info.name, info.size, u64::MAX).await
}

/// The video at `url` kept at `path` once all of it is here: what is
/// there is played as the whole video from then on.
#[cfg(not(target_arch = "wasm32"))]
async fn download_whole(client: &TeamsClient, url: &str, path: &std::path::Path) -> anyhow::Result<()> {
    let part = path.with_added_extension("part");
    if let Err(e) = client.download_to_file(url, &part).await {
        if let Err(kept) = tokio::fs::remove_file(&part).await {
            log::debug!("video: {} was not removed: {kept}", part.display());
        }
        return Err(e);
    }
    Ok(tokio::fs::rename(&part, path).await?)
}

/// A player for the file in `bytes`, its pictures going to `surface`
/// (teams-call's, under the `calls` feature).
#[cfg(feature = "calls")]
fn open_bytes(bytes: Vec<u8>, surface: &NativeSurface, pictured: &Handed) -> Result<Box<dyn Playback>, String> {
    player::open_bytes(bytes, surface, pictured)
}

/// Without the `calls` feature there is no player.
#[cfg(not(feature = "calls"))]
fn open_bytes(_: Vec<u8>, _: &NativeSurface, _: &Handed) -> Result<Box<dyn Playback>, String> {
    Err(NO_PLAYER.to_owned())
}

/// What a tile says in a build without the player.
#[cfg(not(feature = "calls"))]
const NO_PLAYER: &str = "This build plays no video (it was built without calls). Open it in the browser.";

/// A player for tests and scenes: its clock moves only when told
/// ([`FakeClock::set`]), and it records what was asked of it.
pub struct Fake {
    clock: FakeClock,
}

/// A [`Fake`] player's state, shared with the test driving it.
#[derive(Clone, Default)]
pub struct FakeClock(Arc<std::sync::Mutex<FakeState>>);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FakeState {
    pub position: Duration,
    pub duration: Duration,
    pub playing: bool,
    pub ended: bool,
    pub muted: bool,
    pub volume: f32,
    pub speed: PlaybackSpeed,
    pub error: Option<String>,
    /// Every seek asked for, in order.
    pub seeks: Vec<Duration>,
}

impl FakeClock {
    pub fn state(&self) -> FakeState {
        self.0.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// Change the player's state, as its thread would.
    pub fn set(&self, f: impl FnOnce(&mut FakeState)) {
        if let Ok(mut s) = self.0.lock() {
            f(&mut s);
        }
    }
}

impl Fake {
    /// A paused player of a video `duration` long, and its clock.
    pub fn with_clock(duration: Duration) -> (Box<dyn Playback>, FakeClock) {
        let clock = FakeClock::default();
        clock.set(|s| {
            s.duration = duration;
            s.volume = 1.0;
        });
        (Box::new(Fake { clock: clock.clone() }), clock)
    }
}

impl Playback for Fake {
    fn set_speed(&mut self, speed: PlaybackSpeed) {
        self.clock.set(|s| s.speed = speed);
    }
    fn position(&self) -> Duration {
        self.clock.state().position
    }
    fn duration(&self) -> Duration {
        self.clock.state().duration
    }
    fn is_playing(&self) -> bool {
        self.clock.state().playing
    }
    fn has_ended(&self) -> bool {
        self.clock.state().ended
    }
    fn is_muted(&self) -> bool {
        self.clock.state().muted
    }
    fn error(&self) -> Option<String> {
        self.clock.state().error
    }
    fn play(&mut self) {
        self.clock.set(|s| {
            if s.ended {
                s.position = Duration::ZERO;
                s.ended = false;
            }
            s.playing = true;
        });
    }
    fn pause(&mut self) {
        self.clock.set(|s| s.playing = false);
    }
    fn seek(&mut self, to: Duration) {
        self.clock.set(|s| {
            s.position = to.min(s.duration);
            s.ended = false;
            s.seeks.push(to);
        });
    }
    fn set_muted(&mut self, muted: bool) {
        self.clock.set(|s| s.muted = muted);
    }
    fn set_volume(&mut self, volume: f32) {
        self.clock.set(|s| s.volume = volume);
    }
}

#[cfg(test)]
mod download_tests;
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_video_is_kept_under_the_gpui_apps_name_for_it() {
        let a = cache_name("https://fx.sharepoint.com/:v:/r/clip.mp4", "mp4");
        assert_eq!(a, cache_name("https://fx.sharepoint.com/:v:/r/clip.mp4", "mp4"), "the same each time");
        assert!(a.ends_with(".mp4") && a.len() == 16 + 4, "{a}");
        assert_ne!(a, cache_name("https://fx.sharepoint.com/:v:/r/other.mp4", "mp4"));
    }

    #[test]
    fn the_bar_is_full_once_ended_and_empty_with_no_length() {
        let s = Shown { position_ms: 500, duration_ms: 2000, ..Shown::default() };
        assert_eq!(s.fraction(), 0.25);
        assert_eq!(Shown { ended: true, ..s }.fraction(), 1.0);
        assert_eq!(Shown::default().fraction(), 0.0);
    }

    #[test]
    fn a_hidden_inline_video_updates_state_without_requesting_redraws() {
        let (s, clock) = crate::rec_scenes::video_inline_fake(Duration::ZERO, true);
        let mut rt = crate::testing::runtime(s);
        rt.frame(0.1);
        assert!(rt.state.video_drawn(), "visible inline video is drawn");

        clock.set(|c| c.position = Duration::from_millis(200));
        assert!(rt.update_if(|s, tx| s.video_poll(tx)), "visible playback requests redraw");
        assert_eq!(rt.state.ui.layers.video_player.as_ref().map(|v| v.shown.position_ms), Some(200));

        // Behind another view: playback state still tracks the clock without redrawing.
        rt.update(|s, _| s.show_view(teams_model::AppView::Calendar));
        assert!(!rt.state.video_drawn());
        clock.set(|c| c.position = Duration::from_millis(400));
        assert!(!rt.update_if(|s, tx| s.video_poll(tx)), "hidden behind another view skips redraw");
        assert_eq!(rt.state.ui.layers.video_player.as_ref().map(|v| v.shown.position_ms), Some(400));

        // Back in chat, but scrolled out of the visible rows: also skips redraws.
        rt.update(|s, _| s.show_view(teams_model::AppView::Chat));
        let at = rt
            .state
            .m
            .read()
            .panes[Pane::Main.ix()]
            .conv
            .as_ref()
            .and_then(|c| c.messages().iter().position(|m| m.id == crate::rec_scenes::VIDEO_MSG))
            .unwrap_or(0);
        assert!(at > 0);
        rt.update(|s, _| s.ui.transcript.rows[Pane::Main.ix()] = 0..at);
        assert!(!rt.state.video_drawn());
        clock.set(|c| c.position = Duration::from_millis(600));
        assert!(!rt.update_if(|s, tx| s.video_poll(tx)), "scrolled off screen skips redraw");
        assert_eq!(rt.state.ui.layers.video_player.as_ref().map(|v| v.shown.position_ms), Some(600));

        // Expanded over the window: always drawn and redraws as time advances.
        rt.update(|s, _| s.expand_video());
        assert!(rt.state.video_drawn());
        clock.set(|c| c.position = Duration::from_millis(800));
        assert!(rt.update_if(|s, tx| s.video_poll(tx)), "expanded video always redraws");
        assert_eq!(rt.state.ui.layers.video_player.as_ref().map(|v| v.shown.position_ms), Some(800));
    }
}
