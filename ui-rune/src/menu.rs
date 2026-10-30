//! The one shape of every menu and dialog, as the GPUI app's
//! `src/ui/menu.rs` and `src/ui/app/overlay.rs` draw them: a menu is a
//! glass panel of rows (a label, an icon before it when it has one, and
//! whatever the caller adds after it), separators between groups and a
//! heading over a group; a popover sits at a point or beside an element
//! over a transparent backdrop that closes it on a press of either button;
//! a dialog is centred on the dialog glass over the dimmed backdrop. Each
//! menu says what its rows are and do; how they look lives here.
//!
//! A popover's or dialog's backdrop is a rune modal whose dismissal is
//! [`Teams::dismiss_top_layer`]: Escape and a press off the panel close the
//! topmost layer, as the GPUI app's backdrop and root key handler do. A
//! popover's backdrop closes it on the press itself, not its release, as
//! the GPUI app's does "for snappiness" (rune tells a secondary press only
//! at its release, so that one closes it then).

use rune::{Align, Color, Cursor, Drag, El, Icon, Phase, Shadow, Side, TextStyle, Tx, col, el, icon, row, text};
use teams_model::theme::Glass;

use crate::look::{self, Look};
use crate::state::Teams;

/// A menu row's text (13 pt on GPUI's line height).
pub const ROW: TextStyle = look::LABEL;
/// A small heading over a group of rows, and a row's second line.
pub const HEADING: TextStyle = TextStyle::new(11.0, 400.0).lh(17.8);
/// A dialog's title.
pub const TITLE: TextStyle = TextStyle::new(16.0, 600.0).lh(25.9);
/// A dialog's line under its title.
pub const NOTE: TextStyle = TextStyle::new(12.0, 400.0).lh(19.4);

/// Where a popover sits.
#[derive(Clone, Debug, PartialEq)]
pub enum Place {
    /// Its top-left corner at a window point (where a press landed).
    At(f32, f32),
    /// Beside the element keyed `key` (drawn before it), `gap` points off.
    By { key: String, side: Side, align: Align, gap: f32 },
}

/// `e` on what menus, pickers and cards float on: the glass while it is
/// on, else the Kit's floating surface (a kit Menu's: its first layer
/// under the floating elevation), opaque and unblurred.
pub fn glass(t: &Look, e: El) -> El {
    if t.glass { on_glass(e, &t.theme.glass_surface()) } else { t.kit.elevate(e.fill(t.kit.c.layer_01), &t.kit.elevation.floating) }
}

/// `e` on what a dialog and the search palette sit on: the dialog glass
/// while glass is on, else the Kit's dialog surface (its first layer
/// under the overlay elevation).
pub fn dialog_glass(t: &Look, e: El) -> El {
    if t.glass { on_glass(e, &t.theme.dialog_glass()) } else { t.kit.elevate(e.fill(t.kit.c.layer_01), &t.kit.elevation.overlay) }
}

fn on_glass(e: El, glass: &Glass) -> El {
    let mut e = e.fill(look::color(glass.surface)).border(1.0, look::color(glass.outline)).backdrop_blur(glass.blur);
    for s in glass.shadows() {
        e = e.box_shadow(Shadow { x: s.x, y: s.y, blur: s.blur, spread: s.spread, color: look::color(s.color), inset: s.inset });
    }
    e
}

/// The panel: padded, on the glass, keeping a press inside it from the
/// backdrop under it (which would take it for a press off the menu).
pub fn panel(t: &Look) -> El {
    glass(t, col().role("menu").padding(4.0).gap(1.0).radius(8.0)).on_press(|_: &mut Teams| {})
}

/// A row with nothing in it yet, for one made of other things (a face and
/// a name, a check and two lines): padded, lit under the pointer.
/// Handlers go on the result.
pub fn item(t: &Look, key: impl Into<String>) -> El {
    row().key(key).role("menuitem").gap(8.0).items_center().px(10.0).py(5.0).radius(6.0).hover(t.overlay).press(t.overlay_strong).cursor(Cursor::Pointer)
}

/// A row: its label.
pub fn row_of(t: &Look, key: impl Into<String>, label: impl Into<String>) -> El {
    item(t, key).child(label_text(label, t.text))
}

/// A row with an icon before its label.
pub fn icon_row(t: &Look, key: impl Into<String>, glyph: &'static Icon, label: impl Into<String>) -> El {
    item(t, key).child(icon(glyph, 14.0).color(t.secondary)).child(label_text(label, t.text))
}

/// A row that does something to be careful with (a delete, a sign-out):
/// in the danger colour, its icon too.
pub fn danger_row(t: &Look, key: impl Into<String>, glyph: Option<&'static Icon>, label: impl Into<String>) -> El {
    item(t, key).children(glyph.map(|g| icon(g, 14.0).color(t.danger))).child(label_text(label, t.danger))
}

/// A row's label, which gives up its room before the row runs wide.
pub fn label_text(label: impl Into<String>, color: Color) -> El {
    text(label.into()).font(ROW).color(color).truncate().shrink()
}

/// What fills a row between its label and what ends it.
pub fn spacer() -> El {
    el().grow(1.0)
}

/// A row's chevron, for one a submenu hangs off.
pub fn chevron(t: &Look) -> El {
    icon(&crate::icons::CHEVRON_RIGHT, 13.0).color(t.tertiary)
}

/// A tick at a row's end: the choice in force.
pub fn tick(t: &Look) -> El {
    icon(&crate::icons::CHECK, 13.0).color(t.accent)
}

/// A presence dot.
pub fn dot(color: Color, size: f32) -> El {
    col().size(size, size).radius(size / 2.0).fill(color)
}

pub fn separator(t: &Look) -> El {
    el().w_full().h(1.0).my(3.0).fill(t.border)
}

/// A small heading over a group of rows (a count, a section's name).
pub fn heading(t: &Look, label: impl Into<String>) -> El {
    col().px(10.0).pt(6.0).pb(4.0).child(text(label.into()).font(HEADING).color(t.tertiary))
}

/// A popover: `panel` (keyed `key`) placed by `place`, and `extra` (its
/// open submenu, anchored to a row inside it) after it, over a
/// transparent backdrop that takes Escape and closes the topmost layer on
/// a press of either button off them. It arrives from its trigger's side
/// (`motion::pop_in`); it goes at once.
pub fn popover(key: &str, place: Place, panel: El, extra: Option<El>) -> El {
    popover_closing(key, place, panel, extra, Teams::dismiss_top_layer)
}

/// [`popover`] for a menu that isn't a layer (a text field's), which
/// `close` closes.
pub fn popover_closing(key: &str, place: Place, panel: El, extra: Option<El>, close: fn(&mut Teams)) -> El {
    // The panel rides its backdrop in (a child mounted with its parent
    // does, in rune), so the backdrop, transparent, carries the entrance.
    let (dx, dy) = travel(place_side(&place));
    let close_now = move |s: &mut Teams, tx: &mut Tx| {
        // Exits are instant.
        tx.instant();
        close(s);
    };
    let mut backdrop = col()
        .key(format!("{key}-backdrop"))
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .transition(crate::motion::pop_in(dx, dy))
        .modal(false, close)
        .on_drag(move |s: &mut Teams, d: &mut Drag, tx: &mut Tx| on_press_down(d, tx, |tx| close_now(s, tx)))
        .on_secondary_press(move |s: &mut Teams, _, tx| close_now(s, tx));
    let (anchor, side, align, gap) = match place {
        Place::At(x, y) => {
            let point = format!("{key}-point");
            backdrop = backdrop.child(el().key(point.clone()).absolute(x, y).size(0.0, 0.0));
            (point, Side::Bottom, Align::Start, 0.0)
        }
        Place::By { key, side, align, gap } => (key, side, align, gap),
    };
    // A press on the panel itself (its padding) is its own.
    let panel = panel.key(key).on_press(|_: &mut Teams| {}).anchored_fit(anchor, side, align, gap);
    backdrop.child(panel).children(extra)
}

/// The side of its trigger a popover placed by `place` opens toward.
fn place_side(place: &Place) -> Side {
    match place {
        Place::At(..) => Side::Bottom,
        Place::By { side, .. } => *side,
    }
}

/// Where a popover opening toward `side` of its trigger starts, back
/// toward the trigger (the GPUI app's `pop`: a menu under its trigger
/// comes down 4 points).
fn travel(side: Side) -> (f32, f32) {
    let d = crate::motion::POP_TRAVEL;
    match side {
        Side::Bottom => (0.0, -d),
        Side::Top => (0.0, d),
        Side::Right => (-d, 0.0),
        Side::Left => (d, 0.0),
    }
}

/// The topmost layer closed from a press off it, at once: exits are
/// instant.
fn dismiss_now(s: &mut Teams, tx: &mut Tx) {
    tx.instant();
    s.dismiss_top_layer();
}

/// `f` on a press's way down (a drag's first phase: rune's `on_press`
/// waits for the release), for a backdrop that closes on the press.
pub fn on_press_down(d: &Drag, tx: &mut Tx, f: impl FnOnce(&mut Tx)) {
    if d.phase == Phase::Down {
        f(tx);
    }
}

/// A submenu `panel` (keyed `key`) beside the row keyed `row`, as the GPUI
/// app hangs one off its row's right edge, arriving from it.
pub fn submenu(key: &str, row: &str, panel: El) -> El {
    let (dx, dy) = travel(Side::Right);
    panel.key(key).transition(crate::motion::pop_in(dx, dy)).anchored(row, Side::Right, Align::Start, -2.0)
}


/// A dialog: `panel` centred over the dimmed backdrop, which takes Escape
/// and closes the topmost layer when pressed (unless `keep` asks it to
/// close only by the dialog's own buttons). The scrim fades in as the
/// panel rises into place (`motion::modal_in`); both go at once.
pub fn modal(key: &str, panel: El, keep: bool) -> El {
    let t = Look::current();
    // The GPUI app's scrim: padded 24 px but at the top, where its
    // entrance leaves no padding, so the panel rests 12 above the
    // window's middle. The panel rides its scrim in, so the scrim carries
    // the rise too: it reaches `MODAL_RISE` above the window, padded as
    // much at the top, so it covers the window all the way as it rises.
    let rise = crate::motion::MODAL_RISE;
    let backdrop = col()
        .key(format!("{key}-backdrop"))
        .pin(Some(0.0), Some(-rise), Some(0.0), Some(0.0))
        .padding(24.0)
        .pt(rise)
        .center()
        .fill(t.scrim)
        .transition(crate::motion::modal_in())
        .modal(false, Teams::dismiss_top_layer);
    // Over glass, what is behind is blurred as well (T3 Code's backdrop).
    let backdrop = if t.glass { backdrop.backdrop_blur(teams_model::theme::BACKDROP_BLUR) } else { backdrop };
    let backdrop = if keep { backdrop.on_press(|_: &mut Teams| {}) } else { backdrop.on_press_tx(|s: &mut Teams, tx: &mut Tx| dismiss_now(s, tx)) };
    backdrop.child(panel.key(key).on_press(|_: &mut Teams| {}))
}

/// A dialog's panel: `width` wide at most, on the dialog glass, its title
/// and the line under it on top.
pub fn dialog(t: &Look, width: f32, title: impl Into<String>, note: Option<String>) -> El {
    let head = col().px(20.0).pt(16.0).pb(4.0).child(text(title.into()).key("dialog-title").font(TITLE).color(t.text).wrap().w_full());
    let note = note.map(|n| col().px(20.0).pb(10.0).child(text(n).font(NOTE).color(t.tertiary).wrap().w_full()));
    dialog_glass(t, col().role("dialog").w_full().max_w(width).radius(12.0)).child(head).children(note)
}

/// A dialog's button: the primary one on the accent.
pub fn button(t: &Look, key: &str, label: &str, primary: bool) -> El {
    let b = row().key(key).role("button").px(14.0).py(6.0).radius(6.0).cursor(Cursor::Pointer).child(text(label).font(ROW).color(if primary {
        Color::WHITE
    } else {
        t.text
    }));
    if primary { b.fill(t.accent).border(1.0, t.accent) } else { b.border(1.0, t.border).hover(t.overlay) }
}

/// A dialog's row of buttons, at its foot on the right.
pub fn buttons(children: Vec<El>) -> El {
    row().w_full().justify_end().gap(8.0).px(20.0).pt(14.0).pb(16.0).children(children)
}
