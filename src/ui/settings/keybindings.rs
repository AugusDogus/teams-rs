//! Settings, Keybindings: every command with its shortcuts, as T3 Code
//! lists them (`KeybindingsSettings.tsx`). A shortcut is a pill; a click on
//! it listens for the next chord, which Save (or Enter) keeps in its place
//! and Escape drops. A command off its defaults is marked Custom and has an
//! arrow back to them; a row's `+` gives its command another shortcut.
//! What T3 Code's page has and this does not: the `when` editor (a command
//! here is always on, or on in a call), the search field and the link to
//! the file (the rules are kept in the preferences).

use gpui::prelude::FluentBuilder as _;
use gpui::{div, px, AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled, Window};

use super::{card, section_title};
use crate::theme::{corner, Theme};
use crate::ui::app::AppRoot;
use crate::ui::icons::icon;
use crate::ui::keymap::{Command, Group, Shortcut};
use crate::ui::sidebar::keycap;

/// A shortcut being changed in the settings.
#[derive(Clone, Debug, PartialEq)]
pub struct KeyEdit {
    pub command: Command,
    /// Which of the command's shortcuts is replaced; `None` adds another.
    pub slot: Option<usize>,
    /// The chord pressed, waiting to be saved; `None` while listening.
    pub draft: Option<Shortcut>,
}

/// What a row's small button does.
#[derive(Clone, Copy)]
enum RowAction {
    Reset,
    Add,
    Remove(usize),
}

impl AppRoot {
    fn begin_key_edit(&mut self, command: Command, slot: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        self.key_edit = Some(KeyEdit { command, slot, draft: None });
        window.focus(&self.key_capture, cx);
        cx.notify();
    }

    fn save_key_edit(&mut self, cx: &mut Context<Self>) {
        let Some(KeyEdit { command, slot, draft: Some(shortcut) }) = self.key_edit.clone() else {
            return;
        };
        self.prefs.keybindings.set(command, slot, shortcut);
        self.prefs.save();
        self.key_edit = None;
        cx.notify();
    }

    /// A key pressed while a shortcut is being changed: a chord is taken
    /// as the shortcut, Enter keeps the one taken, Escape drops the change.
    fn key_edit_key(&mut self, keystroke: &gpui::Keystroke, cx: &mut Context<Self>) {
        let plain = !keystroke.modifiers.modified();
        if plain && keystroke.key == "escape" {
            self.key_edit = None;
        } else if plain && keystroke.key == "enter" {
            self.save_key_edit(cx);
        } else if let (Some(edit), Some(shortcut)) = (self.key_edit.as_mut(), Shortcut::recorded(&crate::ui::keymap::key_press(keystroke))) {
            edit.draft = Some(shortcut);
        }
        cx.notify();
    }

    fn key_row_action(&mut self, command: Command, action: RowAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            RowAction::Add => return self.begin_key_edit(command, None, window, cx),
            RowAction::Reset => self.prefs.keybindings.reset(command),
            RowAction::Remove(index) => self.prefs.keybindings.remove(command, index),
        }
        self.prefs.save();
        self.key_edit = None;
        cx.notify();
    }

    pub(super) fn render_keybindings_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = Theme::current(cx);
        // The keyboard is back with the window once nothing is being
        // changed (so Escape closes the settings again).
        if self.key_edit.is_none() && self.key_capture.is_focused(window) {
            window.focus(&self.focus_handle, cx);
        }
        let adding = self.key_edit.as_ref().filter(|edit| edit.slot.is_none()).map(|edit| edit.command);
        let mut page = div()
            .flex()
            .flex_col()
            // A click anywhere else stops the listening.
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.key_edit.as_ref().is_some_and(|edit| edit.draft.is_none()) {
                        this.key_edit = None;
                        cx.notify();
                    }
                }),
            );
        for group in Group::ALL {
            let mut rows = Vec::new();
            for command in Command::ALL.into_iter().filter(|command| command.group() == group) {
                let bindings = self.prefs.keybindings.bindings(command);
                for (index, shortcut) in bindings.iter().enumerate() {
                    rows.push(self.key_row(command, Some(index), Some(shortcut), bindings.len(), theme, cx));
                }
                if adding == Some(command) {
                    rows.push(self.key_row(command, None, None, bindings.len(), theme, cx));
                }
            }
            page = page.child(section_title(theme, group.title())).child(card(theme, rows));
        }
        page.into_any_element()
    }

    /// One shortcut of a command: what it does, and the keys with what
    /// changes them. `slot` is its place among the command's shortcuts
    /// (`None`: the one being added).
    fn key_row(&self, command: Command, slot: Option<usize>, bound: Option<&Shortcut>, count: usize, theme: Theme, cx: &mut Context<Self>) -> gpui::Div {
        let keymap = &self.prefs.keybindings;
        let edit = self.key_edit.as_ref().filter(|edit| edit.command == command && edit.slot == slot);
        let draft = edit.and_then(|edit| edit.draft.as_ref());
        let shown = draft.or(bound);
        let conflicts = shown.map(|shortcut| keymap.conflicts(command, shortcut)).unwrap_or_default();
        let custom = keymap.is_custom(command);
        let name = format!("{}-{}", command as usize, slot.map_or("new".to_string(), |index| index.to_string()));
        let id = |part: &str| SharedString::from(format!("key-{part}-{name}"));
        let group = id("row");

        let small = |part: &str, glyph: &'static str, tip: &'static str, action: RowAction, cx: &mut Context<Self>| -> Stateful<gpui::Div> {
            div()
                .id(id(part))
                .size(px(24.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|d| d.bg(theme.overlay))
                .active(|d| d.opacity(0.7))
                .child(icon(glyph, 13., theme.text_tertiary))
                .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip).build(window, cx))
                .on_click(cx.listener(move |this, _, window, cx| this.key_row_action(command, action, window, cx)))
        };

        let mut control = div().flex().flex_none().items_center().gap(px(6.));
        if edit.is_none() {
            // What a row can do shows with the pointer on it; the way back
            // to the defaults stays in view, as a slider's does.
            let mut hovered = div().flex().items_center().gap(px(2.)).opacity(0.).group_hover(group.clone(), |d| d.opacity(1.));
            if let Some(index) = slot.filter(|_| count > 1) {
                hovered = hovered.child(small("remove", "x", "Remove this shortcut", RowAction::Remove(index), cx));
            }
            control = control.child(hovered.child(small("add", "plus", "Add another shortcut", RowAction::Add, cx)));
            if custom && slot == Some(0) {
                control = control.child(small("reset", "rotate-ccw", "Reset to default", RowAction::Reset, cx));
            }
        }
        if !conflicts.is_empty() {
            let names: Vec<&str> = conflicts.iter().take(3).map(|other| other.title()).collect();
            let tip = format!("Also the shortcut for {}{}. One you set wins over a default.", names.join(", "), if conflicts.len() > 3 { ", and more" } else { "" });
            control = control.child(
                div()
                    .id(id("conflict"))
                    .size(px(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("triangle-alert", 14., theme.warning))
                    .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(window, cx)),
            );
        }
        if draft.is_some() {
            control = control.child(
                div()
                    .id(id("save"))
                    .h(px(28.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .rounded(px(corner::SMALL))
                    .bg(theme.accent)
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(gpui::white())
                    .cursor_pointer()
                    .hover(|d| d.opacity(0.9))
                    .active(|d| d.opacity(0.7))
                    .child("Save")
                    .on_click(cx.listener(|this, _, _, cx| this.save_key_edit(cx))),
            );
        }
        let caps = |shortcut: &Shortcut| div().flex().items_center().gap(px(3.)).children(shortcut.caps().into_iter().map(|cap| keycap(cap, &theme)));
        let keys = div().id(id("keys")).h(px(28.)).flex().items_center().rounded(px(6.)).border_1().cursor_pointer().on_click(cx.listener(move |this, _, window, cx| this.begin_key_edit(command, slot, window, cx)));
        control = control.child(match (edit, shown) {
            // Being changed: a field that has the keyboard, with the chord
            // taken so far or the invitation to press one.
            (Some(_), shown) => keys
                .w(px(176.))
                .px(px(8.))
                .border_color(theme.accent)
                .bg(theme.inset)
                .track_focus(&self.key_capture)
                .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                    this.key_edit_key(&event.keystroke, cx);
                    cx.stop_propagation();
                }))
                .map(|field| match shown.filter(|_| draft.is_some()) {
                    Some(shortcut) => field.child(caps(shortcut)),
                    None => field.text_size(px(12.5)).text_color(theme.text_tertiary).child("Press shortcut"),
                }),
            (None, Some(shortcut)) => keys.px(px(5.)).border_color(gpui::transparent_black()).hover(|d| d.border_color(theme.border_strong).bg(theme.overlay)).child(caps(shortcut)),
            (None, None) => keys,
        });

        div()
            .group(group)
            .w_full()
            .px(px(16.))
            .py(px(12.))
            .flex()
            .items_center()
            .gap(px(32.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_size(px(14.))
                            .line_height(px(20.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text)
                            .child(command.title())
                            .when(custom, |d| {
                                d.child(
                                    div()
                                        .h(px(18.))
                                        .px(px(6.))
                                        .flex()
                                        .items_center()
                                        .rounded(px(corner::MARK))
                                        .border_1()
                                        .border_color(theme.border_strong)
                                        .text_size(px(11.))
                                        .text_color(theme.text_secondary)
                                        .child("Custom"),
                                )
                            }),
                    )
                    .child(div().mt(px(4.)).text_size(px(12.)).line_height(px(18.)).text_color(theme.text_secondary).child(command.description())),
            )
            .child(control)
    }
}
