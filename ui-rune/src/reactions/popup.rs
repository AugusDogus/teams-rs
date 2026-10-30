//! The conversation's popups on rune-kit's tokens, where the kit has none
//! that fits (`docs/app.md`'s Rune gaps): the emoji and GIF pickers and
//! the lists of who reacted and who has seen a message on the kit's
//! raised popover surface (G6), the backdrops our menus and pickers sit
//! over, which close them on a press off them (G1 to G5), and the kit's
//! overlay entrance for a popup placed in its row rather than anchored.
//! What `menu.rs` and `float.rs` drew these with arrived from its trigger
//! (`motion::pop_in`); these move as the kit's own do (decision 5).

use rune::{Align, Drag, El, PointerPress, Side, Transition, Tx, Vec2, col, el};

use crate::chrome;
use crate::layers::Layer;
use crate::look::Look;
use crate::menu::Place;
use crate::state::Teams;

/// `e`, `radius` round, on what a picker or a hover list floats on: the
/// glass while glass is on (`chrome::floating`), else the kit's raised
/// popover surface (`chrome::raised`: its raised fill, a half-strength
/// edge and the medium shadow).
pub fn surface(t: &Look, e: El, radius: f32) -> El {
    if t.glass { chrome::floating(t, e.radius(radius)) } else { chrome::raised(&t.kit, e, radius) }
}

/// The kit's overlay entrance on a popup placed where it is drawn (not by
/// an anchor's key: `chrome::raised_in` does those): a fade and a 0.96
/// scale from `origin`, its unit point nearest what opened it, on the
/// overlay spring; none at all in a hover list's instant window.
pub fn entrance(t: &Look, e: El, origin: Vec2, instant: bool) -> El {
    if instant { e.transition(chrome::instant()) } else { e.transition(Transition::scale_anchor(0.96, origin)).motion(t.kit.motion.overlay) }
}

/// `content` beside the element keyed `anchor` (drawn before it), on
/// `side`, `gap` points off, with the kit's overlay entrance from the
/// anchor's side, as `chrome::raised_in` but at its own height: a picker's
/// grid is as tall as the GPUI app's, and flips to the other side rather
/// than being cut to the room on one (`El::anchored`, not `anchored_fit`).
pub fn raised_at(t: &Look, content: El, anchor: &str, side: Side, align: Align, gap: f32) -> El {
    let along = match align {
        Align::Start => 0.0,
        Align::Center => 0.5,
        Align::End => 1.0,
    };
    let origin = match side {
        Side::Top => Vec2::new(along, 1.0),
        Side::Bottom => Vec2::new(along, 0.0),
        Side::Left => Vec2::new(1.0, along),
        Side::Right => Vec2::new(0.0, along),
    };
    content.anchored(anchor, side, align, gap).transition(Transition::scale_anchor(0.96, origin)).motion(t.kit.motion.overlay)
}

/// A picker `panel` (anchored, with its entrance) over a transparent
/// backdrop keyed `key` the size of the window: a press off the panel,
/// either button, closes `layer` on the press itself (the GPUI app's
/// popovers close "for snappiness" then), at once; a press on the panel
/// is its own. The keyboard isn't held (a picker is no modal): Escape
/// reaches the window's chain, which closes the topmost layer.
pub fn picker_backdrop(key: &str, layer: Layer, panel: El) -> El {
    let close = move |s: &mut Teams, tx: &mut Tx| {
        tx.instant();
        s.close_layer(layer);
    };
    col()
        .key(key)
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .transition(chrome::instant())
        .on_drag(move |s: &mut Teams, d: &mut Drag, tx: &mut Tx| crate::menu::on_press_down(d, tx, |tx| close(s, tx)))
        .on_secondary_press(move |s: &mut Teams, _: PointerPress, tx: &mut Tx| close(s, tx))
        .child(panel.on_press(|_: &mut Teams| {}))
}

/// A menu of ours, `panel` (`chrome::menu`, keyed `key`), placed by
/// `place` over a transparent backdrop that holds the keyboard (a rune
/// modal: Escape closes the topmost layer) and closes it on a press of
/// either button off the panel, on the press itself. As a kit menu, it is
/// there the next frame with no entrance; it goes at once, as every exit.
pub fn menu_popover(key: &str, place: Place, panel: El) -> El {
    let close = |s: &mut Teams, tx: &mut Tx| {
        tx.instant();
        s.dismiss_top_layer();
    };
    let mut backdrop = col()
        .key(format!("{key}-backdrop"))
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .transition(chrome::instant())
        .modal(false, Teams::dismiss_top_layer)
        .on_drag(move |s: &mut Teams, d: &mut Drag, tx: &mut Tx| crate::menu::on_press_down(d, tx, |tx| close(s, tx)))
        .on_secondary_press(move |s: &mut Teams, _: PointerPress, tx: &mut Tx| close(s, tx));
    let (anchor, side, align, gap) = match place {
        Place::At(x, y) => {
            let point = format!("{key}-point");
            backdrop = backdrop.child(el().key(point.clone()).absolute(x, y).size(0.0, 0.0));
            (point, Side::Bottom, Align::Start, 0.0)
        }
        Place::By { key, side, align, gap } => (key, side, align, gap),
    };
    backdrop.child(panel.key(key).transition(chrome::instant()).anchored_fit(anchor, side, align, gap))
}
