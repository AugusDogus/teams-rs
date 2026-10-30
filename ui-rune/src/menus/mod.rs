//! The menus and dialogs over the window, each a layer of the stack
//! (`layers.rs`), as the GPUI app's: a sidebar row's (`sidebar`), a
//! message's and a link's (`message`), an open group's members
//! (`members`), my presence's and its duration (`presence`), and the
//! dialogs they open (`dialogs`), and a text field's menu (`field`, no
//! layer). They stay ours on rune-kit's tokens (the user's decision of
//! 2026-10-30, deadbolt's way), drawn as the kit draws its own
//! (`crate::chrome`'s menu rows and `Dialog`, placed by [`popover`]); each
//! is a stand-in in `docs/app.md`'s Rune gaps. Their writes go through
//! the gate in `crate::notice`.

pub mod dialogs;
pub mod field;
pub mod members;
pub mod message;
pub mod presence;
pub mod sidebar;

use rune::{Align, Drag, El, Phase, Side, Spring, SpringPair, TextEdit, Transition, Tx, col, el};

pub use dialogs::{AddMemberDialog, HistoryShare, NewSectionDialog, RenameDialog};
pub use members::MembersMenu;
pub use message::{LinkMenu, MsgMenu};
pub use presence::{AVAILABILITIES, DurationDraft, PresenceDuration, PresenceMenu, PresenceSub, SignOut};
pub use sidebar::{MenuTarget, NotifyLevel, SidebarMenu, SubMenu};

use crate::notice::Notice;
use crate::state::Teams;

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

/// Where a popover sits.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    /// Its top-left corner at a window point (where a press landed).
    At(f32, f32),
    /// Beside the element keyed `key` (drawn before it), `gap` points off.
    By { key: String, side: Side, align: Align, gap: f32 },
}

/// `f` on a press's way down (a drag's first phase: rune's `on_press`
/// waits for the release), for a backdrop that closes on the press.
pub fn on_press_down(d: &Drag, tx: &mut Tx, f: impl FnOnce(&mut Tx)) {
    if d.phase == Phase::Down {
        f(tx);
    }
}

/// A menu over the window, as rune_kit::Menu places one (a stand-in: the
/// kit's rows take no app key and no custom content, its submenus open
/// only from state and its scrim closes on a primary press only, gaps G1
/// to G5): `panel` (keyed `key`) placed by `place`, `extra` (its open
/// submenu, anchored to a row inside it) after it, over a transparent
/// backdrop. Escape and a press of either button off them call `close`,
/// which clears the menu's own state ([`Teams::dismiss_top_layer`] for a
/// layer); the press closes it on its way down, as the GPUI app's backdrop
/// does. Like the kit's, it is there on the next frame with no entrance
/// and fades out over 0.25 s, after a row's choice too unless the row
/// commits with `Tx::instant` (the sidebar's rows do).
pub fn popover(key: &str, place: Place, panel: El, extra: Option<El>, close: fn(&mut Teams)) -> El {
    let mut backdrop = col()
        .key(format!("{key}-backdrop"))
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        // The panel leaves with it: the backdrop's exit is the panel's.
        .transition(menu_fade())
        .modal(false, close)
        .on_drag(move |s: &mut Teams, d: &mut Drag, tx: &mut Tx| {
            if d.phase == Phase::Down {
                // A drag's phases commit at once; this one fades it out.
                tx.animated();
                close(s);
            }
        })
        .on_secondary_press(move |s: &mut Teams, _, _| close(s));
    let (anchor, side, align, gap) = match place {
        Place::At(x, y) => {
            let point = format!("{key}-point");
            backdrop = backdrop.child(el().key(point.clone()).absolute(x, y).size(0.0, 0.0));
            (point, Side::Bottom, Align::Start, 0.0)
        }
        Place::By { key, side, align, gap } => (key, side, align, gap),
    };
    // Above or below its anchor it is at most as tall as the window
    // leaves it, as the kit's dropdowns are; beside it, it only flips. An
    // anchored panel enters on its own, so the motion is its own.
    let panel = panel.key(key).transition(menu_fade());
    let panel = if matches!(side, Side::Top | Side::Bottom) { panel.anchored_fit(anchor, side, align, gap) } else { panel.anchored(anchor, side, align, gap) };
    backdrop.child(panel).children(extra)
}

/// A submenu `panel` (keyed `key`) out of the right edge of the row keyed
/// `row`, its top on the row's, as the kit hangs one.
pub fn submenu(key: &str, row: &str, panel: El) -> El {
    panel.key(key).transition(menu_fade()).anchored(row, Side::Right, Align::Start, 0.0)
}

/// The kit menu's motion: whole on its first frame, gone over 0.25 s.
fn menu_fade() -> Transition {
    Transition::asymmetric(Transition::identity(), Transition::opacity()).springs(SpringPair::new(Spring::NONE, Spring::new(0.25, 0.0)))
}
