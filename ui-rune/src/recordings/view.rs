//! The Recordings view's drawing (the GPUI app's `render_recordings`,
//! `recording_card`, `render_recording`): the grid of cards, or the open
//! recording's stage, controls and transcript.

use rune::{El, ScrollSpec, SurfaceFit, TextStyle, col, el, icon, row, text};
use anomaly_rune_ui::{Button as Action, Segmented, StatusPill, Tone};
use rune_kit::{Button, ButtonVariant, ControlSize, ListRow};
use chrono::Datelike;
use teams_core::recordings::Entry;
#[cfg(feature = "calls")]
use rune::{Color, memo};
#[cfg(feature = "calls")]
use anomaly_rune_ui::ButtonTone;
#[cfg(feature = "calls")]
use rune_kit::Progress as Bar;
#[cfg(feature = "calls")]
use teams_call::transcribe::Progress;

#[cfg(feature = "calls")]
use super::{people::Group, progress_label, running};
use super::item::{Item, Shared, Tile};
#[cfg(target_arch = "wasm32")]
use super::browser::{shared_faces, transcript_status};
use crate::icons;
use crate::look::Look;
use crate::media::Pic;
use crate::prefs::RecordingsLayout;
use crate::recap::{CUE_TEXT, CUE_TIME, SPEAKER};
use crate::state::Teams;

const CARD_TITLE: TextStyle = crate::look::TITLE;
const CARD_LINE: TextStyle = crate::look::SMALL;
const HEAD_TITLE: TextStyle = crate::look::TITLE;
#[cfg(feature = "calls")]
const PATH: TextStyle = crate::look::SMALL;
const NOTE: TextStyle = crate::look::NOTE;
const TILE_NAME: TextStyle = crate::look::LABEL;
const TILE_NAME_SMALL: TextStyle = crate::look::META;

/// Below this width, keep the layout switch under the window controls.
pub(crate) const SWITCH_WIDTH: f32 = 400.0;

/// The view, `width` points wide.
#[cfg(feature = "calls")]
pub fn view(s: &Teams, width: f32) -> El {
    let t = Look::current();
    let r = &s.ui.recordings;
    if let Some(e) = r.open.as_deref().and_then(|id| s.recording(id)) {
        return recording(s, e, width, &t);
    }
    if r.entries.is_empty() && r.shared.cards.is_empty() {
        if r.shared.loading {
            return col().grow(1.0).center().child(crate::sidebar::loader(s, "recordings-loading", 22.0, &t).label("Checking Teams recordings"));
        }
        let note = if r.shared.partial {
            "Some meeting chats couldn't be checked. Reopen Recordings to try again."
        } else {
            "Recordings saved here and shared in recent Teams chats appear together. Open an older meeting chat to include its recordings."
        };
        return anomaly_rune_ui::EmptyState::new("recordings-empty", &icons::RECORDINGS, "No recordings yet.")
            .description(note).build(t.paint()).grow(1.0).min_h(0.0).justify_center().px(8.0);
    }
    library(s, width, &r.entries, &r.shared.cards, r.shared.partial, &t)
}

pub(super) fn library(s: &Teams, width: f32, entries: &[Entry], shared: &[Shared], partial: bool, t: &Look) -> El {
    let mut items: Vec<_> = entries.iter().map(Item::Local).chain(shared.iter().map(Item::Teams)).collect();
    items.sort_by_cached_key(|item| std::cmp::Reverse(item.date()));
    let (key, content) = match s.m.read().prefs.recordings_layout.unwrap_or_default() {
        RecordingsLayout::List => ("recordings-list", list(s, &items, t, width)),
        RecordingsLayout::Grid => {
            let inset = if width < SWITCH_WIDTH { 6.0 } else { 22.0 };
            let area = (width - 2.0 * inset).max(1.0);
            let columns = ((area + 16.0) / 276.0).floor().max(1.0);
            let card_width = ((area - 16.0 * (columns - 1.0)) / columns).floor();
            let grid = row().key("recordings-cards").w_full().flex_wrap().gap(16.0).px(inset).py(22.0).children(items.iter().map(|&item| item.watch(card(s, item, card_width, t))));
            ("recordings-grid", grid)
        }
    };
    let surface = crate::scrollbar::Surface::Plain(crate::scrollbar::Plain::Recordings);
    let list = col().key(surface.key()).w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false })
        .children(partial.then(|| text("Some Teams recordings may be missing. Reopen Recordings to check again.").key("recordings-partial").font(NOTE).color(t.secondary).wrap().w_full().px(16.0).pt(8.0)))
        .child(content.key(key).role("list").label("Recordings"));
    let list = crate::scrollbar::watch(s, surface, list);
    if width < SWITCH_WIDTH {
        col().w_full().grow(1.0).min_h(0.0).child(row().pt(8.0).px(16.0).child(layout_switch(s, t))).child(list)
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

impl Item<'_> {
    fn badges(self, s: &Teams, t: &Look, label: &mut String) -> (El, Option<El>) {
        let (name, tone) = match self {
            Self::Local(_) => ("Local", Tone::Muted),
            Self::Teams(_) => ("Teams", Tone::Accent),
        };
        label.push_str(", ");
        label.push_str(name);
        let source = StatusPill::new(name).key("rec-source").tone(tone).compact(true).build(t.paint()).shrink_by(0.0);
        let status = match self {
            Self::Local(e) => transcript_status(s, e, t, label),
            Self::Teams(_) => None,
        };
        (source, status)
    }
}

fn list(s: &Teams, entries: &[Item<'_>], t: &Look, width: f32) -> El {
    let today = chrono::Local::now().date_naive();
    let mut list = col().w_full().px(if width < SWITCH_WIDTH { 6.0 } else { 22.0 }).py(16.0);
    let mut previous = String::new();
    for &entry in entries {
        let at = entry.date();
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
        let date = at.map(|date| (date.format("%a, %b %-d").to_string(), date.format(teams_core::clock::time()).to_string())).unwrap_or_default();
        list = list.child(entry.watch(list_row(s, entry, date, t, width)));
    }
    list
}

/// Reserve the same overflow count column for both recording sources.
pub(super) fn face_stack(faces: impl Iterator<Item = El>, count: usize, t: &Look) -> El {
    let more = if count > 4 { format!("+{}", count - 4) } else { String::new() };
    row().key("rec-faces").items_center()
        .children(faces.take(4).enumerate().map(|(n, face)| {
            el().key(format!("rec-face-{n}")).padding(2.0).radius(14.0).fill(t.canvas).ml(if n > 0 { -7.0 } else { 0.0 }).child(face)
        }))
        .child(text(more).min_w(22.0).ml(5.0).font(CARD_LINE).color(t.tertiary))
}

/// Keep the photo stack beside the badges on narrow rows and grid cards.
/// The button owns the accessible name, including the source of the names.
#[cfg(feature = "calls")]
fn shared_faces(s: &Teams, entry: Item<'_>, t: &Look, label: &mut String, details: &mut String) -> Option<El> {
    let Item::Teams(e) = entry else { return None };
    if t.streamer { return None }
    let model = s.m.read();
    let Group { source, people } = s.ui.recordings.people.get(&model.me.id, &e.card.href)?;
    let names = people.iter().take(12).map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ");
    let mut description = format!("{}: {names}", source.label());
    if people.len() > 12 {
        description.push_str(&format!(" and {} more", people.len() - 12));
    }
    label.push_str(&format!(", {description}"));
    if !details.is_empty() { details.push_str(" · "); }
    details.push_str(&source.summary(people.len()));
    let faces = people.iter().map(|person| {
        let picture = person.id.as_ref().and_then(|id| model.media.picture(&Pic::Avatar(id.clone())));
        crate::avatar::person(&person.name, person.id.as_deref().unwrap_or(&person.name), picture.as_ref(), 24.0)
    });
    Some(face_stack(faces, people.len(), t).help(description))
}

fn list_row(s: &Teams, entry: Item<'_>, (date, time): (String, String), t: &Look, width: f32) -> El {
    let model = s.m.read();
    let people: Vec<_> = match entry {
        Item::Local(e) => e.participants.iter().filter(|name| **name != e.me).collect(),
        Item::Teams(_) => Vec::new(),
    };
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
    let thumb = row().size(64.0, 36.0).center().gap(3.0).radius(5.0).clip_rounded(5.0).fill(t.inset).border(1.0, t.border);
    let thumb = match entry.thumbnail().filter(|_| !t.streamer).and_then(|pic| model.media.picture(&pic)) {
        Some(picture) => thumb.child(el().key("rec-share-preview").role("image").size(64.0, 36.0).pixels_fit(picture.pixels(), SurfaceFit::Fill)),
        None if matches!(entry, Item::Teams(_)) => thumb.child(icon(&icons::RECORDINGS, 16.0).color(t.ghost)),
        None if people.is_empty() => thumb.child(icon(&icons::MIC, 15.0).color(t.ghost)),
        None => thumb.children(people.iter().take(2).map(|name| face(name, 20.0))),
    };
    let mut details = match entry {
        Item::Local(e) => format!("{} · {with}", short_duration(e.seconds)),
        Item::Teams(e) => e.card.duration.clone().unwrap_or_else(|| "Meeting recording".into()),
    };
    let mut label = t.shown(entry.title()).into_owned();
    let title = t.name(entry.title());
    let (source, status) = entry.badges(s, t, &mut label);
    let faces = shared_faces(s, entry, t, &mut label, &mut details);
    if width < 600.0 {
        let mut item = ListRow::new(label).key(entry.key())
            .title_with(move |font, ink| col().w_full().child(title.font(font).color(ink).truncate().w_full()).child(row().items_center().gap(5.0).flex_wrap().child(source).children(status).children(faces)))
            .description(format!("{date} {time}\n{details}"));
        if width >= 340.0 {
            item = item.leading(thumb);
        }
        return item.on_press(entry.open()).build(&t.kit);
    }
    let mut item = ListRow::new(label).key(entry.key())
        .leading(thumb)
        .leading(col().w(92.0).child(text(date).font(crate::look::LABEL).color(t.text)).child(text(time).font(CARD_LINE).color(t.tertiary)))
        .title_with(move |font, ink| row().items_center().gap(7.0).w_full()
            .child(title.font(font).color(ink).truncate().shrink().min_w(0.0))
            .child(source))
        .description(details);
    if let Some(status) = status {
        item = item.trailing_accessory(status);
    }
    if let Some(faces) = faces {
        item = item.trailing_accessory(faces);
    } else if matches!(entry, Item::Local(_)) {
        item = item.trailing_accessory(face_stack(people.iter().map(|name| face(name, 24.0)), count, t));
    }
    item
        .on_press(entry.open())
        .build(&t.kit)
}

/// Keep local directory names and private Teams links out of element keys.
pub fn card_key(id: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    id.hash(&mut h);
    format!("rec-card-{:016x}", h.finish())
}

/// "24 min", "1 h 2 min", "45 sec": a recording's length as the list
/// says it (the GPUI app's `short_duration`), to the minute as a
/// meeting's is.
pub fn short_duration(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, (secs % 3600) / 60, secs % 60);
    if h > 0 {
        format!("{h} h {m} min")
    } else if m > 0 {
        match m + u64::from(s >= 30) {
            60 => "1 h 0 min".to_owned(),
            m => format!("{m} min"),
        }
    } else {
        format!("{s} sec")
    }
}

/// The recording thumbnail, with a local participant or source fallback.
fn card(s: &Teams, entry: Item<'_>, width: f32, t: &Look) -> El {
    let mut picture = row().key("rec-picture").w_full().h((width * 9.0 / 16.0).round()).center().gap(10.0).fill(t.kit.c.bg_deep);
    let model = s.m.read();
    picture = match (entry, entry.thumbnail().filter(|_| !t.streamer).and_then(|pic| model.media.picture(&pic))) {
        (_, Some(p)) => picture.child(el().key("rec-share-preview").role("image").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).pixels_fit(p.pixels(), SurfaceFit::Fill)),
        (Item::Teams(_), None) => picture.child(icon(&icons::RECORDINGS, 28.0).color(t.ghost)),
        (Item::Local(e), None) => {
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
    let k = &t.kit;
    let when = entry.dated();
    let mut details = match entry {
        Item::Local(e) => {
            let length = format!("{}:{:02}", e.seconds / 60, e.seconds % 60);
            let people = if e.participants.is_empty() { String::new() } else { format!(" · {} people", e.participants.len()) };
            format!("{when} · {length}{people}")
        }
        Item::Teams(e) => [Some(when.as_str()), e.card.duration.as_deref()].into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · "),
    };
    let mut label = format!("{}, {details}", t.shown(entry.title()));
    let (source, status) = entry.badges(s, t, &mut label);
    let faces = shared_faces(s, entry, t, &mut label, &mut details);
    let body = col().w_full().child(picture).child(
        col().w_full().padding(12.0).gap(4.0)
            .child(t.name(entry.title()).font(CARD_TITLE).color(t.text).truncate())
            .child(text(details).font(CARD_LINE).color(t.secondary).wrap().w_full())
            .child(row().items_center().min_h(28.0).gap(5.0).flex_wrap().child(source).children(status).children(faces)),
    );
    Button::new(label).variant(ButtonVariant::Outline).press_on_return(true)
        .label_with(move |_, _| body)
        .on_press(entry.open())
        .build(k).key(entry.key()).w(width).h_fit().px(0.0).radius(k.radius.xl).clip_rounded(k.radius.xl)
}

#[cfg(feature = "calls")]
/// Keep pills short. The complete status belongs in the accessible name
/// and tooltip, with the selectable failure in the transcript pane.
fn transcript_status(s: &Teams, entry: &Entry, t: &Look, label: &mut String) -> Option<El> {
    let progress = s.ui.recordings.queue.get(&entry.id);
    let (words, tone) = match progress {
        Some(Progress::Failed(_)) => ("Transcript failed".to_owned(), Tone::Danger),
        Some(Progress::Downloading(..)) => ("Downloading model".to_owned(), Tone::Accent),
        Some(Progress::Paused(percent)) => (format!("Paused, {percent}%"), Tone::Warning),
        Some(p) => (progress_label(p), Tone::Accent),
        None if entry.has_transcript => return None,
        None => ("No transcript".to_owned(), Tone::Muted),
    };
    let detail = match progress {
        Some(Progress::Failed(_)) if t.streamer => words.clone(),
        Some(Progress::Failed(why)) => format!("Transcript failed: {why}"),
        Some(p) => progress_label(p),
        None => words.clone(),
    };
    label.push_str(", ");
    label.push_str(&detail);
    Some(StatusPill::new(words).key("rec-status").tone(tone).tabular(true).compact(true)
        .build(t.paint()).shrink_by(0.0).label(detail.clone()).help(detail))
}

/// Both the home directory and the recording name can identify people.
#[cfg(feature = "calls")]
fn shown_dir(e: &Entry, t: &Look) -> String {
    if t.streamer { "Local recording".into() } else { e.dir.display().to_string() }
}

#[cfg(feature = "calls")]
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
    let header = header(&e.title, t)
        .child(text(shown_dir(e, t)).font(PATH).color(t.tertiary).truncate().grow(1.0).shrink().min_w(0.0));
    let id = e.id.clone();
    let header = match progress.filter(|p| running(Some(p))) {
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
    let (stacked, player_w, transcript_w) = pane_widths(width);
    let player = s.recording_player(&e.id);
    let at = s.recording_at(&e.id);
    // The stage, as the call's: the shared screen when there was one by
    // now, over the tiles (a strip under it, a grid without).
    let share = player.filter(|v| v.shown.pictured);
    let tiles = s.recording_tiles(e, at);
    let padding = if stacked { 8.0 } else { 24.0 };
    let mut stage = col().key("rec-stage").w_full().grow(1.0).min_h(0.0).clip_soft(0.0).center().gap(16.0).padding(padding);
    if let Some(v) = share {
        stage = stage.child(col().w_full().grow(1.0).min_h(0.0).child(el().key("rec-share").role("image").w_full().h_full().native_surface(&v.surface, SurfaceFit::Fit)));
    }
    stage = stage.child(participants(s, &tiles, stacked || share.is_some(), player_w - 2.0 * padding, t));
    if let Some(v) = player {
        stage = crate::video::playback_surface(stage, v, t);
    }
    let controls = match (player, &r.player_error) {
        (Some(v), _) => crate::video::controls(v, player_w, s.m.read().prefs.video_volume, t),
        (None, Some((_, why))) => {
            let message = if t.streamer { "Cannot play this recording. Details hidden in streamer mode.".to_owned() } else { format!("Cannot play this recording: {why}") };
            let copy = crate::notice::error_copy(s, &message, "rec-error-copy").label("Copy playback error")
                .build(t.paint()).help("Copy playback error");
            col().w_full().padding(padding).child(crate::notice::dialog_error(&message, "rec-error", t).trailing(copy).build(k))
        },
        (None, None) => col(),
    };
    let left = col().grow(1.0).min_w(0.0).min_h(0.0).child(stage).child(controls);
    detail(s, header, left, transcript(s, e, progress, t), stacked, transcript_w, t)
}

pub(super) fn header(title: &str, t: &Look) -> El {
    let back = Action::new("Back").on_press(|s: &mut Teams| s.close_recording()).build(t.paint()).key("rec-back");
    row()
        .key("rec-header")
        .w_full()
        .px(18.0)
        .py(12.0)
        .gap(10.0)
        .items_center()
        .child(back)
        .child(t.name(title).font(HEAD_TITLE).color(t.text).truncate().shrink().min_w(0.0))
}

pub(super) fn pane_widths(width: f32) -> (bool, f32, f32) {
    // Keep the scrubber and volume reachable beside a long transcript.
    // Below the two panes' minimum width, put the transcript under the player.
    let stacked = width < 680.0;
    let transcript_w = (width * 0.4).clamp(320.0, 620.0);
    let player_w = if stacked { width } else { width - transcript_w - 1.0 };
    (stacked, player_w, transcript_w)
}

pub(super) fn detail(s: &Teams, header: El, left: El, transcript: El, stacked: bool, transcript_w: f32, t: &Look) -> El {
    let k = &t.kit;
    let right = col()
        .key("rec-transcript")
        .min_h(0.0)
        .child(crate::scrollbar::framed(
            s,
            crate::scrollbar::Surface::RecordingTranscript,
            col().w_full().grow(1.0).min_h(0.0),
            col().key("rec-scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(transcript),
        ));
    let body = if stacked {
        col().child(left.w_full()).child(rune_kit::Divider::horizontal().build(k)).child(right.w_full().grow(1.0))
    } else {
        row().child(left.h_full()).child(rune_kit::Divider::vertical().build(k)).child(right.w(transcript_w).h_full())
    };
    let body = body.w_full().grow(1.0).min_h(0.0);
    col().key("recording").w_full().grow(1.0).min_h(0.0).child(header).child(rune_kit::Divider::horizontal().build(k)).child(body)
}

#[cfg(feature = "calls")]
/// The transcript beside the stage: each line's speaker, a time that
/// plays from there, the words (selectable); the line being spoken lit.
fn transcript(s: &Teams, e: &Entry, progress: Option<&Progress>, t: &Look) -> El {
    let mut list = col().w_full().px(18.0).py(12.0).gap(4.0);
    let line = |what: String, color: Color| text(what).font(NOTE).color(color).wrap().w_full();
    let current = s.recording_cue(&e.id);
    match (s.ui.recordings.transcripts.get(&e.id), progress) {
        (_, Some(Progress::Failed(why))) => {
            let why = if t.streamer { "Transcript failed. Details hidden in streamer mode." } else { why };
            list = list.child(crate::notice::error_callout(s, why, "rec-transcript-error", "rec-transcript-copy", t));
        }
        (Some(cues), _) if cues.is_empty() => list = list.child(anomaly_rune_ui::EmptyState::new("rec-empty", &icons::NOTEBOOK_PEN, "Empty transcript")
            .description("Nothing was said that the model could make out.").build(t.paint())),
        (Some(cues), _) => {
            for (n, cue) in cues.iter().enumerate() {
                let lit = current == Some(n);
                let version = (&cue.start, &cue.speaker, &cue.text, lit, t.rev, s.m.read().media.len());
                list = list.child(memo(format!("rec-cue-{n}"), version, || {
                    let face = crate::recap::speaker(s, cue.speaker.as_deref().unwrap_or("Unknown"), 26.0);
                    cue_row(n, cue, super::cue_ms(&cue.start), face, lit, t)
                }));
            }
        }
        (None, Some(_)) => list = list.child(line("The transcript shows here when it is made.".to_owned(), t.tertiary)),
        (None, None) => list = list.child(anomaly_rune_ui::EmptyState::new("rec-empty", &icons::NOTEBOOK_PEN, "No transcript yet.")
            .description("Transcribe makes one on this computer.").build(t.paint())),
    }
    list
}

pub(super) fn cue_row(n: usize, cue: &teams_core::util::VttCue, ms: Option<u64>, face: El, lit: bool, t: &Look) -> El {
    let name = cue.speaker.clone().unwrap_or_else(|| "Unknown".to_owned());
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
        .child(col().pt(1.0).child(face))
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

pub(super) fn participants(s: &Teams, tiles: &[Tile], small: bool, width: f32, t: &Look) -> El {
    let layout = Layout::new(tiles.len(), small, Some(width));
    let tiles: Vec<El> = tiles.iter().enumerate().map(|(n, tile)| tile_view(s, n, tile, &layout, t)).collect();
    let grid = grid(tiles, layout.cols);
    if layout.small {
        rune_kit::ScrollOverflow::new("rec-strip", col().w_full().scroll_x().child(grid)).fill(t.canvas).build(&t.kit).w_full()
    } else {
        grid
    }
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
#[path = "view_tests.rs"]
mod tests;
