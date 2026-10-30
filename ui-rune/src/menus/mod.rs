//! The menus and dialogs over the window, each a layer of the stack
//! (`layers.rs`), as the GPUI app's: a sidebar row's (`sidebar`), a
//! message's and a link's (`message`), and the dialogs they open
//! (`dialogs`). Their looks are `crate::menu`'s; their writes go through
//! the gate in `crate::notice`.

pub mod dialogs;
pub mod message;
pub mod sidebar;

use rune::TextEdit;

pub use dialogs::{AddMemberDialog, HistoryShare, NewSectionDialog, RenameDialog};
pub use message::{LinkMenu, MsgMenu};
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
}

impl Default for MenusUi {
    fn default() -> MenusUi {
        MenusUi { notice: None, rename: TextEdit::new(""), section: TextEdit::new("") }
    }
}
