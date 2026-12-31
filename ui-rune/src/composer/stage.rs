//! What goes with the next message besides its text, as the GPUI app's
//! composer stages it: pictures and files pasted, attached through the
//! multi-file picker or, where
//! the clipboard holds a file list, pasted as files, or dropped on the
//! window (a pane takes what is dropped on it, the window the rest for
//! the main pane, as the GPUI app's `drop_pane`). A picture puts its
//! `[image N]` token in the text at the caret, where it goes in the
//! message; each staged thing goes out under a made-up name while its
//! mask is lit (the GPUI app's `anonymise_file_names` for new ones).
//! Their thumbnails come through the image loader.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use rune::{ClipboardContent, Tx};
use teams_core::util::{anonymised_file_name, image_token, renumber_image_tokens};
use teams_model::composer::{html_has_markup, link_over_selection};

use super::Context;
use crate::media::{Pic, Region};
use crate::state::{Pane, Teams};

/// Past this, a file is refused here (Graph takes larger ones through an
/// upload session, but staging them would tie the app up).
const MAX_FILE: u64 = 250 * 1024 * 1024;

/// The pictures and files staged for the next message.
#[derive(Clone, Debug, Default)]
pub struct Staged {
    pub images: Vec<StagedImage>,
    pub files: Vec<StagedFile>,
}

impl Staged {
    pub(super) fn push_named(&mut self, bytes: Vec<u8>, name: String, anonymise: bool, picture: bool, draft: Option<&str>) {
        let name = StagedName::new(name, anonymise);
        let draft = draft.map(str::to_owned);
        if picture {
            let dims = dimensions(&bytes);
            self.images.push(StagedImage { id: String::new(), bytes: bytes.into(), dims, name, draft });
        } else {
            self.files.push(StagedFile { bytes: bytes.into(), name, draft });
        }
    }

    /// Ownership follows the item through renames, removals and chat switches.
    /// Remove pictures from the end so each token still has its original number.
    pub(super) fn remove_draft(&mut self, id: &str, text: &mut String) {
        self.files.retain(|file| file.draft.as_deref() != Some(id));
        for ix in (0..self.images.len()).rev() {
            if self.images[ix].draft.as_deref() == Some(id) {
                self.images.remove(ix);
                *text = renumber_image_tokens(text, ix + 1);
            }
        }
    }

    pub(super) fn has_draft(&self, id: &str) -> bool {
        self.files.iter().any(|file| file.draft.as_deref() == Some(id))
            || self.images.iter().any(|image| image.draft.as_deref() == Some(id))
    }

    pub fn is_empty(&self) -> bool {
        self.images.is_empty() && self.files.is_empty()
    }
}

/// `text` without the tokens of pictures past the first `have`.
pub(super) fn without_orphan_tokens(text: &str, have: usize) -> String {
    let mut text = text.to_owned();
    while let Some(orphan) = teams_core::util::image_tokens(&text).into_iter().map(|(_, n)| n).filter(|n| *n > have).max() {
        text = renumber_image_tokens(&text, orphan);
    }
    text
}

/// A picture staged to send.
#[derive(Clone, Debug)]
pub struct StagedImage {
    pub(crate) draft: Option<String>,
    /// Its thumbnail's key in the image loader.
    pub id: String,
    pub bytes: Arc<[u8]>,
    pub dims: Option<(f32, f32)>,
    pub name: StagedName,
}

/// Any other file staged to send: it goes to OneDrive, then into the
/// message as a file card.
#[derive(Clone, Debug)]
pub struct StagedFile {
    pub(crate) draft: Option<String>,
    pub bytes: Arc<[u8]>,
    pub name: StagedName,
}

/// A staged thing's name: its own, the made-up one it goes out under when
/// anonymised (settled when staged, so the strip's label holds still), and
/// which it goes out under.
#[derive(Clone, Debug)]
pub struct StagedName {
    pub own: String,
    pub anon: String,
    pub anonymise: bool,
}

impl StagedName {
    fn new(own: String, anonymise: bool) -> StagedName {
        let anon = anonymised_file_name(&own);
        StagedName { own, anon, anonymise }
    }

    /// The name it is uploaded under.
    pub fn upload(&self) -> &str {
        if self.anonymise { &self.anon } else { &self.own }
    }
}

/// A picture's size in pixels, from its header.
fn dimensions(bytes: &[u8]) -> Option<(f32, f32)> {
    image::ImageReader::new(std::io::Cursor::new(bytes)).with_guessed_format().ok()?.into_dimensions().ok().map(|(w, h)| (w as f32, h as f32))
}

fn is_picture(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp"))
}

impl Teams {
    /// Stage `bytes` as a picture named `name` on `pane`'s composer.
    fn stage_image(&mut self, pane: Pane, bytes: Vec<u8>, name: String) {
        let dims = dimensions(&bytes);
        let anonymise = self.m.read().prefs.anonymise_file_names;
        let c = self.composer_mut(pane);
        c.staged_seq += 1;
        let id = format!("staged-{}-{}", pane.ix(), c.staged_seq);
        c.staged.images.push(StagedImage { id, bytes: bytes.into(), dims, name: StagedName::new(name, anonymise), draft: None });
    }

    /// Stage the files at `paths`: pictures (by their extension) and other
    /// files each to their strip. Those that can't be read, or are over
    /// 250 MB, are named in a passing toast (the GPUI app's status).
    pub fn stage_files(&mut self, pane: Pane, paths: &[PathBuf]) {
        let mut skipped: Vec<String> = Vec::new();
        self.stage_selected(pane, paths.iter().filter_map(|path| {
            let name = path.file_name().and_then(|n| n.to_str()).map(str::to_owned).unwrap_or_else(|| "file".into());
            let too_big = std::fs::metadata(path).map(|m| m.len() > MAX_FILE).unwrap_or(false);
            let Some(bytes) = (!too_big).then(|| std::fs::read(path).ok()).flatten() else {
                skipped.push(name);
                return None;
            };
            Some((name, bytes))
        }));
        if !skipped.is_empty() {
            self.show_toast(pane, format!("Couldn't stage {}: unreadable, or over 250 MB (the limit here for now). Nothing else changed.", skipped.join(", ")),
                Some("Could not stage some files. Check that they are readable and under 250 MB."));
        }
    }

    pub(crate) fn stage_selected(&mut self, pane: Pane, files: impl Iterator<Item = (String, Vec<u8>)>) {
        let first = self.composer(pane).staged.images.len();
        for (name, bytes) in files {
            if is_picture(Path::new(&name)) {
                self.stage_image(pane, bytes, name);
            } else {
                let anonymise = self.m.read().prefs.anonymise_file_names;
                self.composer_mut(pane).staged.files.push(StagedFile { bytes: bytes.into(), name: StagedName::new(name, anonymise), draft: None });
            }
        }
        self.insert_image_tokens(pane, first);
        self.show_staged(pane);
    }

    /// A file drag came over (`over`), or left, one of the window's drop
    /// targets staging on `pane`: the pane's drop zone shows while the
    /// drag is over any (the GPUI app's `light_drop_zone`).
    pub fn light_drop_zone(&mut self, pane: Pane, over: bool) {
        let c = self.composer_mut(pane);
        c.drop_over = if over { c.drop_over.saturating_add(1) } else { c.drop_over.saturating_sub(1) };
    }

    /// Files dropped on the window, for `pane`: staged on its composer
    /// like pasted ones, the pictures' tokens at the caret (the GPUI app's
    /// `drop_files`); with no chat open there, nothing.
    pub fn drop_files(&mut self, pane: Pane, files: &[PathBuf]) {
        log::info!("{} files dropped on the {pane:?} pane", files.len());
        self.composer_mut(pane).drop_over = 0;
        if self.open_id(pane).is_some() {
            self.stage_files(pane, files);
        }
    }

    /// Put the tokens of the pictures staged from `first` on into the text
    /// at the caret, one line each (an edit's kept pictures holding the
    /// first numbers).
    fn insert_image_tokens(&mut self, pane: Pane, first: usize) {
        let c = self.composer_mut(pane);
        let count = c.staged.images.len();
        if first >= count {
            return;
        }
        let kept = c.kept_images();
        let tokens: Vec<String> = (first + 1..=count).map(|n| image_token(kept + n)).collect();
        c.edit.insert(&tokens.join("\n"));
        self.composer_changed(pane);
    }

    /// Take staged picture `ix` off the strip, and its token out of the
    /// text (the later pictures' tokens counting one lower).
    pub fn remove_staged_image(&mut self, pane: Pane, ix: usize) {
        let c = self.composer_mut(pane);
        if ix >= c.staged.images.len() {
            return;
        }
        c.staged.images.remove(ix);
        let removed = c.kept_images() + ix + 1;
        let text = c.edit.text.clone();
        let renumbered = renumber_image_tokens(&text, removed);
        if renumbered != text {
            // The caret stays where the token was (a space beside it may
            // have gone with it).
            let at = text.bytes().zip(renumbered.bytes()).take_while(|(a, b)| a == b).count().min(renumbered.len());
            c.set_text(&renumbered);
            c.edit.set_caret(at);
        }
        self.composer_changed(pane);
        self.show_staged(pane);
    }

    /// Take picture `n` (from 1) of the message being edited out of it:
    /// its tag, and its token out of the text, the later pictures' tokens
    /// counting one lower (the GPUI app's `remove_composer_picture`).
    pub fn remove_kept_image(&mut self, pane: Pane, n: usize) {
        let c = self.composer_mut(pane);
        let Context::Edit(editing) = &mut c.context else { return };
        if n == 0 || n > editing.images.len() {
            return;
        }
        editing.images.remove(n - 1);
        if n <= editing.shown.len() {
            editing.shown.remove(n - 1);
        }
        let text = c.edit.text.clone();
        let renumbered = renumber_image_tokens(&text, n);
        if renumbered != text {
            let at = text.bytes().zip(renumbered.bytes()).take_while(|(a, b)| a == b).count().min(renumbered.len());
            c.set_text(&renumbered);
            c.edit.set_caret(at);
        }
        self.composer_changed(pane);
        self.restyle_composer(pane);
        self.show_staged(pane);
    }

    /// Take staged file `ix` off the strip.
    pub fn remove_staged_file(&mut self, pane: Pane, ix: usize) {
        let staged = &mut self.composer_mut(pane).staged;
        if ix < staged.files.len() {
            staged.files.remove(ix);
            self.composer_changed(pane);
        }
    }

    /// Flip whether staged picture or file `ix` goes out under its made-up
    /// name.
    pub fn toggle_anonymise(&mut self, pane: Pane, file: bool, ix: usize) {
        let staged = &mut self.composer_mut(pane).staged;
        let name = if file { staged.files.get_mut(ix).map(|f| &mut f.name) } else { staged.images.get_mut(ix).map(|i| &mut i.name) };
        if let Some(name) = name {
            name.anonymise = !name.anonymise;
        }
    }

    /// The staged pictures' thumbnails, handed to the image loader (as it
    /// would a fetched picture's bytes) and kept while staged.
    pub(crate) fn show_staged(&mut self, pane: Pane) {
        let images: Vec<(Pic, Vec<u8>)> = self.composer(pane).staged.images.iter().map(|i| (Pic::Message(i.id.clone()), i.bytes.to_vec())).collect();
        let mut pics: Vec<Pic> = images.iter().map(|(p, _)| p.clone()).collect();
        for (pic, bytes) in images {
            if self.m.read().media.picture(&pic).is_none() {
                self.on_picture(&pic, Ok(Some(bytes)));
            }
        }
        // The pictures of a message being edited, shown beside them: asked
        // for where its row had scrolled out and they were let go.
        let kept: Vec<Pic> = match &self.composer(pane).context {
            Context::Edit(editing) => editing.shown.iter().flatten().cloned().collect(),
            _ => Vec::new(),
        };
        for pic in &kept {
            self.want_picture(pic);
        }
        pics.extend(kept);
        self.m.write().media.show(Region::Staged(pane), pics);
    }

    /// A paste into `pane`'s box, before its editor (the GPUI app's
    /// `paste_into_composer`): a URL over selected text makes it a link,
    /// copied HTML with markup comes in as markdown, a picture is staged
    /// at the caret, and files are staged; plain text is the editor's.
    /// A clipboard with text and a picture (cells copied from a sheet)
    /// pastes as gpui reads it, which rune's read (both at once) doesn't
    /// say: its text on Wayland, its picture on X11
    /// ([`crate::clipboard_image::Order`]). Whether it was taken.
    pub fn paste_into_composer(&mut self, pane: Pane, content: &ClipboardContent) -> bool {
        self.paste_into_composer_as(pane, content, crate::clipboard_image::Order::of_session())
    }

    /// [`Teams::paste_into_composer`], the clipboard read in `order`.
    pub fn paste_into_composer_as(&mut self, pane: Pane, content: &ClipboardContent, order: crate::clipboard_image::Order) -> bool {
        if pane == Pane::Forward && (!content.files().is_empty() || content.image().is_some() && content.text().is_empty()) {
            return true;
        }
        if self.open_id(pane).is_none() && pane != Pane::Forward {
            return false;
        }
        let copied = self.ui.transcript.copied.borrow().clone();
        let c = self.composer_mut(pane);
        // (A forward's note takes words alone.)
        let text_first = (pane == Pane::Forward || order == crate::clipboard_image::Order::TextFirst) && !content.text().is_empty();
        if content.files().is_empty() && (content.image().is_none() || text_first) {
            let selected = c.edit.selected().to_owned();
            if let Some(link) = link_over_selection(&selected, content.text()) {
                c.edit.insert(&link);
                self.composer_changed(pane);
                return true;
            }
            if let Some(markdown) = content.html().filter(|h| html_has_markup(h)).map(teams_core::util::paste_html_to_markdown).filter(|md| !md.trim().is_empty()) {
                c.edit.insert(&markdown);
                self.note_named_mentions(pane, &markdown);
                self.composer_changed(pane);
                return true;
            }
            if !content.text().is_empty() {
                let pasted = content.text();
                if let Some(copied) = copied_to_quote(&copied, pasted) {
                    let at = c.edit.range().0;
                    // The words as any paste, then made the quote: two
                    // steps, so one undo leaves them as they were pasted.
                    c.edit.insert(&copied);
                    let before = if c.edit.text[..at].is_empty() || c.edit.text[..at].ends_with('\n') { "" } else { "\n" };
                    let after = if c.edit.text[at + copied.len()..].starts_with('\n') { "" } else { "\n" };
                    let quote = format!("{before}{}{after}", teams_core::util::as_quote(&copied));
                    c.edit.undo_group(|edit| {
                        edit.set_selection(at, at + copied.len());
                        edit.insert(&quote);
                    });
                    self.note_named_mentions(pane, pasted);
                    self.composer_changed(pane);
                    return true;
                }
                c.edit.insert(pasted);
                self.note_named_mentions(pane, pasted);
                self.composer_changed(pane);
                return true;
            }
            return false;
        }
        if let Some(image) = content.image() {
            self.stage_pasted_picture(pane, image.png().to_vec(), "image.png".into());
        }
        if !content.files().is_empty() {
            self.stage_files(pane, content.files());
        }
        true
    }

    /// Ctrl+Shift+V: the clipboard's words as words, at the caret. Nothing
    /// is made of them: no quote (of words copied from a message here, of
    /// a page's `<blockquote>`, or of lines that came with their `> `,
    /// which lose it), no formatting written out from the clipboard's
    /// HTML, no link laid over a selection. Ctrl+V does those. Augie,
    /// 2026-12-11, of a message he was told to copy that went in as a
    /// quote: "I should be able to paste ... with Ctrl-Shift-V to get the
    /// raw text pasted." Whether anything went in.
    pub fn paste_plain(&mut self, pane: Pane, content: &ClipboardContent) -> bool {
        if self.open_id(pane).is_none() && pane != Pane::Forward {
            return false;
        }
        // (A clipboard with a page's markup and no words of its own.)
        let words = match content.text() {
            "" => content.html().map(teams_core::util::html_to_text).unwrap_or_default(),
            text => teams_core::util::unquoted(text),
        };
        if words.is_empty() {
            return false;
        }
        self.composer_mut(pane).edit.insert(&words);
        self.note_named_mentions(pane, &words);
        self.composer_changed(pane);
        true
    }

    /// A pasted picture's `bytes` staged as `name`, its token at the caret
    /// (the GPUI app's `paste_into_composer`, which names it
    /// `image.<its format's extension>`).
    pub(crate) fn stage_pasted_picture(&mut self, pane: Pane, bytes: Vec<u8>, name: String) {
        let first = self.composer(pane).staged.images.len();
        self.stage_image(pane, bytes, name);
        self.insert_image_tokens(pane, first);
        self.show_staged(pane);
    }

    /// The attach button: the file picker, several files at once (the GPUI
    /// app's `pick_files_to_send`), its pick staged like a paste.
    pub fn attach(&mut self, pane: Pane, tx: &mut Tx) {
        let Some(chat) = self.open_id(pane) else { return };
        #[cfg(target_arch = "wasm32")]
        {
            let _ = tx;
            crate::web::Pick::Attach(pane, chat).open(self);
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let options = rune::FileDialogOptions { title: "Open File".into(), ..Default::default() }.confirm_label("Attach");
            tx.open_files(options, move |s: &mut Teams, picked, _| match picked {
                Ok(Some(paths)) if s.open_id(pane).as_ref() == Some(&chat) => s.stage_files(pane, &paths),
                Ok(_) => {}
                Err(e) => {
                    log::warn!("attach: the file picker didn't open: {e}");
                    s.show_toast(pane, format!("The file picker didn't open ({e}); nothing was staged. A file can be pasted instead."),
                        Some("The file picker did not open. You can paste a file instead."));
                }
            });
        }
    }
}

/// `pasted`, when it is the words last copied out of a message here
/// (`copied`) and reads as a quote of them (`reads_as_quote`): those words,
/// their line ends plain, to go in as a quote.
fn copied_to_quote(copied: &Option<String>, pasted: &str) -> Option<String> {
    let plain = |text: &str| text.replace("\r\n", "\n").trim_matches('\n').to_owned();
    let pasted = plain(pasted);
    let same = copied.as_deref().is_some_and(|copied| plain(copied) == pasted);
    (same && teams_core::util::reads_as_quote(&pasted)).then_some(pasted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_goes_out_as_itself_or_made_up_keeping_its_extension() {
        let named = StagedName::new("holiday.png".into(), false);
        assert_eq!(named.upload(), "holiday.png");
        let anon = StagedName::new("holiday.png".into(), true);
        assert!(anon.upload().ends_with(".png") && anon.upload() != "holiday.png");
    }

    #[test]
    fn pictures_are_known_by_their_extension() {
        assert!(is_picture(Path::new("/tmp/a.JPG")));
        assert!(!is_picture(Path::new("/tmp/a.pdf")));
    }
}
