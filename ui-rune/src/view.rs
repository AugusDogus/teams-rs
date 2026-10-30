//! The window: the sidebar beside the main pane (its top bar over the open
//! chat with its thread beside it, a channel's Files tab, the Activity
//! view, the calendar or the Recordings view, the chat laid out under
//! them), or the settings page over them, in the user's theme, and an
//! observer's status bar under them; the notice over the main pane's foot
//! (over a call's, while one covers the window); the search palette, the
//! open layers (menus, dialogs, a picture's lightbox) and a text field's
//! menu over it all, and a dragged sidebar row's name over them.
//! The sidebar slides as it folds, and its edge drags.

use rune::{Cursor, Cx, Drag, El, Phase, Tx, col, el, row};
use teams_model::AppView;

use crate::look::Look;
use crate::state::{Pane, Teams};
use crate::{sidebar, status, topbar};

pub fn root(s: &Teams, cx: &mut Cx<Teams>) -> El {
    s.tell_sibling();
    let t = Look::install(&s.m.read().prefs, cx.system_dark());
    // Motion reduced on request (`TEAMS_REDUCED_MOTION`), as the desktop
    // can ask; animations stand still while it is.
    if s.ui.shell.reduced_motion {
        cx.reduced_motion(true);
    }
    s.m.read().media.note_reduced_motion(cx.is_reduced_motion());
    let shell = &s.ui.shell;
    // The window's size, for what is laid out against it.
    let [width, height] = cx.layout_size("root").or_else(|| cx.layout_size("settings")).unwrap_or([1100.0, 760.0]);
    // The settings page is drawn over the window, as the GPUI app's page
    // takes its place; the window stays laid out under it, out of reach,
    // so its lists keep their places (rune forgets a scroll position
    // whose element leaves the tree).
    // What kit overlays the views build (a Select's or a Combobox's list,
    // a PopupList) go into, mounted over everything else (`chrome`).
    let settings = s.ui.settings.page.map(|page| crate::settings::page(s, page, &t, cx, [width, height]));
    let (settings, mut floating) = match settings {
        Some((page, floating)) => (Some(page), floating),
        None => (None, Vec::new()),
    };
    let shown = if shell.collapsed { 0.0 } else { shell.sidebar_w };
    // Under a call's surface (or its pre-join screen) the window takes
    // neither the pointer nor the keyboard, and the notice is drawn over
    // the call (the GPUI app's call has a window of its own, the main
    // window's toast in sight beside it).
    let covered = s.call_drawn_here();
    // The other views are drawn over the chat, which stays laid out
    // under them, unseen and out of reach, so its transcript is where the
    // reader left it on the way back (the GPUI app's list keeps its place;
    // one at its newest follows what arrives meanwhile). A channel's
    // Files tab is drawn over its transcript the same way
    // (`threads::chat_area`).
    let over = match shell.view {
        AppView::Chat => None,
        AppView::Activity => Some(crate::activity::view(s, &t)),
        AppView::Calendar => Some(crate::calendar::view(s, cx)),
        AppView::Recordings => Some(crate::recordings::view(s, width - shown)),
    };
    let chat = crate::threads::chat_area(s, width - shown, &mut floating);
    let chat = if over.is_some() { chat.opacity(0.0).inert() } else { chat };
    let body = col()
        .key("views")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(chat)
        .children(over.map(|view| view.pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))));
    let main = col()
        .key("main")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .fill(t.canvas)
        .child(topbar::view(s, &t, &mut floating))
        .child(body)
        // Under the lightbox the notice is the lightbox's, over its
        // backdrop; under a call's surface, the surface's.
        .children((s.ui.layers.lightbox.is_none() && !covered).then(|| crate::notice::view(s, notice_foot(s, cx))).flatten());
    // The sidebar keeps its width inside a column whose width slides, so
    // its rows don't re-wrap as it folds; the column paints its surface.
    let slot = col()
        .key("sidebar-slot")
        .w(shown)
        .h_full()
        .fill(t.sidebar)
        .clip_rounded(0.0)
        .child(sidebar::view(s, &t));
    let under = covered || settings.is_some();
    let (slot, main) = if under { (slot.inert(), main.inert()) } else { (slot, main) };
    let window = row()
        .key("root")
        .w_full()
        .fill(t.canvas)
        .child(slot)
        .child(main)
        .children((!shell.collapsed && !under).then(|| resize_handle(shell.sidebar_w)))
        .children(settings.map(|page| page.pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))))
        // Files dropped off every pane (the sidebar, a pane's margin) stage
        // on the main chat, whose drop zone shows meanwhile (the GPUI
        // app's root `on_drop` and `on_drag_move`).
        .on_drop_files(|s: &mut Teams, files, _| s.drop_files(Pane::Main, files))
        .on_drop_hover(|s: &mut Teams, over, _| s.light_drop_zone(Pane::Main, over));
    // An observer says so along the bottom; offline (scenes, snaps) there
    // is no bar.
    let whole = match status::view(&s.m.read().status) {
        None => window.h_full(),
        Some(bar) => col().key("window").w_full().h_full().fill(t.canvas).child(window.grow(1.0).min_h(0.0)).child(bar),
    };
    // A call's surface covers the window, the notice over it; the
    // palette replaces nothing: it floats over them, under the layers; a
    // call ringing has its card over those, as the GPUI app's global
    // overlays come last; a sidebar row being dragged has its name over
    // everything, an autoscroll's cursor layer is over that, and the kit
    // overlays the views built over that.
    let call = crate::call::view::view(s, [width, height], &mut floating);
    whole
        .children(call)
        .children((covered && s.ui.layers.lightbox.is_none()).then(|| crate::notice::view(s, notice_foot(s, cx))).flatten())
        .children(crate::palette::view(s))
        .children(crate::layers::view(s, [width, height]))
        .children(crate::menus::field::view(s))
        .children(crate::call::view::ringing(s))
        .children(crate::mcp::approval_card(s))
        .children(crate::sidebar_drag::ghost(s, cx))
        .children(crate::autoscroll::overlay(s))
        // Last, over all of it, as `rune_kit::root` mounts them.
        .children(floating)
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

/// How far up the main pane's foot the notice sits: over the composer
/// when the open chat shows one, and over the composer's own toast (a
/// send that failed) while that shows, as the composer's toast sits over
/// the box; over a call, above its control bar.
fn notice_foot(s: &Teams, cx: &mut Cx<Teams>) -> f32 {
    const GAP: f32 = 12.0;
    if s.call_drawn_here() {
        return if s.m.read().call.call.is_some() { crate::call::view::BAR_H + GAP } else { GAP };
    }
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
