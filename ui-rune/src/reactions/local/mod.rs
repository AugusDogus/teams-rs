//! A window can try one local reaction at a time. Only the window owns
//! its pixels and original bytes. A preview never has a Teams emoji key.

mod files;

use std::path::PathBuf;
use std::sync::Arc;

use rune::{El, FileDialogOptions, Pixels, ScrollSpec, SurfaceFit, TextEdit, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant};

use crate::layers::{Layer, PickerFor};
use crate::look::{Look, META};
use crate::media::anim::{Decoded, Play};
use crate::state::{Pane, Teams};
use crate::timers::LOCAL_EMOJI_WAKE;

use super::chips::{FACE, HEIGHT, RADIUS};
use self::files::Collection;

const SIDE: f32 = 38.0;
const ART: f32 = 26.0;
const COLUMNS: usize = 8;
const GRID_HEIGHT: f32 = 3.0 * SIDE + 8.0;
const _: () = assert!(ART <= SIDE && SIDE * COLUMNS as f32 <= super::picker::PANEL_W - 16.0);

#[derive(Default)]
pub(crate) struct Local {
    folder: Option<PathBuf>,
    scale: f32,
    gallery: Gallery,
    // A folder read can span multiple openings of the picker.
    tab: Option<u64>,
    reading: Option<u64>,
    generation: u64,
    preview: Option<Preview>,
    wake_armed: bool,
}

#[derive(Default)]
enum Gallery {
    #[default]
    Empty,
    Note(&'static str),
    Ready {
        entries: Vec<Entry>,
        note: Option<&'static str>,
    },
}

struct Entry {
    name: String,
    bytes: Arc<[u8]>,
    grid: Art,
    chip: Arc<Decoded>,
    cover: Arc<Decoded>,
}

struct Preview {
    generation: u64,
    pane: Pane,
    conversation: String,
    message: String,
    name: String,
    bytes: Arc<[u8]>,
    cover: Art,
    art: Art,
}

impl Preview {
    fn face(&self, key: &str) -> El {
        el().key(key).size(FACE, FACE).pixels_fit(&self.art.pixels, SurfaceFit::Fit)
    }
}

struct Art {
    pixels: Pixels,
    play: Option<Play>,
}

impl Art {
    fn new(decoded: Arc<Decoded>) -> Self {
        let pixels = Pixels::new();
        let animated = decoded.frames.len() > 1;
        let play = Play::new(decoded, &pixels);
        Self { pixels, play: animated.then_some(play) }
    }

    fn advance(&mut self, now: f64, playing: bool) -> Option<f64> {
        let play = self.play.as_mut()?;
        if playing {
            Some(play.advance(now, &self.pixels))
        } else {
            play.pause();
            None
        }
    }
}

impl Entry {
    fn matches(&self, query: &str) -> bool {
        query.is_empty() || self.name.to_lowercase().contains(query)
    }
}

impl Local {
    pub(super) fn clear(&mut self) {
        self.preview = None;
    }

    pub(super) fn open(&self) -> bool {
        self.tab.is_some()
    }

    pub(super) fn close(&mut self) {
        if self.tab.take().is_none() {
            return;
        }
        self.generation += 1;
        if let Gallery::Ready { entries, .. } = &mut self.gallery {
            for entry in entries {
                if let Some(play) = &mut entry.grid.play {
                    play.pause();
                }
            }
        }
    }

    fn matches(&self, query: &str) -> impl Iterator<Item = (usize, &Entry)> {
        let entries = match &self.gallery {
            Gallery::Ready { entries, .. } => entries.as_slice(),
            _ => &[],
        };
        let query = query.trim().to_lowercase();
        entries.iter().enumerate().filter(move |(_, entry)| entry.matches(&query))
    }

    fn loaded(&mut self, generation: u64, result: Result<Collection, &'static str>) -> bool {
        if self.reading != Some(generation) {
            return false;
        }
        self.reading = None;
        self.generation += 1;
        if result.is_err() && let Gallery::Ready { note, .. } = &mut self.gallery {
            *note = Some("Refresh failed. Showing the previous emoji. Check the folder and refresh again.");
            return self.open();
        }
        self.gallery = match result {
            Err(note) => Gallery::Note(note),
            Ok(files) if files.entries.is_empty() && !files.skipped => Gallery::Note("No GIF, PNG or JPEG files in this folder."),
            Ok(files) => {
                let entries = files
                    .entries
                    .into_iter()
                    .map(|file| Entry {
                        name: file.name,
                        bytes: file.bytes,
                        grid: Art::new(file.grid.into()),
                        chip: file.chip.into(),
                        cover: file.cover.into(),
                    })
                    .collect();
                let note = files.skipped.then_some("Some files were invalid or too large, or the folder exceeded the preview limit.");
                Gallery::Ready { entries, note }
            }
        };
        self.open()
    }

    fn for_message(&self, pane: Pane, conversation: &str, message: &str) -> Option<&Preview> {
        self.preview.as_ref().filter(|p| p.pane == pane && p.conversation == conversation && p.message == message)
    }

    pub(crate) fn version(&self, pane: Pane, conversation: &str, message: &str) -> Option<u64> {
        self.for_message(pane, conversation, message).map(|p| p.generation)
    }
}

impl Teams {
    /// Run once after the live window's first frame, off the UI thread.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn preload_local_emoji(&mut self, scale: f32) {
        if self.svc.live() && matches!(self.svc.cache, crate::Cache::Disk(_))
            && self.ui.reacts.local.folder.is_none()
            && let Ok(dir) = crate::downloads::downloads_dir()
        {
            self.load_local_emoji(dir.join("teams-emoji-candidates"), scale);
        }
    }

    pub(crate) fn switch_emoji_tab(&mut self, local: bool, tx: &mut Tx) {
        if !matches!(self.ui.layers.reaction_picker.as_ref().map(|p| &p.target), Some(PickerFor::Message(_))) {
            return;
        }
        self.ui.reacts.local.close();
        self.ui.reacts.picker.search = TextEdit::new("");
        self.ui.reacts.picker.search.focused = true;
        tx.focus("emoji-search", true);
        if !local {
            return;
        }
        self.m.write().media.show(crate::media::Region::EmojiPicker, Vec::new());
        #[cfg(not(target_arch = "wasm32"))]
        self.preload_local_emoji(tx.scale());
        let local = &mut self.ui.reacts.local;
        local.generation += 1;
        local.tab = Some(local.generation);
        if local.scale != tx.scale() {
            self.refresh_local_emoji(tx);
        }
    }

    fn refresh_local_emoji(&mut self, tx: &mut Tx) {
        let local = &self.ui.reacts.local;
        if local.open() && let Some(folder) = local.folder.clone() {
            self.load_local_emoji(folder, tx.scale());
        }
    }

    fn load_local_emoji(&mut self, folder: PathBuf, scale: f32) {
        let local = &mut self.ui.reacts.local;
        if local.folder.as_ref() != Some(&folder) {
            local.gallery = Gallery::Empty;
            local.folder = Some(folder.clone());
        }
        local.scale = scale;
        local.generation += 1;
        let generation = local.generation;
        local.reading = Some(generation);
        #[cfg(not(target_arch = "wasm32"))]
        if let crate::Backend::Online(online) = &self.svc.backend {
            let app = online.app.clone();
            online.rt.spawn_blocking(move || {
                let result = files::read(&folder, scale);
                app.update_if(move |s, _| s.ui.reacts.local.loaded(generation, result));
            });
            return;
        }
        // Deterministic offline scenes only read an explicitly chosen directory.
        local.loaded(generation, files::read(&folder, scale));
    }

    fn choose_emoji_folder(&mut self, tx: &mut Tx) {
        let options = FileDialogOptions { title: "Choose local emoji folder".into(), ..Default::default() };
        let Some(tab) = self.ui.reacts.local.tab else { return };
        tx.open_folder(options, move |s: &mut Teams, answer, tx| {
            if s.ui.reacts.local.tab != Some(tab) {
                return;
            }
            match answer {
                Ok(Some(folder)) => {
                    s.ui.reacts.picker.search = TextEdit::new("");
                    s.load_local_emoji(folder, tx.scale());
                }
                Ok(None) => {}
                Err(_) => s.notify("Could not open the folder picker. Try Choose folder again.".to_owned()),
            }
            tx.focus("emoji-search", true);
        });
    }

    pub(super) fn pick_first_local(&mut self, tx: &mut Tx) {
        let local = &self.ui.reacts.local;
        let first = local.matches(&self.ui.reacts.picker.search.text).next().map(|(i, _)| i);
        if let Some(i) = first {
            self.try_local_emoji(local.generation, i, tx);
        }
    }

    fn try_local_emoji(&mut self, generation: u64, index: usize, tx: &mut Tx) {
        let Some(open) = &self.ui.layers.reaction_picker else { return };
        let PickerFor::Message(message) = &open.target else { return };
        let pane = open.pane;
        let Some(conversation) = self.open_id(pane) else { return };
        if self.ui.reacts.picker.conversation.as_ref() != Some(&conversation) || self.message_in(pane, message).is_none() {
            self.close_layer(Layer::ReactionPicker);
            return;
        }
        let local = &mut self.ui.reacts.local;
        let Gallery::Ready { entries, .. } = &local.gallery else { return };
        if !local.open() || generation != local.generation || index >= entries.len() {
            return;
        }
        let Entry { name, bytes, cover, chip, .. } = &entries[index];
        local.preview = Some(Preview {
            generation,
            pane,
            conversation,
            message: message.clone(),
            name: name.clone(),
            bytes: bytes.clone(),
            cover: Art::new(cover.clone()),
            art: Art::new(chip.clone()),
        });
        self.close_layer(Layer::ReactionPicker);
        tx.instant();
        tx.focus("clear-local-preview", tx.focus_visible());
    }

    pub(crate) fn poll_local_emoji(&mut self, now: f64, playing: bool, tx: &mut Tx) {
        let due = self.play_local_emoji(now, playing);
        let local = &mut self.ui.reacts.local;
        if let Some(due) = due {
            tx.wake_after_key(LOCAL_EMOJI_WAKE, std::time::Duration::from_secs_f64((due - now).max(0.0)));
        } else if local.wake_armed {
            tx.cancel_wake(LOCAL_EMOJI_WAKE);
        }
        local.wake_armed = due.is_some();
    }

    fn play_local_emoji(&mut self, now: f64, playing: bool) -> Option<f64> {
        let mut due = self.play_local_preview(now, playing);
        if self.ui.reacts.local.open() && let Gallery::Ready { entries, .. } = &mut self.ui.reacts.local.gallery {
            let query = self.ui.reacts.picker.search.text.trim().to_lowercase();
            for entry in entries {
                if let Some(next) = entry.grid.advance(now, playing && entry.matches(&query)) {
                    due = Some(due.map_or(next, |d| d.min(next)));
                }
            }
        }
        due
    }

    fn play_local_preview(&mut self, now: f64, playing: bool) -> Option<f64> {
        let preview = self.ui.reacts.local.preview.as_mut()?;
        let ix = preview.pane.ix();
        let model = self.m.read();
        let visible = playing
            && self.ui.transcript.playing[ix]
            && model.panes[ix].conv.as_ref().is_some_and(|c| {
                let messages = c.messages();
                let rows = &self.ui.transcript.rows[ix];
                c.id == preview.conversation
                    && messages[rows.start.min(messages.len())..rows.end.min(messages.len())].iter().any(|m| m.id == preview.message)
            });
        let confirming = !model.prefs.streamer_mode && self.ui.reacts.new_emoji.as_ref().is_some_and(|n| n.confirms(&preview.bytes));
        let chip = preview.art.advance(now, visible && !confirming);
        let cover = preview.cover.advance(now, playing && confirming);
        chip.or(cover)
    }

    fn remove_local_preview(&mut self, generation: u64, tx: &mut Tx) {
        if self.ui.reacts.local.preview.as_ref().is_some_and(|p| p.generation == generation) {
            self.ui.reacts.local.clear();
            tx.instant();
        }
    }

    fn change_local_preview(&mut self, generation: u64, tx: &mut Tx) {
        let Some(p) = &self.ui.reacts.local.preview else { return };
        if p.generation != generation || self.m.read().open_id(p.pane) != Some(p.conversation.as_str()) || self.message_in(p.pane, &p.message).is_none() {
            return;
        }
        self.open_reaction_picker(p.pane, PickerFor::Message(p.message.clone()), "local-preview".to_owned());
        self.switch_emoji_tab(true, tx);
    }

    fn picker_preview(&self) -> Option<&Preview> {
        let open = self.ui.layers.reaction_picker.as_ref()?;
        let PickerFor::Message(message) = &open.target else { return None };
        let local = &self.ui.reacts.local;
        let model = self.m.read();
        let conversation = model.open_id(open.pane)?;
        if !local.open() || self.ui.reacts.picker.conversation.as_deref() != Some(conversation) {
            return None;
        }
        local.for_message(open.pane, conversation, message)
    }

    fn can_upload_preview(&self) -> bool {
        self.svc.live() && self.svc.permits(teams_core::api::Change::Other) && !self.m.read().prefs.streamer_mode
    }
}

fn upload_action(preview: Option<&Preview>, t: &Look) -> El {
    let Some(preview) = preview else {
        return text("Only visible to you").color(t.tertiary).font(t.kit.ty.small);
    };
    let generation = preview.generation;
    Button::new("Upload to org…")
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .leading(preview.face("upload-local-art"))
        .help(format!("Review {} before uploading", preview.name))
        .on_press(move |s: &mut Teams| {
            let Some(p) = s.picker_preview().filter(|p| p.generation == generation && s.can_upload_preview()) else { return };
            let (name, bytes, pixels) = (p.name.clone(), p.bytes.clone(), p.cover.pixels.clone());
            s.close_layer(Layer::ReactionPicker);
            s.confirm_local_upload(&name, bytes, pixels);
        })
        .build(&t.kit)
        .key("upload-local-preview")
        .press_on_return()
}

pub(super) fn grid(s: &Teams, t: &Look) -> El {
    let local = &s.ui.reacts.local;
    let preview = s.picker_preview();
    let k = &t.kit;
    let choose = Button::new("Choose folder")
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .on_press(Teams::choose_emoji_folder)
        .build(k)
        .key("local-emoji-folder")
        .press_on_return();
    let refresh = IconButton::new(&crate::icons::ROTATE_CCW)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .help("Refresh local emoji")
        .disabled(local.folder.is_none() || local.reading.is_some())
        .on_press(Teams::refresh_local_emoji)
        .build(k)
        .key("local-emoji-refresh")
        .press_on_return();
    let mut cells = col().w_full().items_center().py(4.0).key("local-emoji-cells");
    let matches: Vec<_> = local.matches(&s.ui.reacts.picker.search.text).collect();
    let note = match &local.gallery {
        Gallery::Empty if local.reading.is_some() => None,
        Gallery::Empty => Some("Choose a folder of GIF, PNG or JPEG files."),
        Gallery::Note(note) | Gallery::Ready { note: Some(note), .. } => Some(*note),
        Gallery::Ready { .. } if matches.is_empty() => Some("No matching emoji."),
        Gallery::Ready { .. } => None,
    };
    if matches.is_empty() {
        cells = cells.h(GRID_HEIGHT).center();
        if local.reading.is_some() {
            cells = cells.child(crate::sidebar::loader(s, "local-emoji-loading", 16.0, t));
        }
    }
    if let Some(note) = note {
        cells = cells.child(text(note).key("local-emoji-note").font(k.ty.small).color(t.tertiary).wrap().max_w(270.0));
    }
    let generation = local.generation;
    for (index, group) in matches.chunks(COLUMNS).enumerate() {
        let mut line = row().key(format!("local-line-{index}")).w(SIDE * COLUMNS as f32);
        for &(i, entry) in group {
            let name = if t.streamer { format!("Local emoji {}", i + 1) } else { entry.name.clone() };
            let art = el().size(ART, ART).pixels_fit(&entry.grid.pixels, SurfaceFit::Fit);
            let button = IconButton::from_el(art)
                .side(SIDE)
                .variant(IconButtonVariant::Ghost)
                .pressed(preview.is_some_and(|p| p.name == entry.name && p.bytes == entry.bytes))
                .label(&name)
                .help(&name)
                .on_press(move |s: &mut Teams, tx: &mut Tx| s.try_local_emoji(generation, i, tx))
                .build(k);
            line = line.child(button.key(format!("local-emoji-{i}")).press_on_return());
        }
        cells = cells.child(line);
    }
    let grid = col().w_full().h(GRID_HEIGHT).scroll(ScrollSpec { stick_bottom: false }).key("local-emoji-scroll").child(cells);
    let footer = row().w_full().items_center().justify_between()
        .child(upload_action(preview.filter(|_| s.can_upload_preview()), t))
        .child(row().items_center().gap(4.0).child(refresh).child(choose));
    col().w_full().padding(8.0).gap(8.0).child(grid).child(footer)
}

pub(crate) fn chip(s: &Teams, pane: Pane, message: &str, t: &Look) -> Option<El> {
    let preview = s.ui.reacts.local.for_message(pane, s.m.read().open_id(pane)?, message)?;
    let generation = preview.generation;
    let k = &t.kit;
    let label = text("Local").font(META).color(t.accent_text);
    let change = Button::new("Change local emoji preview")
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Mini)
        .leading(preview.face("local-preview-art"))
        .label_with(move |_, _| label)
        .help("Change emoji")
        .on_press(move |s: &mut Teams, tx: &mut Tx| s.change_local_preview(generation, tx))
        .build(k)
        .key("change-local-preview")
        .h(HEIGHT).pl(6.0).pr(3.0).radius(RADIUS)
        .press_on_return();
    let clear = IconButton::new(&crate::icons::X)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Mini)
        .side(HEIGHT)
        .label("Remove local emoji preview")
        .help("Remove preview")
        .on_press(move |s: &mut Teams, tx: &mut Tx| s.remove_local_preview(generation, tx))
        .build(k)
        .key("clear-local-preview")
        .radius(RADIUS)
        .press_on_return()
        .on_key(move |s: &mut Teams, ev, tx| {
            if ev.key == rune::Key::Escape {
                s.remove_local_preview(generation, tx);
                return true;
            }
            false
        });
    Some(row().key("local-preview").role("group").label("Local emoji preview")
        .shrink_by(0.0).items_center().radius(RADIUS)
        .fill(t.accent.alpha(0.08)).border(1.0, t.accent_edge.alpha(0.42))
        .child(change).child(clear))
}

#[cfg(test)]
mod local_tests;
