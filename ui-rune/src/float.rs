//! What floats over the window is drawn on: the glass (the GPUI app's
//! `Theme::glass`: the composer's surface, its outline, the blur behind,
//! a drop shadow and in the dark a hair of light along the top), a menu's
//! panel and rows (`src/ui/menu.rs`), and a popover's transparent backdrop
//! (`Overlay::popover`), for the pickers, the picture's menu, the toast and
//! the lists over reactions.

use rune::{Cursor, Drag, El, PointerPress, TextStyle, Tx, col, el, text};

use crate::layers::Layer;
use crate::look::Look;
use crate::state::Teams;

/// A menu row's label.
#[allow(dead_code)] // No caller since the kit look (Lane B); Lane Z deletes it.
pub const MENU_TEXT: TextStyle = TextStyle::new(13.0, 400.0).lh(18.0);

/// `el` on the glass, or the Kit's floating surface while glass is off
/// ([`crate::menu::glass`]).
pub fn glass(el: El, t: &Look) -> El {
    crate::chrome::floating(t, el)
}

/// `panel` over a transparent backdrop the size of the window, as the
/// GPUI app's popovers float: a press anywhere off the panel, either
/// button, closes `layer` (on the press itself, as `menu::popover`'s);
/// one on the panel stays the panel's. The keyboard isn't held (a
/// popover is no modal): Escape reaches the window's chain, which closes
/// the topmost layer. It arrives as the GPUI app's popovers do, coming
/// down 4 points (`motion::pop_in`, the backdrop carrying the panel in),
/// and goes at once.
#[allow(dead_code)] // No caller since the kit look (Lane B); Lane Z deletes it.
pub fn popover(key: &str, layer: Layer, panel: El) -> El {
    col()
        .key(key)
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .transition(crate::motion::pop_in(0.0, -crate::motion::POP_TRAVEL))
        .on_drag(move |s: &mut Teams, d: &mut Drag, tx: &mut Tx| {
            crate::menu::on_press_down(d, tx, |tx| {
                tx.instant();
                s.close_layer(layer);
            })
        })
        .on_secondary_press(move |s: &mut Teams, _: PointerPress, tx: &mut Tx| {
            tx.instant();
            s.close_layer(layer);
        })
        .child(panel.on_press(|_: &mut Teams| {}))
}

/// A menu's panel: padded, on the glass.
#[allow(dead_code)] // No caller since the kit look (Lane B); Lane Z deletes it.
pub fn menu_panel(t: &Look) -> El {
    glass(col().padding(4.0).gap(1.0).radius(8.0), t)
}

/// A menu's row, labelled: padded, lit under the pointer. Handlers go on
/// the result.
#[allow(dead_code)] // No caller since the kit look (Lane B); Lane Z deletes it.
pub fn menu_row(key: impl Into<String>, label: &str, t: &Look) -> El {
    el().key(key)
        .px(10.0)
        .py(5.0)
        .radius(6.0)
        .cursor(Cursor::Pointer)
        .hover(t.overlay)
        .child(text(label).font(MENU_TEXT).color(t.text))
}
