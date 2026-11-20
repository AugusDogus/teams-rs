//! What the app says of its own controls in the accessibility tree
//! (AccessKit, AT-SPI on Linux). gpui publishes an element that has an id
//! and a role, names it by its label and gives its place on the screen; one
//! with an `on_click` can be pressed through the tree as well. Each of
//! these gives an element both, so a control is named in one call where it
//! is built. A name is what the screen shows (a scrambled one under
//! streamer mode). A named element is listed under the nearest element
//! around it that is in the tree too, so the parts of the window that hold
//! others (a list, a bar, a menu, a pane) are given a role as well: without
//! one, everything hangs off the window in one flat run.

use gpui::{Role, SharedString, StatefulInteractiveElement};

pub(crate) trait Named: StatefulInteractiveElement + Sized {
    /// A control that does one thing when pressed.
    fn a11y_button(self, name: impl Into<SharedString>) -> Self {
        self.role(Role::Button).aria_label(name)
    }

    /// A control that is on or off.
    fn a11y_toggle(self, name: impl Into<SharedString>, on: bool) -> Self {
        self.role(Role::Button).aria_label(name).aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
    }

    /// A heading that opens and closes what is listed under it.
    fn a11y_fold(self, name: impl Into<SharedString>, open: bool) -> Self {
        self.role(Role::Button).aria_label(name).aria_expanded(open)
    }

    /// A row of a list, `selected` the one that is open.
    fn a11y_row(self, name: impl Into<SharedString>, selected: bool) -> Self {
        self.role(Role::ListItem).aria_label(name).aria_selected(selected)
    }

    /// A part of the window that holds named elements (a pane, a box of
    /// controls).
    fn a11y_group(self, name: impl Into<SharedString>) -> Self {
        self.role(Role::Group).aria_label(name)
    }

    /// What holds a list's rows.
    fn a11y_list(self, name: impl Into<SharedString>) -> Self {
        self.role(Role::List).aria_label(name)
    }

    /// A bar of controls.
    fn a11y_toolbar(self, name: impl Into<SharedString>) -> Self {
        self.role(Role::Toolbar).aria_label(name)
    }

    /// What holds a menu's rows.
    fn a11y_menu(self) -> Self {
        self.role(Role::Menu)
    }

    /// A row of a menu.
    fn a11y_menu_item(self, name: impl Into<SharedString>) -> Self {
        self.role(Role::MenuItem).aria_label(name)
    }

    /// A message in a transcript, named by who said it, when, and its words.
    fn a11y_message(self, name: impl Into<SharedString>) -> Self {
        self.role(Role::Article).aria_label(name)
    }
}

impl<E: StatefulInteractiveElement> Named for E {}
