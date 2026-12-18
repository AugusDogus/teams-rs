//! Messages set aside from any composer, shared across conversations.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use rune::{El, Key, KeyEvent, ScrollSpec, Tx, col, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, State};
use teams_core::util::Mention;
use teams_model::stash::{Stash, StashEntry, StashedFile, StashedMention};

use super::{Context, Staged, StagedName, Unsent};
use crate::chrome::keeps_focus;
use crate::icons;
use crate::look::Look;
use crate::services::Cache;
use crate::state::{Pane, Teams};

const FILE: &str = "stash.json";

pub(super) enum StashRequest {
    Manual,
    Recovery,
}

#[derive(Default)]
pub struct MessageStash {
    pub entries: Stash,
    // Observer and fixture windows keep their new attachments in memory.
    attachments: HashMap<String, Staged>,
}

impl MessageStash {
    pub fn load(cache: &Cache) -> Self {
        Self {
            entries: cache.load(FILE).unwrap_or_default(),
            ..Self::default()
        }
    }
}

impl Teams {
    pub fn stash_shortcut(&mut self, pane: Pane) {
        if !self.can_use_stash(pane) {
            return;
        }
        if self.composer(pane).has_content() {
            self.stash_message(pane);
            return;
        }
        let (len, only) = {
            let model = self.m.read();
            let entries = &model.compose.message_stash.entries;
            (entries.len(), entries.entries().first().map(|entry| entry.id.clone()))
        };
        match (len, only) {
            (1, Some(id)) => self.restore_stashed(pane, &id),
            _ => self.toggle_stash(pane),
        }
    }

    fn can_use_stash(&self, pane: Pane) -> bool {
        let composer = self.composer(pane);
        self.open_id(pane).is_some() && !self.notification_only(pane) && composer.sending.is_none() && !matches!(composer.context, Context::Edit(_))
    }

    fn toggle_stash(&mut self, pane: Pane) {
        let was_open = self.composer(pane).stash_selection.is_some();
        close(self);
        self.composer_mut(pane).stash_selection = (!was_open).then_some(0);
        self.focus_composer(pane);
    }

    pub(super) fn stash_key(&mut self, pane: Pane, ev: &KeyEvent, tx: &mut Tx) -> bool {
        let Some(index) = self.composer(pane).stash_selection else { return false };
        let mods = ev.mods;
        let plain = !mods.cmd && !mods.ctrl && !mods.shift && !mods.alt && !mods.logo;
        if plain && ev.key == Key::Escape {
            close(self);
            return true;
        }
        let id_at = |s: &Teams, i: usize| s.m.read().compose.message_stash.entries.entries().get(i).map(|entry| entry.id.clone());
        let len = self.m.read().compose.message_stash.entries.len();
        match ev.key {
            Key::Up | Key::Down if plain => {
                if len > 0 {
                    let next = if ev.key == Key::Up { (index + len - 1) % len } else { (index + 1) % len };
                    self.composer_mut(pane).stash_selection = Some(next);
                    if let Some(id) = id_at(self, next) { tx.scroll_into_view(format!("restore-{id}")); }
                }
            }
            Key::Enter if plain => {
                if let Some(id) = id_at(self, index) { self.restore_stashed(pane, &id); }
            }
            Key::Backspace if (mods.cmd || mods.ctrl) && !mods.alt && !mods.shift => {
                if let Some(id) = id_at(self, index) { self.delete_stashed(pane, &id); }
            }
            _ => return false,
        }
        true
    }

    /// Whether an older entry made way for this one.
    pub(super) fn stash_unsent(&mut self, unsent: &Unsent, request: StashRequest) -> io::Result<bool> {
        let id = uuid::Uuid::new_v4().to_string();
        let entry = StashEntry {
            id: id.clone(),
            created_ms: chrono::Utc::now().timestamp_millis(),
            text: unsent.text.clone(),
            mentions: unsent
                .mentions
                .iter()
                .map(|m| StashedMention {
                    name: m.name.clone(),
                    mri: m.mri.clone(),
                    kind: m.kind.clone(),
                })
                .collect(),
            pictures: unsent.staged.images.iter().map(|image| metadata(&image.name)).collect(),
            files: unsent.staged.files.iter().map(|file| metadata(&file.name)).collect(),
        };
        let mut next = self.m.read().compose.message_stash.entries.clone();
        let evicted = match request {
            StashRequest::Manual if next.len() <= Stash::MAX_ENTRIES => next.push(entry),
            StashRequest::Recovery => {
                if !next.try_recover(entry) {
                    return Err(io::Error::other("stash full"));
                }
                None
            }
            StashRequest::Manual => return Err(io::Error::other("restore or remove a recovered message first")),
        };
        let root = self.stash_root();
        if let Some(root) = &root {
            let written = write_files(root, &id, &unsent.staged).and_then(|()| self.save_stash(&next));
            if let Err(error) = written {
                remove_files(root, &id);
                return Err(error);
            }
        }
        {
            let mut model = self.m.write();
            let stash = &mut model.compose.message_stash;
            stash.entries = next;
            if root.is_none() {
                stash.attachments.insert(id, unsent.staged.clone());
            }
            if let Some(entry) = &evicted {
                stash.attachments.remove(&entry.id);
            }
        }
        if let (Some(entry), Some(root)) = (&evicted, &root) {
            remove_files(root, &entry.id);
        }
        Ok(evicted.is_some())
    }

    fn stash_message(&mut self, pane: Pane) {
        let evicted = match self.stash_unsent(&self.composer(pane).unsent(), StashRequest::Manual) {
            Ok(evicted) => evicted,
            Err(error) => {
                self.show_toast(
                    pane,
                    format!("Could not stash the message ({error}). Its text and attachments are still in the composer."),
                    Some("Could not stash the message. Its text and attachments are still in the composer."),
                );
                return;
            }
        };
        if evicted {
            self.show_toast(
                pane,
                format!(
                    "The oldest message was removed. The stash holds up to {} messages.",
                    Stash::MAX_ENTRIES
                ),
                None,
            );
        }
        let composer = self.composer_mut(pane);
        composer.set_text("");
        composer.mentions.clear();
        composer.staged = Staged::default();
        composer.picker = None;
        close(self);
        self.composer_changed(pane);
        self.show_staged(pane);
        self.persist_drafts();
    }

    fn restore_stashed(&mut self, pane: Pane, id: &str) {
        if !self.can_use_stash(pane) {
            self.show_toast(pane, "Finish the edit or send before restoring a message from the stash.".into(), None);
            return;
        }
        let mut next = self.m.read().compose.message_stash.entries.clone();
        let Some(entry) = next.take(id) else { return };
        let mut words = entry.text.clone();
        let mut missing = Vec::new();
        let memory = self.m.read().compose.message_stash.attachments.get(id).cloned();
        let staged = memory.unwrap_or_else(|| self.read_stashed_files(&entry, &mut words, &mut missing));
        if !self.commit_stash(pane, id, next) {
            return;
        }
        let composer = self.composer_mut(pane);
        let words = Stash::restored_text(&composer.edit.text, &words, composer.staged.images.len());
        composer.set_text(&words);
        for mut image in staged.images {
            composer.staged_seq += 1;
            image.id = format!("staged-{}-{}", pane.ix(), composer.staged_seq);
            composer.staged.images.push(image);
        }
        composer.staged.files.extend(staged.files);
        for mention in entry.mentions {
            if !composer
                .mentions
                .iter()
                .any(|have| have.mri == mention.mri && have.name == mention.name)
            {
                composer.mentions.push(Mention {
                    name: mention.name,
                    mri: mention.mri,
                    kind: mention.kind,
                });
            }
        }
        close(self);
        self.focus_composer(pane);
        self.composer_changed(pane);
        self.show_staged(pane);
        self.persist_drafts();
        if !missing.is_empty() {
            self.show_toast(
                pane,
                format!(
                    "Restored the message without {}. Attach those files again before sending.",
                    missing.join(", ")
                ),
                Some("Restored the message without some files. Attach them again before sending."),
            );
        }
    }

    fn delete_stashed(&mut self, pane: Pane, id: &str) {
        let mut next = self.m.read().compose.message_stash.entries.clone();
        let count = next.take(id).map(|_| next.len());
        if let Some(count) = count && self.commit_stash(pane, id, next) {
            let composer = self.composer_mut(pane);
            composer.stash_selection = composer.stash_selection.map(|i| i.min(count.saturating_sub(1)));
        }
    }

    fn commit_stash(&mut self, pane: Pane, id: &str, next: Stash) -> bool {
        if let Err(error) = self.save_stash(&next) {
            self.show_toast(
                pane,
                format!("Could not update the stash ({error}). The saved message is still there."),
                Some("Could not update the stash. The saved message is still there."),
            );
            return false;
        }
        let mut model = self.m.write();
        model.compose.message_stash.entries = next;
        model.compose.message_stash.attachments.remove(id);
        drop(model);
        if let Some(root) = self.stash_root() {
            remove_files(&root, id);
        }
        true
    }

    fn save_stash(&mut self, entries: &Stash) -> io::Result<()> {
        if self.svc.live() {
            self.svc
                .cache
                .save(FILE, entries)
                .map_err(|error| io::Error::other(error.to_string()))?;
        }
        Ok(())
    }

    fn stash_root(&self) -> Option<PathBuf> {
        match &self.svc.cache {
            Cache::Disk(path) if self.svc.live() => Some(path.join("stash")),
            _ => None,
        }
    }

    fn read_stashed_files(&self, entry: &StashEntry, words: &mut String, missing: &mut Vec<String>) -> Staged {
        let root = match &self.svc.cache {
            Cache::Disk(path) => Some(path.read_path("stash")),
            Cache::Fixtures(_) => None,
        };
        let mut staged = Staged::default();
        for (index, file) in entry.pictures.iter().chain(&entry.files).enumerate() {
            let picture = index < entry.pictures.len();
            let bytes = root
                .as_ref()
                .and_then(|root| file_path(root, &entry.id, index, &file.name))
                .and_then(|path| std::fs::read(path).ok());
            if let Some(bytes) = bytes {
                staged.push_named(bytes, file.name.clone(), file.anonymise, picture, None);
            } else {
                if picture {
                    *words = teams_core::util::renumber_image_tokens(words, staged.images.len() + 1);
                }
                missing.push(file.name.clone());
            }
        }
        staged
    }
}

fn metadata(name: &StagedName) -> StashedFile {
    StashedFile {
        name: name.own.clone(),
        anonymise: name.anonymise,
    }
}

fn entry_dir(root: &Path, id: &str) -> Option<PathBuf> {
    (!id.is_empty() && id.bytes().all(|byte| byte.is_ascii_hexdigit() || byte == b'-')).then(|| root.join(id))
}

fn file_path(root: &Path, id: &str, index: usize, name: &str) -> Option<PathBuf> {
    let name = Path::new(name).file_name().and_then(|name| name.to_str()).unwrap_or("file");
    Some(entry_dir(root, id)?.join(index.to_string()).join(name))
}

fn write_files(root: &Path, id: &str, staged: &Staged) -> io::Result<()> {
    let pictures = staged.images.iter().map(|image| (&image.name, &image.bytes));
    let files = staged.files.iter().map(|file| (&file.name, &file.bytes));
    for (index, (name, bytes)) in pictures.chain(files).enumerate() {
        let path = file_path(root, id, index, &name.own).ok_or_else(|| io::Error::other("invalid stash id"))?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        teams_core::store::write_private_atomic(&path, bytes)?;
    }
    Ok(())
}

fn remove_files(root: &Path, id: &str) {
    if let Some(dir) = entry_dir(root, id)
        && let Err(error) = std::fs::remove_dir_all(dir)
        && error.kind() != io::ErrorKind::NotFound
    {
        log::warn!("could not remove attachments for stashed message {id}: {error}");
    }
}

fn close(s: &mut Teams) {
    for pane in Pane::ALL {
        s.composer_mut(pane).stash_selection = None;
    }
}

pub fn dock(s: &Teams, pane: Pane, t: &Look) -> (Option<El>, Option<El>) {
    let model = s.m.read();
    let stash = &model.compose.message_stash.entries;
    let anchor = format!("{}-stash-tab", pane.key());
    if let Some(selected) = s.composer(pane).stash_selection {
        let now = chrono::Utc::now().timestamp_millis();
        let head = Button::new("Close stash")
            .variant(ButtonVariant::GhostMuted)
            .control_size(ControlSize::Small)
            .icon(&icons::BOOKMARK)
            .label_with(|font, ink| text("Stash").font(font).color(ink).grow(1.0))
            .trailing(row().gap(6.0).items_center()
                .child(text(stash.len().to_string()).font(t.kit.ty.text_xsmall).color(t.tertiary))
                .child(icon(&icons::component::CHEVRON_DOWN, 14.0).color(t.tertiary)))
            .on_press(close)
            .build(&t.kit).key("stash-head").w_full();
        let rows = col().key("stash-rows").max_h(208.0).gap(1.0).scroll(ScrollSpec { stick_bottom: false })
            .children(stash.entries().iter().enumerate().map(|(ix, entry)| menu_row(entry, pane, t, now, ix, selected == ix)))
            .children(stash.is_empty().then(|| {
                // How to stash one, as the GPUI app's empty list says.
                let how = match s.shortcut_label(teams_model::keymap::Command::ComposerStash) {
                    Some(key) => format!("Nothing stashed yet. Press {key} with a message in the box to stash it."),
                    None => "Nothing stashed yet.".to_owned(),
                };
                text(how).font(t.kit.ty.text_xsmall).color(t.secondary).px(26.0).py(4.0).wrap()
            }));
        let list = super::view::attached_banner(t, col().key("stash-menu").w_full().px(4.0).pt(5.0).pb(6.0).gap(2.0))
            .role("list").label("Stashed messages").child(keeps_focus(head)).child(rows)
            .on_any_press(|s: &mut Teams, _, p, _| {
                if p.x < 0.0 || p.y < 0.0 || p.x > p.w || p.y > p.h { close(s); }
            });
        return (Some(list), None);
    }
    if stash.is_empty() {
        return (None, None);
    }
    let help = s.shortcut_label(teams_model::keymap::Command::ComposerStash)
        .map_or_else(|| "Stashed messages".to_owned(), |key| format!("Stashed messages ({key})"));
    let count = stash.len();
    let button = Button::new("Stash")
        .variant(ButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .icon(&icons::BOOKMARK)
        .trailing(text(count.to_string()).font(t.kit.ty.text_xsmall).color(t.tertiary))
        .help(help)
        .on_press(move |s: &mut Teams| s.toggle_stash(pane))
        .build(&t.kit).key(anchor).h(26.0).label(format!("Stashed messages: {count}. Open stash."));
    (None, Some(keeps_focus(super::view::attached_banner(t, button))))
}

fn menu_row(entry: &StashEntry, pane: Pane, t: &Look, now: i64, ix: usize, selected: bool) -> El {
    let id = entry.id.clone();
    // Nothing of its words while the screen is being shown to others
    // (the GPUI app's `render_stash_row`); one with no words already says
    // only what it holds.
    let snippet = if t.streamer && !entry.text.trim().is_empty() { "Stashed message".to_owned() } else { Stash::snippet(entry) };
    let held = entry.pictures.len() + entry.files.len();
    let show_held = held > 0 && !snippet.starts_with('(');
    let minutes = now.saturating_sub(entry.created_ms).max(0) / 60_000;
    let age = match minutes {
        0 => "now".to_owned(),
        1..=59 => format!("{minutes}m"),
        60..=1439 => format!("{}h", minutes / 60),
        _ => format!("{}d", minutes / 1440),
    };
    let details = row().gap(6.0).items_center()
        .children(show_held.then(|| row().gap(3.0).items_center()
            .child(icon(&icons::PAPERCLIP, 12.0).color(t.tertiary))
            .child(text(held.to_string()).font(t.kit.ty.text_xsmall).color(t.tertiary))))
        .child(text(age).font(t.kit.ty.text_xsmall).color(t.tertiary));
    let restore = Button::new(format!("Restore stashed message: {snippet}"))
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .icon(&icons::FILE)
        .label_with(move |font, ink| text(snippet).font(font).color(ink).truncate().grow(1.0).min_w(0.0))
        .trailing(details)
        .state(if selected { State::Hover } else { State::Rest })
        .on_press(move |s: &mut Teams| s.restore_stashed(pane, &id))
        .build(&t.kit).key(format!("restore-{}", entry.id)).grow(1.0).shrink().min_w(0.0);
    let id = entry.id.clone();
    let delete = IconButton::new(&icons::X)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label("Delete stashed message")
        .help("Delete stashed message")
        .on_press(move |s: &mut Teams| s.delete_stashed(pane, &id))
        .build(&t.kit).size(20.0, 20.0);
    row().items_center()
        .on_pointer_move_local(move |s: &mut Teams, p, _| {
            if 0.0 <= p.x && p.x <= p.w && 0.0 <= p.y && p.y <= p.h && s.composer(pane).stash_selection.is_some() {
                s.composer_mut(pane).stash_selection = Some(ix);
            }
        })
        .child(keeps_focus(restore))
        .child(keeps_focus(delete))
}
