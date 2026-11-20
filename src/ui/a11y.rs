//! What the app says of its own controls in the accessibility tree
//! (AccessKit, AT-SPI on Linux). gpui publishes an element that has an id
//! and a role, names it by its label and gives its place on the screen; one
//! with an `on_click` can be pressed through the tree as well. Each of
//! these gives an element both, so a control is named in one call where it
//! is built. A name is what the screen shows (a scrambled one under
//! streamer mode).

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
