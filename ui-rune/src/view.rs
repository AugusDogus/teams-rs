//! The window: the teams rail and rune-kit's `SplitView`, with the
//! sidebar beside a flat main pane, whose
//! toolbar band is the top bar (`topbar.rs`) over the open chat with its
//! thread beside it, a channel's Files tab, the Activity view, the
//! calendar or the Recordings view, the chat laid out under them; or the
//! settings page over it all, in the user's theme, and an observer's
//! status bar under it; the notice over the main card's foot (over a
//! call's, while one covers the window); the search palette, the open
//! layers (menus, dialogs, a picture's lightbox) and a text field's menu
//! over it all, and a dragged sidebar row's name over them.
//! The pane folds and unfolds on the kit's disclosure spring (its toggle,
//! Ctrl+Shift+B, Ctrl+E), and its edge drags (`shell.rs` keeps the width).

use rune::{Cursor, Cx, Drag, El, Phase, Tx, col, el, row};
use rune_kit::shell::{SplitView, TOOLBAR_HEIGHT};
use teams_model::AppView;

use crate::look::Look;
use crate::state::{Pane, Teams};
use crate::{sidebar, status, topbar, window_frame};

/// The sidebar's control and row inset, matching GPUI's `GUTTER`.
pub(crate) const PANE_PAD: f32 = 12.0;

pub(crate) fn window_appearance(s: &Teams, cx: &mut Cx<Teams>) -> std::rc::Rc<Look> {
    // The hand over what a press works (a button, a row, a tab), as the
    // GPUI app showed it: deadbolt's rule of no pointer cursors was this
    // window's until Augie missed the hand (2026-12-09). What takes a
    // press only to keep it from what is under it says so with
    // `chrome::own_press`, and keeps the arrow.
    cx.press_cursor(Cursor::Pointer);
    let model = s.m.read();
    s.ui.transcript.discard_stale(&model);
    let prefs = &model.prefs;
    let zoom = f32::from(prefs.interface_zoom()) / 100.0;
    #[cfg(target_arch = "wasm32")]
    let zoom = zoom * crate::web::scale(s.ui.web.width);
    cx.zoom(zoom);
    if prefs.reduce_motion || s.ui.shell.reduced_motion {
        cx.reduced_motion(true);
    }
    crate::composer::note_scale(cx.env().scale);
    crate::media::anim::note_scale(cx.env().scale);
    model.media.note_reduced_motion(cx.is_reduced_motion());
    let look = Look::install(prefs, cx.system_dark());
    look.note_display(cx.env().scale, cx.is_reduced_motion());
    look
}

pub fn root(s: &Teams, cx: &mut Cx<Teams>) -> El {
    s.tell_sibling();
    let t = window_appearance(s, cx);
    // Rune’s help style is window-wide. Give only the update preview extra room.
    #[cfg(all(feature = "desktop-launch", not(feature = "canary")))]
    if s.ui.settings.update_focused || s.ui.settings.update_hovered {
        cx.help_look(rune::HelpLook::system(t.dark).on_focus(s.ui.settings.update_focused)
            .fill(t.raised).ink(t.text).ring(1.0, t.border_strong).radius(9.0)
            .padding(12.0, 10.0).row_gap(6.0).gap(8.0).max_width(Some(340.0)));
    }
    let shell = &s.ui.shell;
    // Use the viewport on the first frame, then the root inside the Linux resize edges.
    let [width, height] = cx.layout_size("root").unwrap_or_else(|| cx.window_size().into());
    #[cfg(target_arch = "wasm32")]
    let compact = crate::web::compact(s.ui.web.width);
    #[cfg(not(target_arch = "wasm32"))]
    let compact = false;
    let show_spaces = !compact && !s.m.read().prefs.teams_in_sidebar.unwrap_or(false);
    let rail = if show_spaces { crate::spaces::WIDTH } else { 0.0 };
    let drawer = shell.layout_sidebar(width - rail, compact);
    let main_w = width - rail - if drawer { 0.0 } else { shell.pane.shown_width() };
    // Keep the window laid out behind Settings so Rune retains each list's scroll position.
    // What kit overlays the views build (a Select's or a Combobox's list,
    // a PopupList) go into, mounted over everything else (`chrome`).
    let settings = s.ui.settings.page.map(|page| crate::settings::page(s, page, [width, height], &t));
    let (settings, mut floating) = match settings {
        Some((page, floating)) => (Some(page), floating),
        None => (None, Vec::new()),
    };
    // Under a call's surface (or its pre-join screen) the window takes
    // neither the pointer nor the keyboard, and the notice is drawn over
    // the call (the GPUI app's call has a window of its own, the main
    // window's toast in sight beside it).
    let covered = s.call_drawn_here();
    // The new-event form stays open on a validation or save error. Keep
    // its notice above the modal and within reach, as for a call.
    let notice_over_window = covered || s.ui.layers.new_event_form.is_some();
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
        AppView::Recordings => Some(crate::recordings::view(s, main_w)),
    };
    // The chat's own overlays (a box's mention list) go up only while the
    // chat is seen and takes input: not under another view, the settings
    // page or a call's surface.
    let mut chat_floating = Vec::new();
    let chat = crate::threads::chat_area(s, main_w, &mut chat_floating);
    let chat_visible = over.is_none() && settings.is_none() && !covered && s.ui.files.is_none() && !shell.drawer_open();
    if chat_visible {
        floating.extend(chat_floating);
    }
    let chat = if over.is_some() { chat.opacity(0.0).inert() } else { chat };
    let body = col()
        .key("views")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .child(chat)
        .children(over.map(|view| view.pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))));
    // The card's content under its toolbar band; the notice over its foot
    // (under the lightbox the notice is the lightbox's, over its backdrop;
    // under a call's surface, the surface's). No ground of its own: the
    // card's is the canvas, and one here would cover the card's edge,
    // which it fills to.
    let main = col()
        .key("main")
        .w_full()
        .h_full()
        .child(rune_kit::Divider::horizontal().build(&t.kit))
        .child(body)
        .children((settings.is_none() && s.ui.layers.lightbox.is_none() && !notice_over_window).then(|| main_notice(s, cx)).flatten());
    let mut bar_floating = Vec::new();
    let inset = (cx.chrome_insets().leading - rail).max(0.0);
    // The kit reserves a drag band above the sidebar's content. On Linux
    // the search starts at the top instead. Keep the band on macOS where
    // the search would overlap native traffic lights.
    let sidebar_top = if inset > 0.0 { 0.0 } else { -TOOLBAR_HEIGHT };
    // The shared account bar always occupies one row under both lists.
    let footer_h = sidebar::FOOTER_HEIGHT;
    let panel = || {
        let side = sidebar::view(s, &t);
        if show_spaces { side.pb(footer_h) } else { side.child(sidebar::footer(s, &t, shell.sidebar_w()).w_full()) }
    };
    // The root already paints the same ground. Keep both fills when
    // the palette is translucent and the second coat changes the colour.
    let split = SplitView::new(main);
    let split = if t.sidebar.a == 1.0 { split.no_background() } else { split };
    let split = if drawer {
        split
    } else {
        let side = col().child(panel().pin(Some(0.0), Some(sidebar_top), Some(0.0), Some(0.0)));
        split.sidebar(&shell.pane, |s: &mut Teams| &mut s.ui.shell.pane, side)
            .main_min_width(crate::shell::MIN_MAIN)
    };
    let split_kit;
    let split_k = if window_frame::backs_main(s, cx, &t) && t.kit.c.bg_base == t.canvas {
        // The window frame already paints the opaque canvas beneath the main pane.
        let mut kit = t.kit.clone();
        kit.c.bg_base = rune::Color::TRANSPARENT;
        split_kit = kit;
        &split_kit
    } else {
        &t.kit
    };
    let split = split
        .toolbar(topbar::view(s, &t, main_w, cx, &mut bar_floating))
        .toolbar_in_panel()
        .flat_main(true)
        .hide_sidebar_toggle()
        .titlebar_inset(inset)
        .reduced_motion(cx.is_reduced_motion())
        .build(split_k);
    let overlay = shell.drawer_open().then(|| {
        let close = el().key("sidebar-dismiss").grow(1.0).h_full().fill(rune::Color::BLACK.alpha(0.5))
            .role("button").label("Hide sidebar")
            .on_press(|s: &mut Teams, tx: &mut Tx| s.set_sidebar_collapsed(true, tx));
        let panel = panel().w(shell.sidebar_w()).h_full().pt(if inset > 0.0 { TOOLBAR_HEIGHT } else { 0.0 });
        row().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).child(panel).child(close)
    });
    let split = if overlay.is_some() { split.inert() } else { split };
    let split = col().w_full().h_full().child(split).children(overlay);
    let under = covered || settings.is_some();
    if !under && !shell.drawer_open() {
        floating.extend(bar_floating);
    }
    let split = if show_spaces {
        // The split clips its contents at the rail. Keep the shared footer
        // outside it and leave room for the last tile in the scrolling rail.
        let spaces = crate::spaces::view(s, &t).pb(if shell.collapsed() { 0.0 } else { footer_h });
        let footer = (!drawer || shell.drawer_open()).then(|| {
            let width = rail + shell.sidebar_w();
            let footer = sidebar::footer(s, &t, width).w(width)
                .pin(Some(if shell.collapsed() { -width } else { 0.0 }), None, None, Some(0.0))
                .motion(t.kit.motion.disclosure);
            if shell.collapsed() { footer.inert().a11y_hidden() } else { footer }
        });
        row().w_full().h_full().child(spaces).child(col().grow(1.0).min_w(0.0).h_full().child(split)).children(footer)
    } else {
        split
    };
    let split = if under { split.inert() } else { split };
    let window = col()
        .key("root")
        .w_full()
        .child(split)
        .children(settings.map(|page| page.pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))));
    let window = if window_frame::backs_main(s, cx, &t) {
        window
    } else {
        window.fill(t.sidebar)
    };
    // A drop on the sidebar or a margin belongs to the chat only while it is visible.
    let window = if chat_visible && !s.modal_open() && s.ui.forward.is_none() {
        window.on_drop_files(|s: &mut Teams, files, _| s.drop_files(Pane::Main, files))
            .on_drop_hover(|s: &mut Teams, over, _| s.light_drop_zone(Pane::Main, over))
    } else { window };
    // An observer says so along the bottom; offline (scenes, snaps) there
    // is no bar.
    let whole = match status::view(&s.m.read().status) {
        None => window.h_full(),
        Some(bar) => {
            let outer = col().key("window").w_full().h_full();
            // The frame, sidebar and status bar already cover the opaque window.
            let outer = if window_frame::backs_main(s, cx, &t) {
                outer
            } else if t.sidebar.a == 1.0 {
                outer.border(window_frame::EDGE, t.sidebar)
            } else {
                outer.fill(t.sidebar)
            };
            outer.child(window.grow(1.0).min_h(0.0)).child(bar)
        }
    };
    // A call's surface covers the window, the notice over it; the
    // palette replaces nothing: it floats over them, under the layers;
    // the kit overlays the views built over those; a call ringing and an
    // agent asking to sign in have their cards over all of it, as the
    // GPUI app's global overlays come last (an open list's press-off
    // scrim never takes the press meant for Accept or Allow); a sidebar
    // row being dragged has its name over everything, and an autoscroll's
    // cursor layer is over that.
    let call = crate::call::view::view(s, [width, height], cx, &mut floating);
    // Call controls can remain actionable above their own setup dialog.
    let call_menus = if s.ui.layers.matting_setup.is_some() && s.call_popover().is_some() {
        std::mem::take(&mut floating)
    } else {
        Vec::new()
    };
    if s.settings_open() && !s.ui.settings.toasts.is_empty() {
        anomaly_rune_ui::ToastOverlay::new(&s.ui.settings.toasts, |s: &mut Teams| &mut s.ui.settings.toasts)
            .mount(t.paint(), cx, &mut floating);
    }
    let interaction = whole
        .children(call)
        .children(crate::palette::view(s))
        .children(crate::calendar::find::view(s, &t))
        .children(crate::calendar::help::view(s, &t, width))
        .children(crate::forward::view(s, &t, height))
        .children(crate::layers::view(s, [width, height], call_menus, cx))
        .children(crate::menus::field::view(s, [width, height]))
        .children(floating);
    let prejoin_controls = (s.call_drawn_here() && s.m.read().call.call.is_none() && s.m.read().call.prejoin.is_some())
        .then(|| window_frame::buttons(s, cx, &t))
        .flatten()
        .map(|controls| controls.pin(None, Some(11.0), Some(12.0), None));
    let interaction = col().key("interaction-scope").w_full().h_full().child(interaction);
    let content = col().w_full().h_full().child(interaction)
        .children(prejoin_controls)
        .children((notice_over_window && s.ui.layers.lightbox.is_none()).then(|| main_notice(s, cx)).flatten())
        .children(crate::call::view::ringing(s))
        .children(crate::mcp::approval_card(s))
        .children(crate::sidebar_drag::ghost(s, cx))
        .children(crate::autoscroll::overlay(s));
    window_frame::wrap(s, cx, &t, content)
}

/// A strip `width` points from the dialog's left that drags the sidebar's
/// width from outside its pane (the settings page's list, which is drawn
/// at it), between the GPUI app's limits, as `SplitView`'s grip drags the
/// pane's own edge: the width is kept once the drag ends
/// (`Teams::sidebar_poll` waits for it), and a double-click returns the
/// GPUI app's width. Unlike the grip's, a drag here never folds the
/// sidebar away: the settings page's list is drawn at
/// its width.
pub(crate) fn resize_handle(width: f32) -> El {
    el().key("sidebar-resize")
        .w(8.0)
        .pin(Some(width - 4.0), Some(0.0), None, Some(0.0))
        .cursor(Cursor::ResizeColumn)
        .on_drag(|s: &mut Teams, d: &mut Drag, tx: &mut Tx| match d.phase {
            Phase::Down => {
                d.data = s.ui.shell.sidebar_w();
                s.ui.shell.edge_drag = true;
            }
            Phase::Move => {
                tx.instant();
                s.ui.shell.edge_drag = true;
                s.drag_sidebar(d.data, d.dx);
            }
            Phase::Up => {
                if d.cancelled() {
                    s.ui.shell.pane.set_width(d.data);
                }
                s.ui.shell.edge_drag = false;
            }
        })
        .on_double_press(|s: &mut Teams| s.ui.shell.pane.reset_width())
        // A release lost to the window's losing focus ends the drag too.
        .on_window_focus(|s: &mut Teams, focused, _| {
            if !focused {
                s.ui.shell.edge_drag = false;
            }
        })
}

/// Center over the visible composer, clear of its own toast and any
/// adjacent panel. A call or modal uses the entire window instead.
fn main_notice(s: &Teams, cx: &mut Cx<Teams>) -> Option<El> {
    const GAP: f32 = 12.0;
    s.ui.menus.notice.as_ref()?;
    if s.call_drawn_here() {
        let bar = if s.m.read().call.call.is_some() { crate::call::view::BAR_H } else { 0.0 };
        return crate::notice::view(s, bar + GAP);
    }
    if s.ui.layers.new_event_form.is_some() {
        return crate::notice::view(s, GAP);
    }
    let pane = if s.transcript_drawn(Pane::Main) {
        Pane::Main
    } else if s.transcript_drawn(Pane::Thread) {
        Pane::Thread
    } else {
        return crate::notice::view(s, GAP);
    };
    let Some([width, height]) = cx.layout_size(&crate::composer::key_path(pane)) else {
        return crate::notice::view(s, GAP);
    };
    let right = cx.layout_size("chat-area").map_or(0.0, |[area, _]| (area - width).max(0.0));
    let toast = match &s.composer(pane).toast {
        Some(_) => cx.layout_size("toast").map_or(0.0, |[_, h]| h + 8.0),
        None => 0.0,
    };
    crate::notice::view_in(s, height + GAP + toast, right)
}
