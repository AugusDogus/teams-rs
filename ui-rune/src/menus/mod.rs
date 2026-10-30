//! The menus and dialogs over the window, each a layer of the stack
//! (`layers.rs`), as the GPUI app's: a sidebar row's (`sidebar`), a
//! message's and a link's (`message`), an open group's members
//! (`members`), my presence's and its duration (`presence`), and the
//! dialogs they open (`dialogs`), and a text field's menu (`field`, no
//! layer). Their looks are `crate::menu`'s; their writes go through the
//! gate in `crate::notice`.

pub mod dialogs;
pub mod field;
pub mod members;
pub mod message;
pub mod presence;
pub mod sidebar;

use rune::TextEdit;

pub use dialogs::{AddMemberDialog, HistoryShare, NewSectionDialog, RenameDialog};
pub use members::MembersMenu;
pub use message::{LinkMenu, MsgMenu};
pub use presence::{AVAILABILITIES, DurationDraft, PresenceDuration, PresenceMenu, PresenceSub, SignOut};
pub use sidebar::{MenuTarget, NotifyLevel, SidebarMenu, SubMenu};

use crate::notice::Notice;

/// The window's state for its menus and dialogs that isn't a layer's
/// own: the notice, and the fields the dialogs type into (a field's text
/// lives in the window, where rune's lens reaches it).
pub struct MenusUi {
    pub notice: Option<Notice>,
    /// The rename dialog's name.
    pub rename: TextEdit,
    /// The new section dialog's name.
    pub section: TextEdit,
    /// The avatar menu's status message, while it is edited.
    pub status_note: TextEdit,
    /// Where the pointer is for a person's card.
    pub profile_hover: crate::profile::ProfileHover,
    /// How many saves to Downloads are on their way: the notice saying
    /// so stays up until they are done (`downloads.rs`).
    pub downloads_active: usize,
    /// A text field's menu (`field.rs`).
    pub field_menu: Option<field::FieldMenu>,
}

impl Default for MenusUi {
    fn default() -> MenusUi {
        MenusUi {
            notice: None,
            rename: TextEdit::new(""),
            section: TextEdit::new(""),
            status_note: TextEdit::new(""),
            profile_hover: Default::default(),
            downloads_active: 0,
            field_menu: None,
        }
    }
}
