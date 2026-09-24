//! The message composer (the input box under the transcript) as its own
//! view: a textarea that wraps and grows with the message, with emoji,
//! attach and send buttons beside it. `AppRoot` pushes the two flags it
//! needs and handles the actions.

use std::time::Instant;

use gpui::prelude::FluentBuilder as _;
use gpui::{div, px, Context, Entity, InteractiveElement, IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, WeakEntity, Window};
use gpui_component::input::{Textarea, TextareaState};
use gpui_component::{h_flex, v_flex};

use super::app::{AppRoot, MentionPicker, Pane};
use super::look::Look;
use super::menu;
use super::icons::icon;
use super::rich_text::Mark;
use crate::theme::Theme;

gpui::actions!(composer, [ToggleBold, ToggleItalic, ToggleStrike, ToggleCode, UndoWithMarks, RedoWithMarks, BackspaceWithMarks, RightWithMarks]);

/// The composer's keys, bound in every text box's context after the
/// library's own so they are matched first: the mark toggles as Tiptap
/// binds them (Ctrl+E over the box's move-to-end), and undo, redo and
/// Backspace noted on their way through to the box, which keeps them.
pub fn bind_keys(cx: &mut gpui::App) {
    use gpui::KeyBinding;
    let ctx = Some("Input");
    cx.bind_keys([
        KeyBinding::new("ctrl-b", ToggleBold, ctx),
        KeyBinding::new("cmd-b", ToggleBold, ctx),
        KeyBinding::new("ctrl-i", ToggleItalic, ctx),
        KeyBinding::new("cmd-i", ToggleItalic, ctx),
        KeyBinding::new("ctrl-shift-s", ToggleStrike, ctx),
        KeyBinding::new("cmd-shift-s", ToggleStrike, ctx),
        KeyBinding::new("ctrl-e", ToggleCode, ctx),
        KeyBinding::new("cmd-e", ToggleCode, ctx),
        KeyBinding::new("ctrl-z", UndoWithMarks, ctx),
        KeyBinding::new("cmd-z", UndoWithMarks, ctx),
        KeyBinding::new("ctrl-shift-z", RedoWithMarks, ctx),
        KeyBinding::new("cmd-shift-z", RedoWithMarks, ctx),
        KeyBinding::new("ctrl-y", RedoWithMarks, ctx),
        KeyBinding::new("backspace", BackspaceWithMarks, ctx),
        KeyBinding::new("right", RightWithMarks, ctx),
    ]);
}

pub struct ComposerView {
    app: WeakEntity<AppRoot>,
    /// The pane this box composes into.
    pane: Pane,
    input: Entity<TextareaState>,
    /// A conversation is open (otherwise there is nothing to compose into).
    visible: bool,
    sending: bool,
    /// When this view last rebuilt its element tree (for the debug outline).
    pub last_render: Instant,
}

impl ComposerView {
    pub fn new(app: WeakEntity<AppRoot>, input: Entity<TextareaState>, pane: Pane) -> Self {
        Self { app, pane, input, visible: false, sending: false, last_render: Instant::now() }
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

    fn with_app(&self, cx: &mut Context<Self>, f: impl FnOnce(&mut AppRoot, &mut Context<AppRoot>)) {
        let pane = self.pane;
        let _ = self.app.update(cx, |app, cx| {
            app.enter(pane);
            f(app, cx)
        });
    }
}

/// A press handler on a picker row.
pub(super) type Press = dyn Fn(&gpui::MouseDownEvent, &mut Window, &mut gpui::App);

/// The @mention picker's list: the matching people, the chosen one lit;
/// `pick` makes the press handler that puts the `ix`th in.
pub(super) fn mention_picker_list(t: &Theme, look: &Look, state: &MentionPicker, pick: &dyn Fn(usize) -> Box<Press>) -> gpui::Div {
    let hover_bg = t.overlay;
    let mut list = menu::panel(t);
    for (ix, (id, name)) in state.items.iter().enumerate() {
        list = list.child(
            menu::item(t, SharedString::from(format!("mention-{ix}")))
                .when(ix == state.selected, |d| d.bg(hover_bg))
                .child(look.avatar_el(&look.shown_name(name), id, Some(id), 22.))
                .child(div().child(look.name_el(name)))
                .on_mouse_down(gpui::MouseButton::Left, pick(ix)),
        );
    }
    list
}

/// Matches the transcript column's cap.
pub(super) const MAX_W: f32 = 900.;


/// Lay `el` out as the composer box is: centred, at most `MAX_W` wide with
/// the box's side padding, so what sits above the box lines up with it.
/// The air at the composer's sides: what the transcript's padding leaves
/// above the box and the hint's line leaves below.
pub(super) const SIDE_PAD: f32 = 20.;

/// The composer's column: centred, capped at its width, padded at the
/// sides like the box. What sits above the box (a reply or edit card, the
/// staged attachments) goes through here so its edges meet the box's.
pub(super) fn composer_column(el: impl IntoElement) -> gpui::Div {
    // The padding sits outside the cap, as the transcript's does around
    // its column, so a wide window gives the box the column's full width.
    div()
        .w_full()
        .px(px(SIDE_PAD))
        .flex()
        .justify_center()
        .child(div().w_full().max_w(px(MAX_W)).child(el))
}

impl Render for ComposerView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.last_render = Instant::now();
        let t = Theme::current(cx);
        if !self.visible {
            return div().into_any_element();
        }
        let value = self.input.read(cx).value();
        let has_text = !value.trim().is_empty();
        let glass = t.glass_surface();
        let pane = self.pane;
        let can_send = !self.sending && (has_text || self.app.upgrade().is_some_and(|a| a.read(cx).chat_at(pane).has_pending_attachments()));
        // In the call's chat panel there is no room for the hint beside the buttons.
        let narrow = pane == Pane::Meeting;
        let hover_bg = t.overlay;
        // The @mention picker, over the box while an `@query` is typed:
        // the matching people, the chosen one lit; a click or Enter puts
        // them in.
        let mut picker = None;
        if let Some(app) = self.app.upgrade() {
            let app = app.read(cx);
            if let Some(state) = app.chat_at(pane).mention_picker.as_ref() {
                let cx_ref: &Context<Self> = cx;
                let list = mention_picker_list(&t, &app.look(), state, &|ix| {
                    Box::new(cx_ref.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.with_app(cx, |app, cx| app.pick_mention(ix, cx));
                    }))
                });
                picker = Some(div().absolute().left(px(16.)).bottom(gpui::relative(1.)).pb(px(6.)).w(px(280.)).occlude().child(list));
            }
        }
        let button = |id: &'static str, name: &'static str, color: gpui::Hsla| {
            div()
                .id(id)
                .size(px(28.))
                // The hint gives way in a narrow box; the buttons keep their size.
                .flex_shrink_0()
                .rounded(px(7.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .active(|d| d.opacity(0.65))
                .child(icon(name, 16., color))
        };
        div()
            .w_full()
            .px(px(SIDE_PAD))
            .flex()
            .justify_center()
            .on_action(cx.listener(|this, _: &ToggleBold, _, cx| this.with_app(cx, |app, cx| app.toggle_composer_mark(Mark::Bold, cx))))
            .on_action(cx.listener(|this, _: &ToggleItalic, _, cx| this.with_app(cx, |app, cx| app.toggle_composer_mark(Mark::Italic, cx))))
            .on_action(cx.listener(|this, _: &ToggleStrike, _, cx| this.with_app(cx, |app, cx| app.toggle_composer_mark(Mark::Strike, cx))))
            .on_action(cx.listener(|this, _: &ToggleCode, _, cx| this.with_app(cx, |app, cx| app.toggle_composer_mark(Mark::Code, cx))))
            // Undo, redo and Backspace go on to the box (`propagate`), the
            // model told first.
            .on_action(cx.listener(|this, _: &UndoWithMarks, _, cx| {
                this.with_app(cx, |app, _| app.note_composer_undo());
                cx.propagate();
            }))
            .on_action(cx.listener(|this, _: &RedoWithMarks, _, cx| {
                this.with_app(cx, |app, _| app.note_composer_undo());
                cx.propagate();
            }))
            .on_action(cx.listener(|this, _: &BackspaceWithMarks, _, cx| {
                let mut taken = false;
                this.with_app(cx, |app, cx| taken = app.composer_undo_rule(cx) || app.composer_unmark_at_backspace(cx));
                if !taken {
                    cx.propagate();
                }
            }))
            // Right at the end of a code span leaves it; elsewhere it is the
            // box's own arrow.
            .on_action(cx.listener(|this, _: &RightWithMarks, _, cx| {
                let mut left = false;
                this.with_app(cx, |app, cx| left = app.exit_composer_code(cx));
                if !left {
                    cx.propagate();
                }
            }))
            .child(
                v_flex()
                    .relative()
                    .w_full()
                    .max_w(px(MAX_W))
                    .when_some(picker, |col, picker| col.child(picker))
                    .pt(px(4.))
                    .pb(px(12.))
                    .child(
                        v_flex()
                            .relative()
                            // Floating over the transcript: presses on the box
                            // stay with it rather than reaching the messages
                            // scrolled under it.
                            .occlude()
                            .rounded(px(22.))
                            .border_1()
                            .border_color(glass.outline)
                            .bg(glass.surface)
                            // The frosted glass: what is under the box,
                            // blurred and a little richer, under the tint.
                            .backdrop_blur(px(glass.blur))
                            .backdrop_matrix(crate::theme::saturate(glass.saturation))
                            .when_some(glass.shadow, |d, shadow| d.shadow(vec![shadow]))
                            // Dark: a hair of light along the top edge inside.
                            .when_some(glass.highlight, |d, color| {
                                d.child(div().absolute().top_0().left(px(16.)).right(px(16.)).h(px(1.)).bg(color))
                            })
                            .px(px(14.))
                            .pt(px(10.))
                            .pb(px(8.))
                            // The text sits over a row of controls, as in
                            // T3 Code's composer: at least three lines tall
                            // before it grows.
                            .child(
                                div()
                                    .w_full()
                                    .min_h(px(70.))
                                    .child(Textarea::new(&self.input).appearance(false).disabled(self.sending)),
                            )
                            .child(
                                h_flex()
                                    .pt(px(6.))
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        h_flex()
                                            .gap(px(2.))
                                            .ml(px(-6.))
                                            // In a narrow panel (the meeting chat) the
                                            // hint gives way, not the buttons.
                                            .flex_1()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .id("composer-gif")
                                                    .flex_shrink_0()
                                                    .h(px(28.))
                                                    .px(px(6.))
                                                    .rounded(px(7.))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .cursor_pointer()
                                                    .hover(move |d| d.bg(hover_bg))
                                                    .active(|d| d.opacity(0.65))
                                                    .text_size(px(11.))
                                                    .font_weight(gpui::FontWeight::BOLD)
                                                    .text_color(t.text_secondary)
                                                    .child("GIF")
                                                    .on_click(cx.listener(|this, e: &gpui::ClickEvent, window, cx| {
                                                        let pos = e.position();
                                                        this.with_app(cx, move |app, cx| app.open_gif_picker(pos, window, cx));
                                                    })),
                                            )
                                            .child(button("composer-emoji", "smile-plus", t.text_secondary).on_click(cx.listener(
                                                |this, e: &gpui::ClickEvent, window, cx| {
                                                    let pos = e.position();
                                                    this.with_app(cx, move |app, cx| app.open_composer_emoji(pos, window, cx));
                                                },
                                            )))
                                            .child(button("composer-attach", "paperclip", t.text_secondary).on_click(cx.listener(
                                                |this, _, _, cx| this.with_app(cx, |app, cx| app.pick_files_to_send(cx)),
                                            )))
                                            // The hint, once there is text (the row is
                                            // there either way, so nothing shifts).
                                            .when(!narrow, |row| {
                                                row.child(
                                                    div()
                                                        .ml(px(10.))
                                                        .min_w_0()
                                                        .overflow_hidden()
                                                        .whitespace_nowrap()
                                                        .text_ellipsis()
                                                        .text_size(px(11.))
                                                        .text_color(t.text_ghost)
                                                        .when(!has_text, |d| d.invisible())
                                                        .child("Enter to send · Shift+Enter for a new line"),
                                                )
                                            }),
                                    )
                                    // T3 Code's send: a filled round button
                                    // at the right, dimmed with nothing to send.
                                    .child(
                                        div()
                                            .id("composer-send")
                                            .size(px(32.))
                                            .flex_shrink_0()
                                            .rounded_full()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .bg(t.action)
                                            .text_color(t.on_action)
                                            .map(|d| {
                                                if can_send {
                                                    d.cursor_pointer().hover(|d| d.opacity(0.9)).active(|d| d.opacity(0.75))
                                                } else {
                                                    d.opacity(0.3).cursor_default()
                                                }
                                            })
                                            .child(icon("send", 15., t.on_action))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if can_send {
                                                    this.with_app(cx, |app, cx| app.send_current_message(cx));
                                                }
                                            })),
                                    ),
                            ),
                    )
            )
            .into_any_element()
    }
}
