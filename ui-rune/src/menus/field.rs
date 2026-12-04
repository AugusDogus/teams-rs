//! A text field's menu at the pointer, as gpui-component's input has it
//! (`input.rs`'s context menu): Cut, Copy, Paste, a separator, Select All,
//! for the composer's box, the search palette's field and the sidebar's
//! filter. rune's own popup menu is macOS-only, so it is rune_kit's Menu
//! (`menus::kit_menu`), as gpui-component draws its own off macOS. It
//! isn't one of the GPUI app's layers: it floats over everything and has
//! the keyboard while open, as gpui-component's. The keyboard opens on
//! Paste (on Cut while text is selected), Up and Down walk it and Enter
//! or Space chooses the lit row; until an arrow key or Tab has been
//! pressed since the pointer's last press, that row isn't lit yet, and
//! Down first lights it. Escape or a press off it closes it, the focus
//! going back to its field. A row gives its field the keyboard and sends
//! it the key that row stands for (`Tx::send_key`, as an app-drawn Edit
//! menu does), so the field cuts, copies, pastes and selects all as its
//! own keys do: the composer's paste with its pictures, files and links.
//! rune's fields take Ctrl+X, Ctrl+C and Ctrl+A themselves; a sent Ctrl+V
//! they leave to the field's key hook, which asks rune to paste
//! ([`sent_paste`]). Paste is dimmed while the clipboard holds nothing,
//! as gpui-component's (`cx.read_from_clipboard().is_some()`): rune reads
//! the clipboard off the event thread (`Tx::read_clipboard`), so the menu
//! asks as it opens and dims Paste once the answer says it is empty.

use rune::{El, Key, KeyEvent, Mods, TextEdit, Tx};
use rune_kit::MenuItem;

use crate::menus::Place;
use crate::state::{Pane, Teams};

/// A field the menu is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Field {
    /// The pane's composer box.
    Composer(Pane),
    /// The search palette's field.
    Palette,
    /// The sidebar's filter.
    Filter,
    /// The meeting notes' editor beside a call (`call::notes`).
    CallNotes,
}

/// The menu while open: whose, where the press was (window points), and
/// what the clipboard was found to hold.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FieldMenu {
    pub field: Field,
    pub at: (f32, f32),
    pub clipboard: Clipboard,
}

/// What the clipboard holds, as far as the menu knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Clipboard {
    /// Asked as the menu opened, not answered yet: Paste stays lit, as it
    /// is for a clipboard with something on it (the common case), so it
    /// doesn't flicker.
    Asked,
    /// Something to paste: text, a picture or files.
    Holds,
    /// Nothing: Paste is dimmed.
    Empty,
}

impl Teams {
    /// The menu for `field`, at the secondary press at `at`, with the
    /// clipboard read for whether Paste has anything to paste.
    pub fn open_field_menu(&mut self, field: Field, at: (f32, f32), tx: &mut Tx) {
        self.ui.menus.spelling = None;
        self.ui.menus.field_menu = Some(FieldMenu { field, at, clipboard: Clipboard::Asked });
        tx.read_clipboard(move |s: &mut Teams, content: &rune::ClipboardContent, _: &mut Tx| s.clipboard_read_for_menu(field, at, !content.is_empty()));
    }

    pub fn open_composer_field_menu(&mut self, pane: Pane, at: (f32, f32), tx: &mut Tx) {
        self.open_field_menu(Field::Composer(pane), at, tx);
        if !self.m.read().prefs.spellcheck.unwrap_or(true) {
            return;
        }
        let field = format!("{}-composer-art/composer-input", pane.key());
        tx.text_offset_at(field, at.0, at.1, move |s: &mut Teams, offset, _| {
            if s.ui.menus.field_menu.is_some_and(|menu| menu.field == Field::Composer(pane) && menu.at == at) {
                s.ui.menus.spelling = offset.and_then(|offset| crate::composer::spelling::word_at(s.composer(pane), offset));
            }
        });
    }

    /// The clipboard's answer for the menu opened for `field` at `at`; a
    /// menu closed or opened again since keeps what it has.
    fn clipboard_read_for_menu(&mut self, field: Field, at: (f32, f32), holds: bool) {
        if let Some(m) = self.ui.menus.field_menu.as_mut().filter(|m| m.field == field && m.at == at) {
            m.clipboard = if holds { Clipboard::Holds } else { Clipboard::Empty };
        }
    }

    pub fn close_field_menu(&mut self) {
        self.ui.menus.field_menu = None;
        self.ui.menus.spelling = None;
    }

    fn field_edit(&mut self, field: Field) -> &mut TextEdit {
        match field {
            Field::Composer(pane) => &mut self.composer_mut(pane).edit,
            Field::Palette => &mut self.ui.palette.field,
            Field::Filter => &mut self.ui.shell.filter,
            Field::CallNotes => &mut self.ui.call_here.notes.edit,
        }
    }

    /// The selection, if there is one: what Cut and Copy take.
    fn field_selection(&self, field: Field) -> Option<String> {
        let edit = match field {
            Field::Composer(pane) => &self.composer(pane).edit,
            Field::Palette => &self.ui.palette.field,
            Field::Filter => &self.ui.shell.filter,
            Field::CallNotes => &self.ui.call_here.notes.edit,
        };
        Some(edit.selected().to_owned()).filter(|s| !s.is_empty())
    }

    /// A row of the menu chosen: the menu goes at once, `field` has the
    /// keyboard again (a request outside the closing menu wins over the
    /// focus it would hand back), and the key the row stands for reaches
    /// it once this handler is done.
    pub fn field_edit_key(&mut self, field: Field, edit: EditKey, tx: &mut Tx) {
        tx.instant();
        self.close_field_menu();
        self.field_edit(field).focused = true;
        tx.send_key(edit.key_event());
    }
}

/// Whether `ev` is the menu's Paste reaching `field`'s own key hook, and
/// if so a paste into it asked for. rune hands a typed Ctrl+V (⌘V) to the
/// clipboard before any key handler sees it and its fields leave the key
/// alone, so one arriving here was sent (`Tx::send_key`), after the field
/// had the keyboard back: rune pastes into the focused field
/// (`Tx::request_paste`), as for a typed one.
pub fn sent_paste(ev: &KeyEvent, tx: &mut Tx) -> bool {
    let sent = *ev == EditKey::Paste.key_event();
    if sent {
        tx.request_paste();
    }
    sent
}

/// What a row of the menu does, as the key that does it in a field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKey {
    Cut,
    Copy,
    Paste,
    SelectAll,
}

impl EditKey {
    /// Its key with the platform's shortcut modifier (Ctrl, ⌘ on macOS),
    /// as rune hands a typed one to a field.
    pub fn key_event(self) -> KeyEvent {
        let c = match self {
            EditKey::Cut => 'x',
            EditKey::Copy => 'c',
            EditKey::Paste => 'v',
            EditKey::SelectAll => 'a',
        };
        let mac = cfg!(target_os = "macos");
        KeyEvent { key: Key::Command(c), mods: Mods { cmd: true, ctrl: !mac, logo: mac, ..Mods::default() } }
    }
}

/// The menu, while open: rune_kit's Menu (`menus::kit_menu`), keyed
/// `field` (its surface `field-menu`).
pub fn view(s: &Teams) -> Option<El> {
    let m = s.ui.menus.field_menu?;
    let field = m.field;
    let selected = s.field_selection(field).is_some();
    // A row acts and the menu goes at once; one with nothing to act on
    // (Cut and Copy with nothing selected) is the kit's disabled item:
    // dimmed, out of the keyboard's reach, doing nothing.
    let act = |label: &str, enabled: bool, edit: EditKey| {
        MenuItem::new(label).disabled(!enabled).on_select_tx(move |s: &mut Teams, tx: &mut Tx| s.field_edit_key(field, edit, tx))
    };
    Some(super::kit_menu("field", Place::At(m.at.0, m.at.1), Teams::close_field_menu, |menu| {
        let mut menu = menu.min_width(160.0);
        if let (Field::Composer(pane), Some(word)) = (field, &s.ui.menus.spelling) {
            for choice in &word.choices {
                let (choice, word) = (choice.clone(), word.clone());
                menu = menu.item(MenuItem::new(choice.clone()).on_select(move |s: &mut Teams| s.replace_misspelling(pane, &word, &choice)));
            }
            let learned = word.text.clone();
            menu = menu.item(MenuItem::new("Add to dictionary").on_select(move |s: &mut Teams| s.learn_spelling(pane, &learned))).separator();
        }
        menu
            .item(act("Cut", selected, EditKey::Cut))
            .item(act("Copy", selected, EditKey::Copy))
            .item(act("Paste", m.clipboard != Clipboard::Empty, EditKey::Paste))
            .separator()
            .item(act("Select All", true, EditKey::SelectAll))
    }))
}
