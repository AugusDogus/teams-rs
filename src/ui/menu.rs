//! The one shape of every context menu: a glass panel of rows, a row its
//! label with an icon before it when it has one and whatever the caller
//! adds after it (a shortcut, a chevron, a check), separators between
//! groups, a heading over a group. Each menu says what its rows are and
//! do; how they look lives here, so the message, event, link, sidebar,
//! presence, members, image, calendars and @mention menus are one menu.

use gpui::prelude::*;
use gpui::{div, px, Div, ElementId, SharedString, Stateful};
use gpui_component::{h_flex, v_flex};

use super::a11y::Named as _;
use super::icons::icon;
use crate::theme::Theme;

/// The panel: padded, on the glass, keeping a press inside it from the
/// backdrop under it (which would take it for a press off the menu). Its
/// id is where it was asked for, so a menu and the one opened from it are
/// two in the accessibility tree, each holding its own rows.
#[track_caller]
pub(crate) fn panel(t: &Theme) -> Stateful<Div> {
    t.glass(v_flex().p(px(4.)).gap(px(1.)))
        .id(ElementId::CodeLocation(*std::panic::Location::caller()))
        .a11y_menu()
        .rounded(px(8.))
        .occlude()
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

/// A row with nothing in it yet, for one made of other things (a face
/// and a name, a check and two lines): padded, lit under the pointer,
/// dimmed while pressed. Handlers go on the result, and its name for the
/// accessibility tree (`a11y_menu_item`), which the rows below have.
pub(crate) fn item(t: &Theme, id: impl Into<ElementId>) -> Stateful<Div> {
    let hover_bg = t.overlay;
    h_flex()
        .id(id)
        .gap(px(8.))
        .items_center()
        .px(px(10.))
        .py(px(5.))
        .rounded(px(6.))
        .text_size(px(13.))
        .text_color(t.text)
        .cursor_pointer()
        .hover(move |d| d.bg(hover_bg))
        .active(|d| d.opacity(0.65))
}

/// A row: its label.
pub(crate) fn row(t: &Theme, id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    let label = label.into();
    item(t, id).a11y_menu_item(label.clone()).child(label)
}

/// A row with an icon before its label.
pub(crate) fn icon_row(t: &Theme, id: impl Into<ElementId>, glyph: &'static str, label: impl Into<SharedString>) -> Stateful<Div> {
    let label = label.into();
    item(t, id).a11y_menu_item(label.clone()).child(icon(glyph, 14., t.text_secondary)).child(label)
}

/// A row that does something to be careful with (a delete, a sign-out):
/// in the danger colour, its icon too.
pub(crate) fn danger_row(t: &Theme, id: impl Into<ElementId>, glyph: Option<&'static str>, label: impl Into<SharedString>) -> Stateful<Div> {
    let label = label.into();
    item(t, id)
        .a11y_menu_item(label.clone())
        .text_color(t.danger)
        .when_some(glyph, |d, glyph| d.child(icon(glyph, 14., t.danger)))
        .child(label)
}

pub(crate) fn separator(t: &Theme) -> Div {
    div().h(px(1.)).my(px(3.)).bg(t.border)
}

/// A small heading over a group of rows (a count, a section's name).
pub(crate) fn heading(t: &Theme, text: impl Into<SharedString>) -> Div {
    div().px(px(10.)).pt(px(6.)).pb(px(4.)).text_size(px(11.)).text_color(t.text_tertiary).child(text.into())
}
