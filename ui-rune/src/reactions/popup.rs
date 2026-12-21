//! The conversation's popups on rune-kit's tokens, where the kit has none
//! that fits (`docs/app.md`'s Rune gaps): the emoji and GIF pickers and
//! the lists of who reacted and who has seen a message on the kit's
//! raised popover surface (G6), the backdrop our pickers sit over, which
//! closes them on a press off it (G1 to G5; our menus are placed by
//! `menus::popover`), and the kit's
//! overlay entrance for a popup placed in its row rather than anchored.
//! They move as the kit's own do, not as the GPUI app's popovers, which
//! arrive from their trigger (decision 5).

use rune::{Align, Drag, El, PointerPress, Side, Transition, Tx, Vec2, col};
use rune_kit::{ControlSize, ListRow};

use crate::chrome;
use crate::layers::Layer;
use crate::look::Look;
use crate::media::{Media, Pic};
use crate::state::Teams;

/// The same selectable, streamer-safe names appear over receipts and reactions.
pub fn person_row(id: &str, name: &str, name_key: &str, media: &Media, t: &Look) -> El {
    let picture = media.picture(&Pic::Avatar(id.to_owned()));
    let title = t.selectable_name(name).key(name_key.to_owned());
    ListRow::new(t.shown(name))
        .key(format!("person-{id}"))
        .control_size(ControlSize::Mini)
        .leading(crate::avatar::person(name, id, picture.as_ref(), 18.0))
        .title_with(move |font, ink| title.font(font).color(ink).wrap().wrap_anywhere())
        .build(&t.kit)
        // The popup sizes to its rows. A full-width row collapses to the header width.
        .w(196.0)
}

/// `e`, `radius` round, on what a picker or a hover list floats on: the
/// glass while glass is on (`chrome::floating`), else the kit's raised
/// popover surface (`rune_kit::popover::raised`: its raised fill, a
/// half-strength edge and the medium shadow).
pub fn surface(t: &Look, e: El, radius: f32) -> El {
    if t.glass { chrome::floating(t, e.radius(radius)) } else { rune_kit::popover::raised(&t.kit, e, radius) }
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
    content.anchored(anchor, side, align, gap).transition(Transition::scale_anchor(0.96, chrome::anchor_origin(side, align))).token_motion(t.kit.motion.overlay)
}

/// A picker `panel` (anchored, with its entrance) over a transparent
/// backdrop keyed `key` the size of the window: a press off the panel,
/// either button, closes `layer` on the press itself (the GPUI app's
/// popovers close "for snappiness" then), at once; a press on the panel
/// is its own. When `modal` is false the keyboard isn't held (Escape
/// reaches the window's chain, which closes the topmost layer); when
/// `modal` is true (opened over a modal dialog such as Forward) the
/// backdrop takes modal scope so clicks and focus stay inside the picker
/// instead of falling through to the dialog underneath.
pub fn picker_backdrop(key: &str, layer: Layer, panel: El, modal: bool) -> El {
    let close = move |s: &mut Teams, tx: &mut Tx| {
        tx.instant();
        s.close_layer(layer);
    };
    let mut backdrop = col()
        .key(key)
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .transition(chrome::instant())
        .on_drag(move |s: &mut Teams, d: &mut Drag, tx: &mut Tx| crate::menus::on_press_down(d, tx, |tx| close(s, tx)))
        .on_secondary_press(move |s: &mut Teams, _: PointerPress, tx: &mut Tx| close(s, tx))
        .child(panel.on_press(|_: &mut Teams| {}).cursor(rune::Cursor::Default));
    if modal {
        backdrop = backdrop.modal_tx(false, close).modal_scope("interaction-scope");
    }
    backdrop
}
