//! The dialogs the menus open (the GPUI app's `render_rename_dialog` and
//! `render_add_member_dialog` in `members.rs`, `render_new_section_dialog`
//! in `folders.rs`): naming a group, how much history someone added sees,
//! and a new section for a chat. Each one's last button is a write,
//! through the gate.

use rune::{Cursor, El, Key, Tx, col, row, text, text_input};
use teams_core::api::Change;
use teams_core::api::models::Person;

use crate::layers::Layer;
use crate::look::Look;
use crate::menu;
use crate::notice::Held;
use crate::state::{Pane, Teams};

/// Naming a group, while the dialog is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenameDialog {
    pub conv: String,
}

/// A new section for a chat, while the dialog is open.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewSectionDialog {
    pub conv: String,
}

/// Adding someone to a group, while the dialog asks how much history they
/// see.
#[derive(Clone, Debug)]
pub struct AddMemberDialog {
    pub conv: String,
    pub person: Person,
    pub history: HistoryShare,
}

/// The official client's choice when adding people: none of the chat's
/// history, the last so many days of it, or all of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryShare {
    None,
    Days(u32),
    All,
}

impl HistoryShare {
    /// As the service takes it: 0 for none, -1 for all, else the time in
    /// milliseconds the shared history starts at.
    pub fn share_history_time(self) -> i64 {
        match self {
            HistoryShare::None => 0,
            HistoryShare::All => -1,
            HistoryShare::Days(n) => chrono::Utc::now().timestamp_millis() - i64::from(n) * 24 * 60 * 60 * 1000,
        }
    }
}

impl Teams {
    /// After a change of a group (its name, its members): the roster from
    /// a fresh `/updates`, and the line the service posts about it.
    pub(crate) fn after_membership_change(&mut self) {
        self.m.sync.updates.token = None;
        self.load_updates(true);
        for pane in Pane::ALL {
            self.load_messages(pane, true);
        }
    }

    /// The rename dialog for group `conv`, its field holding the group's
    /// name (a name the members' names make up is no name).
    pub fn open_rename_dialog(&mut self, conv: &str) {
        let current = self.m.sidebar.find(conv).filter(|c| c.titled).map(|c| c.title.clone()).unwrap_or_default();
        self.ui.layers.members_menu = None;
        self.ui.menus.rename = rune::TextEdit::new(current);
        self.ui.menus.rename.focused = true;
        self.ui.layers.rename_dialog = Some(RenameDialog { conv: conv.to_owned() });
    }

    /// Save the dialog's name (empty takes the name away).
    pub fn rename_group(&mut self) {
        let Some(RenameDialog { conv }) = self.ui.layers.rename_dialog.take() else { return };
        let topic = self.ui.menus.rename.text.trim().to_owned();
        self.write("Naming a group", Change::Other, move |client| async move { client.set_topic(&conv, &topic).await }, |s: &mut Teams, _, _| {
            s.after_membership_change();
            true
        });
    }

    /// Ask how much history `person` is to see before adding them to
    /// `conv` (the palette's pick in its Add people mode).
    pub fn open_add_member_dialog(&mut self, conv: String, person: Person) {
        self.ui.layers.add_member_dialog = Some(AddMemberDialog { conv, person, history: HistoryShare::None });
    }

    /// Add the dialog's person with the history chosen.
    pub fn add_member(&mut self) {
        let Some(AddMemberDialog { conv, person, history }) = self.ui.layers.add_member_dialog.take() else { return };
        let share = history.share_history_time();
        let ids = vec![person.object_id];
        self.write("Adding someone to a chat", Change::Other, move |client| async move { client.add_members(&conv, &ids, share).await }, |s: &mut Teams, _, _| {
            s.after_membership_change();
            true
        });
    }

    fn set_history(&mut self, history: HistoryShare) {
        if let Some(d) = self.ui.layers.add_member_dialog.as_mut() {
            d.history = history;
        }
    }

    /// The "New section" dialog for chat `conv`.
    pub fn open_new_section_dialog(&mut self, conv: &str) {
        self.ui.menus.section = rune::TextEdit::new("");
        self.ui.menus.section.focused = true;
        self.ui.layers.new_section_dialog = Some(NewSectionDialog { conv: conv.to_owned() });
    }

    /// Make the section named in the dialog with its chat in it: a change
    /// to the folder tree, which this copy doesn't load (the GPUI app's
    /// `create_section` needs its version).
    pub fn create_section(&mut self) {
        if self.ui.menus.section.text.trim().is_empty() {
            return self.notify("Give the section a name first.".to_owned());
        }
        self.ui.layers.new_section_dialog = None;
        let why = self.held(Change::Other).unwrap_or(Held::NotYet);
        self.hold("Making a section", why);
    }
}

/// A dialog's field: Escape goes up the window's chain (closing the
/// dialog), Return does the dialog's work.
fn field(edit: &rune::TextEdit, key: &str, lens: fn(&mut Teams) -> &mut rune::TextEdit, submit: fn(&mut Teams), t: &Look) -> El {
    let input = text_input(edit, menu::ROW)
        .key(key)
        .single_line()
        .w_full()
        .color(t.text)
        .caret(t.text, t.selection)
        .on_edit(lens)
        .on_input_key(|s: &mut Teams, ev, tx: &mut Tx| ev.key == Key::Escape && s.escape(tx))
        .on_submit(move |s: &mut Teams, _| submit(s));
    col().mx(20.0).px(10.0).py(4.0).radius(6.0).border(1.0, t.border).fill(t.canvas).child(input)
}

/// "Name the group".
pub fn rename_view(s: &Teams) -> El {
    let t = Look::current();
    let note = "Everyone in the chat sees the name. Leave it empty to go back to the members' names.".to_owned();
    let panel = menu::dialog(&t, 400.0, "Name the group", Some(note))
        .child(field(&s.ui.menus.rename, "rename-field", |s| &mut s.ui.menus.rename, Teams::rename_group, &t))
        .child(menu::buttons(vec![
            menu::button(&t, "rename-cancel", "Cancel", false).on_press(|s: &mut Teams| s.close_layer(Layer::RenameDialog)),
            menu::button(&t, "rename-save", "Save", true).on_press(|s: &mut Teams| s.rename_group()),
        ]));
    menu::modal("rename-dialog", panel, false)
}

/// "New section".
pub fn new_section_view(s: &Teams, d: &NewSectionDialog) -> El {
    let t = Look::current();
    let title = s.m.sidebar.title_of(&d.conv).unwrap_or_default();
    let panel = menu::dialog(&t, 400.0, "New section", Some(format!("{title} will be the first chat in it.")))
        .child(field(&s.ui.menus.section, "section-field", |s| &mut s.ui.menus.section, Teams::create_section, &t))
        .child(menu::buttons(vec![
            menu::button(&t, "section-cancel", "Cancel", false).on_press(|s: &mut Teams| s.close_layer(Layer::NewSectionDialog)),
            menu::button(&t, "section-create", "Create", true).on_press(|s: &mut Teams| s.create_section()),
        ]));
    menu::modal("new-section-dialog", panel, false)
}

/// "Add … to the chat": how much of its history they see.
pub fn add_member_view(d: &AddMemberDialog) -> El {
    let t = Look::current();
    let mode = d.history;
    let days = match mode {
        HistoryShare::Days(n) => n,
        _ => 7,
    };
    // A choice: a radio dot and its words, the whole row a target.
    let choice = |key: &str, label: El, on: bool| {
        let ring = col().size(16.0, 16.0).radius(8.0).border(2.0, if on { t.accent } else { t.border_strong }).center().children(on.then(|| menu::dot(t.accent, 8.0)));
        row().key(key).gap(10.0).items_center().px(20.0).py(7.0).hover(t.overlay).cursor(Cursor::Pointer).child(ring).child(label)
    };
    let words = |w: &str| text(w).font(menu::ROW).color(t.text);
    let stepper = |key: &str, glyph: &str| {
        col().key(key).size(20.0, 20.0).radius(4.0).center().border(1.0, t.border).hover(t.overlay).cursor(Cursor::Pointer).child(text(glyph).font(menu::ROW).color(t.secondary))
    };
    let days_label = row()
        .gap(6.0)
        .items_center()
        .child(words("Include history from the past"))
        .child(stepper("hist-less", "−").on_press(move |s: &mut Teams| s.set_history(HistoryShare::Days(days.saturating_sub(1).max(1)))))
        .child(col().min_w(20.0).center().child(words(&days.to_string())))
        .child(stepper("hist-more", "+").on_press(move |s: &mut Teams| s.set_history(HistoryShare::Days((days + 1).min(365)))))
        .child(words(if days == 1 { "day" } else { "days" }));
    let panel = menu::dialog(&t, 440.0, format!("Add {} to the chat", d.person.display_name), Some("How much of the chat's history should they see?".to_owned()))
        .child(choice("hist-none", words("Don't include chat history"), mode == HistoryShare::None).on_press(|s: &mut Teams| s.set_history(HistoryShare::None)))
        .child(choice("hist-days", days_label, matches!(mode, HistoryShare::Days(_))).on_press(move |s: &mut Teams| {
            if !matches!(s.ui.layers.add_member_dialog.as_ref().map(|d| d.history), Some(HistoryShare::Days(_))) {
                s.set_history(HistoryShare::Days(days));
            }
        }))
        .child(choice("hist-all", words("Include all chat history"), mode == HistoryShare::All).on_press(|s: &mut Teams| s.set_history(HistoryShare::All)))
        .child(menu::buttons(vec![
            menu::button(&t, "add-member-cancel", "Cancel", false).on_press(|s: &mut Teams| s.close_layer(Layer::AddMemberDialog)),
            menu::button(&t, "add-member-add", "Add", true).on_press(|s: &mut Teams| s.add_member()),
        ]));
    menu::modal("add-member-dialog", panel, false)
}
