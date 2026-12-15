//! The Recordings view's drawing (the GPUI app's `render_recordings`,
//! `recording_card`, `render_recording`): the grid of cards, or the open
//! recording's stage, controls and transcript.

use rune::{Color, El, ScrollSpec, SurfaceFit, TextStyle, col, el, icon, memo, row, text};
use anomaly_rune_ui::{Button as Action, ButtonTone, Segmented};
use rune_kit::{Button, ButtonVariant, ControlSize, ListRow, Progress as Bar};
use chrono::Datelike;
use teams_call::call::record::Entry;
use teams_call::transcribe::Progress;

use super::{Tile, progress_label, running};
use crate::icons;
use crate::look::Look;
use crate::media::Pic;
use crate::prefs::RecordingsLayout;
use crate::recap::{CUE_TEXT, CUE_TIME, SPEAKER, speaker};
use crate::state::Teams;

const CARD_TITLE: TextStyle = crate::look::TITLE;
const CARD_LINE: TextStyle = crate::look::SMALL;
const HEAD_TITLE: TextStyle = crate::look::TITLE;
const PATH: TextStyle = crate::look::SMALL;
const NOTE: TextStyle = crate::look::NOTE;
const TILE_NAME: TextStyle = crate::look::LABEL;
const TILE_NAME_SMALL: TextStyle = crate::look::META;

/// Below this width, keep the layout switch under the window controls.
pub(crate) const SWITCH_WIDTH: f32 = 400.0;

/// The view, `width` points wide.
pub fn view(s: &Teams, width: f32) -> El {
    let t = Look::current();
    let r = &s.ui.recordings;
    if let Some(e) = r.open.as_deref().and_then(|id| s.recording(id)) {
        return recording(s, e, width, &t);
    }
    if r.entries.is_empty() {
        let note = if s.m.read().prefs.record_calls {
            "Join a call in this app to record it locally."
        } else {
            "Turn on \"Record calls on this computer\" in Settings > Calls to save calls you join in this app."
        };
        return anomaly_rune_ui::EmptyState::new("recordings-empty", &icons::VIDEO, "No recordings yet.")
            .description(note).build(t.paint()).grow(1.0).min_h(0.0).justify_center().px(8.0);
    }
    let (key, content) = match s.m.read().prefs.recordings_layout.unwrap_or_default() {
        RecordingsLayout::List => ("recordings-list", list(s, &r.entries, &t, width)),
        RecordingsLayout::Grid => {
            let area = (width - 44.0).max(1.0);
            let columns = ((area + 16.0) / 276.0).floor().max(1.0);
            let card_width = ((area - 16.0 * (columns - 1.0)) / columns).floor();
            let grid = row().key("recordings-cards").w_full().flex_wrap().gap(16.0).padding(22.0).children(r.entries.iter().map(|e| card(s, e, card_width, &t)));
            ("recordings-grid", grid)
        }
    };
    let surface = crate::scrollbar::Surface::Plain(crate::scrollbar::Plain::Recordings);
    let list = col().key(surface.key()).w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false })
        .child(content.key(key).role("list").label("Recordings"));
    let list = crate::scrollbar::watch(s, surface, list);
    if width < SWITCH_WIDTH {
        col().w_full().grow(1.0).min_h(0.0).child(row().pt(8.0).px(16.0).child(layout_switch(s, &t))).child(list)
    } else {
        list
    }
}

pub fn layout_switch(s: &Teams, t: &Look) -> El {
    let layout = s.m.read().prefs.recordings_layout.unwrap_or_default();
    let selected = usize::from(layout == RecordingsLayout::Grid);
    Segmented::new("recordings-layout", &["List", "Grid"], Some(selected)).label("Recordings layout").fit().on_pick(|s: &mut Teams, index, _| {
        let layout = if index == 0 { RecordingsLayout::List } else { RecordingsLayout::Grid };
        s.m.write().prefs.recordings_layout = Some(layout);
        s.prefs_changed();
    }).build(t.paint())
}

fn list(s: &Teams, entries: &[Entry], t: &Look, width: f32) -> El {
    let today = chrono::Local::now().date_naive();
    let mut list = col().w_full().px(if width < SWITCH_WIDTH { 6.0 } else { 22.0 }).py(16.0);
    let mut previous = String::new();
    for entry in entries {
        let at = chrono::DateTime::parse_from_rfc3339(&entry.started).ok().map(|date| date.with_timezone(&chrono::Local));
        let group = match at.map(|date| date.date_naive()) {
            Some(day) if day.iso_week() == today.iso_week() => "This week".to_owned(),
            Some(day) if day.iso_week() == (today - chrono::Duration::days(7)).iso_week() => "Last week".to_owned(),
            Some(day) if day.year() == today.year() => day.format("%B").to_string(),
            Some(day) => day.format("%B %Y").to_string(),
            None => "Undated".to_owned(),
        };
        if group != previous {
            list = list.child(text(group.to_uppercase()).font(crate::look::SECTION).color(t.tertiary).px(10.0).pt(if previous.is_empty() { 0.0 } else { 18.0 }).pb(6.0));
            previous = group;
        }
        let date = at.map(|date| (date.format("%a, %b %-d").to_string(), date.format("%-I:%M %p").to_string())).unwrap_or_default();
        list = list.child(list_row(s, entry, date, t, width));
    }
    list
}

fn list_row(s: &Teams, entry: &Entry, (date, time): (String, String), t: &Look, width: f32) -> El {
    let model = s.m.read();
    let people: Vec<_> = entry.participants.iter().filter(|name| **name != entry.me).collect();
    let face = |name: &str, size| {
        let id = model.sidebar.names.iter().find_map(|(id, known)| (known == name).then_some(id));
        let picture = id.filter(|_| !t.streamer).and_then(|id| model.media.picture(&Pic::Avatar(id.clone())));
        crate::avatar::person(name, id.map_or(name, String::as_str), picture.as_ref(), size)
    };
    let count = people.len();
    let shown_name = |name: &str| {
        let shown = if t.streamer { teams_model::streamer::scramble(name) } else { name.to_owned() };
        shown.split_whitespace().next().unwrap_or_default().to_owned()
    };
    let with = match count {
        0 => "Just you".to_owned(),
        1..=3 => format!("With {}", people.iter().map(|name| shown_name(name)).collect::<Vec<_>>().join(", ")),
        _ => format!("With {} and {} more", people[..2].iter().map(|name| shown_name(name)).collect::<Vec<_>>().join(", "), count - 2),
    };
    let share = Pic::Local(entry.dir.join("share.png").to_string_lossy().into_owned());
    let thumb = row().size(64.0, 36.0).center().gap(3.0).radius(5.0).clip_rounded(5.0).fill(t.inset).border(1.0, t.border);
    let thumb = match model.media.picture(&share).filter(|_| !t.streamer) {
        Some(picture) => thumb.child(el().key("rec-share-preview").role("image").size(64.0, 36.0).pixels_fit(picture.pixels(), SurfaceFit::Fill)),
        None if people.is_empty() => thumb.child(icon(&icons::MIC, 15.0).color(t.ghost)),
        None => thumb.children(people.iter().take(2).map(|name| face(name, 20.0))),
    };
    let details = format!("{} · {with}", short_duration(entry.seconds));
    let label = t.shown(&entry.title);
    let id = entry.id.clone();
    let title = t.name(&entry.title);
    let status = transcript_status(s, entry, t).map(|status| status.max_w(220.0).truncate());
    if width < 600.0 {
        let mut item = ListRow::new(label).key(card_key(&id))
            .title_with(move |font, ink| col().w_full().child(title.font(font).color(ink).truncate().w_full()).children(status))
            .description(format!("{date} {time}\n{details}"));
        if width >= 340.0 {
            item = item.leading(thumb);
        }
        return item.on_press(move |s: &mut Teams| s.open_recording(&id)).build(&t.kit);
    }
    let mut item = ListRow::new(label).key(card_key(&id))
        .leading(thumb)
        .leading(col().w(92.0).child(text(date).font(crate::look::LABEL).color(t.text)).child(text(time).font(CARD_LINE).color(t.tertiary)))
        .title_with(move |font, ink| title.font(font).color(ink).truncate().w_full())
        .description(details);
    if let Some(status) = status {
        item = item.trailing_accessory(status);
    }
    item
        // The faces overlapped, each ringed in the canvas, as the GPUI
        // app stacks them; a count's width kept where there is none, so
        // the faces line up down the list.
        .trailing_accessory(row().key("rec-faces").items_center()
            .children(people.iter().take(4).enumerate().map(|(n, name)| {
                el().key(format!("rec-face-{n}")).padding(2.0).radius(14.0).fill(t.canvas).ml(if n > 0 { -7.0 } else { 0.0 }).child(face(name, 24.0))
            }))
            .child(text(if count > 4 { format!("+{}", count - 4) } else { String::new() }).w(22.0).ml(5.0).font(CARD_LINE).color(t.tertiary)))
        .on_press(move |s: &mut Teams| s.open_recording(&id))
        .build(&t.kit)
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

/// "24 min", "1 h 2 min", "45 sec": a recording's length as the list
/// says it (the GPUI app's `short_duration`), to the minute as a
/// meeting's is.
pub fn short_duration(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    if h > 0 {
        format!("{h} h {m} min")
    } else if m > 0 {
        format!("{} min", m + u64::from(s >= 30))
    } else {
        format!("{s} sec")
    }
}

/// A recording's card: the shared screen's picture, the title, when, how
/// long and how many people, and where its transcript is. A call nobody
/// shared a screen in has no picture of its own (cameras aren't
/// recorded): who was in it stands in, as the call's tiles were, four
/// faces at most and a count of the rest; a microphone where it was only
/// us.
fn card(s: &Teams, e: &Entry, width: f32, t: &Look) -> El {
    let share = Pic::Local(e.dir.join("share.png").to_string_lossy().into_owned());
    let mut picture = row().key("rec-picture").w_full().h((width * 9.0 / 16.0).round()).center().gap(10.0).fill(t.kit.c.bg_deep);
    let model = s.m.read();
    picture = match model.media.picture(&share).filter(|_| !t.streamer) {
        Some(p) => picture.child(el().key("rec-share-preview").role("image").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).pixels_fit(p.pixels(), SurfaceFit::Fill)),
        None => {
            let others: Vec<&String> = e.participants.iter().filter(|name| **name != e.me).collect();
            if others.is_empty() {
                picture.child(icon(&icons::MIC, 28.0).color(t.ghost))
            } else {
                let faces = others.iter().take(4).map(|name| {
                    let id = model.sidebar.names.iter().find_map(|(id, known)| (known == *name).then_some(id));
                    let face = id.filter(|_| !t.streamer).and_then(|id| model.media.picture(&Pic::Avatar(id.clone())));
                    crate::avatar::person(name, id.map_or(name.as_str(), String::as_str), face.as_ref(), 48.0)
                });
                let more = (others.len() > 4).then(|| text(format!("+{}", others.len() - 4)).font(crate::look::LABEL).color(t.tertiary));
                picture.children(faces).children(more)
            }
        }
    };
    drop(model);
    let length = format!("{}:{:02}", e.seconds / 60, e.seconds % 60);
    let people = if e.participants.is_empty() { String::new() } else { format!(" · {} people", e.participants.len()) };
    let id = e.id.clone();
    let k = &t.kit;
    let details = format!("{} · {length}{people}", started(e));
    let mut label = format!("{}, {details}", t.shown(&e.title));
    let status = card_status(s, e, t).map(|(words, color)| {
        label.push_str(&format!(", {words}"));
        text(words).key("rec-status").font(CARD_LINE).color(color)
    });
    let body = col().w_full().child(picture).child(
        col().w_full().padding(12.0).gap(4.0)
            .child(t.name(&e.title).font(CARD_TITLE).color(t.text).truncate())
            .child(text(details).font(CARD_LINE).color(t.secondary))
            // Keep the grid aligned as transcription starts and finishes.
            .child(status.unwrap_or_else(|| el().h(CARD_LINE.line_height))),
    );
    Button::new(label).variant(ButtonVariant::Outline).press_on_return(true)
        .label_with(move |_, _| body)
        .on_press(move |s: &mut Teams| s.open_recording(&id))
        .build(k).key(card_key(&e.id)).w(width).h_fit().px(0.0).radius(k.radius.xl).clip_rounded(k.radius.xl)
}

/// What a list's row says of a recording's transcript, where it is not
/// simply there (the GPUI app's `render_recordings` list): that it
/// failed and why in the danger ink, how far it is, or that there is
/// none.
fn transcript_status(s: &Teams, entry: &Entry, t: &Look) -> Option<El> {
    let (status, color) = match (s.ui.recordings.queue.get(&entry.id), entry.has_transcript) {
        (Some(Progress::Failed(_)), _) if t.streamer => ("Transcript failed".to_owned(), t.danger),
        (Some(Progress::Failed(why)), _) => (format!("Transcript failed: {why}"), t.danger),
        (Some(progress), _) => (progress_label(progress), t.secondary),
        (None, true) => return None,
        (None, false) => ("No transcript".to_owned(), t.tertiary),
    };
    Some(text(status).key("rec-status").font(CARD_LINE).color(color))
}

/// The same on a grid's card (the GPUI app's `recording_card`): its
/// progress's own words, a failure's too ("Failed: why", in the danger
/// ink), under the card's two lines in the quiet ink.
fn card_status(s: &Teams, entry: &Entry, t: &Look) -> Option<(String, Color)> {
    let progress = s.ui.recordings.queue.get(&entry.id);
    let status = match (progress, entry.has_transcript) {
        (Some(Progress::Failed(_)), _) if t.streamer => "Transcript failed".to_owned(),
        (Some(progress), _) => progress_label(progress),
        (None, true) => return None,
        (None, false) => "No transcript".to_owned(),
    };
    let color = if matches!(progress, Some(Progress::Failed(_))) { t.danger } else { t.tertiary };
    Some((status, color))
}

/// Both the home directory and the recording name can identify people.
fn shown_dir(e: &Entry, t: &Look) -> String {
    if t.streamer { "Local recording".into() } else { e.dir.display().to_string() }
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
    let back = Action::new("Back").on_press(|s: &mut Teams| s.close_recording()).build(t.paint()).key("rec-back");
    let mut header = row()
        .key("rec-header")
        .w_full()
        .px(18.0)
        .py(12.0)
        .gap(10.0)
        .items_center()
        .child(back)
        .child(t.name(&e.title).font(HEAD_TITLE).color(t.text).truncate().shrink().min_w(0.0))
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
            let tone = if cues.is_none() { ButtonTone::Primary } else { ButtonTone::Neutral };
            header.child(Action::new(action).tone(tone).on_press(move |s: &mut Teams| s.transcribe_recording(&id)).build(t.paint()).key("rec-transcribe"))
        }
    };
    // Keep the scrubber and volume reachable beside a long transcript.
    // Below the two panes' minimum width, put the transcript under the player.
    let stacked = width < 680.0;
    let transcript_w = (width * 0.4).clamp(320.0, 620.0);
    let player_w = if stacked { width } else { width - transcript_w - 1.0 };
    let player = s.recording_player(&e.id);
    let at = s.recording_at(&e.id);
    // The stage, as the call's: the shared screen when there was one by
    // now, over the tiles (a strip under it, a grid without).
    let share = player.filter(|v| v.shown.pictured);
    let tiles = s.recording_tiles(e, at);
    let padding = if stacked { 8.0 } else { 24.0 };
    let layout = Layout::new(tiles.len(), stacked || share.is_some(), Some(player_w - 2.0 * padding));
    let mut stage = col().key("rec-stage").w_full().grow(1.0).min_h(0.0).clip_soft(0.0).center().gap(16.0).padding(padding);
    if let Some(v) = share {
        stage = stage.child(col().w_full().grow(1.0).min_h(0.0).child(el().key("rec-share").role("image").w_full().h_full().native_surface(&v.surface, SurfaceFit::Fit)));
    }
    let tiles: Vec<El> = tiles.iter().enumerate().map(|(n, tile)| tile_view(s, n, tile, &layout, t)).collect();
    let grid = grid(tiles, layout.cols);
    let tiles = if layout.small {
        rune_kit::ScrollOverflow::new("rec-strip", col().w_full().scroll_x().child(grid)).fill(t.canvas).build(k).w_full()
    } else {
        grid
    };
    stage = stage.child(tiles).on_press(|s: &mut Teams| s.toggle_video()).cursor(rune::Cursor::Default);
    let controls = match (player, &r.player_error) {
        (Some(v), _) => crate::video::controls(v.controls_state(), false, s.m.read().prefs.video_volume, t),
        (None, Some((_, why))) => {
            let message = if t.streamer { "Cannot play this recording. Details hidden in streamer mode.".to_owned() } else { format!("Cannot play this recording: {why}") };
            let copy = rune_kit::CopyButton::new(&message).label("Copy playback error").help("Copy playback error")
                .control_size(ControlSize::Small).build(k).key("rec-error-copy");
            crate::notice::dialog_error(&message, "rec-error", t).trailing(copy).build(k)
        },
        (None, None) => col(),
    };
    let left = col().grow(1.0).min_w(0.0).min_h(0.0).child(stage).child(controls);
    let right = col()
        .key("rec-transcript")
        .min_h(0.0)
        .child(crate::scrollbar::framed(
            s,
            crate::scrollbar::Surface::RecordingTranscript,
            col().w_full().grow(1.0).min_h(0.0),
            col().key("rec-scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(transcript(s, e, progress, t)),
        ));
    let body = if stacked {
        col().child(left.w_full()).child(rune_kit::Divider::horizontal().build(k)).child(right.w_full().grow(1.0))
    } else {
        row().child(left.h_full()).child(rune_kit::Divider::vertical().build(k)).child(right.w(transcript_w).h_full())
    };
    let body = body.w_full().grow(1.0).min_h(0.0);
    col().key("recording").w_full().grow(1.0).min_h(0.0).child(header).child(rune_kit::Divider::horizontal().build(k)).child(body)
}

/// The transcript beside the stage: each line's speaker, a time that
/// plays from there, the words (selectable); the line being spoken lit.
fn transcript(s: &Teams, e: &Entry, progress: Option<&Progress>, t: &Look) -> El {
    let mut list = col().w_full().px(18.0).py(12.0).gap(4.0);
    let line = |what: String, color: Color| text(what).font(NOTE).color(color).wrap().w_full();
    let current = s.recording_cue(&e.id);
    match (s.ui.recordings.transcripts.get(&e.id), progress) {
        (_, Some(Progress::Failed(why))) => {
            let why = if t.streamer { "Transcript failed. Details hidden in streamer mode." } else { why };
            list = list.child(crate::notice::error_callout(why, "rec-transcript-error", "rec-transcript-copy", t));
        }
        (Some(cues), _) if cues.is_empty() => list = list.child(anomaly_rune_ui::EmptyState::new("rec-empty", &icons::NOTEBOOK_PEN, "Empty transcript")
            .description("Nothing was said that the model could make out.").build(t.paint())),
        (Some(cues), _) => {
            for (n, cue) in cues.iter().enumerate() {
                let lit = current == Some(n);
                let version = (&cue.start, &cue.speaker, &cue.text, lit, t.rev, s.m.read().media.len());
                list = list.child(memo(format!("rec-cue-{n}"), version, || cue_row(s, n, cue, lit, t)));
            }
        }
        (None, Some(_)) => list = list.child(line("The transcript shows here when it is made.".to_owned(), t.tertiary)),
        (None, None) => list = list.child(anomaly_rune_ui::EmptyState::new("rec-empty", &icons::NOTEBOOK_PEN, "No transcript yet.")
            .description("Transcribe makes one on this computer.").build(t.paint())),
    }
    list
}

fn cue_row(s: &Teams, n: usize, cue: &teams_core::util::VttCue, lit: bool, t: &Look) -> El {
    let name = cue.speaker.clone().unwrap_or_else(|| "Unknown".to_owned());
    let ms = super::cue_ms(&cue.start);
    // The name and time play from this line, the time turning accent
    // under the pointer to say so; the words stay selectable.
    let heading = row().shrink().min_w(0.0)
        .gap(8.0)
        .items_end()
        .child(t.name(&name).font(SPEAKER).color(t.text).truncate().shrink().min_w(0.0))
        .child(text(&cue.start).key("cue-time").font(CUE_TIME).color(if lit { t.accent_text } else { t.ghost }).group_color(t.accent_text));
    let seek = if let Some(ms) = ms {
        Button::new(format!("Play from {}, {}", cue.start, t.shown(&name)))
            .variant(ButtonVariant::GhostMuted).control_size(ControlSize::Small)
            .press_on_return(true).label_with(move |_, _| heading)
            .on_press(move |s: &mut Teams| s.play_video_from(ms))
            .build(&t.kit).key(format!("rec-seek-{n}")).hover_group().shrink().min_w(0.0)
    } else {
        heading
    };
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
                .child(row().w_full().child(seek))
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
    fn a_length_is_said_to_the_minute_as_the_gpui_apps() {
        use super::short_duration;
        assert_eq!(short_duration(6), "6 sec");
        assert_eq!(short_duration(26 * 60 + 4), "26 min");
        assert_eq!(short_duration(26 * 60 + 30), "27 min");
        assert_eq!(short_duration(3600 + 2 * 60 + 59), "1 h 2 min");
    }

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
