//! The GPUI-style Linux caption buttons and compositor resize handles.

use rune::{Cx, El, el};
#[cfg(not(target_arch = "wasm32"))]
use rune::{Color, ResizeEdge, Shadow, TiledEdges, Tx, row};

#[cfg(not(target_arch = "wasm32"))]
use crate::{icons::component, sidebar::icon_button};
use crate::{look::Look, state::Teams};

#[cfg(not(target_arch = "wasm32"))]
pub fn configure(app: rune::App<Teams>) -> rune::App<Teams> {
    #[cfg(all(target_os = "linux", feature = "calls"))]
    let app = if !rune::tooling::Args::parse().headless() {
        app.cpu_first(rune::CpuFirst::Only).on_frame_drawn(crate::call::video::processor::drawn)
    } else {
        app
    };
    if cfg!(target_os = "linux") {
        app.window_options(rune::WindowOptions::default().borderless(true).transparent(true))
    } else {
        app
    }
}

/// Xwayland already hands presentation to the Wayland compositor. A
/// second FIFO on the X11 surface can queue several frames of old scroll
/// positions. Leave native Wayland and direct X11 presentation alone.
#[cfg(target_os = "linux")]
pub fn xwayland() -> bool {
    use x11rb::protocol::xproto::ConnectionExt as _;

    if std::env::var_os("WAYLAND_DISPLAY").is_some() || std::env::var_os("WAYLAND_SOCKET").is_some() {
        return false;
    }
    let Ok((conn, _)) = x11rb::connect(None) else { return false };
    let Ok(query) = conn.query_extension(b"XWAYLAND") else { return false };
    query.reply().is_ok_and(|reply| reply.present)
}

#[cfg(target_arch = "wasm32")]
pub fn buttons(s: &Teams, _: &Cx<Teams>, _: &Look) -> Option<El> {
    // Only the expanded demo places its exit button over the toolbar.
    s.ui.web.expanded.then(|| el().size(48.0, 26.0))
}

#[cfg(not(target_arch = "wasm32"))]
pub fn buttons(_: &Teams, cx: &Cx<Teams>, t: &Look) -> Option<El> {
    if !cfg!(target_os = "linux") || cx.is_full_screen() {
        return None;
    }
    let actions = cx.window_actions();
    let (label, glyph) = if cx.is_maximized() {
        ("Restore", &component::WINDOW_RESTORE)
    } else {
        ("Maximize", &component::WINDOW_MAXIMIZE)
    };
    let button = |key: &str, label: &str, glyph, act: fn(&mut Tx)| {
        icon_button(glyph, label, None, false)
            .on_press(move |_: &mut Teams, tx: &mut rune::Tx| act(tx))
            .build(&t.kit).key(key).size(26.0, 26.0).radius(13.0)
    };
    Some(row().key("window-controls").gap(8.0).items_center()
        .children((actions.minimize != Some(false)).then(|| button("wc-min", "Minimize", &component::WINDOW_MINIMIZE, Tx::minimize)))
        .children((actions.maximize != Some(false)).then(|| button("wc-max", label, glyph, Tx::toggle_maximized)))
        .children((actions.close != Some(false)).then(|| button("wc-close", "Close", &component::WINDOW_CLOSE, Tx::close_window))))
}

const RADIUS: f32 = 10.0;
// Cover the entire antialiased corner, including at fractional scales.
pub const EDGE: f32 = RADIUS + 2.0;

#[cfg(not(target_arch = "wasm32"))]
fn framed(s: &Teams, cx: &Cx<Teams>) -> bool {
    cfg!(target_os = "linux") && crate::native_window::has_native_window(s.m.win()) && !cx.is_maximized() && !cx.is_full_screen()
}

#[cfg(not(target_arch = "wasm32"))]
pub fn backs_canvas(s: &Teams, cx: &Cx<Teams>, t: &Look) -> bool {
    t.canvas.a == 1.0 && framed(s, cx)
}

#[cfg(target_arch = "wasm32")]
pub fn backs_canvas(_: &Teams, _: &Cx<Teams>, _: &Look) -> bool {
    false
}

#[cfg(not(target_arch = "wasm32"))]
pub fn backs_main(s: &Teams, cx: &Cx<Teams>, t: &Look) -> bool {
    s.m.win() == crate::host::Win::Main && t.sidebar.a == 1.0 && backs_canvas(s, cx, t)
}

#[cfg(target_arch = "wasm32")]
pub fn backs_main(_: &Teams, _: &Cx<Teams>, _: &Look) -> bool {
    false
}

#[cfg(target_arch = "wasm32")]
pub fn wrap(_: &Teams, _: &Cx<Teams>, _: &Look, content: El) -> El {
    content
}

#[cfg(not(target_arch = "wasm32"))]
pub fn wrap(s: &Teams, cx: &Cx<Teams>, t: &Look, content: El) -> El {
    if !framed(s, cx) {
        return content;
    }
    let tiled = cx.tiled_edges().unwrap_or_default();
    let TiledEdges { top, right, bottom, left, .. } = tiled;
    let inset = |tiled: bool| if tiled { 0.0 } else { 10.0 };
    let rounding = |a: bool, b: bool| if a || b { 0.0 } else { RADIUS };
    let corners = [rounding(top, left), rounding(top, right), rounding(bottom, right), rounding(bottom, left)];
    let frame = el().w_full().h_full().corners(corners).fill(t.canvas).clip_corners(corners).child(content);
    // An opaque frame hides the centre of its shadow. Rune can shade
    // just the edges if the fill and shadow belong to the same element.
    let shadow = Shadow { x: 0.0, y: 0.0, blur: 5.0, spread: 0.0, color: Color::BLACK.alpha(if t.dark { 0.5 } else { 0.25 }), inset: false };
    let (frame, behind) = if tiled.any() {
        (frame, None)
    } else if t.canvas.a == 1.0 {
        (frame.box_shadow(shadow), None)
    } else {
        // A translucent canvas must still show the shadow through it.
        let behind = el().pin(Some(inset(left)), Some(inset(top)), Some(inset(right)), Some(inset(bottom)))
            .corners(corners).box_shadow(shadow);
        (frame, Some(behind))
    };
    el().key("client-window-frame").w_full().h_full()
        .pl(inset(left)).pt(inset(top)).pr(inset(right)).pb(inset(bottom))
        .children(behind).child(frame)
        .child(resize_edges(tiled))
}

#[cfg(not(target_arch = "wasm32"))]
fn resize_edges(TiledEdges { top, right, bottom, left, .. }: TiledEdges) -> El {
    let edge = |key: &str, direction, [l, t, r, b]: [Option<f32>; 4]| {
        el().key(key).pin(l, t, r, b).window_resize(direction).a11y_hidden()
    };
    let near = Some(0.0);
    el().key("window-resize-edges").pin(near, near, near, near)
        .children((!top).then(|| edge("north", ResizeEdge::North, [near, near, near, None]).h(10.0)))
        .children((!right).then(|| edge("east", ResizeEdge::East, [None, near, near, near]).w(10.0)))
        .children((!bottom).then(|| edge("south", ResizeEdge::South, [near, None, near, near]).h(10.0)))
        .children((!left).then(|| edge("west", ResizeEdge::West, [near, near, None, near]).w(10.0)))
        .children((!top && !left).then(|| edge("northwest", ResizeEdge::NorthWest, [near, near, None, None]).size(10.0, 10.0)))
        .children((!top && !right).then(|| edge("northeast", ResizeEdge::NorthEast, [None, near, near, None]).size(10.0, 10.0)))
        .children((!bottom && !left).then(|| edge("southwest", ResizeEdge::SouthWest, [near, None, None, near]).size(10.0, 10.0)))
        .children((!bottom && !right).then(|| edge("southeast", ResizeEdge::SouthEast, [None, None, near, near]).size(10.0, 10.0)))
}
