//! The dialogs the menus open (the GPUI app's `render_rename_dialog` and
//! `render_add_member_dialog` in `members.rs`, `render_new_section_dialog`
//! in `folders.rs`): naming a group, how much history someone added sees,
//! and a new section for a chat. Each one's last button is a write,
//! through the gate.

use rune::{El, Key, Tx, col, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, NumberField, NumberFieldState, RadioGroup, RadioItem, SidebarRow, TextInput};
use teams_core::api::Change;
use teams_core::api::models::Person;

use crate::chrome;
use crate::layers::Layer;
use crate::look::Look;
use crate::state::{Pane, Teams};

/// The sidebar edits its own row. The members menu can open even when
/// the chat is filtered out or the sidebar is folded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RenameDialog {
    pub conv: String,
    pub(crate) inline: bool,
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
        self.begin_rename(conv, false);
    }

    pub(crate) fn begin_rename(&mut self, conv: &str, inline: bool) {
        let current = self.m.read().sidebar.find(conv).filter(|c| c.titled).map(|c| c.title.clone()).unwrap_or_default();
        self.ui.layers.members_menu = None;
        self.ui.menus.rename = rune::TextEdit::new(current);
        self.ui.menus.rename.focused = true;
        self.ui.layers.rename_dialog = Some(RenameDialog { conv: conv.to_owned(), inline });
    }

    /// Save the dialog's name (empty takes the name away).
    pub fn rename_group(&mut self) {
        let Some(RenameDialog { conv, .. }) = self.ui.layers.rename_dialog.take() else { return };
        let topic = std::mem::take(&mut self.ui.menus.rename).text.trim().to_owned();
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

/// Only Save or Return commits. Moving focus to another chat discards
/// the pending name, even when the group is not the open conversation.
pub(crate) fn inline_rename(s: &Teams, conv: String, t: &Look) -> El {
    let edit = &s.ui.menus.rename;
    let cancel = |s: &mut Teams| s.close_layer(Layer::RenameDialog);
    let field = SidebarRow::new("Group name")
        .selected(true)
        .renaming(edit, |s: &mut Teams| &mut s.ui.menus.rename,
            |s, _| s.rename_group(), move |s, _| cancel(s))
        .build(&t.kit);
    let note = if edit.text.trim().is_empty() { "Save to restore members’ names for everyone." } else { "Everyone in the chat will see this name." };
    let cancel = Button::new("Cancel").control_size(ControlSize::Small).variant(ButtonVariant::Ghost)
        .on_press(cancel).build(&t.kit).key("rename-cancel");
    let save = Button::new("Save").control_size(ControlSize::Small).variant(ButtonVariant::Submit)
        .on_press(Teams::rename_group).build(&t.kit).key("rename-save");
    col().w_full().gap(4.0).py(4.0)
        .child(field)
        .child(text(note).font(t.kit.ty.small).color(t.secondary).wrap().w_full().px(6.0))
        .child(row().w_full().justify_end().gap(4.0).child(cancel).child(save))
        .on_focus_within_change(move |s: &mut Teams, within, _: &mut Tx| {
            if !within && s.ui.layers.rename_dialog.as_ref().is_some_and(|d| d.inline && d.conv == conv) {
                s.close_layer(Layer::RenameDialog);
            }
        })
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
/// choices share one radio group. The days field is a separate tab stop.
pub fn add_member_view(d: &AddMemberDialog, history_days: &NumberFieldState) -> El {
    let t = Look::current();
    let k = &t.kit;
    let mode = d.history;
    let days = match mode {
        HistoryShare::Days(n) => n,
        _ => DEFAULT_HISTORY_DAYS,
    };
    let recent = matches!(mode, HistoryShare::Days(_));
    let history = RadioGroup::new()
        .item(RadioItem::new("Don't include chat history", mode == HistoryShare::None).on_select(|s: &mut Teams| s.set_history(HistoryShare::None)))
        .item(RadioItem::new("Include all chat history", mode == HistoryShare::All).on_select(|s: &mut Teams| s.set_history(HistoryShare::All)))
        .item(RadioItem::new("Include recent history", recent).on_select(move |s: &mut Teams| s.set_history(HistoryShare::Days(days))))
        .build(k)
        .key("history-share")
        .label("Chat history");
    let count = NumberField::new(history_days)
        .label("Days of chat history")
        .select_all_on_focus(true)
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
    let days_label = text("Days of chat history").font(k.ty.ui).color(k.c.text_base);
    chrome::Dialog::new("add-member", format!("Add {} to the chat", t.shown(&d.person.display_name)), Teams::dismiss_top_layer)
        .description("How much of the chat's history should they see?")
        .width(440.0)
        .child(col().px(16.0).gap(8.0).child(history).child(row().gap(10.0).items_center().child(days_label).child(count)))
        .child(cancel_and(&t, "add-member", "add", "Add", Layer::AddMemberDialog, Teams::add_member))
        .build(&t)
}
