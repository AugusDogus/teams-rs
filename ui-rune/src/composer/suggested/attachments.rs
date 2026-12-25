//! Draft-owned attachments in the active composer and in parked chats.

use teams_core::util::image_token;
use teams_model::suggested::DraftFile;

use super::Files;
use crate::{Pane, Teams};

pub(super) fn with_picture_tokens(text: &str, count: usize) -> String {
    let mut words = text.trim().to_owned();
    for n in 1..=count {
        if !words.is_empty() {
            words.push('\n');
        }
        words.push_str(&teams_core::util::image_token(n));
    }
    words
}

impl Teams {
    /// Both insertion and later downloads tag the exact items we add.
    /// A restored draft already has tokens, so its text is left alone.
    pub(super) fn stage_suggestion_files(&mut self, pane: Pane, id: &str, files: Files, mut text: Option<String>) -> Vec<DraftFile> {
        let composer = self.composer_mut(pane);
        let mut given = Vec::with_capacity(files.len());
        for (file, bytes) in files {
            let picture = file.is_picture();
            composer.staged.push_named(bytes, file.name.clone(), false, picture, Some(id));
            given.push(file);
            if picture {
                composer.staged_seq += 1;
                if let Some(image) = composer.staged.images.last_mut() {
                    image.id = format!("staged-{}-{}", pane.ix(), composer.staged_seq);
                }
                if let Some(text) = &mut text {
                    text.push('\n');
                    text.push_str(&image_token(composer.staged.images.len()));
                }
            }
        }
        if let Some(text) = text {
            composer.replace_text(&text);
        }
        given
    }

    /// A chat switch parks the strip in the model, separate from its text.
    /// Never identify a user's files by name, position or displayed mask.
    pub(super) fn unstage_suggestion(&mut self, conversation: &str, id: &str) {
        let mut model = self.m.write();
        let inbox = &mut model.compose.suggested;
        inbox.staged_files.remove(conversation);
        inbox.files_refused.remove(conversation);
        let open = Pane::ALL.map(|pane| (pane, model.open_id(pane) == Some(conversation)));
        let compose = &mut model.compose;
        // In no box, or set aside in one for an edit: its words are the
        // saved ones. (They may name pictures with none staged, after a
        // restart and before the files are fetched again.)
        let boxed = open.iter().any(|(pane, open)| *open && !self.ui.composer[pane.ix()].editing());
        if !boxed {
            let mut boxes = open.iter().filter_map(|(pane, open)| open.then_some(pane.ix()));
            let aside = boxes.find(|ix| self.ui.composer[*ix].set_aside.is_some()).and_then(|ix| self.ui.composer[ix].set_aside.as_mut());
            let mut text = compose.drafts.get(conversation).unwrap_or_default().to_owned();
            let left = aside.or_else(|| compose.stashed.get_mut(conversation)).map_or(0, |stash| {
                stash.staged.remove_draft(id, &mut text);
                stash.staged.images.len()
            });
            compose.drafts.note(conversation, &super::super::stage::without_orphan_tokens(&text, left));
        }
        drop(model);
        for pane in open.into_iter().filter_map(|(pane, open)| open.then_some(pane)) {
            let composer = self.composer_mut(pane);
            if composer.fetching_suggestion.as_deref() == Some(id) {
                composer.fetching_suggestion = None;
            }
            if composer.editing() {
                // (Its files stay on the strip through an edit.)
                composer.staged.files.retain(|file| file.draft.as_deref() != Some(id));
                continue;
            }
            let pictures = composer.staged.images.len();
            let mut text = composer.edit.text.clone();
            composer.staged.remove_draft(id, &mut text);
            text = super::super::stage::without_orphan_tokens(&text, composer.staged.images.len());
            if text != composer.edit.text {
                composer.replace_text(&text);
                self.m.write().compose.drafts.note(conversation, &text);
                self.restyle_composer(pane);
            }
            if self.composer(pane).staged.images.len() != pictures {
                self.show_staged(pane);
            }
        }
    }
}
