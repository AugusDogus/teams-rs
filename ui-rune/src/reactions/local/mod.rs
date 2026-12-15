//! A window can try one local reaction at a time. Only the window owns
//! its pixels and original bytes. A preview never has a Teams emoji key.

mod files;

use std::path::PathBuf;
use std::sync::Arc;

use rune::{El, FileDialogOptions, Pixels, ScrollSpec, SurfaceFit, TextEdit, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant};

use crate::layers::{Layer, PickerFor};
use crate::look::{Look, META};
use crate::media::anim::Play;
use crate::state::{Pane, Teams};

use self::files::{Candidate, Collection};

const SIDE: f32 = 38.0;
const COLUMNS: usize = 8;
const _: () = assert!(SIDE * COLUMNS as f32 <= super::picker::PANEL_W - 16.0);

#[derive(Default)]
pub(crate) struct Local {
    folder: Option<PathBuf>,
    gallery: Gallery,
    generation: u64,
    preview: Option<Preview>,
}

#[derive(Default)]
enum Gallery {
    #[default]
    Closed,
    Reading,
    Note(&'static str),
    Ready {
        entries: Vec<Entry>,
        skipped: bool,
    },
}

struct Entry {
    file: Candidate,
    pixels: Pixels,
}

struct Preview {
    generation: u64,
    pane: Pane,
    conversation: String,
    message: String,
    name: String,
    bytes: Arc<[u8]>,
    pixels: Pixels,
    play: Option<Play>,
}

impl Local {
    pub(super) fn clear(&mut self) {
        self.preview = None;
    }

    pub(super) fn open(&self) -> bool {
        !matches!(self.gallery, Gallery::Closed)
    }

    pub(super) fn close(&mut self) {
        self.generation += 1;
        self.gallery = Gallery::Closed;
    }

    fn matches(&self, query: &str) -> impl Iterator<Item = (usize, &Entry)> {
        let entries = match &self.gallery {
            Gallery::Ready { entries, .. } => entries.as_slice(),
            _ => &[],
        };
        let query = query.trim().to_lowercase();
        entries.iter().enumerate().filter(move |(_, entry)| entry.file.name.to_lowercase().contains(&query))
    }

    fn loaded(&mut self, generation: u64, result: Result<Collection, &'static str>) -> bool {
        if self.generation != generation || !self.open() {
            return false;
        }
        self.gallery = match result {
            Err(note) => Gallery::Note(note),
            Ok(files) if files.entries.is_empty() && !files.skipped => Gallery::Note("No GIF or PNG files in this folder."),
            Ok(files) => {
                let entries = files
                    .entries
                    .into_iter()
                    .map(|file| {
                        let pixels = Pixels::new();
                        let decoded = &file.decoded;
                        pixels.set(decoded.width, decoded.height, decoded.frames[0].0.clone());
                        Entry { file, pixels }
                    })
                    .collect();
                Gallery::Ready { entries, skipped: files.skipped }
            }
        };
        true
    }

    pub(crate) fn version(&self, pane: Pane, conversation: &str, message: &str) -> Option<u64> {
        self.preview.as_ref().filter(|p| p.pane == pane && p.conversation == conversation && p.message == message).map(|p| p.generation)
    }
}

impl Teams {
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
        let folder = self.ui.reacts.local.folder.clone();
        #[cfg(not(target_arch = "wasm32"))]
        let folder = folder.or_else(|| {
            if !self.svc.live() || !matches!(self.svc.cache, crate::Cache::Disk(_)) {
                return None;
            }
            crate::downloads::downloads_dir().ok().map(|dir| dir.join("teams-emoji-candidates"))
        });
        if let Some(folder) = folder {
            self.load_local_emoji(folder);
        } else {
            self.ui.reacts.local.gallery = Gallery::Note("Choose a folder of GIF or PNG files.");
        }
    }

    fn load_local_emoji(&mut self, folder: PathBuf) {
        let local = &mut self.ui.reacts.local;
        local.folder = Some(folder.clone());
        local.generation += 1;
        let generation = local.generation;
        local.gallery = Gallery::Reading;
        #[cfg(not(target_arch = "wasm32"))]
        if let crate::Backend::Online(online) = &self.svc.backend {
            let app = online.app.clone();
            online.rt.spawn_blocking(move || {
                let result = files::read(&folder);
                app.update_if(move |s, _| s.ui.reacts.local.loaded(generation, result));
            });
            return;
        }
        // Deterministic offline scenes only read an explicitly chosen directory.
        local.loaded(generation, files::read(&folder));
    }

    fn choose_emoji_folder(&mut self, tx: &mut Tx) {
        let options = FileDialogOptions { title: "Choose local emoji folder".into(), ..Default::default() };
        let generation = self.ui.reacts.local.generation;
        tx.open_folder(options, move |s: &mut Teams, answer, tx| {
            if s.ui.reacts.local.generation != generation || !s.ui.reacts.local.open() {
                return;
            }
            match answer {
                Ok(Some(folder)) => {
                    s.ui.reacts.picker.search = TextEdit::new("");
                    s.load_local_emoji(folder);
                }
                Ok(None) => {}
                Err(_) => s.ui.reacts.local.gallery = Gallery::Note("Could not open the folder picker. Try again."),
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
        let Gallery::Ready { entries, .. } = &mut local.gallery else { return };
        if generation != local.generation || index >= entries.len() {
            return;
        }
        let Entry { file, pixels } = entries.swap_remove(index);
        let play = (file.decoded.frames.len() > 1).then(|| Play::new(file.decoded, &pixels));
        local.preview =
            Some(Preview { generation, pane, conversation, message: message.clone(), name: file.name, bytes: file.bytes, pixels, play });
        self.close_layer(Layer::ReactionPicker);
        tx.instant();
        tx.focus("clear-local-preview", tx.focus_visible());
    }

    pub(crate) fn play_local_emoji(&mut self, now: f64, playing: bool) -> Option<f64> {
        let preview = self.ui.reacts.local.preview.as_mut()?;
        let play = preview.play.as_mut()?;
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
        if !visible {
            play.pause();
            return None;
        }
        Some(play.advance(now, &preview.pixels))
    }

    fn remove_local_preview(&mut self, generation: u64, tx: &mut Tx) {
        if self.ui.reacts.local.preview.as_ref().is_some_and(|p| p.generation == generation) {
            self.ui.reacts.local.clear();
            tx.instant();
        }
    }

    fn can_upload_preview(&self) -> bool {
        self.svc.live() && self.svc.permits(teams_core::api::Change::Other) && !self.m.read().prefs.streamer_mode
    }
}

pub(super) fn grid(s: &Teams, t: &Look) -> El {
    let local = &s.ui.reacts.local;
    let k = &t.kit;
    let choose = Button::new("Choose folder")
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .on_press(Teams::choose_emoji_folder)
        .build(k)
        .key("local-emoji-folder")
        .press_on_return();
    let mut cells = col().w_full().items_center().key("local-emoji-cells");
    let matches: Vec<_> = local.matches(&s.ui.reacts.picker.search.text).collect();
    let generation = local.generation;
    for (index, group) in matches.chunks(COLUMNS).enumerate() {
        let mut line = row().key(format!("local-line-{index}")).w(SIDE * COLUMNS as f32);
        for &(i, entry) in group {
            let name = if t.streamer { format!("Local emoji {}", i + 1) } else { entry.file.name.clone() };
            let art = el().size(26.0, 26.0).pixels_fit(&entry.pixels, SurfaceFit::Fit);
            let button = IconButton::from_el(art)
                .side(SIDE)
                .variant(IconButtonVariant::Ghost)
                .label(&name)
                .help(&name)
                .on_press(move |s: &mut Teams, tx: &mut Tx| s.try_local_emoji(generation, i, tx))
                .build(k);
            line = line.child(button.key(format!("local-emoji-{i}")).press_on_return());
        }
        cells = cells.child(line);
    }
    let note = match &local.gallery {
        Gallery::Reading => Some("Loading local emoji…"),
        Gallery::Note(note) => Some(*note),
        Gallery::Ready { skipped: true, .. } => Some("Some files were invalid or too large, or the folder exceeded the preview limit."),
        Gallery::Ready { .. } if matches.is_empty() => Some("No matching emoji."),
        _ => None,
    };
    if let Some(note) = note {
        cells = cells.child(text(note).key("local-emoji-note").font(k.ty.small).color(t.tertiary).wrap().max_w(270.0).mt(12.0));
    }
    let grid = col().w_full().max_h(246.0).scroll(ScrollSpec { stick_bottom: false }).key("local-emoji-scroll").child(cells);
    let footer =
        row().w_full().items_center().justify_between().child(text("Only visible to you").color(t.tertiary).font(k.ty.small)).child(choose);
    col().w_full().padding(8.0).gap(8.0).child(grid).child(footer)
}

pub(crate) fn chip(s: &Teams, pane: Pane, message: &str, t: &Look) -> Option<El> {
    let local = &s.ui.reacts.local;
    let preview = local.preview.as_ref()?;
    let generation = local.version(pane, s.m.read().open_id(pane)?, message)?;
    let k = &t.kit;
    let art = el().key("local-preview-art").size(super::chips::FACE, super::chips::FACE).pixels_fit(&preview.pixels, SurfaceFit::Fit);
    let count = text("1").font(META).color(t.text);
    let clear = Button::new("Remove local emoji preview")
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Mini)
        .leading(art)
        .label_with(move |_, _| count)
        .help("Remove local preview")
        .on_press(move |s: &mut Teams, tx: &mut Tx| s.remove_local_preview(generation, tx))
        .build(k)
        .key("clear-local-preview")
        .press_on_return()
        .on_key(move |s: &mut Teams, ev, tx| {
            if ev.key == rune::Key::Escape {
                s.remove_local_preview(generation, tx);
                return true;
            }
            false
        });
    let clear = super::chips::style(clear, true, t);
    // Leave room for the pill's keyboard focus ring without moving the
    // upload icon outside a narrow thread.
    let marker = text("Local preview").font(META).color(t.secondary).ml(7.0);
    let mut group = row().key("local-preview").items_center().child(clear).child(marker);
    if s.can_upload_preview() {
        let upload = IconButton::new(&crate::icons::UPLOAD)
            .variant(IconButtonVariant::GhostMuted)
            .side(20.0)
            .help("Upload to org…")
            .on_press(move |s: &mut Teams| {
                if s.can_upload_preview()
                    && let Some(p) = &s.ui.reacts.local.preview
                    && p.generation == generation
                {
                    let (name, bytes, pixels) = (p.name.clone(), p.bytes.clone(), p.pixels.clone());
                    s.confirm_local_upload(&name, bytes, pixels);
                }
            })
            .build(k)
            .key("upload-local-preview")
            .press_on_return();
        group = group.child(upload);
    }
    Some(group)
}

#[cfg(test)]
mod local_tests;
