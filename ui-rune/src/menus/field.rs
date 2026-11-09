//! A text field's menu at the pointer, as gpui-component's input has it
//! (`input.rs`'s context menu): Cut, Copy, Paste, a separator, Select All,
//! for the composer's box, the search palette's field and the sidebar's
//! filter. rune's own popup menu is macOS-only, so it is drawn as the
//! window's menus are (`chrome`'s rows on `menus::popover`). It isn't one of the
//! GPUI app's layers (gpui-component draws it natively there): it floats
//! over everything, and Escape or a press off it closes it, the focus
//! going back to its field. A row gives its field the keyboard and sends
//! it the key that row stands for (`Tx::send_key`, as an app-drawn Edit
//! menu does), so the field cuts, copies, pastes and selects all as its
//! own keys do: the composer's paste with its pictures, files and links.
//! rune's fields take Ctrl+X, Ctrl+C and Ctrl+A themselves; a sent Ctrl+V
//! they leave to the field's key hook, which asks rune to paste
//! ([`sent_paste`]). Paste is never dimmed: rune can't say what the
//! clipboard holds until it is read.

use rune::{El, Key, KeyEvent, Mods, TextEdit, Tx};

use crate::chrome;
use crate::look::Look;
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
}

/// The menu while open: whose, and where the press was (window points).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FieldMenu {
    pub field: Field,
    pub at: (f32, f32),
}

impl Teams {
    /// The menu for `field`, at the secondary press at `at`.
    pub fn open_field_menu(&mut self, field: Field, at: (f32, f32)) {
        self.ui.menus.field_menu = Some(FieldMenu { field, at });
    }

    pub fn close_field_menu(&mut self) {
        self.ui.menus.field_menu = None;
    }

    fn field_edit(&mut self, field: Field) -> &mut TextEdit {
        match field {
            Field::Composer(pane) => &mut self.composer_mut(pane).edit,
            Field::Palette => &mut self.ui.palette.field,
            Field::Filter => &mut self.ui.shell.filter,
        }
    }

    /// The selection, if there is one: what Cut and Copy take.
    fn field_selection(&self, field: Field) -> Option<String> {
        let edit = match field {
            Field::Composer(pane) => &self.composer(pane).edit,
            Field::Palette => &self.ui.palette.field,
            Field::Filter => &self.ui.shell.filter,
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

/// The menu, while open.
pub fn view(s: &Teams) -> Option<El> {
    let m = s.ui.menus.field_menu?;
    let t = Look::current();
    let field = m.field;
    let selected = s.field_selection(field).is_some();
    // A row acts and the menu goes at once; one with nothing to act on
    // (Cut and Copy with nothing selected) is drawn dim and does nothing.
    let act = |key: &str, label: &str, enabled: bool, edit: EditKey| -> El {
        if !enabled {
            // Dimmed as the kit dims a disabled item, lit by nothing.
            let words = rune::text(label.to_owned()).font(t.kit.ty.ui_compact).color(t.kit.c.text_base);
            return rune::row().key(key).role("menuitem").label(label.to_owned()).h(28.0).pl(12.0).pr(6.0).center_y().child(words).dim(0.5);
        }
        chrome::menu_item(&t, key, None, label).on_press_tx(move |s: &mut Teams, tx: &mut Tx| s.field_edit_key(field, edit, tx))
    };
    let panel = chrome::menu(&t)
        .min_w(160.0)
        .child(act("field-cut", "Cut", selected, EditKey::Cut))
        .child(act("field-copy", "Copy", selected, EditKey::Copy))
        .child(act("field-paste", "Paste", true, EditKey::Paste))
        .child(chrome::menu_separator(&t))
        .child(act("field-select-all", "Select All", true, EditKey::SelectAll));
    Some(super::popover("field-menu", Place::At(m.at.0, m.at.1), panel, None, Teams::close_field_menu))
}
