//! A message's hover bar, the GPUI app's `render_msg_toolbar` (Discord's
//! "reactor"): the three reactions offered first, the emoji picker, then
//! reply, forward, edit (ours) and the message's menu, floated over the
//! top of the hovered message's bubble, hanging off its right edge unless
//! the bubble is narrower than the bar (someone else's "ok" near the
//! left), then off its left. It shows while the pointer is on the bubble
//! or the bar, for a grace after leaving both (so the pointer can cross
//! onto the part of the bar past the bubble), and stays while the picker
//! or menu it opened is open over it.

use std::time::Duration;

use rune::{El, Tx, row};
use rune_kit::{ControlSize, IconButton, IconButtonVariant};
use teams_model::MessageVm;

use super::EmojiBook;
use super::chips::face;
use crate::chrome;
use crate::icons;
use crate::layers::{Layer, PickerFor};
use crate::look::Look;
use crate::media::Media;
use crate::state::{Pane, Teams};

/// How long the bar outlasts the pointer (the GPUI app's hover grace).
pub const GRACE: Duration = Duration::from_millis(250);
/// A button's side: the kit's Regular icon button.
const BUTTON: f32 = 24.0;

/// Where the pointer is over a pane's hovered message.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MsgHover {
    /// The message's id.
    pub msg: String,
    /// On its bubble.
    pub bubble: bool,
    /// On its bar.
    pub bar: bool,
    /// The bubble's width as last laid out, for which edge the bar hangs
    /// from.
    pub width: Option<f32>,
}

/// The bar as a message row draws it: everything its memo hashes.
#[derive(Clone, Debug, Hash, PartialEq)]
pub struct Bar {
    /// The reactions offered, and whether each is ours on the message.
    pub faces: Vec<(String, bool)>,
    /// The message is ours: it can be edited.
    pub own: bool,
    /// The bar hangs from the bubble's right edge.
    pub from_right: bool,
    /// A layer is open over the window (the message's own menu or
    /// picker): the bar stays put under it, as the GPUI app's does, and
    /// is not lifted over what is drawn after it.
    pub under_layer: bool,
}

impl Teams {
    /// The hover bar message `m` of `pane` shows, if it shows one.
    pub fn bar_for(&self, pane: Pane, m: &MessageVm) -> Option<Bar> {
        let hover = self.ui.reacts.hover[pane.ix()].as_ref().filter(|h| h.msg == m.id)?;
        let shown = hover.bubble || hover.bar || self.bar_pinned(pane, &m.id);
        // A message on its way has one too, as in the GPUI app.
        if !shown || self.ui.layers.lightbox.is_some() || m.call_event.is_some() || m.member_event.is_some() {
            return None;
        }
        let top = self.m.read().emoji.top();
        let buttons = top.len() + 3 + usize::from(m.from_me);
        let bar_w = buttons as f32 * BUTTON + buttons.saturating_sub(1) as f32 + 8.0;
        let right_bubble = m.from_me && self.m.read().prefs.own_bubbles.unwrap_or(false)
            && !(pane == Pane::Main && m.thread_root.as_deref() == Some(m.id.as_str()));
        let from_right = right_bubble || hover.width.unwrap_or(f32::MAX) >= bar_w;
        let faces = top
            .into_iter()
            .map(|k| {
                let mine = m.reactions.iter().any(|(r, _, mine)| *r == k && *mine);
                (k, mine)
            })
            .collect();
        Some(Bar { faces, own: m.from_me, from_right, under_layer: self.ui.layers.top().is_some() })
    }

    /// Whether a layer the bar opened for `msg` is open over it.
    fn bar_pinned(&self, pane: Pane, msg: &str) -> bool {
        let picker = self.ui.layers.reaction_picker.as_ref().is_some_and(|p| p.pane == pane && p.target == PickerFor::Message(msg.to_owned()));
        let menu = self.ui.layers.msg_menu.as_ref().is_some_and(|m| m.pane == pane && m.msg_id == msg);
        picker || menu
    }

    /// The pointer came onto (or, after the grace, left) message `msg`'s
    /// bubble.
    pub fn note_bubble_hover(&mut self, pane: Pane, msg: &str, inside: bool) {
        let slot = &mut self.ui.reacts.hover[pane.ix()];
        match slot {
            Some(h) if h.msg == msg => h.bubble = inside,
            _ if inside => *slot = Some(MsgHover { msg: msg.to_owned(), bubble: true, bar: false, width: None }),
            _ => return,
        }
        self.drop_hover_if_gone(pane);
    }

    /// The pointer came onto (or left) the bar over `msg`.
    pub fn note_bar_hover(&mut self, pane: Pane, msg: &str, inside: bool) {
        if let Some(h) = self.ui.reacts.hover[pane.ix()].as_mut().filter(|h| h.msg == msg) {
            h.bar = inside;
        }
        self.drop_hover_if_gone(pane);
    }

    /// The hovered bubble's width, as laid out.
    fn note_bubble_width(&mut self, pane: Pane, msg: &str, width: f32, tx: &mut Tx) {
        if let Some(h) = self.ui.reacts.hover[pane.ix()].as_mut().filter(|h| h.msg == msg && h.width.is_none_or(|w| (w - width).abs() > 0.5)) {
            h.width = Some(width);
        } else {
            // Scrolling moves the bubble every frame. Only a change in
            // width can move the bar to the other edge.
            tx.live_only();
        }
    }

    /// The pointer is on neither the bubble nor its bar, and nothing pins
    /// it: the hover is over.
    pub(crate) fn drop_hover_if_gone(&mut self, pane: Pane) {
        let gone = self.ui.reacts.hover[pane.ix()].as_ref().is_some_and(|h| !h.bubble && !h.bar && !self.bar_pinned(pane, &h.msg));
        if gone {
            self.ui.reacts.hover[pane.ix()] = None;
        }
    }

    /// The bar's React: the emoji picker for message `msg`, under the
    /// button.
    fn react_from_bar(&mut self, pane: Pane, msg: &str) {
        self.close_layer(Layer::MsgMenu);
        self.open_reaction_picker(pane, PickerFor::Message(msg.to_owned()), react_key(msg));
    }

    /// The bar's "…": the message's menu, just under the bar so it doesn't
    /// cover it.
    fn more_from_bar(&mut self, pane: Pane, msg: &str) {
        self.close_layer(Layer::ReactionPicker);
        self.open_msg_menu_under(pane, msg, format!("bar-more-{msg}"));
    }
}

/// The key of the bar's React button over message `msg`: what the picker
/// it opens is anchored to.
pub fn react_key(msg: &str) -> String {
    format!("bar-react-{msg}")
}

/// A message's content (its bubble, pictures or lone emoji) as what the
/// pointer hovers for the bar, with the bar over it while it shows.
pub fn wrap(content: El, pane: Pane, msg: &str, bar: Option<&Bar>, book: &EmojiBook, media: &Media, t: &Look) -> El {
    let id = msg.to_owned();
    // Unkeyed, so its texts' key paths stay the row's (`m-<id>/b0.0`).
    let mut content = content
        .on_hover_change(move |s: &mut Teams, inside, _| s.note_bubble_hover(pane, &id, inside))
        .hover_delays(Duration::ZERO, GRACE);
    if let Some(bar) = bar {
        let id = msg.to_owned();
        content = content.on_layout_tx(move |s: &mut Teams, [_, _, w, _], tx| s.note_bubble_width(pane, &id, w, tx)).child(view(pane, msg, bar, book, media, t));
    }
    content
}

/// The bar: mostly above the bubble, overlapping only its top, so its own
/// hover keeps it out there. On the kit's raised surface: the offered
/// reactions as cells lit under the pointer (ours pressed in), the rest
/// the kit's muted icon buttons. None takes the keyboard: a press leaves
/// the composer typing (`chrome::keeps_focus`).
fn view(pane: Pane, msg: &str, bar: &Bar, book: &EmojiBook, media: &Media, t: &Look) -> El {
    let k = &t.kit;
    let on = |m: &str, f: fn(&mut Teams, Pane, &str)| {
        let m = m.to_owned();
        move |s: &mut Teams, tx: &mut Tx| {
            tx.instant();
            f(s, pane, &m)
        }
    };
    type Press = Box<dyn Fn(&mut Teams, &mut Tx)>;
    let button = |glyph: &'static rune::Icon, label: &str, key: String, press: Press| {
        let b = IconButton::new(glyph).variant(IconButtonVariant::GhostMuted).control_size(ControlSize::Regular).help(label).on_press(move |s: &mut Teams, tx: &mut Tx| press(s, tx)).build(k);
        chrome::keeps_focus(b.key(key))
    };
    let id = msg.to_owned();
    let mut r = row()
        .key(format!("bar-{msg}"))
        .gap(1.0)
        .padding(3.0)
        .radius(k.radius.lg)
        .fill(k.c.surface_raised)
        .border(1.0, k.c.border_base)
        .on_hover_change(move |s: &mut Teams, inside, _| s.note_bar_hover(pane, &id, inside))
        .hover_delays(Duration::ZERO, GRACE);
    // Over the rows around its message; under a layer open over the
    // window (lifted, it was drawn over its own message's menu).
    if !bar.under_layer {
        r = r.raise();
    }
    r = k.elevate(r, &k.elevation.floating);
    r = if bar.from_right { r.pin(None, Some(-22.0), Some(0.0), None) } else { r.pin(Some(0.0), Some(-22.0), None, None) };
    for (i, (key, mine)) in bar.faces.iter().enumerate() {
        let (m, kk, on_now) = (msg.to_owned(), key.clone(), *mine);
        let cell = IconButton::from_el(face(key, 16.0, book, media))
            .variant(IconButtonVariant::Ghost).label(super::emoji_name(key)).pressed(*mine)
            .on_press(move |s: &mut Teams, tx: &mut Tx| {
                tx.instant();
                s.toggle_reaction(pane, &m, &kk, !on_now);
            })
            .build(k);
        r = r.child(chrome::keeps_focus(cell.key(format!("bar-rx{i}"))));
    }
    r = r.child(button(&icons::SMILE_PLUS, "React", react_key(msg), Box::new(on(msg, Teams::react_from_bar))));
    r = r.child(rune_kit::Divider::vertical().build(k).h(16.0).self_center());
    // A channel post's Reply opens its thread, which slides open.
    let reply = on(msg, Teams::start_reply);
    r = r.child(button(
        &icons::REPLY,
        "Reply",
        "bar-reply".into(),
        Box::new(move |s: &mut Teams, tx: &mut Tx| {
            let was_open = s.thread_open();
            reply(s, tx);
            s.thread_slides_open(was_open, tx);
        }),
    ));
    r = r.child(button(&icons::FORWARD, "Forward", "bar-forward".into(), Box::new(on(msg, Teams::start_forward))));
    if bar.own {
        r = r.child(button(&icons::PENCIL, "Edit", "bar-edit".into(), Box::new(on(msg, Teams::start_edit))));
    }
    r.child(button(&icons::MORE_HORIZONTAL, "More options", format!("bar-more-{msg}"), Box::new(on(msg, Teams::more_from_bar))))
}
