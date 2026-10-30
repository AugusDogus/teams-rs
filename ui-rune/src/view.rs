//! The window: the sidebar beside the main pane (its top bar over the open
//! chat with its thread beside it, a channel's Files tab, the Activity
//! view, or a note for a view not drawn yet), in the user's theme, and
//! an observer's status bar under them; the notice over the main pane's
//! foot; the search palette and the open layers (menus, dialogs, a
//! picture's lightbox) over it all, and a dragged sidebar row's name over
//! them.
//! The sidebar slides as it folds, and its edge drags.

use rune::{Cursor, Cx, Drag, El, Phase, Tx, col, el, row, text};
use teams_model::AppView;

use crate::look::{self, Look};
use crate::state::{Pane, Teams};
use crate::{grain, sidebar, status, topbar};

pub fn root(s: &Teams, cx: &mut Cx<Teams>) -> El {
    let t = Look::install(&s.m.prefs, cx.system_dark());
    // Animations stand still while motion is reduced.
    s.m.media.note_reduced_motion(cx.is_reduced_motion());
    let shell = &s.ui.shell;
    // The window's size, for how many tiles of grain each surface takes.
    let [width, height] = cx.layout_size("root").or_else(|| cx.layout_size("settings")).unwrap_or([1100.0, 760.0]);
    // Settings replace the window's content, as the GPUI app's page does.
    // An agent waiting to be let in is asked over everything, the
    // settings page too.
    if let Some(page) = s.ui.settings.page {
        return crate::settings::window(s, page, &t, cx, [width, height]).children(crate::mcp::approval_card(s));
    }
    let shown = if shell.collapsed { 0.0 } else { shell.sidebar_w };
    let body = match shell.view {
        // A channel's Files tab is drawn over its transcript while it
        // shows (`threads::chat_area`).
        AppView::Chat => crate::threads::chat_area(s, width - shown),
        AppView::Activity => crate::activity::view(s, &t),
        AppView::Calendar => crate::calendar::view(s, cx),
        view => not_yet(view, &t),
    };
    let main = col()
        .key("main")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .fill(t.canvas)
        .child(grain::layer(width - shown, height))
        .child(topbar::view(s, &t))
        .child(body)
        // Under the lightbox the notice is the lightbox's, over its
        // backdrop.
        .children(s.ui.layers.lightbox.is_none().then(|| crate::notice::view(s, notice_foot(s, cx))).flatten());
    // The sidebar keeps its width inside a column whose width slides, so
    // its rows don't re-wrap as it folds; the column paints its surface.
    let slot = col()
        .key("sidebar-slot")
        .w(shown)
        .h_full()
        .fill(t.sidebar)
        .clip_rounded(0.0)
        .child(grain::layer(shell.sidebar_w, height))
        .child(sidebar::view(s, &t));
    // Under a call's surface (or its pre-join screen) the window takes
    // neither the pointer nor the keyboard.
    let covered = s.call_shown();
    let (slot, main) = if covered { (slot.inert(), main.inert()) } else { (slot, main) };
    let window = row()
        .key("root")
        .w_full()
        .fill(t.canvas)
        .child(slot)
        .child(main)
        .children((!shell.collapsed && !covered).then(|| resize_handle(shell.sidebar_w)));
    // An observer says so along the bottom; offline (scenes, snaps) there
    // is no bar.
    let whole = match status::view(&s.m.status) {
        None => window.h_full(),
        Some(bar) => col().key("window").w_full().h_full().fill(t.canvas).child(window.grow(1.0).min_h(0.0)).child(bar),
    };
    // A call's surface covers the window; the palette replaces nothing:
    // it floats over them, under the layers; a sidebar row being dragged
    // has its name over everything.
    whole
        .children(crate::call::view::view(s, [width, height]))
        .children(crate::palette::view(s))
        .children(crate::layers::view(s, [width, height]))
        .children(crate::mcp::approval_card(s))
        .children(crate::sidebar_drag::ghost(s, cx))
}

/// The strip along the sidebar's edge that drags it, between the GPUI
/// app's limits; the width is kept when the drag ends.
pub(crate) fn resize_handle(width: f32) -> El {
    el().key("sidebar-resize")
        .w(8.0)
        .pin(Some(width - 4.0), Some(0.0), None, Some(0.0))
        .cursor(Cursor::ResizeColumn)
        .on_drag(|s: &mut Teams, d: &mut Drag, _: &mut Tx| match d.phase {
            Phase::Down => d.data = s.ui.shell.sidebar_w,
            Phase::Move => s.drag_sidebar(d.data, d.dx),
            Phase::Up if d.cancelled() => s.ui.shell.sidebar_w = d.data,
            Phase::Up => s.sidebar_drag_ended(),
        })
}

/// A view this build doesn't draw yet.
/// How far up the main pane's foot the notice sits: over the composer
/// when the open chat shows one, and over the composer's own toast (a
/// send that failed) while that shows, as the composer's toast sits over
/// the box.
fn notice_foot(s: &Teams, cx: &mut Cx<Teams>) -> f32 {
    const GAP: f32 = 12.0;
    if s.ui.shell.view != AppView::Chat || s.open_id(Pane::Main).is_none() || s.ui.files.is_some() {
        return GAP;
    }
    let composer = cx.layout_size(&crate::composer::key_path(Pane::Main)).map_or(0.0, |[_, h]| h);
    let toast = match &s.composer(Pane::Main).toast {
        Some(_) => cx.layout_size("toast").map_or(0.0, |[_, h]| h + 8.0),
        None => 0.0,
    };
    composer + GAP + toast
}

fn not_yet(view: AppView, t: &Look) -> El {
    let what = match view {
        AppView::Activity => "Activity",
        AppView::Calendar => "The calendar",
        AppView::Recordings => "Recordings",
        AppView::Chat => "This view",
    };
    let note = text(format!("{what} isn't drawn in this build yet; teams-client has it.")).font(look::NOTE).color(t.tertiary);
    col().key("view-placeholder").w_full().grow(1.0).min_h(0.0).center().child(note)
}
