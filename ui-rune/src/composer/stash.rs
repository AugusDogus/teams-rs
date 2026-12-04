//! Messages set aside from any composer, shared across conversations.

use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};

use rune::{El, Key, KeyEvent, ScrollSpec, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Placement};
use teams_core::util::Mention;
use teams_model::stash::{Stash, StashEntry, StashedFile, StashedMention};

use super::{Context, Staged, StagedName};
use crate::look::Look;
use crate::menus::{self, Place};
use crate::services::Cache;
use crate::state::{Pane, Teams};

const FILE: &str = "stash.json";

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
            (0, _) => {}
            _ => self.toggle_stash(pane),
        }
    }

    fn can_use_stash(&self, pane: Pane) -> bool {
        let composer = self.composer(pane);
        self.open_id(pane).is_some() && composer.sending.is_none() && !matches!(composer.context, Context::Edit(_))
    }

    fn toggle_stash(&mut self, pane: Pane) {
        let was_open = self.composer(pane).stash_open;
        close(self);
        self.composer_mut(pane).stash_open = !was_open;
    }

    fn stash_message(&mut self, pane: Pane) {
        let composer = self.composer(pane);
        let id = uuid::Uuid::new_v4().to_string();
        let entry = StashEntry {
            id: id.clone(),
            created_ms: chrono::Utc::now().timestamp_millis(),
            text: composer.edit.text.clone(),
            mentions: composer
                .mentions
                .iter()
                .map(|m| StashedMention {
                    name: m.name.clone(),
                    mri: m.mri.clone(),
                    kind: m.kind.clone(),
                })
                .collect(),
            pictures: composer.staged.images.iter().map(|image| metadata(&image.name)).collect(),
            files: composer.staged.files.iter().map(|file| metadata(&file.name)).collect(),
        };
        let staged = composer.staged.clone();
        let mut next = self.m.read().compose.message_stash.entries.clone();
        let evicted = next.push(entry);
        let root = self.stash_root();
        if let Some(root) = &root {
            let written = write_files(root, &id, &staged).and_then(|()| self.save_stash(&next));
            if let Err(error) = written {
                remove_files(root, &id);
                self.show_toast(
                    pane,
                    format!("Could not stash the message ({error}). Its text and attachments are still in the composer."),
                );
                return;
            }
        }
        {
            let mut model = self.m.write();
            let stash = &mut model.compose.message_stash;
            stash.entries = next;
            if root.is_none() {
                stash.attachments.insert(id, staged);
            }
            if let Some(entry) = &evicted {
                stash.attachments.remove(&entry.id);
            }
        }
        if let Some(entry) = evicted {
            if let Some(root) = &root {
                remove_files(root, &entry.id);
            }
            self.show_toast(
                pane,
                format!(
                    "The oldest message was removed. The stash holds up to {} messages.",
                    Stash::MAX_ENTRIES
                ),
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
            self.show_toast(pane, "Finish the edit or send before restoring a message from the stash.".into());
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
            );
        }
    }

    fn delete_stashed(&mut self, pane: Pane, id: &str) {
        let mut next = self.m.read().compose.message_stash.entries.clone();
        if next.take(id).is_some() && self.commit_stash(pane, id, next) && self.m.read().compose.message_stash.entries.is_empty() {
            close(self);
        }
    }

    fn commit_stash(&mut self, pane: Pane, id: &str, next: Stash) -> bool {
        if let Err(error) = self.save_stash(&next) {
            self.show_toast(
                pane,
                format!("Could not update the stash ({error}). The saved message is still there."),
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
            Cache::Disk(path) => Some(path.join("stash")),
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
                staged.push_named(bytes, file.name.clone(), file.anonymise, picture);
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
        teams_core::store::write_atomic(&path, bytes)?;
    }
    Ok(())
}

fn remove_files(root: &Path, id: &str) {
    if let Some(dir) = entry_dir(root, id) {
        if let Err(error) = std::fs::remove_dir_all(dir) {
            if error.kind() != io::ErrorKind::NotFound {
                log::warn!("could not remove attachments for stashed message {id}: {error}");
            }
        }
    }
}

fn close(s: &mut Teams) {
    for pane in Pane::ALL {
        s.composer_mut(pane).stash_open = false;
    }
}

pub fn tab(s: &Teams, pane: Pane, t: &Look, floating: &mut Vec<El>) -> Option<El> {
    let model = s.m.read();
    let stash = &model.compose.message_stash.entries;
    if stash.is_empty() {
        return None;
    }
    let anchor = format!("{}-stash-tab", pane.key());
    if s.composer(pane).stash_open {
        let list = crate::chrome::menu(t)
            .w(360.0)
            .max_h(360.0)
            .scroll(ScrollSpec { stick_bottom: false })
            .child(text("Stashed messages").font(t.kit.ty.ui_medium).color(t.text).px(12.0).py(8.0))
            .children(stash.entries().iter().map(|entry| menu_row(entry, pane, t)));
        floating.push(menus::popover(
            "stash-menu",
            Place::By {
                key: anchor.clone(),
                placement: Placement::TopEnd,
                gap: 4.0,
            },
            list,
            None,
            close,
        ));
    }
    let help = s.shortcut_label(teams_model::keymap::Command::ComposerStash)
        .map_or_else(|| "Stashed messages".to_owned(), |key| format!("Stashed messages ({key})"));
    let button = Button::new(format!("Stash · {}", stash.len()))
        .variant(ButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .help(help)
        .on_press(move |s: &mut Teams| s.toggle_stash(pane))
        .build(&t.kit);
    Some(crate::chrome::keeps_focus(button.key(anchor).fill(t.kit.c.layer_01)))
}

fn menu_row(entry: &StashEntry, pane: Pane, t: &Look) -> El {
    let id = entry.id.clone();
    let snippet = Stash::snippet(entry);
    let restore = crate::chrome::menu_row(t, format!("restore-{id}"))
        .grow(1.0)
        .min_w(0.0)
        .label(snippet.clone())
        .child(text(snippet).font(t.kit.ty.ui).color(t.text).truncate())
        .on_press(move |s: &mut Teams| s.restore_stashed(pane, &id));
    let id = entry.id.clone();
    let keyboard_id = id.clone();
    let delete = IconButton::new(&crate::icons::X)
        .variant(IconButtonVariant::GhostMuted)
        .control_size(ControlSize::Small)
        .label("Delete stashed message")
        .help("Delete stashed message")
        .on_press(move |s: &mut Teams| s.delete_stashed(pane, &id))
        .build(&t.kit);
    row()
        .items_center()
        .on_key(move |s: &mut Teams, key: &KeyEvent, _| {
            if matches!(key.key, Key::Backspace) && (key.mods.cmd || key.mods.ctrl) {
                s.delete_stashed(pane, &keyboard_id);
                return true;
            }
            false
        })
        .child(restore)
        .child(crate::chrome::keeps_focus(delete))
}
