//! The message composer (the input box under the transcript) as its own
//! cached view. Its element reads the `InputState` entity, so typing still
//! re-renders it, but a frame that only scrolled the transcript reuses its
//! layout and paint. `AppRoot` pushes the two flags it needs.

use std::time::Instant;

use gpui::{div, px, Context, Entity, IntoElement, ParentElement, Render, Styled, Window};
use gpui_component::input::{Input, InputState};

use crate::theme::Theme;

pub struct ComposerView {
    input: Entity<InputState>,
    /// A conversation is open (otherwise there is nothing to compose into).
    visible: bool,
    sending: bool,
    /// When this view last rebuilt its element tree (for the debug outline).
    pub last_render: Instant,
}

impl ComposerView {
    pub fn new(input: Entity<InputState>) -> Self {
        Self { input, visible: false, sending: false, last_render: Instant::now() }
    }

    pub fn set_state(&mut self, visible: bool, sending: bool, cx: &mut Context<Self>) {
        if (visible, sending) != (self.visible, self.sending) {
            self.visible = visible;
            self.sending = sending;
            cx.notify();
        }
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        cx.notify();
    }
}

/// Matches the transcript column's cap.
const MAX_W: f32 = 900.;
/// The composer's fixed height (single-line input plus its box and
/// margins); a cached view must be given its size by its parent.
pub const HEIGHT: f32 = 64.;

impl Render for ComposerView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.last_render = Instant::now();
        let t = Theme::current(cx);
        if !self.visible {
            return div().into_any_element();
        }
        div()
            .w_full()
            .h(px(HEIGHT))
            .flex()
            .justify_center()
            .child(
                div().w_full().max_w(px(MAX_W)).px(px(16.)).pt(px(4.)).pb(px(14.)).child(
                    div()
                        .rounded(px(12.))
                        .border_1()
                        .border_color(t.border_strong)
                        .bg(t.composer)
                        .px(px(12.))
                        .py(px(6.))
                        .child(Input::new(&self.input).appearance(false).disabled(self.sending)),
                ),
            )
            .into_any_element()
    }
}
