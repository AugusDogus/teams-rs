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
use super::chips::face_or_glyph;
use crate::chrome;
use crate::icons;
use crate::layers::{Layer, PickerFor};
use crate::look::Look;
use crate::media::Media;
use crate::state::{Pane, Teams};

/// How long the bar outlasts the pointer (the GPUI app's hover grace).
pub const GRACE: Duration = Duration::from_millis(250);

/// Where the pointer is over a pane's hovered message.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MsgHover {
    /// The message's id.
    pub msg: String,
    /// On its bubble.
    pub bubble: bool,
    /// On its bar.
    pub bar: bool,
}

/// The bar as a message row draws it: everything its memo hashes.
#[derive(Clone, Debug, Hash, PartialEq)]
pub struct Bar {
    /// The reactions offered, and whether each is ours on the message.
    pub faces: Vec<(String, bool)>,
    /// Bitmask of each face's decoded/pending art state so late CDN loads redraw the open bar.
    pub art_mask: u16,
    /// The message is ours: it can be edited.
    pub own: bool,
    /// A right-aligned bubble can always overhang to its left.
    pub right_bubble: bool,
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
        let top = self.quick_reactions();
        let (right_bubble, art_mask) = {
            let model = self.m.read();
            let right_bubble = m.from_me && model.prefs.own_bubbles.unwrap_or(false)
                && !(pane == Pane::Main && m.thread_root.as_deref() == Some(m.id.as_str()));
            let mut mask = 0u16;
            for (i, key) in top.iter().take(8).enumerate() {
                let pic = super::reaction_pic(key);
                if model.media.picture(&pic).is_some() {
                    mask |= 1u16 << i;
                }
                if model.media.pending(&pic) {
                    mask |= 1u16 << (i + 8);
                }
            }
            (right_bubble, mask)
        };
        let faces = top
            .into_iter()
            .map(|k| {
                let mine = m.reactions.iter().any(|(r, _, mine)| *r == k && *mine);
                (k, mine)
            })
            .collect();
        Some(Bar { faces, art_mask, own: m.from_me, right_bubble, under_layer: self.ui.layers.top().is_some() || self.settings_open() })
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
        if inside && self.ui.scrollbars.is_gliding(crate::scrollbar::Surface::Transcript(pane)) {
            return;
        }
        let slot = &mut self.ui.reacts.hover[pane.ix()];
        match slot {
            Some(h) if h.msg == msg => h.bubble = inside,
            _ if inside => *slot = Some(MsgHover { msg: msg.to_owned(), bubble: true, bar: false }),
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

    /// The pointer is on neither the bubble nor its bar, and nothing pins
    /// it: the hover is over.
    pub(crate) fn drop_hover_if_gone(&mut self, pane: Pane) {
        let gone = self.ui.reacts.hover[pane.ix()].as_ref().is_some_and(|h| !h.bubble && !h.bar && !self.bar_pinned(pane, &h.msg));
        if gone {
            self.ui.reacts.hover[pane.ix()] = None;
        }
    }

    /// Clear an unpinned hover bar when wheel scrolling starts so a hovered
    /// bubble does not keep a raised blur chip active across scroll frames.
    pub(crate) fn clear_unpinned_hover(&mut self, pane: Pane) -> bool {
        let drop = self.ui.reacts.hover[pane.ix()].as_ref().is_some_and(|h| !self.bar_pinned(pane, &h.msg));
        if drop {
            self.ui.reacts.hover[pane.ix()] = None;
        }
        drop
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
        content = content.child(view(pane, msg, bar, book, media, t));
    }
    content
}

/// The bar: mostly above the bubble, overlapping only its top, so its own
/// hover keeps it out there. On the transcript's light frost, the offered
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
        .border(1.0, k.c.border_base)
        .on_hover_change(move |s: &mut Teams, inside, _| s.note_bar_hover(pane, &id, inside))
        .hover_delays(Duration::ZERO, GRACE);
    // Over the rows around its message; under a layer open over the
    // window (lifted, it was drawn over its own message's menu).
    if !bar.under_layer {
        r = r.raise();
    }
    r = chrome::transcript_chip(t, r);
    for (i, (key, mine)) in bar.faces.iter().enumerate() {
        let (m, kk, on_now) = (msg.to_owned(), key.clone(), *mine);
        let cell = IconButton::from_el(face_or_glyph(key, 16.0, book, media, t.text))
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
    r = r.child(button(&icons::MORE_HORIZONTAL, "More options", format!("bar-more-{msg}"), Box::new(on(msg, Teams::more_from_bar))));
    if bar.right_bubble {
        // Anchor to the bubble's top-right edge so a wider bar (e.g. 6–8
        // pinned reactions on a short message) overhangs left without
        // triggering a horizontal escape warning when unraised under a layer.
        return row().w(0.0).pin(None, Some(-22.0), Some(0.0), None).justify_end().child(r.shrink_by(0.0));
    }
    // The spacer takes only the width left over after the real buttons.
    // A short message starts the bar at its left edge on the first layout.
    row().pin(Some(0.0), Some(-22.0), Some(0.0), None)
        .child(rune::el().grow(1.0).min_w(0.0))
        .child(r.shrink_by(0.0))
}
