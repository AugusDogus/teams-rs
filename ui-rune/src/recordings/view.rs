//! The Recordings view's drawing (the GPUI app's `render_recordings`,
//! `recording_card`, `render_recording`): the grid of cards, or the open
//! recording's stage, controls and transcript.

use rune::{Color, El, ScrollSpec, SurfaceFit, TextStyle, col, el, icon, memo, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Progress as Bar};
use teams_call::call::record::Entry;
use teams_call::transcribe::Progress;

use super::{Tile, progress_label, running};
use crate::icons;
use crate::look::Look;
use crate::media::Pic;
use crate::recap::{CUE_TEXT, CUE_TIME, SPEAKER, speaker};
use crate::state::Teams;

const EMPTY: TextStyle = crate::look::BODY;
const EMPTY_NOTE: TextStyle = crate::look::NOTE;
const CARD_TITLE: TextStyle = crate::look::TITLE;
const CARD_LINE: TextStyle = crate::look::SMALL;
const HEAD_TITLE: TextStyle = crate::look::TITLE;
const PATH: TextStyle = crate::look::SMALL;
const NOTE: TextStyle = crate::look::NOTE;
const TILE_NAME: TextStyle = crate::look::LABEL;
const TILE_NAME_SMALL: TextStyle = crate::look::META;

/// The view, `width` points wide.
pub fn view(s: &Teams, width: f32) -> El {
    let t = Look::current();
    let r = &s.ui.recordings;
    if let Some(e) = r.open.as_deref().and_then(|id| s.recording(id)) {
        return recording(s, e, width, &t);
    }
    if r.entries.is_empty() {
        let note = if s.m.read().prefs.record_calls {
            "The next call you join is recorded here."
        } else {
            "Turn on \"Record calls on this computer\" in Settings > Calls, and the calls you join land here."
        };
        return col()
            .key("recordings-empty")
            .w_full()
            .grow(1.0)
            .min_h(0.0)
            .center()
            .gap(8.0)
            .child(text("No recordings yet.").font(EMPTY).color(t.secondary))
            .child(text(note).font(EMPTY_NOTE).color(t.tertiary));
    }
    let grid = row().key("recordings-cards").w_full().flex_wrap().gap(14.0).padding(18.0).children(r.entries.iter().map(|e| card(s, e, &t)));
    crate::scrollbar::watch(s, crate::scrollbar::Surface::Plain(crate::scrollbar::Plain::Recordings), col().key("recordings-grid").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(grid))
}

/// A recording's card's key: its id hashed. The id is its directory's
/// name, which is named for the call's title (a direct call's is the
/// other person's name), and a key is printed in the element tree, so it
/// carries no name, in streamer mode or out of it.
pub fn card_key(id: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    id.hash(&mut h);
    format!("rec-card-{:016x}", h.finish())
}

/// When a recording started, as a card says it ("Oct 28, 9:30 AM").
fn started(e: &Entry) -> String {
    chrono::DateTime::parse_from_rfc3339(&e.started).map(|d| d.with_timezone(&chrono::Local).format("%b %-d, %-I:%M %p").to_string()).unwrap_or_default()
}

/// A recording's card: the shared screen's picture (a microphone without
/// one), the title, when, how long and how many people, and where its
/// transcript is.
fn card(s: &Teams, e: &Entry, t: &Look) -> El {
    let progress = s.ui.recordings.queue.get(&e.id);
    let status = match (progress, e.has_transcript) {
        (Some(p), _) => progress_label(p),
        (None, true) => "Transcript ready".to_owned(),
        (None, false) => "No transcript yet".to_owned(),
    };
    let share = Pic::Local(e.dir.join("share.png").to_string_lossy().into_owned());
    let mut picture = col().w_full().h(140.0).center().fill(t.kit.c.bg_deep);
    picture = match s.m.read().media.picture(&share) {
        Some(p) => picture.child(el().role("image").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).pixels_fit(p.pixels(), SurfaceFit::Fill)),
        None => picture.child(icon(&icons::MIC, 28.0).color(t.ghost)),
    };
    let length = format!("{}:{:02}", e.seconds / 60, e.seconds % 60);
    let people = if e.participants.is_empty() { String::new() } else { format!(" · {} people", e.participants.len()) };
    let failed = matches!(progress, Some(Progress::Failed(_)));
    let id = e.id.clone();
    let k = &t.kit;
    // Lit under the pointer and pressed as the kit's rows are.
    k.interactive(col().key(card_key(&e.id)).w(260.0).radius(k.radius.xl).clip_rounded(k.radius.xl).fill(k.c.layer_01).border(1.0, k.c.border_muted))
        .child(picture)
        .child(
            col()
                .w_full()
                .padding(12.0)
                .gap(4.0)
                .child(t.name(&e.title).font(CARD_TITLE).color(t.text).truncate())
                .child(text(format!("{} · {length}{people}", started(e))).font(CARD_LINE).color(t.secondary))
                .child(text(status).key("rec-status").font(CARD_LINE).color(if failed { t.danger } else { t.tertiary })),
        )
        .on_press(move |s: &mut Teams| s.open_recording(&id))
}

/// Where a recording is: its directory, which is named for its title, so
/// in streamer mode with that name scrambled as the title is.
fn shown_dir(e: &Entry, t: &Look) -> String {
    match (e.dir.parent(), e.dir.file_name()) {
        (Some(parent), Some(name)) if t.streamer => parent.join(t.shown(&name.to_string_lossy()).as_ref()).display().to_string(),
        _ => e.dir.display().to_string(),
    }
}

/// The open recording: Back, its title and where it is, the Transcribe
/// action or where the transcript is; under them the stage with the
/// controls, and the transcript beside it.
fn recording(s: &Teams, e: &Entry, width: f32, t: &Look) -> El {
    let r = &s.ui.recordings;
    let progress = r.queue.get(&e.id);
    let cues = r.transcripts.get(&e.id);
    let action = match progress {
        Some(p) if running(Some(p)) => progress_label(p),
        Some(Progress::Failed(_)) => "Try again".to_owned(),
        _ if cues.is_some() => "Transcribe again".to_owned(),
        _ => "Transcribe".to_owned(),
    };
    let k = &t.kit;
    let back = Button::new("Back").variant(ButtonVariant::Neutral).control_size(ControlSize::Large).on_press(|s: &mut Teams| s.close_recording()).build(k).key("rec-back");
    let mut header = row()
        .key("rec-header")
        .w_full()
        .px(18.0)
        .py(12.0)
        .gap(10.0)
        .items_center()
        .child(back)
        .child(t.name(&e.title).font(HEAD_TITLE).color(t.text))
        .child(text(shown_dir(e, t)).font(PATH).color(t.tertiary).truncate().grow(1.0).shrink().min_w(0.0));
    let id = e.id.clone();
    header = match progress.filter(|p| running(Some(p))) {
        // A kit Progress under what it is doing: the model's bytes, the
        // audio's percent, or waiting (indeterminate).
        Some(p) => {
            let share = match p {
                Progress::Downloading(got, all) if *all > 0 => Some(*got as f32 / *all as f32),
                Progress::Transcribing(pct) => Some(f32::from(*pct) / 100.0),
                _ => None,
            };
            header.child(col().w(260.0).child(Bar::new(share).label(action).build(k).key("rec-progress")))
        }
        None => {
            let variant = if cues.is_none() { ButtonVariant::Submit } else { ButtonVariant::Neutral };
            header.child(Button::new(action).variant(variant).control_size(ControlSize::Large).on_press(move |s: &mut Teams| s.transcribe_recording(&id)).build(k).key("rec-transcribe"))
        }
    };
    let transcript_w = (width * 0.4).clamp(320.0, 620.0);
    let player = s.recording_player(&e.id);
    let at = s.recording_at(&e.id);
    // The stage, as the call's: the shared screen when there was one by
    // now, over the tiles (a strip under it, a grid without).
    let share = player.filter(|v| v.shown.pictured);
    let tiles = s.recording_tiles(e, at);
    let layout = Layout::new(tiles.len(), share.is_some(), Some(width - transcript_w - 48.0));
    let mut stage = col().key("rec-stage").w_full().grow(1.0).min_h(0.0).clip_rounded(0.0).center().gap(16.0).padding(24.0);
    if let Some(v) = share {
        stage = stage.child(col().w_full().grow(1.0).min_h(0.0).child(el().key("rec-share").role("image").w_full().h_full().native_surface(&v.surface, SurfaceFit::Fit)));
    }
    let tiles: Vec<El> = tiles.iter().enumerate().map(|(n, tile)| tile_view(s, n, tile, &layout, t)).collect();
    stage = stage.child(grid(tiles, layout.cols)).on_press(|s: &mut Teams| s.toggle_video());
    let controls = match (player, &r.player_error) {
        (Some(v), _) => crate::video::controls(v.shown, false, s.m.read().prefs.video_volume, t),
        (None, Some((_, why))) => col().px(18.0).py(12.0).child(text(format!("Cannot play this recording: {why}")).key("rec-error").font(NOTE).color(t.danger).wrap().w_full()),
        (None, None) => col(),
    };
    let left = col().grow(1.0).min_w(0.0).h_full().child(stage).child(controls);
    let right = col()
        .key("rec-transcript")
        .w(transcript_w)
        .h_full()
        .child(crate::scrollbar::framed(
            s,
            crate::scrollbar::Surface::RecordingTranscript,
            col().w_full().grow(1.0).min_h(0.0),
            col().key("rec-scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(transcript(s, e, progress, t)),
        ));
    let body = row().w_full().grow(1.0).min_h(0.0).child(left).child(el().w(1.0).h_full().fill(k.c.border_muted)).child(right);
    col().key("recording").w_full().grow(1.0).min_h(0.0).child(header).child(el().w_full().h(1.0).fill(k.c.border_muted)).child(body)
}

/// The transcript beside the stage: each line's speaker, a time that
/// plays from there, the words (selectable); the line being spoken lit.
fn transcript(s: &Teams, e: &Entry, progress: Option<&Progress>, t: &Look) -> El {
    let mut list = col().w_full().px(18.0).py(12.0).gap(4.0);
    let line = |what: String, color: Color| text(what).font(NOTE).color(color).wrap().w_full();
    let current = s.recording_cue(&e.id);
    match (s.ui.recordings.transcripts.get(&e.id), progress) {
        (_, Some(Progress::Failed(why))) => list = list.child(line(why.clone(), t.danger)),
        (Some(cues), _) if cues.is_empty() => list = list.child(line("Nothing was said that the model could make out.".to_owned(), t.tertiary)),
        (Some(cues), _) => {
            for (n, cue) in cues.iter().enumerate() {
                let lit = current == Some(n);
                let version = (&cue.start, &cue.speaker, &cue.text, lit, t.rev, s.m.read().media.len());
                list = list.child(memo(format!("rec-cue-{n}"), version, || cue_row(s, n, cue, lit, t)));
            }
        }
        (None, Some(_)) => list = list.child(line("The transcript shows here when it is made.".to_owned(), t.tertiary)),
        (None, None) => list = list.child(line("No transcript yet. Transcribe makes one on this computer.".to_owned(), t.tertiary)),
    }
    list
}

fn cue_row(s: &Teams, n: usize, cue: &teams_core::util::VttCue, lit: bool, t: &Look) -> El {
    let name = cue.speaker.clone().unwrap_or_else(|| "Unknown".to_owned());
    let ms = super::cue_ms(&cue.start);
    // The name and time play from this line, the time turning accent
    // under the pointer to say so; the words stay selectable.
    let mut seek = row()
        .key(format!("rec-seek-{n}"))
        .gap(8.0)
        .items_end()
        .hover_group()
        .child(t.name(&name).font(SPEAKER).color(t.text))
        .child(text(&cue.start).key("cue-time").font(CUE_TIME).color(if lit { t.accent_text } else { t.ghost }).group_color(t.accent_text));
    if let Some(ms) = ms {
        seek = seek.on_press(move |s: &mut Teams| s.play_video_from(ms));
    }
    let mut r = row()
        .key(format!("rec-cue-{n}"))
        .w_full()
        .gap(10.0)
        .items_start()
        .px(8.0)
        .py(6.0)
        .radius(t.kit.radius.lg)
        .child(col().pt(1.0).child(speaker(s, &name, 26.0)))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(2.0)
                .child(seek)
                .child(text(&cue.text).font(CUE_TEXT).color(t.secondary).wrap().w_full().selectable(true).selection_color(t.selection)),
        );
    if lit {
        r = r.fill(t.overlay);
    }
    r
}

/// How the stage's tiles are laid out (the GPUI app's `TileLayout`): a
/// grid of large ones, or one small strip under a shared screen.
pub struct Layout {
    pub cols: usize,
    pub w: f32,
    pub small: bool,
    pub avatar: f32,
}

impl Layout {
    /// For `count` tiles, `small` under a share; narrowed to fit `fit_w`
    /// when given.
    pub fn new(count: usize, small: bool, fit_w: Option<f32>) -> Layout {
        let cols = match (small, count) {
            (true, n) => n.max(1),
            (false, 0..=1) => 1,
            (false, 2..=4) => 2,
            (false, _) => 3,
        };
        let mut w: f32 = match (small, cols) {
            (true, _) => 160.0,
            (false, 1) => 420.0,
            (false, 2) => 340.0,
            (false, _) => 280.0,
        };
        if let Some(fit) = fit_w {
            w = w.min((fit - 12.0 * (cols as f32 - 1.0)) / cols as f32).max(72.0);
        }
        let avatar = (if small { 36.0 } else { 64.0 } as f32).min(w * 0.62 * 0.45);
        Layout { cols, w, small, avatar }
    }
}

/// Tiles in rows of `cols`, centred.
fn grid(tiles: Vec<El>, cols: usize) -> El {
    let mut grid = col().key("rec-tiles").gap(12.0).items_center();
    let mut tiles = tiles.into_iter().peekable();
    while tiles.peek().is_some() {
        grid = grid.child(row().gap(12.0).children(tiles.by_ref().take(cols.max(1))));
    }
    grid
}

/// A person's tile, the `n`th, lit while they talk (the GPUI app's
/// `call_tile`, with no video: a recording has none). Keyed by its place,
/// not the name it shows.
fn tile_view(s: &Teams, n: usize, tile: &Tile, layout: &Layout, t: &Look) -> El {
    let picture = tile.user_id.as_ref().and_then(|id| s.m.read().media.picture(&Pic::Avatar(id.clone())));
    let avatar = crate::avatar::person(&tile.name, tile.user_id.as_deref().unwrap_or(&tile.name), picture.as_ref(), layout.avatar);
    let font = if layout.small { TILE_NAME_SMALL } else { TILE_NAME };
    let mut label = row().max_w(layout.w - 12.0).px(6.0).gap(4.0).items_center().child(t.name(&tile.name).font(font).color(t.text).truncate().shrink().min_w(0.0));
    if tile.is_me {
        label = label.child(text("(You)").font(font).color(t.secondary));
    }
    col()
        .key(format!("rec-tile-{n}"))
        .size(layout.w, layout.w * 0.62)
        .radius(t.kit.radius.xl)
        .fill(t.kit.c.bg_deep)
        .border(2.0, if tile.ring { t.accent } else { t.border })
        .center()
        .gap(if layout.small { 4.0 } else { 10.0 })
        .child(avatar)
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::Layout;

    #[test]
    fn tiles_lay_out_as_the_calls_do() {
        let three = Layout::new(3, false, None);
        assert_eq!((three.cols, three.w, three.avatar), (2, 340.0, 64.0));
        let strip = Layout::new(3, true, None);
        assert_eq!((strip.cols, strip.w, strip.avatar), (3, 160.0, 36.0));
        // Narrowed to fit, never under 72.
        assert_eq!(Layout::new(2, false, Some(500.0)).w, 244.0);
        assert_eq!(Layout::new(5, false, Some(100.0)).w, 72.0);
    }
}
