//! The Recordings view: the calls recorded on this computer (see
//! `call::record`) as a grid of cards, each with the share's picture,
//! the title, when and how long, and where its transcript is (each is
//! made by `transcribe` when its call ends); opening one plays it as the
//! call looked: the shared screen over everyone's tiles, a tile lit while
//! they talk (from the recorded dominant speaker and sound, as the call
//! lit it), beside the transcript, whose line being spoken is lit and
//! kept in view, and whose times seek there.

use super::*;
use super::calls::{tile_grid, Tile, TileLayout};
use crate::call::record::{Entry, Talk};
use crate::transcribe::Progress;
use std::path::PathBuf;

/// What the view keeps.
#[derive(Default)]
pub(in crate::ui) struct Recorded {
    pub entries: Vec<Entry>,
    /// The recording open over the grid, by id.
    pub open: Option<String>,
    /// The transcription queue as last drawn, to notice a change.
    pub seen: Vec<(PathBuf, Progress)>,
    /// Transcripts read from disk, by id.
    pub transcripts: HashMap<String, Vec<crate::util::VttCue>>,
    pub tick_running: bool,
    /// The recordings have been read from disk once.
    pub listed: bool,
    /// The open transcript's scroll, and its bar.
    pub scroll: gpui::ScrollHandle,
    pub bar: std::rc::Rc<ScrollbarState>,
    /// The line last brought into view as it played.
    pub followed: Option<usize>,
    /// A recording that would not open in the player, by id: the error.
    pub player_error: Option<(String, String)>,
    /// Who talked when, by id, read as a recording is opened.
    pub talk: HashMap<String, Talk>,
}

/// The player's key for a recording, so the view knows its own.
fn player_key(id: &str) -> String {
    format!("recording:{id}")
}

/// A transcript line's start ("h:mm:ss") in ms.
fn cue_ms(start: &str) -> Option<u64> {
    start.split(':').try_fold(0u64, |acc, part| Some(acc * 60 + part.parse::<u64>().ok()?)).map(|s| s * 1000)
}

impl AppRoot {
    pub(in crate::ui) fn show_recordings(&mut self, cx: &mut Context<Self>) {
        self.transcript_leaving();
        self.view = AppView::Recordings;
        chat!(self).composer_focus_pending = true;
        self.recorded.entries = crate::call::record::entries();
        self.recorded.seen = crate::transcribe::snapshot();
        self.start_recorded_tick(cx);
        cx.notify();
    }

    pub(super) fn open_recording(&mut self, id: &str, cx: &mut Context<Self>) {
        self.recorded.open = Some(id.to_string());
        self.recorded.scroll = gpui::ScrollHandle::new();
        self.recorded.followed = None;
        self.recorded.player_error = None;
        self.load_local_transcript(id);
        if let (false, Some(dir)) = (self.recorded.talk.contains_key(id), crate::call::record::dir_of(id)) {
            let id = id.to_string();
            cx.spawn(async move |this, cx| {
                let talk = cx.background_spawn(async move { Talk::read(&dir) }).await;
                let _ = this.update(cx, |this, cx| {
                    this.recorded.talk.insert(id, talk);
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    /// A person's user id, from the names we know.
    fn user_id_for_name(&self, name: &str) -> Option<String> {
        self.names.iter().find(|(_, v)| *v == name).map(|(k, _)| k.clone())
    }

    /// Everyone in a recorded call as the call's tiles, us first, lit as
    /// the call lit them at `at`: us while our sound was active; another
    /// while they were the dominant speaker and the meeting's sound was
    /// active (with no dominant speaker named yet, the one other person).
    fn recording_tiles(&self, e: &Entry, at: u64) -> Vec<Tile> {
        let talk = self.recorded.talk.get(&e.id);
        let dominant = talk.and_then(|t| t.dominant_at(at));
        let sounding = talk.is_some_and(|t| t.others_at(at));
        let others: Vec<&String> = e.participants.iter().filter(|n| **n != e.me).collect();
        let me = (!e.me.is_empty()).then(|| Tile {
            name: e.me.clone(),
            id: e.me.clone(),
            user_id: Some(self.my_id.clone()),
            is_me: true,
            muted: false,
            ring: talk.is_some_and(|t| t.me_at(at)),
            video: None,
        });
        let lone = others.len() == 1;
        me.into_iter()
            .chain(others.into_iter().map(|name| Tile {
                name: name.clone(),
                id: name.clone(),
                user_id: self.user_id_for_name(name),
                is_me: false,
                muted: false,
                ring: sounding && dominant.map_or(lone, |d| d == name),
                video: None,
            }))
            .collect()
    }

    /// Put the open recording in the player, paused at its start, unless
    /// it is there already or would not open.
    fn ensure_recording_player(&mut self, e: &Entry) {
        let key = player_key(&e.id);
        if self.video_player.as_ref().is_some_and(|v| v.url == key) || self.recorded.player_error.as_ref().is_some_and(|(id, _)| *id == e.id) {
            return;
        }
        match crate::player::Player::open_recording(&e.dir) {
            Ok(player) => {
                player.set_volume(self.prefs.video_volume);
                if std::env::var_os("TEAMS_MUTE_VIDEO").is_some() {
                    player.set_muted(true);
                }
                self.video_player = Some(VideoPlayerView {
                    title: e.title.clone(),
                    url: key,
                    poster: None,
                    player: Some(player),
                    loading: false,
                    error: None,
                    scrub_bounds: Default::default(),
                    volume_bounds: Default::default(),
                    inline: true,
                });
            }
            Err(err) => self.recorded.player_error = Some((e.id.clone(), format!("{err:#}"))),
        }
    }

    /// Stop a recording playing, when one is.
    fn close_recording_player(&mut self) {
        if self.video_player.as_ref().is_some_and(|v| v.url.starts_with("recording:")) {
            self.video_player = None;
        }
    }

    /// Play from a transcript line.
    fn play_recording_from(&mut self, ms: u64, cx: &mut Context<Self>) {
        if let Some(p) = self.video_player.as_mut().filter(|v| v.url.starts_with("recording:")).and_then(|v| v.player.as_mut()) {
            p.seek(Duration::from_millis(ms));
            p.play();
        }
        cx.notify();
    }

    fn load_local_transcript(&mut self, id: &str) {
        let Some(dir) = crate::call::record::dir_of(id) else { return };
        if let Ok(text) = std::fs::read_to_string(crate::transcribe::transcript_path(&dir)) {
            self.recorded.transcripts.insert(id.to_string(), crate::util::parse_vtt(&text));
        }
    }

    /// Make the transcript of a recording again (or after a failure);
    /// the one there stays up until the new one is written.
    fn transcribe_recording(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(dir) = crate::call::record::dir_of(id) else { return };
        crate::transcribe::transcribe(dir);
        cx.notify();
    }

    /// While the view is up, follow the transcription queue: the cards
    /// redraw when it moves, and a finished transcript is read.
    fn start_recorded_tick(&mut self, cx: &mut Context<Self>) {
        if self.recorded.tick_running {
            return;
        }
        self.recorded.tick_running = true;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(400)).await;
            let keep = this.update(cx, |this, cx| {
                if this.view != AppView::Recordings {
                    this.recorded.tick_running = false;
                    this.close_recording_player();
                    cx.notify();
                    return false;
                }
                let now = crate::transcribe::snapshot();
                if now != this.recorded.seen {
                    this.recorded.seen = now;
                    this.recorded.entries = crate::call::record::entries();
                    if let Some(id) = this.recorded.open.clone() {
                        this.load_local_transcript(&id);
                    }
                    cx.notify();
                }
                true
            });
            if !matches!(keep, Ok(true)) {
                break;
            }
        })
        .detach();
    }

    pub(in crate::ui) fn render_recordings(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        if let Some(id) = self.recorded.open.clone() {
            if let Some(entry) = self.recorded.entries.iter().find(|e| e.id == id).cloned() {
                self.ensure_recording_player(&entry);
                self.follow_recording_cue(&entry);
                return self.render_recording(&entry, &t, cx);
            }
            self.recorded.open = None;
        }
        // (Listed here too: a view opened at launch has had no click to list them.)
        if !self.recorded.listed {
            self.recorded.listed = true;
            self.recorded.entries = crate::call::record::entries();
        }
        let entries = self.recorded.entries.clone();
        // As many cards to a row as the view holds at 260 or wider, each
        // taking an equal share of it: rows end at the view's edge.
        let area = (self.chat_area_w - 2. * 22.).max(260.);
        let columns = ((area + 16.) / (260. + 16.)).floor().max(1.);
        let card_w = ((area - 16. * (columns - 1.)) / columns).floor();
        let mut grid = div().flex().flex_wrap().gap(px(16.)).p(px(22.));
        if entries.is_empty() {
            let on = self.prefs.record_calls;
            return v_flex()
                .size_full()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .child(div().text_size(px(14.)).text_color(t.text_secondary).child("No recordings yet."))
                .child(div().text_size(px(12.5)).text_color(t.text_tertiary).child(if on {
                    "The next call you join is recorded here."
                } else {
                    "Turn on \"Record calls on this computer\" in Settings > Calls, and the calls you join land here."
                }))
                .into_any_element();
        }
        // Prototypes of a list, for choosing among (2026-11-30):
        // TEAMS_DEBUG_REC_LIST=a|b|c shows one in the grid's place.
        if let Ok(kind) = std::env::var("TEAMS_DEBUG_REC_LIST") {
            return self.recordings_list_prototype(&kind, &entries, &t, cx);
        }
        for e in entries {
            grid = grid.child(self.recording_card(&e, card_w, &t, cx));
        }
        div().id("recordings-grid").a11y_list("Recordings").size_full().overflow_y_scroll().child(grid).into_any_element()
    }

    /// A list of the recordings, three ways (see `render_recordings`):
    /// "a" a file list with columns, "b" rows under the week or month
    /// they were made in, "c" rows with the grid's picture beside them.
    fn recordings_list_prototype(&self, kind: &str, entries: &[Entry], t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        use chrono::Datelike as _;
        let local = |iso: &str| chrono::DateTime::parse_from_rfc3339(iso).ok().map(|d| d.with_timezone(&chrono::Local));
        let status = |e: &Entry| -> (String, Hsla) {
            match (crate::transcribe::progress(&e.dir), e.has_transcript) {
                (Some(Progress::Failed(why)), _) => (format!("Failed: {why}"), t.danger),
                (Some(p), _) => (progress_label(&p), t.text_secondary),
                (None, true) => ("Transcript".into(), t.text_secondary),
                (None, false) => ("No transcript".into(), t.text_ghost),
            }
        };
        let others = |e: &Entry| -> Vec<String> { e.participants.iter().filter(|name| **name != e.me).cloned().collect() };
        let face = |name: &str, size: f32| {
            let id = self.names.iter().find(|(_, known)| known.as_str() == name).map(|(id, _)| id.as_str());
            self.look().avatar_el(&self.shown_name(name), id.unwrap_or(name), id, size)
        };
        // The faces of who was in it, overlapping, and how many more.
        let faces = |e: &Entry, size: f32, most: usize| {
            let people = others(e);
            h_flex()
                .flex_none()
                .items_center()
                .children(people.iter().take(most).enumerate().map(|(n, name)| {
                    div().when(n > 0, |d| d.ml(px(-size * 0.28))).rounded_full().border_2().border_color(t.canvas).child(face(name, size))
                }))
                .when(people.len() > most, |d| d.child(div().ml(px(5.)).text_size(px(11.5)).text_color(t.text_tertiary).child(format!("+{}", people.len() - most))))
        };
        // "With Julian, Henry and 3 more", by first names.
        let with = |e: &Entry| -> String {
            let people = others(e);
            let first = |name: &String| self.shown_name(name).split_whitespace().next().unwrap_or("").to_string();
            match people.len() {
                0 => "Just you".into(),
                1..=3 => format!("With {}", people.iter().map(first).collect::<Vec<_>>().join(", ")),
                n => format!("With {} and {} more", people.iter().take(2).map(first).collect::<Vec<_>>().join(", "), n - 2),
            }
        };
        // The grid's picture, `w` wide: the screen shared, or who was there.
        let picture = |e: &Entry, w: f32| -> AnyElement {
            let h = (w * 9. / 16.).round();
            let thumb = e.dir.join("share.png");
            let frame = div().w(px(w)).h(px(h)).flex_none().rounded(px(6.)).overflow_hidden().bg(t.inset).border_1().border_color(t.border);
            if thumb.is_file() {
                frame.child(gpui::img(thumb).size_full().object_fit(gpui::ObjectFit::Cover)).into_any_element()
            } else {
                let people = others(e);
                let size = (h * 0.5).clamp(12., 40.);
                frame
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(size * 0.18))
                    .map(|d| if people.is_empty() { d.child(icon("mic", size * 0.8, t.text_ghost)) } else { d.children(people.iter().take(3).map(|name| face(name, size))) })
                    .into_any_element()
            }
        };
        let hover_bg = t.overlay;
        let open = |e: &Entry, row: gpui::Div| {
            let id = e.id.clone();
            row.id(SharedString::from(format!("rec-{}", e.id)))
                .a11y_button(e.title.clone())
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .on_click(cx.listener(move |this, _, _, cx| this.open_recording(&id, cx)))
        };
        let title = |e: &Entry, size: f32| div().min_w_0().truncate().text_size(px(size)).font_weight(FontWeight::MEDIUM).text_color(t.text).child(self.name_clip(div()).child(e.title.clone()));
        let mut list = v_flex().px(px(22.)).py(px(16.));
        match kind {
            // A file list: a line each, in columns under their names.
            "a" => {
                let cell = |w: f32| div().w(px(w)).flex_none().text_size(px(12.)).text_color(t.text_secondary);
                list = list.child(
                    h_flex()
                        .h(px(28.))
                        .px(px(10.))
                        .gap(px(12.))
                        .items_center()
                        .border_b_1()
                        .border_color(t.border)
                        .text_size(px(11.5))
                        .text_color(t.text_tertiary)
                        .child(div().flex_1().child("Name"))
                        .child(div().w(px(140.)).flex_none().child("Recorded"))
                        .child(div().w(px(84.)).flex_none().child("Length"))
                        .child(div().w(px(104.)).flex_none().child("People"))
                        .child(div().w(px(120.)).flex_none().child("Transcript")),
                );
                for e in entries {
                    let (word, tone) = status(e);
                    let when = local(&e.started).map(|d| d.format("%b %-d, %-I:%M %p").to_string()).unwrap_or_default();
                    let row = h_flex()
                        .h(px(44.))
                        .px(px(10.))
                        .gap(px(12.))
                        .items_center()
                        .border_b_1()
                        .border_color(t.border)
                        .child(h_flex().flex_1().min_w_0().gap(px(10.)).items_center().child(picture(e, 50.)).child(title(e, 13.)))
                        .child(cell(140.).child(when))
                        .child(cell(84.).child(short_duration(e.seconds)))
                        .child(div().w(px(104.)).flex_none().child(faces(e, 20., 3)))
                        .child(div().w(px(120.)).flex_none().truncate().text_size(px(12.)).text_color(tone).child(word));
                    list = list.child(open(e, row));
                }
            }
            // Under the week or month they were made in: when, what, who.
            "b" => {
                let today = chrono::Local::now().date_naive();
                let week = |d: chrono::NaiveDate| d.iso_week();
                let mut heading = String::new();
                for e in entries {
                    let at = local(&e.started);
                    let under = match at.map(|d| d.date_naive()) {
                        Some(d) if week(d) == week(today) => "This week".to_string(),
                        Some(d) if week(d) == week(today - chrono::Duration::days(7)) => "Last week".to_string(),
                        Some(d) if d.year() == today.year() => d.format("%B").to_string(),
                        Some(d) => d.format("%B %Y").to_string(),
                        None => "Undated".to_string(),
                    };
                    if under != heading {
                        list = list.child(div().pt(px(if heading.is_empty() { 0. } else { 18. })).pb(px(6.)).px(px(10.)).text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.text_tertiary).child(under.to_uppercase()));
                        heading = under;
                    }
                    let (word, tone) = status(e);
                    let row = h_flex()
                        .h(px(52.))
                        .px(px(10.))
                        .gap(px(14.))
                        .items_center()
                        .rounded(px(8.))
                        .child(
                            v_flex()
                                .w(px(92.))
                                .flex_none()
                                .child(div().text_size(px(13.)).text_color(t.text).child(at.map(|d| d.format("%a, %b %-d").to_string()).unwrap_or_default()))
                                .child(div().text_size(px(11.5)).text_color(t.text_tertiary).child(at.map(|d| d.format("%-I:%M %p").to_string()).unwrap_or_default())),
                        )
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .child(title(e, 13.5))
                                .child(div().min_w_0().truncate().text_size(px(12.)).text_color(t.text_secondary).child(format!("{} · {}", short_duration(e.seconds), with(e)))),
                        )
                        .child(faces(e, 24., 4))
                        .child(div().w(px(110.)).flex_none().truncate().text_size(px(12.)).text_color(tone).child(word));
                    list = list.child(open(e, row));
                }
            }
            // Rows with the grid's picture beside what the card says.
            _ => {
                for e in entries {
                    let (word, tone) = status(e);
                    let when = local(&e.started).map(|d| d.format("%a, %b %-d · %-I:%M %p").to_string()).unwrap_or_default();
                    let row = h_flex()
                        .p(px(10.))
                        .gap(px(14.))
                        .items_center()
                        .rounded(px(10.))
                        .child(picture(e, 152.))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(3.))
                                .child(title(e, 14.))
                                .child(div().text_size(px(12.)).text_color(t.text_secondary).child(format!("{when} · {}", short_duration(e.seconds))))
                                .child(div().min_w_0().truncate().text_size(px(12.)).text_color(t.text_tertiary).child(with(e)))
                                .child(div().text_size(px(12.)).text_color(tone).child(word)),
                        );
                    list = list.child(open(e, row));
                }
            }
        }
        div().id("recordings-list").a11y_list("Recordings").size_full().overflow_y_scroll().child(list).into_any_element()
    }

    fn recording_card(&self, e: &Entry, card_w: f32, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let id = e.id.clone();
        let progress = crate::transcribe::progress(&e.dir);
        let status: String = match (&progress, e.has_transcript) {
            (Some(p), _) => progress_label(p),
            (None, true) => "Transcript ready".into(),
            (None, false) => "No transcript yet".into(),
        };
        let thumb = e.dir.join("share.png");
        // (A sixteen-by-nine picture, whatever the card's width.)
        let picture_h = (card_w * 9. / 16.).round();
        let picture: AnyElement = if thumb.is_file() {
            // The box holds the height: an img alone grows to its picture's
            // aspect (a 1280x820 share overflowed the card).
            div()
                .w_full()
                .h(px(picture_h))
                .flex_none()
                .overflow_hidden()
                .rounded_t(px(10.))
                // (Clipping is to a box's rectangle: the picture takes the
                // card's corners itself, inside the card's hairline.)
                .child(gpui::img(thumb).size_full().object_fit(gpui::ObjectFit::Cover).rounded_t(px(9.)))
                .into_any_element()
        } else {
            // A call nobody shared a screen in has no picture of its own
            // (cameras aren't recorded): who was in it stands in, as the
            // call's tiles were.
            let others: Vec<&String> = e.participants.iter().filter(|name| **name != e.me).collect();
            let faces = others.iter().take(4).map(|name| {
                let id = self.names.iter().find(|(_, known)| *known == *name).map(|(id, _)| id.as_str());
                self.look().avatar_el(&self.shown_name(name), id.unwrap_or(name.as_str()), id, 48.)
            });
            div()
                .w_full()
                .h(px(picture_h))
                .rounded_t(px(10.))
                .bg(t.canvas)
                .flex()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .map(|d| if others.is_empty() { d.child(icon("mic", 28., t.text_ghost)) } else { d.children(faces) })
                .when(others.len() > 4, |d| d.child(div().text_size(px(13.)).text_color(t.text_tertiary).child(format!("+{}", others.len() - 4))))
                .into_any_element()
        };
        let when = chrono::DateTime::parse_from_rfc3339(&e.started).map(|d| d.with_timezone(&chrono::Local).format("%b %-d, %-I:%M %p").to_string()).unwrap_or_default();
        let length = format!("{}:{:02}", e.seconds / 60, e.seconds % 60);
        let people = if e.participants.is_empty() { String::new() } else { format!(" · {} people", e.participants.len()) };
        div()
            .id(SharedString::from(format!("rec-{}", e.id)))
            .a11y_button(e.title.clone())
            .aria_description(format!("{when} · {length}{people}"))
            .w(px(card_w))
            .rounded(px(10.))
            .bg(t.overlay)
            .border_1()
            .border_color(t.border)
            .cursor_pointer()
            .hover(|d| d.border_color(t.accent))
            .child(picture)
            .child(
                v_flex()
                    // (16 clear of the card's edges and of its picture, the
                    // lines' own leading counted.)
                    .px(px(15.))
                    .pt(px(11.))
                    .pb(px(14.))
                    .gap(px(4.))
                    .child(div().text_size(px(13.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(self.name_clip(div()).child(e.title.clone())))
                    .child(div().text_size(px(12.)).text_color(t.text_secondary).child(format!("{when} · {length}{people}")))
                    .child(div().text_size(px(12.)).text_color(if matches!(progress, Some(Progress::Failed(_))) { t.danger } else { t.text_tertiary }).child(status)),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.open_recording(&id, cx)))
            .into_any_element()
    }

    fn render_recording(&self, e: &Entry, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let id = e.id.clone();
        let progress = crate::transcribe::progress(&e.dir);
        let running = matches!(progress, Some(Progress::Queued | Progress::Downloading(..) | Progress::Transcribing(_)));
        let cues = self.recorded.transcripts.get(&e.id);
        let button = |id: &'static str, label: String, filled: bool| {
            div()
                .id(id)
                .h(px(30.))
                .px(px(12.))
                .rounded(px(7.))
                .flex()
                .items_center()
                .text_size(px(13.))
                .cursor_pointer()
                .active(|d| d.opacity(0.75))
                .map(|d| if filled { d.bg(t.accent).text_color(gpui::white()).font_weight(FontWeight::SEMIBOLD) } else { d.bg(t.overlay).text_color(t.text).hover(move |d| d.bg(t.overlay_strong)) })
                .child(label)
        };
        let action_label = match &progress {
            Some(p @ (Progress::Queued | Progress::Downloading(..) | Progress::Transcribing(_))) => progress_label(p),
            Some(Progress::Failed(_)) => "Try again".to_string(),
            _ if cues.is_some() => "Transcribe again".to_string(),
            _ => "Transcribe".to_string(),
        };
        let transcribe_id = id.clone();
        let mut header = h_flex()
            .px(px(18.))
            .py(px(12.))
            .gap(px(10.))
            .items_center()
            .border_b_1()
            .border_color(t.border)
            .child(button("rec-back", "Back".into(), false).on_click(cx.listener(|this, _, _, cx| {
                this.recorded.open = None;
                this.close_recording_player();
                cx.notify();
            })))
            .child(div().flex_none().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).whitespace_nowrap().child(e.title.clone()))
            .child(div().flex_1().min_w_0().text_size(px(12.)).text_color(t.text_tertiary).whitespace_nowrap().overflow_hidden().text_ellipsis().child(e.dir.display().to_string()));
        if !running {
            header = header.child(button("rec-transcribe", action_label.clone(), cues.is_none()).on_click(cx.listener(move |this, _, _, cx| this.transcribe_recording(&transcribe_id, cx))));
        } else {
            header = header.child(div().text_size(px(12.5)).text_color(t.text_secondary).child(action_label.clone()));
        }
        let current = self.recording_cue(e);
        let mut list = v_flex().id("rec-transcript").size_full().overflow_y_scroll().track_scroll(&self.recorded.scroll).px(px(18.)).py(px(12.)).gap(px(4.));
        match (cues, &progress) {
            (_, Some(Progress::Failed(err))) => {
                list = list.child(div().text_size(px(13.)).text_color(t.danger).child(err.clone()));
            }
            (Some(cues), _) if cues.is_empty() => {
                list = list.child(div().text_size(px(13.)).text_color(t.text_tertiary).child("Nothing was said that the model could make out."));
            }
            (Some(cues), _) => {
                for (n, cue) in cues.iter().enumerate() {
                    let name = cue.speaker.clone().unwrap_or_else(|| "Unknown".into());
                    let uid = self.user_id_for_name(&name);
                    let ms = cue_ms(&cue.start);
                    // The name and time play from this line; the words stay
                    // selectable.
                    let seek = div()
                        .id(SharedString::from(format!("rec-cue-{n}")))
                        .flex()
                        .gap(px(8.))
                        .items_baseline()
                        .cursor_pointer()
                        .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(self.name_el(&name)))
                        .child(div().text_size(px(11.)).text_color(if current == Some(n) { t.link() } else { t.text_ghost }).hover(|d| d.text_color(t.link())).child(cue.start.clone()))
                        .when_some(ms, |d, ms| d.on_click(cx.listener(move |this, _, _, cx| this.play_recording_from(ms, cx))));
                    list = list.child(
                        h_flex()
                            .items_start()
                            .gap(px(10.))
                            .px(px(8.))
                            .py(px(6.))
                            .rounded(px(8.))
                            .when(current == Some(n), |d| d.bg(t.overlay))
                            .child(div().pt(px(1.)).child(self.look().avatar_el(&self.shown_name(&name), &name, uid.as_deref(), 26.)))
                            .child(
                                v_flex()
                                    .min_w_0()
                                    .flex_1()
                                    .gap(px(2.))
                                    .child(seek)
                                    .child(div().text_size(px(13.)).text_color(t.text_secondary).child(
                                        TextView::html(SharedString::from(format!("rec-vtt-{}-{n}", e.id.len())), super::html::escape_text(&cue.text)).selectable(true),
                                    )),
                            ),
                    );
                }
            }
            (None, Some(_)) => {
                list = list.child(div().text_size(px(13.)).text_color(t.text_tertiary).child("The transcript shows here when it is made."));
            }
            (None, None) => {
                list = list.child(div().text_size(px(13.)).text_color(t.text_tertiary).child("No transcript yet. Transcribe makes one on this computer."));
            }
        }
        let target = crate::ui::scroll_target::ScrollTarget::from(&self.recorded.scroll);
        let transcript = div().relative().flex_1().min_h_0().child(list).child(crate::ui::scrollbar::vertical(&target, &self.recorded.bar));
        let key = player_key(&e.id);
        let view = self.video_player.as_ref().filter(|v| v.url == key);
        let controls = match (view, &self.recorded.player_error) {
            (Some(view), _) => self.render_video_controls(view, false, cx),
            (None, Some((_, err))) => div().px(px(18.)).py(px(12.)).text_size(px(12.5)).text_color(t.danger).child(format!("Cannot play this recording: {err}")).into_any_element(),
            (None, None) => div().into_any_element(),
        };
        // The stage, as the call's: the shared screen when there was one
        // by now, over the tiles (a strip under it, a grid without).
        let at = view.and_then(|v| v.player.as_ref()).map_or(0, |p| p.position().as_millis() as u64);
        let share = self.player_frame.clone().filter(|_| view.is_some());
        let transcript_w = (self.chat_area_w * 0.4).clamp(320., 620.);
        let people = self.recording_tiles(e, at);
        let layout = TileLayout::new(people.len(), share.is_some(), Some(self.chat_area_w - transcript_w - 48.));
        let tiles = people.into_iter().map(|p| self.call_tile(p, &layout, t, cx)).collect();
        let stage = div()
            .id("rec-stage")
            .flex_1()
            .min_h_0()
            .overflow_hidden()
            .bg(t.canvas)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(16.))
            .p(px(24.))
            .when_some(share, |d, img| d.child(div().flex_1().min_h_0().w_full().child(gpui::img(img).size_full().object_fit(gpui::ObjectFit::Contain))))
            .child(tile_grid(tiles, layout.cols))
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.video_focus, cx);
                    if let Some(p) = this.video_player.as_mut().filter(|v| v.url.starts_with("recording:")).and_then(|v| v.player.as_mut()) {
                        p.toggle();
                    }
                    cx.notify();
                }),
            );
        // The stage with the controls under it, the transcript beside.
        let body = h_flex()
            .flex_1()
            .min_h_0()
            .items_stretch()
            .child(v_flex().flex_1().min_w_0().child(stage).child(controls).track_focus(&self.video_focus))
            .child(v_flex().w(px(transcript_w)).flex_none().border_l_1().border_color(t.border).child(transcript));
        v_flex().size_full().child(header).child(body).into_any_element()
    }

    /// The transcript line being spoken where the recording is playing:
    /// the last to start by then, once playback has begun.
    fn recording_cue(&self, e: &Entry) -> Option<usize> {
        let player = self.video_player.as_ref().filter(|v| v.url == player_key(&e.id))?.player.as_ref()?;
        let at = player.position().as_millis() as u64;
        if at == 0 && !player.is_playing() {
            return None;
        }
        let cues = self.recorded.transcripts.get(&e.id)?;
        cues.iter().rposition(|c| cue_ms(&c.start).is_some_and(|ms| ms <= at))
    }

    /// While it plays, bring each line to the top as it is reached.
    fn follow_recording_cue(&mut self, e: &Entry) {
        let playing = self.video_player.as_ref().filter(|v| v.url == player_key(&e.id)).and_then(|v| v.player.as_ref()).is_some_and(|p| p.is_playing());
        // A line passed while paused (a seek) is brought up when play starts.
        let current = self.recording_cue(e);
        if let (true, Some(n)) = (playing, current) {
            if current != self.recorded.followed {
                self.recorded.scroll.scroll_to_top_of_item(n);
                self.recorded.followed = current;
            }
        }
    }
}

fn progress_label(p: &Progress) -> String {
    match p {
        Progress::Queued => "Waiting to transcribe".into(),
        Progress::Downloading(got, all) => format!("Fetching the speech model, {} of {} MB", got >> 20, all >> 20),
        Progress::Transcribing(pct) => format!("Transcribing, {pct}%"),
        Progress::Failed(e) => format!("Failed: {e}"),
    }
}
