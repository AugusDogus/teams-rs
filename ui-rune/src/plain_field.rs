//! A plain field (rune-kit's `TextInput::plain()`, built from the kit's
//! parts and tokens as the kit builds one at the pinned rev) whose editor
//! opens the window's own field menu (`menus::field`). rune gives a text
//! field with no `on_secondary_press` of its own a menu of its own, which
//! wins over an ancestor's (a right-click, the Menu key, Shift+F10) and,
//! with no native pop-up menus on Linux, opens nothing there; the kit's
//! `TextInput` puts no handler on its editor (gap: `TextInput` takes no
//! secondary press). The sidebar's filter and the palette's field are
//! drawn with it.

use std::rc::Rc;

use rune::{El, Icon, PointerPress, TextEdit, TextStyle, Tx, el, icon, row, text_input};
use rune_kit::Kit;

type Apply = Box<dyn FnOnce(El) -> El>;

/// A borderless single-line field filling its parent:
/// `PlainField::new(&s.filter).placeholder("Search").on_edit(..).on_menu(..).build(&kit)`.
pub struct PlainField {
    edit: TextEdit,
    placeholder: String,
    style: Option<TextStyle>,
    height: Option<f32>,
    leading: Option<(&'static Icon, f32)>,
    trailing: Option<El>,
    clear: Option<Apply>,
    editor: Vec<Apply>,
    menu: Vec<Apply>,
}

impl PlainField {
    pub fn new(edit: &TextEdit) -> PlainField {
        PlainField { edit: edit.clone(), placeholder: String::new(), style: None, height: None, leading: None, trailing: None, clear: None, editor: Vec::new(), menu: Vec::new() }
    }
    /// The words shown while it is empty, which name the editor too.
    pub fn placeholder(mut self, p: impl Into<String>) -> Self {
        self.placeholder = p.into();
        self
    }
    /// The text's type, in place of the kit's `ui_compact`.
    pub fn text_style(mut self, style: TextStyle) -> Self {
        self.style = Some(style);
        self
    }
    /// The box's height, in place of 28 points (or the style's line and 12).
    pub fn height(mut self, points: f32) -> Self {
        self.height = Some(points.max(1.0));
        self
    }
    /// A glyph `size` points before the text, in the kit's muted icon ink.
    pub fn leading_icon(mut self, glyph: &'static Icon, size: f32) -> Self {
        self.leading = Some((glyph, size.max(1.0)));
        self
    }
    pub fn trailing(mut self, e: El) -> Self {
        self.trailing = Some(e);
        self
    }
    /// The kit's clear button at the field's end, `f` its press.
    pub fn clear_button<S: 'static>(mut self, f: impl Fn(&mut S, &mut Tx) + 'static) -> Self {
        self.clear = Some(Box::new(move |e: El| e.on_press_tx(f)));
        self
    }
    pub fn on_edit<S: 'static>(mut self, f: impl for<'a> Fn(&'a mut S) -> &'a mut TextEdit + 'static) -> Self {
        self.editor.push(Box::new(move |e: El| e.on_edit(f)));
        self
    }
    pub fn on_change<S: 'static>(mut self, f: impl Fn(&mut S, &mut Tx) + 'static) -> Self {
        self.editor.push(Box::new(move |e: El| e.on_input_change(f)));
        self
    }
    pub fn on_key<S: 'static>(mut self, f: impl Fn(&mut S, &rune::KeyEvent, &mut Tx) -> bool + 'static) -> Self {
        self.editor.push(Box::new(move |e: El| e.on_input_key(f)));
        self
    }
    pub fn on_submit<S: 'static>(mut self, f: impl Fn(&mut S, &mut Tx) + 'static) -> Self {
        self.editor.push(Box::new(move |e: El| e.on_submit(f)));
        self
    }
    /// A secondary press on the editor or the box around it (and the Menu
    /// key or Shift+F10 in the editor): the window's field menu.
    pub fn on_menu<S: 'static>(mut self, f: impl Fn(&mut S, PointerPress, &mut Tx) + 'static) -> Self {
        let f = Rc::new(f);
        let g = f.clone();
        self.menu.push(Box::new(move |e: El| e.on_secondary_press(move |s: &mut S, p, tx: &mut Tx| (*f)(s, p, tx))));
        self.menu.push(Box::new(move |e: El| e.on_secondary_press(move |s: &mut S, p, tx: &mut Tx| (*g)(s, p, tx))));
        self
    }

    /// The kit's plain `TextInput` (`text_input.rs` at the pinned rev): the
    /// editor keyed `input` in a `value` row cut at the box's padding, a
    /// `textbox` box routing presses to it, its trailing slot and its clear
    /// keyed `trailing` and `action`.
    pub fn build(self, k: &Kit) -> El {
        let c = &k.c;
        let style = self.style.unwrap_or(k.ty.ui_compact);
        let height = self.height.map_or_else(|| 28.0_f32.max(style.line_px() + 12.0), |h| h.max(style.line_px()));
        let mut menu = self.menu.into_iter();
        let name = (!self.placeholder.is_empty()).then(|| self.placeholder.clone());
        let mut field = text_input(&self.edit, style)
            .single_line()
            .key("input")
            .grow(1.0)
            .shrink()
            .min_w(0.0)
            .color(c.text_base)
            .placeholder(self.placeholder, c.text_faint)
            .caret(c.text_base, k.selection());
        if let Some(name) = name {
            field = field.label(name);
        }
        for f in self.editor {
            field = f(field);
        }
        if let Some(f) = menu.next() {
            field = f(field);
        }
        let mut value = row().key("value").grow(1.0).shrink().min_w(0.0).gap(6.0).center_y().clip_rounded(0.0);
        value = match self.leading {
            Some((glyph, size)) => value.child(el().key("leading").pl(8.0).center().child(icon(glyph, size).color(c.icon_muted)).a11y_hidden()),
            None => value.child(el().w(2.0)),
        };
        let mut e = row().role("textbox").w_full().h(height).pr(8.0).gap(8.0).child(value.child(field));
        if let Some(t) = self.trailing {
            e = e.child(row().key("trailing").self_center().center_y().child(t));
        }
        if let Some(press) = self.clear {
            let b = row()
                .key("action")
                .role("button")
                .label("Clear")
                .size(28.0, 28.0)
                .self_center()
                .center()
                .radius(k.radius.md)
                .child(icon(k.glyph.clear, 16.0).color(c.icon_muted))
                .mr(-8.0)
                .hit()
                .hover(c.hover)
                .press(press_over(c.hover, c.pressed));
            e = e.child(press(b));
        }
        match menu.next() {
            Some(f) => f(e),
            None => e,
        }
    }
}

/// The press overlay over the hover one that gives `pressed` over the
/// fill, as the kit's `press_over` (crate-private) composes it.
fn press_over(hover: rune::Color, pressed: rune::Color) -> rune::Color {
    if hover.a >= 0.999 {
        return pressed;
    }
    pressed.alpha(((pressed.a - hover.a) / (1.0 - hover.a)).clamp(0.0, 1.0))
}
