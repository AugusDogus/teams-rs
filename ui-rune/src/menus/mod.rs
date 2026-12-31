//! The menus and dialogs over the window, each a layer of the stack
//! (`layers.rs`), as the GPUI app's: a sidebar row's (`sidebar`), a
//! message's and a link's (`message`), an open group's members
//! (`members`), my presence's and its duration (`presence`), and the
//! dialogs they open (`dialogs`), and a text field's menu (`field`, no
//! layer). Kit menus embed the reaction strip, New event's switches,
//! the member roster and the calendar choices through `Menu::custom`.
//! Presence keeps a separate surface so the status field can hold focus.
//! Dialogs are `chrome::Dialog`. Their writes go through the
//! gate in `crate::notice`.

pub mod dialogs;
pub mod field;
pub mod members;
pub mod message;
pub mod presence;
pub mod sidebar;

use rune::{Drag, El, Key, KeyEvent, Mods, Phase, Spring, SpringPair, TextEdit, Transition, Tx, col, el};
use rune_kit::{Menu, Placement};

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
    pub(crate) error_copies: std::collections::HashMap<&'static str, rune_kit::CopyButtonState>,
    /// The rename dialog's name.
    pub rename: TextEdit,
    /// The new section dialog's name.
    pub section: TextEdit,
    /// The number of days in the Add people dialog.
    pub history_days: rune_kit::NumberFieldState,
    /// The avatar menu's status message, while it is edited.
    pub status_note: TextEdit,
    /// Where the pointer is for a person's card.
    pub profile_hover: crate::profile::ProfileHover,
    /// Keys of saves to Downloads currently on their way: each download button
    /// checks its own key and the notice stays up until empty (`downloads.rs`).
    pub downloads_in_flight: std::collections::HashSet<String>,
    /// A text field's menu (`field.rs`).
    pub field_menu: Option<field::FieldMenu>,
    pub(crate) native_field_menu: Option<rune::PopupMenu>,
}

impl Default for MenusUi {
    fn default() -> MenusUi {
        MenusUi {
            notice: None,
            error_copies: Default::default(),
            rename: TextEdit::new(""),
            section: TextEdit::new(""),
            history_days: rune_kit::NumberFieldState::new(Some(f64::from(dialogs::DEFAULT_HISTORY_DAYS))),
            status_note: TextEdit::new(""),
            profile_hover: Default::default(),
            downloads_in_flight: Default::default(),
            field_menu: None,
            native_field_menu: None,
        }
    }
}

/// Where a popover sits.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    /// Its top-left corner at a window point (where a press landed).
    At(f32, f32),
    /// Beside the element keyed `key` (drawn before it), `gap` points off,
    /// where `placement` puts it.
    By { key: String, placement: Placement, gap: f32 },
}

/// `button`, which opens a menu, opening it as the press on it goes down
/// (a drag's first phase: rune's `on_press` waits for the release), at
/// the window point the press landed on, as the GPUI app's `on_mouse_down`
/// opens its Calendars menu, a reminder's Snooze and New event's pickers
/// at `e.position`: `open(s, Some(point))`. From the keyboard (Space or
/// Enter, rune's `on_press`) it opens beside the button, `open(s, None)`;
/// the release of a press that opened it changes nothing, `is_open`
/// saying it already is.
pub fn opens_on_press_down(button: El, open: impl Fn(&mut Teams, Option<(f32, f32)>) + Clone + 'static, is_open: impl Fn(&Teams) -> bool + 'static) -> El {
    let down = open.clone();
    button
        .on_drag(move |s: &mut Teams, d: &mut Drag, _: &mut Tx| {
            if d.phase == Phase::Down {
                let [x, y] = d.window_point();
                down(s, Some((x, y)));
            }
        })
        .on_press(move |s: &mut Teams| {
            if !is_open(s) {
                open(s, None);
            }
        })
}

impl Place {
    /// At `at` (a press's window point) moved by `offset`, else under the
    /// element keyed `key`, 4 points off, its left edge on the element's
    /// (a menu the keyboard opened).
    pub fn at_or_under(at: Option<(f32, f32)>, offset: (f32, f32), key: &str) -> Place {
        match at {
            Some((x, y)) => Place::At(x + offset.0, y + offset.1),
            None => Place::By { key: key.to_owned(), placement: Placement::BottomStart, gap: 4.0 },
        }
    }
}

/// `f` on a press's way down (a drag's first phase: rune's `on_press`
/// waits for the release), for a backdrop that closes on the press.
pub fn on_press_down(d: &Drag, tx: &mut Tx, f: impl FnOnce(&mut Tx)) {
    if d.phase == Phase::Down {
        f(tx);
    }
}

/// The transparent backdrop under a menu over the window, keyed
/// `KEY-backdrop`: a modal, so what is under it takes no input and the
/// keyboard goes into the menu as it opens (to its checked row, else its
/// first: rune focuses an opening modal's first stop) and back where it
/// was as it closes. Escape and a press of either button off the menu
/// call `close`, which clears the menu's own state
/// ([`Teams::dismiss_top_layer`] for a layer); the press closes it on its
/// way down, as the GPUI app's backdrop does (a kit Menu's own scrim
/// closes on a primary press only, G4).
fn backdrop(key: &str, close: impl Fn(&mut Teams, &mut Tx) + Copy + 'static) -> El {
    col()
        .key(format!("{key}-backdrop"))
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        // The panel leaves with it: the backdrop's exit is the panel's.
        .transition(menu_fade())
        .modal_tx(false, close)
        .modal_scope("interaction-scope")
        .on_drag(move |s: &mut Teams, d: &mut Drag, tx: &mut Tx| {
            if d.phase == Phase::Down {
                // A drag's phases commit at once; this one fades it out.
                tx.animated();
                close(s, tx);
            }
        })
        .on_secondary_press(move |s: &mut Teams, _, tx| close(s, tx))
}

/// An app-owned menu over the window, placed as rune_kit::Menu places one
/// (`rune_kit::popover::anchored`): `panel` (keyed `key`, a
/// [`crate::chrome::menu`] taking the keyboard as the kit's) placed by
/// `place`, `extra` (its open submenu, anchored to a row inside it) after
/// it, over [`backdrop`]. Like the kit's, it is there on the next frame
/// with no entrance and fades out over 0.25 s, after a row's choice too
/// unless the row commits with `Tx::instant` (the sidebar's rows do);
/// above or below its anchor it is at most as tall as the window leaves
/// it.
pub fn popover(key: &str, place: Place, panel: El, extra: Option<El>, close: fn(&mut Teams)) -> El {
    let mut backdrop = backdrop(key, move |s, _| close(s));
    let (anchor, placement, gap) = match place {
        Place::At(x, y) => {
            let point = format!("{key}-point");
            backdrop = backdrop.child(el().key(point.clone()).absolute(x, y).size(0.0, 0.0));
            (point, Placement::BottomStart, 0.0)
        }
        Place::By { key, placement, gap } => (key, placement, gap),
    };
    let k = &crate::look::Look::current().kit;
    backdrop.child(rune_kit::popover::anchored(k, panel.key(key), &anchor, placement, gap)).children(extra)
}

/// rune_kit's Menu over the window, keyed `key` (its surface `KEY-menu`,
/// its items keyed explicitly or `KEY-itemN` by position), with the entries `entries` gives it, placed by `place`, over
/// [`backdrop`] (closed by `close`, as our menus are) rather than the
/// kit's own scrim, so a secondary press off it closes it too, on the
/// press's way down. The kit's surface, items, check marks, danger ink,
/// keyboard (a `menu` focus group of focusable items, opening on the
/// checked one), placement and fade are its own. A menu hung from an element
/// (`Place::By`) is hung from it as the kit hangs a menu from its trigger
/// using the kit's floating placement, flipping where it doesn't fit.
pub fn kit_menu(key: &str, place: Place, close: fn(&mut Teams), entries: impl FnOnce(Menu) -> Menu) -> El {
    kit_menu_tx(key, place, move |s, _| close(s), entries)
}

fn menu_surface(menu: Menu, t: &crate::look::Look) -> Menu {
    if !t.glass {
        return menu;
    }
    let glass = t.theme.glass_surface();
    menu.surface_fill(crate::look::color(glass.surface)).backdrop_blur(glass.blur)
        .inner_border(1.0).border_color(crate::look::color(glass.outline))
}

fn kit_menu_tx(key: &str, place: Place, close: impl Fn(&mut Teams, &mut Tx) + Copy + 'static, entries: impl FnOnce(Menu) -> Menu) -> El {
    let t = crate::look::Look::current();
    let menu = entries(Menu::new(key)).open(true);
    let menu = match place {
        Place::At(x, y) => menu.at(x, y),
        Place::By { .. } => menu,
    };
    // The kit puts its surface into the layer last, after the point a
    // menu at a point hangs from; there is no scrim (no `on_close`) and
    // no submenu.
    let mut layer = Vec::new();
    menu_surface(menu, &t).build_overlay(&t.kit, &mut layer);
    let Some(surface) = layer.pop() else {
        log::warn!(
            "the {key} menu: rune_kit::Menu::build_overlay put no surface in its layer, so only its backdrop is drawn (Escape or a press closes it); \
             rune-kit has changed what it builds, so check menus::kit_menu against it"
        );
        return backdrop(&format!("{key}-menu"), close);
    };
    let surface = match place {
        Place::At(..) => surface,
        Place::By { key: anchor, placement, gap } => rune_kit::popover::anchored(&t.kit, surface, &anchor, placement, gap),
    };
    let surface = surface.on_press(|_: &mut Teams| {}).cursor(rune::Cursor::Default);
    backdrop(&format!("{key}-menu"), close).children(layer).child(surface)
}

/// How a submenu of ours came out: under the pointer, going as the
/// pointer reaches another row, or from the keyboard (Right, Enter or
/// Space on its row), holding the keyboard until Left or Escape.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Reach {
    #[default]
    Pointer,
    Keys,
}

/// A submenu `panel` (keyed `key`) out of the right edge of the row keyed
/// `row`, its top on the row's, as the kit hangs one. Out from the
/// keyboard (`reach`), it has the keyboard: a modal over its menu, so
/// rune moves the focus into it (to its checked row, else its first) and
/// back to `row` as it goes; Left puts it away (`back`), and Escape or a
/// press off it closes the whole menu (`close`), as gpui-component's
/// submenus close with their menu.
pub fn submenu(key: &str, row: &str, panel: El, reach: Reach, back: fn(&mut Teams), close: fn(&mut Teams)) -> El {
    let panel = match reach {
        Reach::Pointer => panel,
        Reach::Keys => panel.modal(true, close).on_key(move |s: &mut Teams, ev: &KeyEvent, tx: &mut Tx| {
            let left = ev.key == Key::Left && ev.mods == Mods::default();
            if left && !tx.key_repeat() {
                back(s);
            }
            left
        }),
    };
    rune_kit::popover::anchored(&crate::look::Look::current().kit, panel.key(key), row, Placement::RightStart, 0.0)
}

/// What a row a submenu hangs off does with a key: Right, as
/// gpui-component's menus have it, and Enter and Space, which press any
/// other row, bring its submenu out with the keyboard in it (`open`);
/// other keys go on.
pub fn submenu_row_key(ev: &KeyEvent, tx: &Tx, open: impl FnOnce()) -> bool {
    let opens = ev.mods == Mods::default() && (matches!(&ev.key, Key::Right | Key::Enter) || ev.key == Key::Text(" ".into()));
    if opens && !tx.key_repeat() {
        open();
    }
    opens
}

/// The kit menu's motion: whole on its first frame, gone over 0.25 s.
fn menu_fade() -> Transition {
    Transition::asymmetric(Transition::identity(), Transition::opacity()).springs(SpringPair::new(Spring::NONE, Spring::new(0.25, 0.0)))
}
