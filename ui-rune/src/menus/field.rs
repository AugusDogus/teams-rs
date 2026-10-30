//! A text field's menu at the pointer, as gpui-component's input has it
//! (`input.rs`'s context menu): Cut, Copy, Paste, a separator, Select All,
//! for the composer's box, the search palette's field and the sidebar's
//! filter. rune's own popup menu is macOS-only, so it is drawn as the
//! window's menus are (`chrome`'s rows on `menus::popover`). It isn't one of the
//! GPUI app's layers (gpui-component draws it natively there): it floats
//! over everything, and Escape or a press off it closes it, the focus
//! going back to its field.

use rune::{ClipboardContent, El, Tx, TextEdit};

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

    /// What `field` does when its text changes, as when typed into.
    fn field_changed(&mut self, field: Field, tx: &mut Tx) {
        match field {
            Field::Composer(pane) => self.composer_changed(pane),
            Field::Palette => self.palette_changed(tx),
            Field::Filter => self.filter_changed(),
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

    /// Cut: the selection copied, and taken out of the field.
    pub fn field_cut(&mut self, field: Field, tx: &mut Tx) {
        let Some(selected) = self.field_selection(field) else { return };
        tx.copy(selected);
        self.field_edit(field).insert("");
        self.field_changed(field, tx);
    }

    /// Copy: the selection copied.
    pub fn field_copy(&mut self, field: Field, tx: &mut Tx) {
        if let Some(selected) = self.field_selection(field) {
            tx.copy(selected);
        }
    }

    /// Paste: what the clipboard holds, over the selection, once it is
    /// read (the composer's own paste first: pictures, files, a link over
    /// the selection, formatted text).
    pub fn field_paste(&mut self, field: Field, tx: &mut Tx) {
        tx.read_clipboard(move |s: &mut Teams, content: &ClipboardContent, tx| s.paste_into_field(field, content, tx));
    }

    /// `content` pasted into `field`.
    pub fn paste_into_field(&mut self, field: Field, content: &ClipboardContent, tx: &mut Tx) {
        if let Field::Composer(pane) = field
            && self.paste_into_composer(pane, content)
        {
            return;
        }
        if content.text().is_empty() {
            return;
        }
        let _ = self.field_edit(field).paste(content.text());
        self.field_changed(field, tx);
    }

    /// Select All: the field's whole text selected.
    pub fn field_select_all(&mut self, field: Field) {
        let edit = self.field_edit(field);
        let end = edit.text.len();
        edit.set_selection(0, end);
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
    let act = |key: &str, label: &str, enabled: bool, f: fn(&mut Teams, Field, &mut Tx)| -> El {
        if !enabled {
            // Dimmed as the kit dims a disabled item, lit by nothing.
            let words = rune::text(label.to_owned()).font(t.kit.ty.ui_compact).color(t.kit.c.text_base);
            return rune::row().key(key).role("menuitem").label(label.to_owned()).h(28.0).pl(12.0).pr(6.0).center_y().child(words).dim(0.5);
        }
        chrome::menu_item(&t, key, None, label).on_press_tx(move |s: &mut Teams, tx: &mut Tx| {
            tx.instant();
            s.close_field_menu();
            f(s, field, tx);
        })
    };
    let panel = chrome::menu(&t)
        .min_w(160.0)
        .child(act("field-cut", "Cut", selected, Teams::field_cut))
        .child(act("field-copy", "Copy", selected, Teams::field_copy))
        .child(act("field-paste", "Paste", true, Teams::field_paste))
        .child(chrome::menu_separator(&t))
        .child(act("field-select-all", "Select All", true, |s, field, _| s.field_select_all(field)));
    Some(super::popover("field-menu", Place::At(m.at.0, m.at.1), panel, None, Teams::close_field_menu))
}
