//! The message composer (the input box under the transcript) as its own
//! view: a textarea that wraps and grows with the message, with emoji,
//! attach and send buttons beside it. `AppRoot` pushes the two flags it
//! needs and handles the actions.

use std::time::Instant;

use gpui::prelude::FluentBuilder as _;
use gpui::{div, px, Context, Entity, InteractiveElement, IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, WeakEntity, Window};
use gpui_component::input::{Textarea, TextareaState};
use gpui_component::native_menu::NativeMenu;
use gpui_component::{h_flex, v_flex};

use super::app::{picture_button, picture_buttons, picture_frame, picture_name_tip, AppRoot, EmojiCompletion, MentionPicker, Pane};
use super::a11y::Named as _;
use super::look::Look;
use super::menu;
use super::icons::icon;
use super::app::Wrap;
use crate::theme::Theme;

gpui::actions!(composer, [WrapBold, WrapItalic, WrapUnderline, WrapStrike, SpellFix1, SpellFix2, SpellFix3, SpellFix4, SpellFix5, SpellLearn]);

/// The action behind the box's menu's `ix`th spelling suggestion.
fn spell_fix_action(ix: usize) -> Option<Box<dyn gpui::Action>> {
    match ix {
        0 => Some(Box::new(SpellFix1)),
        1 => Some(Box::new(SpellFix2)),
        2 => Some(Box::new(SpellFix3)),
        3 => Some(Box::new(SpellFix4)),
        4 => Some(Box::new(SpellFix5)),
        _ => None,
    }
}

/// The composer's keys, bound in every text box's context after the
/// library's own so they are matched first: Discord's, wrapping the
/// selection in markers, and Ctrl+Home and Ctrl+End with their Shift.
pub fn bind_keys(cx: &mut gpui::App) {
    use gpui::KeyBinding;
    let ctx = Some("Input");
    cx.bind_keys([
        KeyBinding::new("ctrl-b", WrapBold, ctx),
        KeyBinding::new("cmd-b", WrapBold, ctx),
        KeyBinding::new("ctrl-i", WrapItalic, ctx),
        KeyBinding::new("cmd-i", WrapItalic, ctx),
        KeyBinding::new("ctrl-u", WrapUnderline, ctx),
        KeyBinding::new("cmd-u", WrapUnderline, ctx),
        KeyBinding::new("ctrl-shift-s", WrapStrike, ctx),
        KeyBinding::new("cmd-shift-s", WrapStrike, ctx),
        // The whole text's start and end, which the library gives keys
        // on a Mac alone (Cmd+Up and Cmd+Down).
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-home", gpui_component::input::MoveToStart, ctx),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-end", gpui_component::input::MoveToEnd, ctx),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-shift-home", gpui_component::input::SelectToStart, ctx),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-shift-end", gpui_component::input::SelectToEnd, ctx),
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
    /// The words offered in the empty box in its placeholder's place: a
    /// suggested draft, which Tab puts in (`AppRoot::suggested_hint`).
    hint: Option<SharedString>,
    /// Where the emoji button and the box were last drawn: the button's
    /// picker opens against them.
    emoji_button: super::hover_intent::Zone,
    box_zone: super::hover_intent::Zone,
    /// When this view last rebuilt its element tree (for the debug outline).
    pub last_render: Instant,
}

impl ComposerView {
    pub fn new(app: WeakEntity<AppRoot>, input: Entity<TextareaState>, pane: Pane) -> Self {
        Self { app, pane, input, visible: false, sending: false, hint: None, emoji_button: Default::default(), box_zone: Default::default(), last_render: Instant::now() }
    }

    pub fn set_state(&mut self, visible: bool, sending: bool, cx: &mut Context<Self>) {
        if (visible, sending) != (self.visible, self.sending) {
            self.visible = visible;
            self.sending = sending;
            cx.notify();
        }
    }

    pub fn set_hint(&mut self, hint: Option<SharedString>, cx: &mut Context<Self>) {
        if self.hint != hint {
            self.hint = hint;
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

/// The box's right-click menu: the input's own rows (Cut, Copy, Paste,
/// Select All), under what a misspelled word at the click may have been
/// meant to be and "Add to dictionary".
fn composer_menu(app: WeakEntity<AppRoot>, pane: Pane) -> impl Fn(NativeMenu, &mut Window, &mut gpui::App) -> NativeMenu + 'static {
    use gpui_component::input::{Copy, Cut, Paste, SelectAll};
    move |mut menu, _, cx| {
        // (What the right-click was on was worked out when the button
        // went down: the box is being updated here and cannot be read.)
        let Ok((suggestions, has_selection)) = app.read_with(cx, |app, _| app.composer_menu_rows(pane)) else { return menu };
        if let Some(suggestions) = suggestions {
            for (ix, word) in suggestions.into_iter().enumerate() {
                if let Some(action) = spell_fix_action(ix) {
                    menu = menu.menu(word, action);
                }
            }
            menu = menu.menu("Add to dictionary", Box::new(SpellLearn)).separator();
        }
        menu.menu_with_disabled("Cut", !has_selection, Box::new(Cut))
            .menu_with_disabled("Copy", !has_selection, Box::new(Copy))
            .menu_with_disabled("Paste", cx.read_from_clipboard().is_none(), Box::new(Paste))
            .separator()
            .menu("Select All", Box::new(SelectAll))
    }
}

/// A press handler on a picker row.
pub(super) type Press = dyn Fn(&gpui::MouseDownEvent, &mut Window, &mut gpui::App);

/// The @mention picker's list: the matching people, the chosen one lit;
/// `pick` makes the press handler that puts the `ix`th in.
pub(super) fn mention_picker_list(t: &Theme, look: &Look, state: &MentionPicker, pick: &dyn Fn(usize) -> Box<Press>) -> gpui::Stateful<gpui::Div> {
    let hover_bg = t.overlay;
    let mut list = menu::panel(t);
    for (ix, (id, name)) in state.items.iter().enumerate() {
        list = list.child(
            menu::item(t, SharedString::from(format!("mention-{ix}")))
                .a11y_menu_item(look.shown_name(name))
                .aria_selected(ix == state.selected)
                .when(ix == state.selected, |d| d.bg(hover_bg))
                .child(look.avatar_el(&look.shown_name(name), id, Some(id), 22.))
                .child(div().child(look.name_el(name)))
                .on_mouse_down(gpui::MouseButton::Left, pick(ix)),
        );
    }
    list
}

/// The `:name` list: what was typed, then the emoji it names, each with
/// its picture and name, the chosen one lit; `face` draws an emoji's
/// picture and `pick` makes the press handler that puts the `ix`th in.
pub(super) fn emoji_completion_list(t: &Theme, state: &EmojiCompletion, face: &dyn Fn(&str) -> gpui::AnyElement, pick: &dyn Fn(usize) -> Box<Press>) -> gpui::Stateful<gpui::Div> {
    let hover_bg = t.overlay;
    let mut list = menu::panel(t).child(menu::heading(t, format!("Emoji matching :{}", state.query)));
    for (ix, hit) in state.items.iter().enumerate() {
        list = list.child(
            menu::item(t, SharedString::from(format!("emoji-complete-{ix}")))
                .a11y_menu_item(format!(":{}:", hit.name))
                .aria_selected(ix == state.selected)
                .when(ix == state.selected, |d| d.bg(hover_bg))
                .child(face(&hit.key))
                .child(div().child(format!(":{}:", hit.name)))
                .on_mouse_down(gpui::MouseButton::Left, pick(ix)),
        );
    }
    list
}

/// A picker's list where its box has it: over a chat's box, on its left;
/// under a dialog's (`below`), which has no room above it, drawn over the
/// dialog and kept in the window.
fn over_box(list: gpui::Stateful<gpui::Div>, below: bool) -> gpui::Div {
    if below {
        let list = gpui::anchored().snap_to_window_with_margin(gpui::Edges::all(px(8.))).child(div().pt(px(6.)).w(px(280.)).occlude().child(list));
        div().absolute().left(px(TEXT_INSET)).top(gpui::relative(1.)).child(gpui::deferred(list).with_priority(1))
    } else {
        div().absolute().left(px(16.)).bottom(gpui::relative(1.)).pb(px(6.)).w(px(280.)).occlude().child(list)
    }
}

/// The reading column the transcript and the composer share, centred in
/// the pane as T3 Code's is: others' words and your bubbles keep to it, so
/// a wide window doesn't put them a screen apart.
pub(super) const MAX_W: f32 = 720.;


/// Lay `el` out as the composer box is: centred, at most `MAX_W` wide with
/// the box's side padding, so what sits above the box lines up with it.
/// The air at the composer's sides: what the transcript's padding leaves
/// above the box and the hint's line leaves below.
pub(super) const SIDE_PAD: f32 = 22.;
/// The composer box's corner radius, and how far down its column the box
/// starts: what a bar attached to its top lines up with.
pub(super) const BOX_RADIUS: f32 = 16.;
pub(super) const BOX_TOP_GAP: f32 = 4.;
/// How far the input sets its text in from its own edge.
const TEXT_INSET: f32 = 10.;
/// A hint's words, set where the field's own first line is: the field's
/// inset from its edge, and its text's size and line.
const HINT_INSET_X: f32 = 10.;
const HINT_INSET_Y: f32 = 8.;
const HINT_TEXT: f32 = 14.;
const HINT_LINE: f32 = 20.;

/// How far "⇥ Tab" stands from a hint's last word (T3 Code's `ml-2`).
const HINT_CHIP_GAP: f32 = 8.;

/// A hint's words with "⇥ Tab" in their line, after the last word, as
/// T3 Code sets it (`{placeholder}{placeholderSuffix}`, the suffix an
/// inline box): the words are followed by letters that are not drawn and
/// are as wide as the chip, which the lines are wrapped with, and the chip
/// is drawn where those letters fell. The letters are a word's, so they
/// go to the next line with the last word and never alone; after a last
/// word that ends in a mark the wrapping would part from it ("up?", whose
/// "?" alone would go with them) they are a word of their own, as T3
/// Code's chip is. (The chip was
/// a box of its own beside the words' box, and so stood alone under them
/// whenever they wrapped: Augie's screenshot, 2026-12-03.)
fn hint_with_chip(words: &SharedString, t: &Theme, window: &mut Window, cx: &gpui::App) -> (gpui::StyledText, impl IntoElement) {
    const CHIP: &str = "⇥ Tab";
    const CHIP_TEXT: f32 = 11.5;
    // The window's own font (`chrome::window_frame`).
    let font = gpui::Font { fallbacks: Some(gpui::FontFallbacks::from_fonts(vec!["Noto Color Emoji".into(), "Twemoji".into()])), ..gpui::font(crate::theme::ui_font(cx)) };
    let run = |len: usize, weight: gpui::FontWeight, color: gpui::Hsla| gpui::TextRun { len, font: gpui::Font { weight, ..font.clone() }, color, background_color: None, underline: None, strikethrough: None };
    let wide = |text: &'static str, size: f32, weight: gpui::FontWeight| f32::from(window.text_system().shape_line(text.into(), px(size), &[run(text.len(), weight, gpui::black())], None).width);
    // The chip: its words, 5px each side and its outline.
    let chip_wide = wide(CHIP, CHIP_TEXT, gpui::FontWeight::MEDIUM) + 12.;
    let letter = wide("m", HINT_TEXT, gpui::FontWeight::NORMAL).max(1.);
    // (gpui wraps before any character that is neither a letter, a digit
    // nor one of a few marks: `LineWrapper::is_word_char`.)
    let joined = words.chars().next_back().is_some_and(|last| last.is_alphanumeric() || matches!(last, '.' | ',' | ':' | ';' | '\'' | '’' | '%'));
    let (space, gap) = if joined { ("", HINT_CHIP_GAP) } else { (" ", (HINT_CHIP_GAP - wide(" ", HINT_TEXT, gpui::FontWeight::NORMAL)).max(0.)) };
    let held = "m".repeat(((gap + chip_wide) / letter).ceil().max(1.) as usize);
    let at = words.len() + space.len();
    // (A highlight's colour is blended with the text's, so a clear one
    // would leave the letters drawn: each run has its own colour.)
    let text = gpui::StyledText::new(format!("{words}{space}{held}"))
        .with_runs(vec![run(at, gpui::FontWeight::NORMAL, t.text_tertiary), run(held.len(), gpui::FontWeight::NORMAL, gpui::transparent_black())]);
    let layout = text.layout().clone();
    let chip = div()
        .px(px(5.))
        .rounded(px(5.))
        .border_1()
        .border_color(t.border_strong)
        .text_size(px(CHIP_TEXT))
        .line_height(px(17.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(t.text_secondary)
        .child(CHIP);
    let drawn = gpui::canvas(
        move |_, window, cx| {
            let held_at = layout.position_for_index(at)?;
            let mut chip = chip.into_any_element();
            chip.prepaint_as_root(held_at + gpui::point(px(gap), px(0.5)), gpui::AvailableSpace::min_size(), window, cx);
            Some(chip)
        },
        |_, chip, window, cx| {
            if let Some(mut chip) = chip {
                chip.paint(window, cx);
            }
        },
    )
    .absolute()
    .size_0();
    (text, drawn)
}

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
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.last_render = Instant::now();
        let t = Theme::current(cx);
        if !self.visible {
            return div().into_any_element();
        }
        let value = self.input.read(cx).value();
        let has_text = !value.trim().is_empty();
        let glass = t.glass_surface();
        let pane = self.pane;
        // In a dialog of its own (the forward's): the words and their
        // emoji, in the dialog's field, with nothing to attach and no
        // send button, which the dialog has.
        let bare = pane.words_only();
        let can_send = !self.sending && (has_text || self.app.upgrade().is_some_and(|a| a.read(cx).chat_at(pane).has_pending_attachments()));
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
                picker = Some(over_box(list, bare));
            } else if let Some(state) = app.chat_at(pane).emoji_completion.as_ref() {
                // The `:name` list, in the same place.
                let cx_ref: &Context<Self> = cx;
                let list = emoji_completion_list(&t, state, &|key| app.emoji_completion_face(key, 22.), &|ix| {
                    Box::new(cx_ref.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.with_app(cx, |app, cx| app.pick_emoji_completion(ix, cx));
                    }))
                });
                picker = Some(over_box(list, bare));
            }
        }
        // The files staged to send, as cards under the words: where the
        // message will have them. Each has the name it goes out under,
        // and takes a made-up one, or comes out, by its buttons.
        let staged_files = self.app.upgrade().map(|app| app.read(cx).staged_files(pane)).unwrap_or_default();
        let file_cards: Vec<gpui::Div> = staged_files
            .into_iter()
            .enumerate()
            .map(|(ix, (name, anonymised))| {
                let kind = name.rsplit_once('.').map(|(_, ext)| ext.to_uppercase()).filter(|ext| ext.len() <= 5).map_or("File".to_string(), |ext| format!("{ext} file"));
                let small = |id: String, glyph: &'static str, lit: bool| {
                    div()
                        .id(SharedString::from(id))
                        .size(px(24.))
                        .flex_none()
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        // (Lit: filled, as a staged picture's button is.)
                        .map(|d| if lit { d.bg(t.accent) } else { d.hover(move |d| d.bg(hover_bg)) })
                        .active(|d| d.opacity(0.65))
                        .child(icon(glyph, 14., if lit { gpui::white() } else { t.text_tertiary }))
                };
                h_flex()
                    .h(px(46.))
                    .max_w(px(300.))
                    .pl(px(10.))
                    .pr(px(6.))
                    .gap(px(8.))
                    .rounded(px(crate::theme::corner::CONTROL))
                    .border_1()
                    .border_color(t.border)
                    .bg(t.overlay)
                    .child(icon("file", 20., t.text_secondary))
                    .child(
                        v_flex()
                            .min_w_0()
                            .flex_1()
                            .child(div().text_size(px(13.)).line_height(px(18.)).font_weight(gpui::FontWeight::MEDIUM).text_color(t.text).truncate().child(name))
                            .child(div().text_size(px(11.)).line_height(px(15.)).text_color(t.text_tertiary).child(kind)),
                    )
                    .child(
                        small(format!("staged-file-{ix}-name"), "venetian-mask", anonymised)
                            .a11y_toggle("Send under a made-up name", anonymised)
                            .tooltip(move |window, cx| {
                                gpui_component::tooltip::Tooltip::new(if anonymised { "Sent under a made-up name; click to send its real name" } else { "Sent under its real name; click to make one up" }).build(window, cx)
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.with_app(cx, |app, cx| app.toggle_staged_file_name(ix, cx));
                                cx.notify();
                            })),
                    )
                    .child(small(format!("staged-file-{ix}-remove"), "x", false).a11y_button("Remove file").on_click(cx.listener(move |this, _, _, cx| {
                        this.with_app(cx, |app, cx| app.remove_staged_file(ix, cx));
                        cx.notify();
                    })))
            })
            .collect();
        // The staged pictures with no place in the words go after them,
        // as the message will have them.
        let strays = self.app.upgrade().map(|app| app.read(cx).stray_pictures(pane, cx)).unwrap_or_default();
        let stray_pictures: Vec<gpui::Stateful<gpui::Div>> = strays
            .into_iter()
            .map(|stray| {
                let (ix, anonymised) = (stray.ix, stray.anonymised);
                let tip = picture_name_tip(&stray.name, anonymised);
                picture_frame(format!("stray-picture-{ix}"), stray.image, stray.size, t.border_strong).child(
                    picture_buttons()
                        .child(
                            picture_button(format!("stray-picture-{ix}-name"), "venetian-mask", anonymised.then_some(t.accent))
                                .a11y_toggle("Send under a made-up name", anonymised)
                                .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.with_app(cx, |app, cx| app.toggle_staged_picture_name(ix, cx));
                                    cx.notify();
                                })),
                        )
                        .child(picture_button(format!("stray-picture-{ix}-remove"), "x", None).a11y_button("Remove picture").on_click(cx.listener(move |this, _, window, cx| {
                            this.with_app(cx, |app, cx| app.remove_pending_image(ix, window, cx));
                            cx.notify();
                        }))),
                )
            })
            .collect();
        let button = |id: &'static str, name: &'static str, color: gpui::Hsla| {
            div()
                .id(id)
                .size(px(32.))
                // The hint gives way in a narrow box; the buttons keep their size.
                .flex_shrink_0()
                .rounded(px(crate::theme::corner::CONTROL))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(move |d| d.bg(hover_bg))
                .active(|d| d.opacity(0.65))
                .child(icon(name, 19., color))
        };
        div()
            .w_full()
            .when(!bare, |d| d.px(px(SIDE_PAD)))
            .flex()
            .justify_center()
            .on_action(cx.listener(|this, _: &WrapBold, window, cx| this.with_app(cx, |app, cx| app.wrap_composer_selection(Wrap::Bold, window, cx))))
            .on_action(cx.listener(|this, _: &WrapItalic, window, cx| this.with_app(cx, |app, cx| app.wrap_composer_selection(Wrap::Italic, window, cx))))
            .on_action(cx.listener(|this, _: &WrapUnderline, window, cx| this.with_app(cx, |app, cx| app.wrap_composer_selection(Wrap::Underline, window, cx))))
            .on_action(cx.listener(|this, _: &WrapStrike, window, cx| this.with_app(cx, |app, cx| app.wrap_composer_selection(Wrap::Strike, window, cx))))
            .on_action(cx.listener(|this, _: &SpellFix1, window, cx| this.with_app(cx, |app, cx| app.apply_spell_fix(0, window, cx))))
            .on_action(cx.listener(|this, _: &SpellFix2, window, cx| this.with_app(cx, |app, cx| app.apply_spell_fix(1, window, cx))))
            .on_action(cx.listener(|this, _: &SpellFix3, window, cx| this.with_app(cx, |app, cx| app.apply_spell_fix(2, window, cx))))
            .on_action(cx.listener(|this, _: &SpellFix4, window, cx| this.with_app(cx, |app, cx| app.apply_spell_fix(3, window, cx))))
            .on_action(cx.listener(|this, _: &SpellFix5, window, cx| this.with_app(cx, |app, cx| app.apply_spell_fix(4, window, cx))))
            .on_action(cx.listener(|this, _: &SpellLearn, _, cx| this.with_app(cx, |app, cx| app.learn_spell_fix(cx))))
            .child(
                v_flex()
                    .relative()
                    .w_full()
                    .max_w(px(MAX_W))
                    .when_some(picker, |col, picker| col.child(picker))
                    .when(!bare, |col| col.pt(px(BOX_TOP_GAP)).pb(px(16.)))
                    .child(
                        v_flex()
                            .id("composer-box")
                            .a11y_group("Message box")
                            .relative()
                            .child(super::hover_intent::zone_recorder(&self.box_zone))
                            // Floating over the transcript: presses on the box
                            // stay with it rather than reaching the messages
                            // scrolled under it.
                            .occlude()
                            .when(!bare, |d| {
                                d.rounded(px(BOX_RADIUS))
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
                                    // One edge for what is in the box, 16 in from its
                                    // sides: the words, and the glyphs under them.
                                    .px(px(16.))
                                    .pt(px(6.))
                                    .pb(px(12.))
                            })
                            // (The dialog's field is the box: the words keep
                            // the input's own inset from it.)
                            .when(bare, |d| d.px(px(TEXT_INSET)).pb(px(4.)))
                            // The text sits over a row of controls, as in
                            // T3 Code's composer: a line at rest, as the
                            // official client's box is, growing with what's
                            // typed.
                            .child({
                                let field = Textarea::new(&self.input).appearance(false).disabled(self.sending).context_menu(composer_menu(self.app.clone(), self.pane));
                                // A draft offered in the empty box, as T3 Code
                                // offers a prompt (its placeholder layer, the
                                // words whole and wrapped, "⇥ Tab" after them):
                                // the words give the box its height and the
                                // field lies over their first line, so the
                                // caret stands where they begin. Nothing is in
                                // the box until Tab.
                                let hint = self.hint.clone().filter(|_| value.is_empty()).map(|words| hint_with_chip(&words, &t, window, cx));
                                let input = self.input.clone();
                                div()
                                    // (The input sets its text in from its own edge.)
                                    .mx(px(-TEXT_INSET))
                                    .min_h(px(24.))
                                    // (After the box's own handler, which puts the caret at the click.)
                                    .on_mouse_down(gpui::MouseButton::Right, cx.listener(|this, _, _, cx| this.with_app(cx, |app, cx| app.note_composer_right_click(cx))))
                                    .map(|d| match hint {
                                        None => d.child(field),
                                        Some((words, chip)) => d
                                            .relative()
                                            .child(
                                                div()
                                                    .id("composer-hint")
                                                    .relative()
                                                    .pl(px(HINT_INSET_X))
                                                    // (The field wraps its words a little short of its edge.)
                                                    .pr(px(HINT_INSET_X + 14.))
                                                    .pt(px(HINT_INSET_Y))
                                                    .pb(px(4.))
                                                    .max_h(px(16. * HINT_LINE + 2. * HINT_INSET_Y))
                                                    .overflow_hidden()
                                                    .text_size(px(HINT_TEXT))
                                                    .line_height(px(HINT_LINE))
                                                    .text_color(t.text_tertiary)
                                                    .cursor_text()
                                                    .on_mouse_down(gpui::MouseButton::Left, move |_, window, cx| input.update(cx, |state, cx| state.focus(window, cx)))
                                                    .child(words)
                                                    .child(chip),
                                            )
                                            .child(div().absolute().top_0().left_0().right_0().child(field)),
                                    })
                            })
                            .when(!stray_pictures.is_empty(), |col| col.child(h_flex().flex_wrap().gap(px(8.)).pt(px(6.)).pb(px(4.)).children(stray_pictures)))
                            .when(!file_cards.is_empty(), |col| col.child(h_flex().flex_wrap().gap(px(8.)).pt(px(6.)).pb(px(4.)).children(file_cards)))
                            .child(
                                h_flex()
                                    .pt(px(2.))
                                    .items_center()
                                    .justify_between()
                                    .child(
                                        h_flex()
                                            .gap(px(4.))
                                            // (A glyph is 6.5 in from its button's edge.
                                            // A dialog's box has its emoji at the right,
                                            // as the official client's has, beside where
                                            // its picker opens.)
                                            .map(|row| if bare { row.justify_end().mr(px(-6.5)) } else { row.ml(px(-6.5)) })
                                            // In a narrow panel (the meeting chat) the
                                            // hint gives way, not the buttons.
                                            .flex_1()
                                            .min_w_0()
                                            .when(!bare, |row| {
                                                row.child(button("composer-attach", "paperclip", t.text_secondary).a11y_button("Attach files").on_click(cx.listener(
                                                    |this, _, _, cx| this.with_app(cx, |app, cx| app.pick_files_to_send(cx)),
                                                )))
                                            })
                                            .child(button("composer-emoji", "smile-plus", t.text_secondary).a11y_button("Emoji").child(super::hover_intent::zone_recorder(&self.emoji_button)).on_click(cx.listener(
                                                |this, e: &gpui::ClickEvent, window, cx| {
                                                    // (Pressed through the accessibility tree before a frame has placed it: where the press was.)
                                                    let button = this.emoji_button.get().unwrap_or_else(|| gpui::Bounds::new(e.position(), gpui::Size::default()));
                                                    let boxed = this.box_zone.get().unwrap_or(button);
                                                    this.with_app(cx, move |app, cx| app.open_composer_emoji(button, boxed, window, cx));
                                                },
                                            )))
                                            .when(!bare, |row| {
                                                row.child(
                                                div()
                                                    .id("composer-gif")
                                                    .a11y_button("GIF")
                                                    .flex_shrink_0()
                                                    .size(px(32.))
                                                    .rounded(px(crate::theme::corner::CONTROL))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .cursor_pointer()
                                                    .hover(move |d| d.bg(hover_bg))
                                                    .active(|d| d.opacity(0.65))
                                                    // A small framed badge, its letters and
                                                    // its frame the glyphs' line weight: last
                                                    // of the three, and no heavier than them.
                                                    .child(
                                                        div()
                                                            .h(px(15.))
                                                            .px(px(3.5))
                                                            .flex()
                                                            .items_center()
                                                            .rounded(px(4.))
                                                            .border_1()
                                                            .border_color(t.text_secondary)
                                                            .text_size(px(9.))
                                                            .font_weight(gpui::FontWeight::SEMIBOLD)
                                                            .text_color(t.text_secondary)
                                                            .child("GIF"),
                                                    )
                                                    .on_click(cx.listener(|this, e: &gpui::ClickEvent, window, cx| {
                                                        let pos = e.position();
                                                        this.with_app(cx, move |app, cx| app.open_gif_picker(pos, window, cx));
                                                    })),
                                                )
                                            })

                                            // Which key sends is on the send
                                            // button, under the pointer.
                                    )
                                    // T3 Code's send: a filled round button
                                    // at the right, neutral with nothing to send.
                                    .when(!bare, |row| {
                                        row.child(
                                        div()
                                            .id("composer-send")
                                            .a11y_button("Send")
                                            .when(!can_send, |d| d.aria_description("Nothing to send"))
                                            .tooltip(|window, cx| gpui_component::tooltip::Tooltip::new("Send (Enter) · Shift+Enter for a new line").build(window, cx))
                                            // The toolbar's buttons' size, so the row
                                            // is no taller than they need; as far from
                                            // the box's side as from its foot.
                                            .size(px(32.))
                                            .mr(px(-4.))
                                            .flex_shrink_0()
                                            .rounded_full()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .map(|d| {
                                                if can_send {
                                                    d.bg(t.action).cursor_pointer().hover(|d| d.opacity(0.9)).active(|d| d.opacity(0.75))
                                                } else {
                                                    // Nothing to send: a neutral disc, as
                                                    // T3 Code's, not a dimmed accent.
                                                    // (Its edge keeps its shape plain.)
                                                    d.bg(t.overlay_strong).border_1().border_color(t.border_strong).cursor_default()
                                                }
                                            })
                                            .child(icon("send", 15., if can_send { t.on_action } else { t.text_tertiary }))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if can_send {
                                                    this.with_app(cx, |app, cx| app.send_current_message(cx));
                                                }
                                            })),
                                        )
                                    }),
                            ),
                    )
            )
            .into_any_element()
    }
}
