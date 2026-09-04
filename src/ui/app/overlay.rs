//! One place that lays out overlays, so each dialog, viewer, menu and
//! picker stops hand-rolling its own scrim, occlusion, deferred priority
//! and outside-click dismissal.
//!
//! An overlay is one of two shapes:
//! - a [`OverlayKind::Modal`], centred over a dimmed backdrop (a dialog, a
//!   file viewer, the video player);
//! - a [`OverlayKind::Popover`], anchored at a point over a transparent
//!   backdrop (a menu, a flyout, the emoji picker).
//!
//! The caller builds only its own panel (which should occlude and stop its
//! own mouse-downs) and says what dismissing it does; [`Overlay::render`]
//! wraps it uniformly. Popovers defer above the ordinary content by their
//! `priority`; modals rise and fade through [`crate::ui::motion::modal_in`].
//!
//! On this primitive: the text/recap/video and duration/new-section/event
//! dialogs (modals), and the reaction, message, members, calendars, image,
//! presence and sidebar menus (popovers). Deliberately not: the lightbox
//! (its backdrop pans and zooms), the event flyout (its backdrop opens the
//! full dialog on a double click), and search, the call and the pre-join
//! screen, which replace the content rather than float over it.

use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{div, px, AnyElement, Context, InteractiveElement, IntoElement, ParentElement, Pixels, Point, SharedString, StatefulInteractiveElement, Styled};

use super::AppRoot;

/// Where an overlay sits over the app.
pub(super) enum OverlayKind {
    /// Centred over a dimmed backdrop.
    Modal,
    /// Anchored at a point over a transparent backdrop.
    Popover(Point<Pixels>),
}

pub(super) struct Overlay {
    id: SharedString,
    kind: OverlayKind,
    /// Deferred priority for a popover (a submenu sits above its parent).
    /// Unused by a modal, which is an ordinary child painted in stack order.
    priority: usize,
    /// A click on the backdrop dismisses the overlay (the default). Off for
    /// an overlay that must be dismissed deliberately.
    dismiss_on_click: bool,
    /// The dim of a modal's backdrop.
    dim: f32,
    /// Which corner of the popover meets its anchor point.
    anchor: Option<gpui::Anchor>,
    /// The popover's entrance travel (dx, dy).
    pop: (f32, f32),
    /// An extra child of the scrim, beside the panel (a menu's open submenu,
    /// itself a deferred layer above the panel).
    sibling: Option<AnyElement>,
}

impl Overlay {
    /// A centred modal over a dimmed backdrop.
    pub(super) fn modal(id: impl Into<SharedString>) -> Self {
        Self { id: id.into(), kind: OverlayKind::Modal, priority: 0, dismiss_on_click: true, dim: 0.6, anchor: None, pop: (0., -4.), sibling: None }
    }

    /// A popover anchored at `at`, over a transparent backdrop. `priority`
    /// orders it against other popovers (a submenu above its parent).
    pub(super) fn popover(id: impl Into<SharedString>, at: Point<Pixels>, priority: usize) -> Self {
        Self { id: id.into(), kind: OverlayKind::Popover(at), priority, dismiss_on_click: true, dim: 0., anchor: None, pop: (0., -4.), sibling: None }
    }

    /// Which corner of the popover meets its anchor point (default top-left).
    pub(super) fn anchor(mut self, corner: gpui::Anchor) -> Self {
        self.anchor = Some(corner);
        self
    }

    /// The popover's entrance travel.
    pub(super) fn pop(mut self, dx: f32, dy: f32) -> Self {
        self.pop = (dx, dy);
        self
    }

    /// An extra child of the scrim (an open submenu, which is its own
    /// deferred layer above the panel).
    pub(super) fn sibling(mut self, sibling: Option<AnyElement>) -> Self {
        self.sibling = sibling;
        self
    }

    /// The backdrop's dim (a modal over a lighter or heavier scrim).
    pub(super) fn dim(mut self, dim: f32) -> Self {
        self.dim = dim;
        self
    }

    /// Wrap `panel` in the scrim and anchoring; `dismiss` runs on a click on
    /// the backdrop. The panel is expected to occlude and stop its own
    /// mouse-downs so a click inside it doesn't dismiss.
    pub(super) fn render(
        self,
        panel: AnyElement,
        dismiss: impl Fn(&mut AppRoot, &mut Context<AppRoot>) + 'static,
        cx: &mut Context<AppRoot>,
    ) -> AnyElement {
        let dismiss = Rc::new(dismiss);
        let scrim_id = SharedString::from(format!("{}-scrim", self.id));
        match self.kind {
            OverlayKind::Modal => {
                // A click that both starts and ends on the backdrop (never a
                // drag out of the panel) dismisses the modal.
                let on_backdrop = {
                    let dismiss = dismiss.clone();
                    cx.listener(move |this, _: &gpui::ClickEvent, _, cx| {
                        dismiss(this, cx);
                        cx.notify();
                    })
                };
                let scrim = div()
                    .id(scrim_id)
                    .absolute()
                    .inset_0()
                    .p(px(24.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(gpui::hsla(0., 0., 0., self.dim))
                    .occlude()
                    .when(self.dismiss_on_click, |d| d.on_click(on_backdrop))
                    .child(panel);
                crate::ui::motion::modal_in(SharedString::from(format!("{}-in", self.id)), scrim)
            }
            OverlayKind::Popover(at) => {
                // A menu dismisses on the press, for snappiness.
                let on_left = {
                    let dismiss = dismiss.clone();
                    cx.listener(move |this, _: &gpui::MouseDownEvent, _, cx| {
                        dismiss(this, cx);
                        cx.notify();
                    })
                };
                let on_right = {
                    let dismiss = dismiss.clone();
                    cx.listener(move |this, _: &gpui::MouseDownEvent, _, cx| {
                        dismiss(this, cx);
                        cx.notify();
                    })
                };
                let (dx, dy) = self.pop;
                let anchored = gpui::anchored()
                    .position(at)
                    .when_some(self.anchor, |a, corner| a.anchor(corner))
                    .snap_to_window_with_margin(gpui::Edges::all(px(8.)))
                    .child(crate::ui::motion::pop_in(SharedString::from(format!("{}-in", self.id)), div().child(panel), dx, dy));
                div()
                    .id(scrim_id)
                    .absolute()
                    .inset_0()
                    .occlude()
                    // A press anywhere off the menu, either button, closes it.
                    .when(self.dismiss_on_click, |d| {
                        d.on_mouse_down(gpui::MouseButton::Left, on_left)
                            .on_mouse_down(gpui::MouseButton::Right, on_right)
                    })
                    .child(gpui::deferred(anchored).with_priority(self.priority))
                    .children(self.sibling)
                    .into_any_element()
            }
        }
    }
}
