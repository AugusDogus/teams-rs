//! The menus and dialogs over the window, each a layer of the stack
//! (`layers.rs`), as the GPUI app's: a sidebar row's (`sidebar`), a
//! message's and a link's (`message`), an open group's members
//! (`members`), my presence's and its duration (`presence`), and the
//! dialogs they open (`dialogs`), and a text field's menu (`field`, no
//! layer). A plain list is rune_kit's Menu ([`kit_menu`]: the link's and
//! the field's here, and the picture's, a reminder's Snooze, an event's
//! and New event's lists), as Anomaly's hex app has its plain lists (the
//! user's decision of 2026-11-08); a menu with a row of its own, a name
//! blurred in streamer mode (the Calendars menu) or a submenu that comes
//! out under the pointer stays ours on
//! rune-kit's tokens, drawn and keyed as the kit's (`crate::chrome`'s
//! menu rows, placed by [`popover`]), each a stand-in in `docs/app.md`'s
//! Rune gaps. Dialogs are `chrome::Dialog`. Their writes go through the
//! gate in `crate::notice`.

pub mod dialogs;
pub mod field;
pub mod members;
pub mod message;
pub mod presence;
pub mod sidebar;

use rune::{Align, Drag, El, Key, KeyEvent, Mods, Phase, Side, Spring, SpringPair, TextEdit, Transition, Tx, col, el};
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
    /// How many saves to Downloads are on their way: the notice saying
    /// so stays up until they are done (`downloads.rs`).
    pub downloads_active: usize,
    /// A text field's menu (`field.rs`).
    pub field_menu: Option<field::FieldMenu>,
    pub(crate) native_field_menu: Option<rune::PopupMenu>,
}

impl Default for MenusUi {
    fn default() -> MenusUi {
        MenusUi {
            notice: None,
            rename: TextEdit::new(""),
            section: TextEdit::new(""),
            history_days: rune_kit::NumberFieldState::new(Some(f64::from(dialogs::DEFAULT_HISTORY_DAYS))),
            status_note: TextEdit::new(""),
            profile_hover: Default::default(),
            downloads_active: 0,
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

/// A menu of ours over the window (for one the kit's Menu can't be: a
/// custom row, G5, or a submenu that comes out under the pointer or on
/// Right, G3), placed as rune_kit::Menu places one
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
/// its items `KEY-itemN` by place, G1: tests reach them by their role and
/// label), with the entries `entries` gives it, placed by `place`, over
/// [`backdrop`] (closed by `close`, as our menus are) rather than the
/// kit's own scrim, so a secondary press off it closes it too, on the
/// press's way down. The kit's surface, items, check marks, danger ink,
/// keyboard (a `menu` focus group of focusable items, opening on the
/// checked one), placement and fade are its own; its surface takes the
/// glass while glass is on and keeps its presses
/// ([`crate::chrome::kit_menu_surface`]). A menu hung from an element
/// (`Place::By`) is hung from it as the kit hangs a menu from its trigger
/// (`El::anchored_fit` beside it, flipping where it doesn't fit); the
/// trigger the kit hands back (an empty row: no trigger is given it) isn't
/// drawn.
pub fn kit_menu(key: &str, place: Place, close: fn(&mut Teams), entries: impl FnOnce(Menu) -> Menu) -> El {
    kit_menu_tx(key, place, move |s, _| close(s), entries)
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
    let _trigger = menu.build(&t.kit, &mut layer);
    let Some(surface) = layer.pop() else {
        log::warn!(
            "the {key} menu: rune_kit::Menu::build put no surface in its layer, so only its backdrop is drawn (Escape or a press closes it); \
             rune-kit has changed what it builds, so check menus::kit_menu against it"
        );
        return backdrop(&format!("{key}-menu"), close);
    };
    let surface = match place {
        Place::At(..) => surface,
        Place::By { key: anchor, placement, gap } => hang(surface, &anchor, placement, gap),
    };
    backdrop(&format!("{key}-menu"), close).children(layer).child(crate::chrome::kit_menu_surface(&t, surface))
}

/// `surface` beside the element keyed `anchor`, `gap` points off, where
/// `placement` puts it, as rune-kit places a menu beside its trigger:
/// above or below it at most as tall as the window leaves it, beside it
/// flipping only.
fn hang(surface: El, anchor: &str, placement: Placement, gap: f32) -> El {
    let (side, align) = match placement {
        Placement::Top => (Side::Top, Align::Center),
        Placement::TopStart => (Side::Top, Align::Start),
        Placement::TopEnd => (Side::Top, Align::End),
        Placement::Bottom => (Side::Bottom, Align::Center),
        Placement::BottomStart => (Side::Bottom, Align::Start),
        Placement::BottomEnd => (Side::Bottom, Align::End),
        Placement::Left => (Side::Left, Align::Center),
        Placement::Right => (Side::Right, Align::Center),
        Placement::RightStart => (Side::Right, Align::Start),
        Placement::RightEnd => (Side::Right, Align::End),
        Placement::LeftStart => (Side::Left, Align::Start),
        Placement::LeftEnd => (Side::Left, Align::End),
    };
    match side {
        Side::Top | Side::Bottom => surface.anchored_fit(anchor, side, align, gap),
        Side::Left | Side::Right => surface.anchored(anchor, side, align, gap),
    }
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
