//! A picture, card or other non-text piece of a message that takes part in
//! a window selection the way a picture's alt text does in a browser: it
//! draws its child as is, is highlighted when a selection sweeps over it,
//! and contributes a stand-in text to what is copied.

use gpui::{
    fill, AnyElement, App, Bounds, Element, ElementId, GlobalElementId, Hitbox, HitboxBehavior, InspectorElementId, IntoElement,
    LayoutId, Pixels, SharedString, Window,
};
use gpui_base::{TextSelectionCopyHeading, TextSelectionCoverage, TextSelectionEndpoint, TextSelectionHandle, TextSelectionRegistration, TextSelectionSnapshot};
use gpui_component::ActiveTheme as _;

pub struct CopyStandIn {
    handle: TextSelectionHandle,
    child: AnyElement,
    /// What a selection within this piece alone copies.
    text: SharedString,
    /// What it contributes to a selection spanning other pieces too.
    spanning: SharedString,
    /// The heading of the message (or other piece) this is part of.
    heading: Option<TextSelectionCopyHeading>,
    /// This is the piece's header row on screen: a selection reaching it
    /// copies the heading.
    heading_row: bool,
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
        heading: None,
        heading_row: false,
        base: gpui_component::text::document_order_base(),
    }
}

impl CopyStandIn {
    /// The heading of the piece this belongs to (see
    /// [`TextSelectionCopyHeading`]).
    pub fn heading(mut self, key: u64, text: impl Into<SharedString>) -> Self {
        self.heading = Some(TextSelectionCopyHeading { key, text: text.into() });
        self
    }

    /// This is the piece's header row: a drag from it copies the heading.
    pub fn heading_row(mut self) -> Self {
        self.heading_row = true;
        self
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
        // A selection takes the piece along only when it reaches it. A press
        // on a spot with no text (a name line, a gap) is anchored to the last
        // participant starting above it, which may be this piece with the
        // point below it: the selection then begins after the piece, and
        // the piece is neither copied nor highlighted, as in a browser.
        let reached = self.handle.snapshot(cx).is_some_and(|snapshot| reaches(&snapshot, self.handle.entity_id(), bounds.size.height));
        self.handle.set_fallback_copy_text(if reached { self.text.to_string() } else { String::new() }, cx);
        self.handle.set_spanning_copy_text(Some(self.spanning.clone()), cx);
        self.handle.set_copy_heading(self.heading.clone(), cx);
        self.handle.set_heading_row(self.heading_row, cx);
        // No text bounds: a drag can't begin on the piece (it has its own
        // click), but a selection passing over it takes it along.
        let order = gpui_component::text::selection_document_order(self.base, cx);
        self.handle.register(TextSelectionRegistration::new(hitbox.clone(), bounds).with_document_order(order), window, cx);
        self.child.paint(window, cx);
        if reached {
            window.paint_quad(fill(bounds, cx.theme().selection));
        }
    }
}

/// Whether a selection with `snapshot` reaches a piece `height` tall owned
/// by `id`. Its endpoints in the piece are in the piece's coordinates: one
/// above the top or below the bottom lies in the gap next to it.
fn reaches(snapshot: &TextSelectionSnapshot, id: gpui::EntityId, height: Pixels) -> bool {
    let inside = |endpoint: TextSelectionEndpoint| {
        let y = endpoint.content_point().y;
        y >= Pixels::ZERO && y < height
    };
    let own = |endpoint: TextSelectionEndpoint| endpoint.entity_id() == Some(id);
    let (anchor, cursor) = (snapshot.anchor(), snapshot.cursor());
    match snapshot.coverage() {
        TextSelectionCoverage::Full => true,
        // The selection runs from the endpoint here to later pieces: it
        // reaches this one unless that endpoint is below it.
        TextSelectionCoverage::ToEnd => {
            let here = if own(anchor) { anchor } else { cursor };
            here.content_point().y < height
        }
        // From earlier pieces to the endpoint here: unless that is above.
        TextSelectionCoverage::FromStart => {
            let here = if own(anchor) { anchor } else { cursor };
            here.content_point().y >= Pixels::ZERO
        }
        // Both endpoints here (or one alone): reached when either is in the
        // piece or they lie on opposite sides of it.
        TextSelectionCoverage::Bounded => {
            let (a, c) = (anchor.content_point().y, cursor.content_point().y);
            inside(anchor) || inside(cursor) || (a < Pixels::ZERO) != (c < Pixels::ZERO)
        }
    }
}
