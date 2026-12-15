//! A new custom emoji from the emoji picker's `+` cell, as the GPUI app
//! makes one (`pick_custom_emoji_picture`, `add_custom_emoji`,
//! `render_new_custom_emoji_dialog`): a picture is picked, its name asked
//! for in a dialog (the file's name made one), then both go to the
//! service (teams-core's `create_custom_emoji`: an object readable by the
//! whole tenant, its bytes, then its metadata), the tenant's custom emoji
//! are read again and the notice says "Added :name:". The dialog isn't a
//! layer in the GPUI app either: it is drawn over them all while open, and
//! closes by its own close, not the layers'.
//!
//! The emoji is the whole organization's, so only the live copy makes one:
//! an observer's `+` says why not and asks nothing (teams-core's gate
//! would refuse it too). Never exercised against the service from a test
//! copy (AGENTS.md: every test emoji is a real one for everybody).

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rune::{El, FileDialogOptions, FileDialogResult, SurfaceFit, TextEdit, Tx, col, el, row, text};
use anomaly_rune_ui::{Button, ButtonTone, ModalPanel, ModalWidth};
use icu_normalizer::{DecomposingNormalizer, properties::CanonicalCombiningClassMap};
use rune_kit::{Field, TextInput};
use teams_core::api::Change;
use teams_core::api::models::EmojiCatalog;

use crate::chrome;
use crate::look::Look;
use crate::media::Pic;
use crate::notice::Held;
use crate::state::Teams;

pub use teams_core::api::custom_emoji::{MAX_BYTES, name_problem};
use teams_core::api::custom_emoji::{MAX_NAME_LEN, SIZE_ERROR};

/// What the dialog is called by while its making is held or fails.
const WHAT: &str = "Making a custom emoji";

pub(super) const PREVIEW_SIDE: f32 = 64.0;

/// A custom emoji being made: its picture, and how its making stands. Its
/// name is `ReactUi::new_emoji_name`, the dialog's field.
pub struct NewEmoji {
    source: Source,
    /// The picture and the name are on their way to the service: the
    /// dialog waits, and stays.
    pub busy: bool,
    /// Why the last Add didn't go, or what the service said.
    pub error: Option<EmojiError>,
}

impl NewEmoji {
    pub(super) fn confirms(&self, original: &Arc<[u8]>) -> bool {
        matches!(&self.source, Source::Preview { bytes, .. } if Arc::ptr_eq(bytes, original))
    }
}

enum Source {
    File(PathBuf),
    // The precise bytes the user saw, even if the file is replaced.
    Preview { bytes: Arc<[u8]>, pixels: rune::Pixels },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EmojiError {
    Name(&'static str),
    Upload(String),
}

/// Keep one pending separator while typing. It becomes a hyphen only
/// between words, never beside an explicit hyphen or underscore.
fn editing_name(input: &str) -> String {
    let accents = CanonicalCombiningClassMap::new();
    let mut name = String::with_capacity(input.len());
    let mut pending = false;
    // Separate accents from their base letters so both forms of é become e.
    for c in DecomposingNormalizer::new_nfd().normalize_iter(input.chars()) {
        if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
            if pending && c.is_ascii_alphanumeric() {
                name.push('-');
            }
            name.push(c.to_ascii_lowercase());
            pending = false;
        } else if accents.get_u8(c) == 0 {
            pending = name.ends_with(|last: char| last.is_ascii_alphanumeric());
        }
    }
    if pending {
        name.push(' ');
    }
    name
}

fn normalize_name(input: &str) -> String {
    let mut name = editing_name(input);
    if name.ends_with(' ') {
        name.pop();
    }
    name
}

/// Suggest a valid shortcut from the stem without losing hyphens.
pub fn suggested_name(path: &Path) -> String {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let mut name = normalize_name(&stem);
    name.truncate(MAX_NAME_LEN);
    name
}

/// Check the bytes we will send, even if the file changed since selection.
pub fn picture_bytes(read: std::io::Result<Vec<u8>>) -> Result<Vec<u8>, String> {
    let bytes = read.map_err(|e| format!("The picture could not be read: {e}"))?;
    if !(1..=MAX_BYTES).contains(&bytes.len()) {
        return Err(SIZE_ERROR.into());
    }
    let invalid = "Choose a valid PNG, GIF or JPEG image.";
    let format = image::guess_format(&bytes).map_err(|_| invalid)?;
    if !matches!(format, image::ImageFormat::Png | image::ImageFormat::Gif | image::ImageFormat::Jpeg)
        || !image::ImageReader::with_format(std::io::Cursor::new(&bytes), format).into_dimensions().is_ok_and(|(w, h)| w > 0 && h > 0)
    {
        return Err(invalid.into());
    }
    Ok(bytes)
}

impl Teams {
    /// The picker's `+` cell (the picker closed already): the live copy
    /// asks for a picture; an observer, or an offline window, says the
    /// emoji wasn't made and why.
    pub fn new_custom_emoji(&mut self, tx: &mut Tx) {
        if !self.svc.permits(Change::Other) {
            self.hold(WHAT, self.held(Change::Other).unwrap_or(Held::Observer));
            return;
        }
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            return crate::web::Pick::Emoji.open(self);
        }
        let options = FileDialogOptions { title: "Choose".into(), ..Default::default() };
        tx.open_file(options, |s: &mut Teams, result, _| s.on_emoji_picture_picked(result));
    }

    /// The picture picked for a new custom emoji: the dialog opens over the
    /// window, its name made from the file's.
    pub fn on_emoji_picture_picked(&mut self, result: FileDialogResult) {
        match result {
            Ok(Some(path)) => {
                self.ui.reacts.new_emoji_name = TextEdit::new(suggested_name(&path));
                self.want_picture(&Pic::Local(path.to_string_lossy().into_owned()));
                self.ui.reacts.new_emoji = Some(NewEmoji { source: Source::File(path), busy: false, error: None });
            }
            Ok(None) => {}
            Err(e) => {
                log::warn!("custom emoji: the file picker didn't open: {e}");
                self.notify_private(format!("The file picker didn't open ({e}); no custom emoji was made."), "The file picker did not open. No custom emoji was made.");
            }
        }
    }

    pub(crate) fn confirm_local_upload(&mut self, filename: &str, bytes: Arc<[u8]>, pixels: rune::Pixels) {
        self.ui.reacts.new_emoji_name = TextEdit::new(suggested_name(Path::new(filename)));
        self.ui.reacts.new_emoji = Some(NewEmoji { source: Source::Preview { bytes, pixels }, busy: false, error: None });
    }

    /// The dialog's Add: the name checked, the picture read, both sent
    /// up; the dialog waits for the answer.
    pub fn add_custom_emoji(&mut self) {
        let name = self.ui.reacts.new_emoji_name.text.trim().to_owned();
        let Some(new) = self.ui.reacts.new_emoji.as_mut() else { return };
        if new.busy {
            return;
        }
        if let Some(why) = name_problem(&name) {
            new.error = Some(EmojiError::Name(why));
            return;
        }
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            return self.save_demo_emoji(name);
        }
        let read = match &new.source {
            Source::File(path) => std::fs::File::open(path).and_then(|file| {
                let mut bytes = Vec::new();
                file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes)?;
                Ok(bytes)
            }),
            Source::Preview { bytes, .. } => {
                if !self.svc.live() || self.m.read().prefs.streamer_mode {
                    new.error = Some(EmojiError::Upload("Upload requires the live app with streamer mode off.".into()));
                    return;
                }
                Ok(bytes.to_vec())
            }
        };
        let bytes = match picture_bytes(read) {
            Ok(bytes) => bytes,
            Err(why) => {
                new.error = Some(EmojiError::Upload(why));
                return;
            }
        };
        if !self.svc.permits(Change::Other) {
            self.hold(WHAT, self.held(Change::Other).unwrap_or(Held::Observer));
            return;
        }
        if let Some(new) = self.ui.reacts.new_emoji.as_mut() {
            new.busy = true;
            new.error = None;
        }
        self.svc.spawn(
            move |client| async move {
                let id = client.create_custom_emoji(&name, bytes).await?;
                anyhow::Ok((id, client.custom_emoji().await))
            },
            |s: &mut Teams, result, _| match result {
                Ok((id, Ok(catalog))) => s.on_custom_emoji_made(Ok((id, catalog))),
                Ok((_, Err(error))) => {
                    // It is already published. Never offer to upload it twice.
                    s.finish_emoji_upload();
                    s.on_custom_emoji(Err(error));
                    s.notify("Added the emoji. The picker could not refresh. Restart Teams to reload it.");
                    true
                }
                Err(error) => s.on_custom_emoji_made(Err(error)),
            },
        );
    }

    fn finish_emoji_upload(&mut self) {
        if self.ui.reacts.new_emoji.take().is_some_and(|new| matches!(new.source, Source::Preview { .. })) {
            self.ui.reacts.local.clear();
        }
        self.ui.reacts.new_emoji_name = TextEdit::new("");
    }

    /// The service's answer to Add: made, the dialog closes, the emoji
    /// (read again) are the picker's and the notice says so; else the
    /// dialog says why, and Add can go again.
    pub fn on_custom_emoji_made(&mut self, result: anyhow::Result<(String, EmojiCatalog)>) -> bool {
        match result {
            Ok((id, catalog)) => {
                self.finish_emoji_upload();
                self.on_custom_emoji(Ok(catalog));
                self.notify_private(format!("Added :{}:", id.split(';').next().unwrap_or(&id)), "Custom emoji added.");
            }
            Err(e) => {
                log::warn!("custom emoji not made: {e:#}");
                if let Some(new) = self.ui.reacts.new_emoji.as_mut() {
                    new.busy = false;
                    new.error = Some(EmojiError::Upload(format!("{e:#}")));
                }
            }
        }
        true
    }

    /// Cancel, a press off the dialog or Escape: it closes, unless its
    /// emoji is on its way.
    pub fn cancel_new_custom_emoji(&mut self) {
        if self.ui.reacts.new_emoji.as_ref().is_some_and(|n| !n.busy) {
            self.ui.reacts.new_emoji = None;
            self.ui.reacts.new_emoji_name = TextEdit::new("");
        }
    }
}

/// The dialog, while a custom emoji is being made (`ModalPanel`, as the
/// kit draws one): its picture beside its name, who gets it, what went
/// wrong, Cancel and Add. It closes by its own close: Escape, its Close
/// and a press off it cancel, which leaves it open while its emoji is on
/// its way.
pub fn view(s: &Teams) -> Option<El> {
    let new = s.ui.reacts.new_emoji.as_ref()?;
    let t = Look::current();
    let k = &t.kit;
    let preview = matches!(new.source, Source::Preview { .. });
    if preview && t.streamer {
        let close = Button::new("Close").on_press(Teams::cancel_new_custom_emoji).build(t.paint()).key("new-emoji-cancel");
        let panel = ModalPanel::new("new-emoji-dialog", "Custom emoji", ModalWidth::Narrow)
            .body(text("Upload details are hidden in streamer mode.").font(k.ty.small).color(t.secondary).wrap())
            .button(close);
        return Some(chrome::form_with(&t, "new-emoji", panel, Teams::cancel_new_custom_emoji));
    }
    let pixels = match &new.source {
        Source::File(path) => s.m.read().media.picture(&Pic::Local(path.to_string_lossy().into_owned())).map(|p| p.pixels().clone()),
        Source::Preview { pixels, .. } => Some(pixels.clone()),
    };
    let picture = match pixels {
        Some(p) => el().key("new-emoji-picture").role("image").size(PREVIEW_SIDE, PREVIEW_SIDE).radius(k.radius.lg).clip_rounded(k.radius.lg).pixels_fit(&p, SurfaceFit::Fit),
        None => el().key("new-emoji-picture").size(PREVIEW_SIDE, PREVIEW_SIDE).radius(k.radius.lg).fill(k.c.bg_deep),
    };
    let name_error = match &new.error {
        Some(EmojiError::Name(why)) => Some(*why),
        _ => name_problem(s.ui.reacts.new_emoji_name.text.trim()),
    };
    let field = TextInput::new(&s.ui.reacts.new_emoji_name)
        .label("Name").placeholder("name").width(None).invalid(name_error.is_some())
        .on_edit(|s: &mut Teams| &mut s.ui.reacts.new_emoji_name)
        .on_input_paste(|s: &mut Teams, content, _| {
            let name = &mut s.ui.reacts.new_emoji_name;
            if !content.has_plain() || name.range().1 != name.text.len() {
                return false;
            }
            name.paste(content.text());
            name.amend_text(normalize_name(&name.text));
            true
        })
        .on_change(|s: &mut Teams, _| {
            let name = &mut s.ui.reacts.new_emoji_name;
            name.amend_text(editing_name(&name.text));
            if let Some(new) = &mut s.ui.reacts.new_emoji
                && matches!(new.error, Some(EmojiError::Name(_))) {
                new.error = None;
            }
        })
        .on_blur(|s: &mut Teams, _| {
            let name = &mut s.ui.reacts.new_emoji_name;
            name.amend_text(name.text.trim().to_owned());
        })
        .build(k).key("new-emoji-name");
    let name = Field::new().label("Name").suffix("Type :name: in a message.")
        .control(field).error_opt(name_error).build(k).key("new-emoji-field").grow(1.0).min_w(0.0);
    let failure = match &new.error {
        Some(EmojiError::Upload(why)) => {
            let message = if t.streamer { "Could not add the emoji. Details hidden in streamer mode." } else { why };
            Some(crate::notice::dialog_error(message, "description", &t).build(k).key("new-emoji-error"))
        }
        _ => None,
    };
    let cancel = Button::new("Cancel").tone(ButtonTone::Ghost).on_press(Teams::cancel_new_custom_emoji).build(t.paint());
    let add = Button::new(if new.busy { "Adding…" } else if preview { "Upload to org" } else { "Add" })
        .tone(ButtonTone::Primary).disabled(new.busy || name_error.is_some())
        .on_press(|s: &mut Teams| s.add_custom_emoji()).build(t.paint());
    let warning = if preview {
        "Everyone in your organization will see this emoji. You may need an admin to delete it."
    } else if cfg!(target_arch = "wasm32") {
        "Available in this demo until you exit."
    } else {
        "Everyone in the organization gets it, in their picker and reactions."
    };
    let body = col().w_full()
        .gap(12.0)
        .child(row().gap(14.0).items_center().child(picture).child(name))
        .child(text(warning).font(k.ty.text_xsmall).color(t.tertiary).wrap().w_full())
        .children(failure);
    let panel = ModalPanel::new("new-emoji-dialog", if preview { "Upload to your organization?" } else { "New custom emoji" }, ModalWidth::Narrow)
        .body(body).button(cancel.key("new-emoji-cancel")).button(add.key("new-emoji-add"));
    Some(chrome::form_with(&t, "new-emoji", panel, Teams::cancel_new_custom_emoji))
}

#[cfg(test)]
#[path = "new_emoji_tests.rs"]
mod tests;
