//! The window: the sidebar beside the main chat pane, on Waku's dark canvas.

use rune::{Cx, El, el, row};

use crate::look::Look;
use crate::state::{Pane, Teams};
use crate::{sidebar, transcript};

pub fn root(s: &Teams, _: &mut Cx<Teams>) -> El {
    let t = Look::current();
    row()
        .key("root")
        .w_full()
        .h_full()
        .fill(t.canvas)
        .child(sidebar::view(s))
        .child(el().w(1.0).h_full().fill(t.border))
        .child(transcript::view(s, Pane::Main))
}
