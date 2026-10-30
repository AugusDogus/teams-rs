//! The window: the sidebar beside the main chat pane, on Waku's dark canvas,
//! and an observer's status bar under them.

use rune::{Cx, El, col, el, row};

use crate::look::Look;
use crate::state::{Pane, Teams};
use crate::{sidebar, status, transcript};

pub fn root(s: &Teams, _: &mut Cx<Teams>) -> El {
    let t = Look::current();
    let main = row()
        .key("root")
        .w_full()
        .fill(t.canvas)
        .child(sidebar::view(s))
        .child(el().w(1.0).h_full().fill(t.border))
        .child(transcript::view(s, Pane::Main));
    // An observer says so along the bottom; offline (scenes, snaps) there
    // is no bar.
    match status::view(&s.m.status) {
        None => main.h_full(),
        Some(bar) => col().key("window").w_full().h_full().fill(t.canvas).child(main.grow(1.0).min_h(0.0)).child(bar),
    }
}
