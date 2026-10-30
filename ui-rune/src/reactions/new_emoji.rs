//! A new custom emoji from the emoji picker's `+` cell, as the GPUI app
//! makes one (`pick_custom_emoji_picture`, `add_custom_emoji`,
//! `render_new_custom_emoji_dialog`): a picture is picked, its name asked
//! for in a dialog (the file's name made one), then both go to the
//! service (teams-core's `create_custom_emoji`: an object readable by the
//! whole tenant, its bytes, then its metadata), the tenant's custom emoji
//! are read again and the notice says "Added :name:". The dialog isn't a
//! layer in the GPUI app either: it is drawn over them all while open.
//!
//! The emoji is the whole organization's, so only the live copy makes one:
//! an observer's `+` says why not and asks nothing (teams-core's gate
//! would refuse it too). Never exercised against the service from a test
//! copy (AGENTS.md: every test emoji is a real one for everybody).

use std::path::{Path, PathBuf};

use rune::{Color, Cursor, El, FileDialogOptions, FileDialogResult, SurfaceFit, TextEdit, TextStyle, Tx, col, el, row, text, text_input};
use teams_core::api::Change;
use teams_core::api::models::EmojiCatalog;

use crate::look::{self, Look};
use crate::media::Pic;
use crate::notice::Held;
use crate::state::Teams;

/// The largest picture Teams takes for a custom emoji (the GPUI app's 2 MB).
pub const MAX_BYTES: usize = 2 << 20;

/// What the dialog is called by while its making is held or fails.
const WHAT: &str = "Making a custom emoji";

const TITLE: TextStyle = TextStyle::new(15.0, 600.0).lh(20.0);
const SMALL: TextStyle = TextStyle::new(12.0, 400.0).lh(16.0);
const FIELD: TextStyle = TextStyle::new(13.0, 400.0).lh(18.0);
const BUTTON: TextStyle = TextStyle::new(12.5, 400.0).lh(17.0);
const BUTTON_STRONG: TextStyle = TextStyle::new(12.5, 600.0).lh(17.0);

/// A custom emoji being made: its picture, and how its making stands. Its
/// name is `ReactUi::new_emoji_name`, the dialog's field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewEmoji {
    pub path: PathBuf,
    /// The picture and the name are on their way to the service: the
    /// dialog waits, and stays.
    pub busy: bool,
    /// Why the last Add didn't go, or what the service said.
    pub error: Option<String>,
}

/// The name a picture's file suggests: its name without the extension,
/// in lower case, anything but letters and digits made an underscore.
pub fn suggested_name(path: &Path) -> String {
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    stem.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' }).collect()
}

/// Why `name` (trimmed) can't name a custom emoji, if it can't.
pub fn name_problem(name: &str) -> Option<&'static str> {
    (name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')).then_some("The name is letters, digits and underscores, nothing else.")
}

/// The picture's bytes, when Teams takes a picture that large; else why
/// not, as the dialog says it.
pub fn picture_bytes(read: std::io::Result<Vec<u8>>) -> Result<Vec<u8>, String> {
    match read {
        Ok(b) if b.len() <= MAX_BYTES => Ok(b),
        Ok(_) => Err("The picture is over 2 MB; Teams wants a smaller one.".to_owned()),
        Err(e) => Err(format!("The picture could not be read: {e}")),
    }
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
                self.ui.reacts.new_emoji = Some(NewEmoji { path, busy: false, error: None });
            }
            Ok(None) => {}
            Err(e) => {
                log::warn!("custom emoji: the file picker didn't open: {e}");
                self.notify(format!("The file picker didn't open ({e}); no custom emoji was made."));
            }
        }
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
            new.error = Some(why.to_owned());
            return;
        }
        let bytes = match picture_bytes(std::fs::read(&new.path)) {
            Ok(bytes) => bytes,
            Err(why) => {
                new.error = Some(why);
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
                let catalog = client.custom_emoji().await?;
                anyhow::Ok((id, catalog))
            },
            |s: &mut Teams, result, _| s.on_custom_emoji_made(result),
        );
    }

    /// The service's answer to Add: made, the dialog closes, the emoji
    /// (read again) are the picker's and the notice says so; else the
    /// dialog says why, and Add can go again.
    pub fn on_custom_emoji_made(&mut self, result: anyhow::Result<(String, EmojiCatalog)>) -> bool {
        match result {
            Ok((id, catalog)) => {
                self.ui.reacts.new_emoji = None;
                self.on_custom_emoji(Ok(catalog));
                self.notify(format!("Added :{}:", id.split(';').next().unwrap_or(&id)));
            }
            Err(e) => {
                log::warn!("custom emoji not made: {e:#}");
                if let Some(new) = self.ui.reacts.new_emoji.as_mut() {
                    new.busy = false;
                    new.error = Some(format!("{e:#}"));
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
            self.ui.reacts.new_emoji_name.focused = false;
        }
    }
}

/// The dialog, while a custom emoji is being made: its picture beside its
/// name, who gets it, what went wrong, Cancel and Add, on the glass over
/// a dimmed window.
pub fn view(s: &Teams) -> Option<El> {
    let new = s.ui.reacts.new_emoji.as_ref()?;
    let t = Look::current();
    let picture = match s.m.read().media.picture(&Pic::Local(new.path.to_string_lossy().into_owned())) {
        Some(p) => el().key("new-emoji-picture").role("image").size(64.0, 64.0).radius(8.0).clip_rounded(8.0).pixels_fit(p.pixels(), SurfaceFit::Fit),
        None => el().key("new-emoji-picture").size(64.0, 64.0).radius(8.0).fill(t.inset),
    };
    let field = text_input(&s.ui.reacts.new_emoji_name, FIELD)
        .key("new-emoji-name")
        .single_line()
        .w_full()
        .color(t.text)
        .placeholder("name", t.tertiary)
        .caret(t.text, t.selection)
        .on_edit(|s: &mut Teams| &mut s.ui.reacts.new_emoji_name);
    let name = col()
        .grow(1.0)
        .min_w(0.0)
        .gap(4.0)
        .child(text("Name, typed as :name: in a message").font(SMALL).color(t.secondary))
        .child(col().px(8.0).py(4.0).radius(6.0).border(1.0, t.border_strong).child(field));
    let cancel = row()
        .key("new-emoji-cancel")
        .h(30.0)
        .px(12.0)
        .radius(7.0)
        .items_center()
        .border(1.0, t.border_strong)
        .hover(t.overlay)
        .cursor(Cursor::Pointer)
        .child(text("Cancel").font(BUTTON).color(t.text))
        .on_press(|s: &mut Teams| s.cancel_new_custom_emoji());
    let add = row()
        .key("new-emoji-add")
        .h(30.0)
        .px(12.0)
        .radius(7.0)
        .items_center()
        .fill(t.accent)
        .opacity(if new.busy { 0.6 } else { 1.0 })
        .cursor(Cursor::Pointer)
        .child(text(if new.busy { "Adding…" } else { "Add" }).font(BUTTON_STRONG).color(Color::WHITE))
        .on_press(|s: &mut Teams| s.add_custom_emoji());
    let card = crate::menu::glass(&t, col().key("new-emoji").w(360.0).radius(12.0).padding(18.0).gap(12.0))
        .child(text("New custom emoji").font(TITLE).color(t.text))
        .child(row().gap(14.0).items_center().child(picture).child(name))
        .child(text("Everyone in the organization gets it, in their picker and reactions.").font(SMALL).color(t.tertiary).wrap().w_full())
        .children(new.error.as_ref().map(|e| text(e).key("new-emoji-error").font(look::LABEL).color(t.danger).wrap().w_full()))
        .child(row().w_full().justify_end().gap(8.0).child(cancel).child(add))
        // A press inside is the card's, not the backdrop's.
        .on_press(|_: &mut Teams| {});
    Some(
        col()
            .key("new-emoji-backdrop")
            .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
            .center()
            .fill(Color::BLACK.alpha(0.45))
            .modal(false, Teams::cancel_new_custom_emoji)
            .on_press(|s: &mut Teams| s.cancel_new_custom_emoji())
            .child(card),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_files_name_makes_the_emojis() {
        assert_eq!(suggested_name(Path::new("/tmp/Party Parrot-2.png")), "party_parrot_2");
        assert_eq!(suggested_name(Path::new("cat.gif")), "cat");
    }

    #[test]
    fn a_name_is_letters_digits_and_underscores() {
        assert!(name_problem("party_parrot_2").is_none());
        for bad in ["", "party parrot", "parrot!", "pärrot"] {
            assert!(name_problem(bad).is_some(), "{bad:?}");
        }
    }

    #[test]
    fn a_picture_over_two_megabytes_is_refused() {
        assert_eq!(picture_bytes(Ok(vec![0; MAX_BYTES])).map(|b| b.len()), Ok(MAX_BYTES));
        assert!(picture_bytes(Ok(vec![0; MAX_BYTES + 1])).is_err_and(|e| e.contains("over 2 MB")));
        assert!(picture_bytes(Err(std::io::Error::other("gone"))).is_err_and(|e| e.contains("could not be read: gone")));
    }
}
