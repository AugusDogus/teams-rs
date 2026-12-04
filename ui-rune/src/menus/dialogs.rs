//! The dialogs the menus open (the GPUI app's `render_rename_dialog` and
//! `render_add_member_dialog` in `members.rs`, `render_new_section_dialog`
//! in `folders.rs`): naming a group, how much history someone added sees,
//! and a new section for a chat. Each one's last button is a write,
//! through the gate.

use rune::{El, Key, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, NumberField, NumberFieldState, TextInput};
use teams_core::api::Change;
use teams_core::api::models::Person;

use crate::chrome;
use crate::layers::Layer;
use crate::look::Look;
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

pub(super) const DEFAULT_HISTORY_DAYS: u32 = 7;
const MAX_HISTORY_DAYS: u32 = 365;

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
        self.m.write().sync.updates.token = None;
        self.load_updates(true);
        for pane in Pane::ALL {
            self.load_messages(pane, true);
        }
        self.refresh_presence();
    }

    /// The rename dialog for group `conv`, its field holding the group's
    /// name (a name the members' names make up is no name).
    pub fn open_rename_dialog(&mut self, conv: &str) {
        let current = self.m.read().sidebar.find(conv).filter(|c| c.titled).map(|c| c.title.clone()).unwrap_or_default();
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
        self.ui.menus.history_days = NumberFieldState::new(Some(f64::from(DEFAULT_HISTORY_DAYS)));
        self.ui.layers.add_member_dialog = Some(AddMemberDialog { conv, person, history: HistoryShare::None });
    }

    /// Add the dialog's person with the history chosen.
    pub fn add_member(&mut self) {
        let Some(AddMemberDialog { conv, person, history }) = self.ui.layers.add_member_dialog.take() else { return };
        let share = history.share_history_time();
        let name = if self.m.read().prefs.streamer_mode { teams_model::streamer::scramble(&person.display_name) } else { person.display_name.clone() };
        let ids = vec![person.object_id];
        self.write("Adding someone to a chat", Change::Other, move |client| async move { client.add_members(&conv, &ids, share).await }, move |s: &mut Teams, result, _| {
            s.membership_changed(result, format!("Added {name}"), || format!("Couldn't add {name}"));
            true
        });
    }

    fn set_history(&mut self, history: HistoryShare) {
        if let Some(d) = self.ui.layers.add_member_dialog.as_mut() {
            d.history = history;
            if !matches!(history, HistoryShare::Days(_)) {
                self.ui.menus.history_days.set_value(Some(f64::from(DEFAULT_HISTORY_DAYS)));
            }
        }
    }

    /// The "New section" dialog for chat `conv`.
    pub fn open_new_section_dialog(&mut self, conv: &str) {
        self.ui.menus.section = rune::TextEdit::new("");
        self.ui.menus.section.focused = true;
        self.ui.layers.new_section_dialog = Some(NewSectionDialog { conv: conv.to_owned() });
    }

}

/// A dialog's field (the kit's): Escape goes up the window's chain
/// (closing the dialog), Return does the dialog's work.
fn field(edit: &rune::TextEdit, key: &str, placeholder: &str, lens: fn(&mut Teams) -> &mut rune::TextEdit, submit: fn(&mut Teams), t: &Look) -> El {
    let input = TextInput::new(edit)
        .placeholder(placeholder)
        .width(None)
        .on_edit(lens)
        .on_key(|s: &mut Teams, ev, tx| ev.key == Key::Escape && s.escape(tx))
        .on_submit(move |s: &mut Teams, _| submit(s))
        .build(&t.kit)
        .key(key);
    col().w_full().px(16.0).child(input)
}

/// A dialog's buttons, at its foot on the right: the kit's, the primary
/// one last (rune-kit's Dialog has no footer slot: gap G14).
pub(crate) fn actions(buttons: Vec<El>) -> El {
    row().w_full().justify_end().gap(8.0).px(16.0).pt(16.0).pb(16.0).children(buttons)
}

/// A dialog's Cancel, and its primary button `label`: the kit's ghost and
/// submit buttons, keyed `KEY-cancel` and `KEY-PRIMARY`.
fn cancel_and(t: &Look, key: &str, primary: &str, label: &str, close: Layer, act: fn(&mut Teams)) -> El {
    let k = &t.kit;
    let cancel = Button::new("Cancel").variant(ButtonVariant::Ghost).control_size(ControlSize::Large).on_press(move |s: &mut Teams| s.close_layer(close)).build(k).key(format!("{key}-cancel"));
    let go = Button::new(label).variant(ButtonVariant::Submit).control_size(ControlSize::Large).on_press(act).build(k).key(format!("{key}-{primary}"));
    actions(vec![cancel, go])
}

/// "Name the group".
pub fn rename_view(s: &Teams) -> El {
    let t = Look::current();
    let note = "Everyone in the chat sees the name. Leave it empty to go back to the members' names.";
    chrome::Dialog::new("rename", "Name the group", Teams::dismiss_top_layer)
        .description(note)
        .width(400.0)
        .child(field(&s.ui.menus.rename, "rename-field", "Group name", |s| &mut s.ui.menus.rename, Teams::rename_group, &t))
        .child(cancel_and(&t, "rename", "save", "Save", Layer::RenameDialog, Teams::rename_group))
        .build(&t)
}

/// "New section".
pub fn new_section_view(s: &Teams, d: &NewSectionDialog) -> El {
    let model = s.m.read();
    let t = Look::current();
    let title = model.sidebar.title_of(&d.conv).unwrap_or_default();
    chrome::Dialog::new("new-section", "New section", Teams::dismiss_top_layer)
        .description(format!("{} will be the first chat in it.", t.shown(title)))
        .width(400.0)
        .child(field(&s.ui.menus.section, "section-field", "Section name", |s| &mut s.ui.menus.section, Teams::create_section, &t))
        .child(cancel_and(&t, "section", "create", "Create", Layer::NewSectionDialog, Teams::create_section))
        .build(&t)
}

/// "Add … to the chat": how much of its history they see. The three
/// choices use custom radio rows so the days option can contain a kit NumberField.
pub fn add_member_view(d: &AddMemberDialog, history_days: &NumberFieldState) -> El {
    let t = Look::current();
    let k = &t.kit;
    let mode = d.history;
    let days = match mode {
        HistoryShare::Days(n) => n,
        _ => DEFAULT_HISTORY_DAYS,
    };
    // A choice: a radio dot and its words, the whole row a target.
    let choice = |key: &str, words: &str, label: El, on: bool| {
        let ring = el().size(16.0, 16.0).radius(8.0).border(1.0, if on { k.c.bg_accent } else { k.c.border_strong }).center().children(on.then(|| el().size(8.0, 8.0).radius(4.0).fill(k.c.bg_accent)));
        k.interactive(row().key(key).role("radio").label(words.to_owned()).h(32.0).gap(10.0).items_center().px(16.0)).child(ring).child(label)
    };
    let words = |w: &str| text(w.to_owned()).font(k.ty.ui_compact).color(k.c.text_base);
    let count = NumberField::new(history_days)
        .label("Days of chat history")
        .range(1.0..=f64::from(MAX_HISTORY_DAYS))
        .integer()
        .allow_empty(false)
        .stepper(true)
        .width(Some(92.0))
        .on_edit(|s: &mut Teams| &mut s.ui.menus.history_days)
        .on_change(|s: &mut Teams, value| {
            if let Some(value) = value.filter(|v| (1.0..=f64::from(MAX_HISTORY_DAYS)).contains(v)) {
                s.set_history(HistoryShare::Days(value as u32));
            }
        })
        .build(k)
        .key("hist-count");
    let days_label = row()
        .gap(6.0)
        .items_center()
        .child(words("Include history from the past"))
        .child(count)
        .child(words(if days == 1 { "day" } else { "days" }));
    chrome::Dialog::new("add-member", format!("Add {} to the chat", t.shown(&d.person.display_name)), Teams::dismiss_top_layer)
        .description("How much of the chat's history should they see?")
        .width(440.0)
        .child(choice("hist-none", "Don't include chat history", words("Don't include chat history"), mode == HistoryShare::None).on_press(|s: &mut Teams| s.set_history(HistoryShare::None)))
        .child(
            choice("hist-days", "Include history from the past days", days_label, matches!(mode, HistoryShare::Days(_))).on_press(move |s: &mut Teams| {
                if !matches!(s.ui.layers.add_member_dialog.as_ref().map(|d| d.history), Some(HistoryShare::Days(_))) {
                    s.set_history(HistoryShare::Days(days));
                }
            }),
        )
        .child(choice("hist-all", "Include all chat history", words("Include all chat history"), mode == HistoryShare::All).on_press(|s: &mut Teams| s.set_history(HistoryShare::All)))
        .child(cancel_and(&t, "add-member", "add", "Add", Layer::AddMemberDialog, Teams::add_member))
        .build(&t)
}
