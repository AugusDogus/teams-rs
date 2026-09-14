//! A picture, card or other non-text piece of a message that takes part in
//! a window selection the way a picture's alt text does in a browser: it
//! draws its child as is, is highlighted when a selection sweeps over it,
//! and contributes a stand-in text to what is copied.

use gpui::{
    fill, AnyElement, App, Bounds, Element, ElementId, GlobalElementId, Hitbox, HitboxBehavior, InspectorElementId, IntoElement,
    LayoutId, Pixels, SharedString, Window,
};
use gpui_base::{TextSelectionHandle, TextSelectionRegistration};
use gpui_component::ActiveTheme as _;

pub struct CopyStandIn {
    handle: TextSelectionHandle,
    child: AnyElement,
    /// What a selection within this piece alone copies.
    text: SharedString,
    /// What it contributes to a selection spanning other pieces too.
    spanning: SharedString,
    /// The transcript item's order base, captured now: it is gone by the
    /// time the element paints.
    base: Option<u64>,
}

/// `handle` must outlive the frame (kept by the host), as the selection
/// registry remembers the participant by it.
pub fn copy_stand_in(handle: &TextSelectionHandle, text: impl Into<SharedString>, spanning: impl Into<SharedString>, child: impl IntoElement) -> CopyStandIn {
    CopyStandIn {
        handle: handle.clone(),
        child: child.into_any_element(),
        text: text.into(),
        spanning: spanning.into(),
        base: gpui_component::text::document_order_base(),
    }
}

impl IntoElement for CopyStandIn {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for CopyStandIn {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Hitbox {
        self.child.prepaint(window, cx);
        window.insert_hitbox(bounds, HitboxBehavior::Normal)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.handle.set_fallback_copy_text(self.text.to_string(), cx);
        self.handle.set_spanning_copy_text(Some(self.spanning.clone()), cx);
        // No text bounds: a drag can't begin on the piece (it has its own
        // click), but a selection passing over it takes it along.
        let order = gpui_component::text::selection_document_order(self.base, cx);
        self.handle.register(TextSelectionRegistration::new(hitbox.clone(), bounds).with_document_order(order), window, cx);
        self.child.paint(window, cx);
        if self.handle.snapshot(cx).is_some() {
            window.paint_quad(fill(bounds, cx.theme().selection));
        }
    }
}
