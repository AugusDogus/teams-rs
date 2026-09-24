//! Client-side window frame, ported from Waku (GPL-3.0, github.com/egoist/waku
//! `src/app/window_chrome.rs`): rounded corners, a hairline border, and a drop
//! shadow when the compositor delegates decorations to the client, plus the
//! resize handles that decoration mode requires. Server-decorated windows pass
//! through untouched.

use gpui::{
    div, px, transparent_black, AnyElement, App, BoxShadow, Decorations, Div, Hsla,
    InteractiveElement, IntoElement, MouseButton, ParentElement, ResizeEdge,
    Styled, Tiling, Window,
};

use crate::theme::Theme;

const CLIENT_FRAME_INSET: f32 = 10.0;
const CLIENT_FRAME_ROUNDING: f32 = 10.0;

/// Wrap `content` in the client-drawn frame when needed. Also where every
/// window picks up the resolved UI font (see [`crate::theme::ui_font`]).
pub fn window_frame(content: AnyElement, window: &mut Window, cx: &App) -> AnyElement {
    let font = crate::theme::ui_font(cx);
    // The UI font's fallback for what it lacks: the colour emoji font, or
    // an emoji in a text box comes out as DejaVu's monochrome outline, the
    // system's first font that covers it.
    let ui_font = gpui::Font {
        family: font,
        features: Default::default(),
        fallbacks: Some(gpui::FontFallbacks::from_fonts(vec!["Noto Color Emoji".into(), "Twemoji".into()])),
        weight: Default::default(),
        style: Default::default(),
    };
    let Decorations::Client { tiling } = window.window_decorations() else {
        window.set_client_inset(px(0.0));
        return div().size_full().font(ui_font).child(content).into_any_element();
    };

    let inset = px(CLIENT_FRAME_INSET);
    let rounding = px(CLIENT_FRAME_ROUNDING);
    let border = px(1.0);
    let theme = Theme::current(cx);
    window.set_client_inset(inset);

    let frame = div()
        .relative()
        .size_full()
        .overflow_hidden()
        // Opaque content area; Root's window background is transparent so only
        // this framed region is filled and the shadow inset shows the desktop.
        .bg(theme.canvas)
        .child(super::grain::grain())
        .when(!(tiling.top || tiling.left), |frame| {
            frame.rounded_tl(rounding)
        })
        .when(!(tiling.top || tiling.right), |frame| {
            frame.rounded_tr(rounding)
        })
        .when(!(tiling.bottom || tiling.left), |frame| {
            frame.rounded_bl(rounding)
        })
        .when(!(tiling.bottom || tiling.right), |frame| {
            frame.rounded_br(rounding)
        })
        .when(!tiling.top, |frame| frame.border_t(border))
        .when(!tiling.bottom, |frame| frame.border_b(border))
        .when(!tiling.left, |frame| frame.border_l(border))
        .when(!tiling.right, |frame| frame.border_r(border))
        .border_color(theme.border_strong)
        .when(!tiling.is_tiled(), |frame| {
            frame.shadow(vec![BoxShadow::new(
                px(0.0),
                px(0.0),
                Hsla {
                    h: 0.0,
                    s: 0.0,
                    l: 0.0,
                    a: if theme.is_dark { 0.5 } else { 0.25 },
                },
            )
            .blur_radius(inset / 2.0)])
        })
        .child(content);

    div()
        .id("client-window-backdrop")
        .relative()
        .size_full()
        .font(ui_font)
        .bg(transparent_black())
        .when(!tiling.top, |backdrop| backdrop.pt(inset))
        .when(!tiling.bottom, |backdrop| backdrop.pb(inset))
        .when(!tiling.left, |backdrop| backdrop.pl(inset))
        .when(!tiling.right, |backdrop| backdrop.pr(inset))
        .child(frame)
        .children(
            window
                .is_resizable()
                .then(|| client_resize_handles(tiling, inset))
                .into_iter()
                .flatten(),
        )
        .into_any_element()
}

fn client_resize_handles(tiling: Tiling, inset: gpui::Pixels) -> Vec<AnyElement> {
    let mut handles = Vec::with_capacity(8);
    if !tiling.top {
        handles.push(client_resize_handle(ResizeEdge::Top, inset));
    }
    if !tiling.bottom {
        handles.push(client_resize_handle(ResizeEdge::Bottom, inset));
    }
    if !tiling.left {
        handles.push(client_resize_handle(ResizeEdge::Left, inset));
    }
    if !tiling.right {
        handles.push(client_resize_handle(ResizeEdge::Right, inset));
    }
    if !tiling.top && !tiling.left {
        handles.push(client_resize_handle(ResizeEdge::TopLeft, inset));
    }
    if !tiling.top && !tiling.right {
        handles.push(client_resize_handle(ResizeEdge::TopRight, inset));
    }
    if !tiling.bottom && !tiling.left {
        handles.push(client_resize_handle(ResizeEdge::BottomLeft, inset));
    }
    if !tiling.bottom && !tiling.right {
        handles.push(client_resize_handle(ResizeEdge::BottomRight, inset));
    }
    handles
}

fn client_resize_handle(edge: ResizeEdge, inset: gpui::Pixels) -> AnyElement {
    let (id, handle): (&'static str, Div) = match edge {
        ResizeEdge::Top => (
            "client-resize-top",
            div()
                .absolute()
                .top_0()
                .left(inset)
                .right(inset)
                .h(inset)
                .cursor_n_resize(),
        ),
        ResizeEdge::Bottom => (
            "client-resize-bottom",
            div()
                .absolute()
                .bottom_0()
                .left(inset)
                .right(inset)
                .h(inset)
                .cursor_s_resize(),
        ),
        ResizeEdge::Left => (
            "client-resize-left",
            div()
                .absolute()
                .top(inset)
                .bottom(inset)
                .left_0()
                .w(inset)
                .cursor_w_resize(),
        ),
        ResizeEdge::Right => (
            "client-resize-right",
            div()
                .absolute()
                .top(inset)
                .bottom(inset)
                .right_0()
                .w(inset)
                .cursor_e_resize(),
        ),
        ResizeEdge::TopLeft => (
            "client-resize-top-left",
            div()
                .absolute()
                .top_0()
                .left_0()
                .size(inset)
                .cursor_nwse_resize(),
        ),
        ResizeEdge::TopRight => (
            "client-resize-top-right",
            div()
                .absolute()
                .top_0()
                .right_0()
                .size(inset)
                .cursor_nesw_resize(),
        ),
        ResizeEdge::BottomLeft => (
            "client-resize-bottom-left",
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .size(inset)
                .cursor_nesw_resize(),
        ),
        ResizeEdge::BottomRight => (
            "client-resize-bottom-right",
            div()
                .absolute()
                .bottom_0()
                .right_0()
                .size(inset)
                .cursor_nwse_resize(),
        ),
    };

    handle
        .id(id)
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            cx.stop_propagation();
            window.start_window_resize(edge);
        })
        .into_any_element()
}

use gpui::prelude::FluentBuilder as _;
