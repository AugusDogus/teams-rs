//! The Recordings view: the calls recorded on this computer (see
//! `call::record`) as a grid of cards, each with the share's picture,
//! the title, when and how long, and whether it has a transcript yet;
//! opening one shows its transcript, or makes it (`transcribe`) with the
//! progress on the card.

use super::*;
use crate::call::record::Entry;
use crate::transcribe::Progress;
use std::sync::{Arc, Mutex};

/// What the view keeps.
#[derive(Default)]
pub(in crate::ui) struct Recorded {
    pub entries: Vec<Entry>,
    /// The recording open over the grid, by id.
    pub open: Option<String>,
    /// Transcriptions under way (or just finished), by id.
    pub jobs: HashMap<String, Arc<Mutex<Progress>>>,
    /// Transcripts read from disk, by id.
    pub transcripts: HashMap<String, Vec<crate::util::VttCue>>,
    pub tick_running: bool,
}

impl AppRoot {
    pub(in crate::ui) fn show_recordings(&mut self, cx: &mut Context<Self>) {
        self.note_prev_view(AppView::Recordings);
        self.transcript_leaving();
        self.view = AppView::Recordings;
        chat!(self).composer_focus_pending = true;
        self.recorded.entries = crate::call::record::entries();
        cx.notify();
    }

    fn open_recording(&mut self, id: &str, cx: &mut Context<Self>) {
        self.recorded.open = Some(id.to_string());
        self.load_local_transcript(id);
        cx.notify();
    }

    fn load_local_transcript(&mut self, id: &str) {
        let Some(dir) = crate::call::record::dir_of(id) else { return };
        if let Ok(text) = std::fs::read_to_string(crate::transcribe::transcript_path(&dir)) {
            self.recorded.transcripts.insert(id.to_string(), crate::util::parse_vtt(&text));
        }
    }

    /// Start (or restart) the transcript of a recording.
    fn transcribe_recording(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(dir) = crate::call::record::dir_of(id) else { return };
        let progress = Arc::new(Mutex::new(Progress::Starting));
        self.recorded.jobs.insert(id.to_string(), progress.clone());
        self.recorded.transcripts.remove(id);
        crate::transcribe::start(dir, self.rt.clone(), progress);
        self.start_recorded_tick(cx);
        cx.notify();
    }

    /// Follow the jobs under way: the cards redraw with their progress,
    /// and a finished one gets its transcript read.
    fn start_recorded_tick(&mut self, cx: &mut Context<Self>) {
        if self.recorded.tick_running {
            return;
        }
        self.recorded.tick_running = true;
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(400)).await;
            let keep = this.update(cx, |this, cx| {
                let mut finished: Vec<String> = Vec::new();
                let mut running = false;
                for (id, p) in &this.recorded.jobs {
                    match p.lock().map(|g| g.clone()).unwrap_or(Progress::Starting) {
                        Progress::Done => finished.push(id.clone()),
                        Progress::Failed(_) => {}
                        _ => running = true,
                    }
                }
                for id in finished {
                    this.recorded.jobs.remove(&id);
                    this.load_local_transcript(&id);
                    this.recorded.entries = crate::call::record::entries();
                }
                cx.notify();
                if !running {
                    this.recorded.tick_running = false;
                }
                running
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
                return self.render_recording(&entry, &t, cx);
            }
            self.recorded.open = None;
        }
        let entries = self.recorded.entries.clone();
        let mut grid = div().flex().flex_wrap().gap(px(14.)).p(px(18.));
        if entries.is_empty() {
            let on = self.prefs.record_calls;
            return v_flex()
                .flex_1()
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
        for e in entries {
            grid = grid.child(self.recording_card(&e, &t, cx));
        }
        div().id("recordings-grid").flex_1().min_h_0().overflow_y_scroll().child(grid).into_any_element()
    }

    fn recording_card(&self, e: &Entry, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let id = e.id.clone();
        let progress = self.recorded.jobs.get(&e.id).and_then(|p| p.lock().ok().map(|g| g.clone()));
        let status: String = match (&progress, e.has_transcript) {
            (Some(Progress::Starting), _) => "Starting…".into(),
            (Some(Progress::Downloading(got, all)), _) => format!("Fetching the model, {} of {} MB", got >> 20, all >> 20),
            (Some(Progress::Transcribing(pct)), _) => format!("Transcribing, {pct}%"),
            (Some(Progress::Failed(e)), _) => format!("Failed: {e}"),
            (Some(Progress::Done), _) | (None, true) => "Transcript ready".into(),
            (None, false) => "No transcript yet".into(),
        };
        let thumb = e.dir.join("share.png");
        let picture: AnyElement = if thumb.is_file() {
            gpui::img(thumb).w_full().h(px(140.)).object_fit(gpui::ObjectFit::Cover).rounded_t(px(10.)).into_any_element()
        } else {
            div()
                .w_full()
                .h(px(140.))
                .rounded_t(px(10.))
                .bg(t.canvas)
                .flex()
                .items_center()
                .justify_center()
                .child(icon("mic", 28., t.text_ghost))
                .into_any_element()
        };
        let when = chrono::DateTime::parse_from_rfc3339(&e.started).map(|d| d.with_timezone(&chrono::Local).format("%b %-d, %-I:%M %p").to_string()).unwrap_or_default();
        let length = format!("{}:{:02}", e.seconds / 60, e.seconds % 60);
        let people = if e.participants.is_empty() { String::new() } else { format!(" · {} people", e.participants.len()) };
        div()
            .id(SharedString::from(format!("rec-{}", e.id)))
            .w(px(260.))
            .rounded(px(10.))
            .bg(t.overlay)
            .border_1()
            .border_color(t.border)
            .cursor_pointer()
            .hover(|d| d.border_color(t.accent))
            .child(picture)
            .child(
                v_flex()
                    .p(px(12.))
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
        let progress = self.recorded.jobs.get(&e.id).and_then(|p| p.lock().ok().map(|g| g.clone()));
        let running = matches!(progress, Some(Progress::Starting | Progress::Downloading(..) | Progress::Transcribing(_)));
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
            Some(Progress::Starting) => "Starting…".to_string(),
            Some(Progress::Downloading(got, all)) => format!("Fetching the model, {} of {} MB", got >> 20, all >> 20),
            Some(Progress::Transcribing(pct)) => format!("Transcribing, {pct}%"),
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
                cx.notify();
            })))
            .child(div().flex_none().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).whitespace_nowrap().child(e.title.clone()))
            .child(div().flex_1().min_w_0().text_size(px(12.)).text_color(t.text_tertiary).whitespace_nowrap().overflow_hidden().text_ellipsis().child(e.dir.display().to_string()));
        if !running {
            header = header.child(button("rec-transcribe", action_label.clone(), cues.is_none()).on_click(cx.listener(move |this, _, _, cx| this.transcribe_recording(&transcribe_id, cx))));
        } else {
            header = header.child(div().text_size(px(12.5)).text_color(t.text_secondary).child(action_label.clone()));
        }
        let mut list = v_flex().id("rec-transcript").flex_1().min_h_0().overflow_y_scroll().px(px(18.)).py(px(12.)).gap(px(12.));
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
                    let uid = self.names.iter().find(|(_, v)| **v == name).map(|(k, _)| k.clone());
                    list = list.child(
                        h_flex()
                            .items_start()
                            .gap(px(10.))
                            .child(div().pt(px(1.)).child(self.look().avatar_el(&self.shown_name(&name), &name, uid.as_deref(), 26.)))
                            .child(
                                v_flex()
                                    .min_w_0()
                                    .flex_1()
                                    .gap(px(2.))
                                    .child(
                                        h_flex()
                                            .gap(px(8.))
                                            .items_baseline()
                                            .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(self.name_el(&name)))
                                            .child(div().text_size(px(11.)).text_color(t.text_ghost).child(cue.start.clone())),
                                    )
                                    .child(div().text_size(px(13.)).text_color(t.text_secondary).child(
                                        TextView::html(SharedString::from(format!("rec-vtt-{}-{n}", e.id.len())), super::html::escape_text(&cue.text)).selectable(true),
                                    )),
                            ),
                    );
                }
            }
            (None, Some(_)) => {
                list = list.child(div().text_size(px(13.)).text_color(t.text_tertiary).child("Working on it…"));
            }
            (None, None) => {
                list = list.child(div().text_size(px(13.)).text_color(t.text_tertiary).child("No transcript yet. Transcribe makes one on this computer; the first time fetches the model (487 MB)."));
            }
        }
        v_flex().flex_1().min_h_0().child(header).child(list).into_any_element()
    }
}
