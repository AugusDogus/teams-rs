//! The reactions under a message, as the GPUI app draws them
//! (`render_reactions`): a chip per reaction, its art (15 pt) and how many
//! even for one, ours edged in the accent; a press reacts or takes
//! ours back. Resting on a chip that others reacted with lists who did
//! (`render_reaction_people`): after a short wait, on the kit's raised
//! popover surface (the glass while glass is on) over the chip, kept
//! inside the window, open while the pointer is on the chip or the list.
//! A chip's count rolls when it changes (rune-kit's RollingText).

use std::time::Duration;

use rune::{Align, Color, El, Side, SurfaceFit, TextStyle, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, RollingText};
use teams_model::MessageVm;

use super::{EmojiBook, emoji_name, popup, reaction_pic};
use crate::look::Look;
use crate::media::Media;
use crate::state::{Pane, Teams};

/// How long the pointer rests on a chip before its list opens, and how
/// long the list outlasts it (the GPUI app's `reaction_hover`).
const OPEN_AFTER: Duration = Duration::from_millis(350);
const GRACE: Duration = Duration::from_millis(80);

pub(crate) const FACE: f32 = 15.0;
pub(crate) const HEIGHT: f32 = 22.0;
pub(crate) const RADIUS: f32 = 10.0;
const _: () = assert!(FACE <= HEIGHT && RADIUS * 2.0 <= HEIGHT);

pub(super) fn style(chip: El, mine: bool, t: &Look) -> El {
    chip.fill(t.kit.c.layer_01)
        .gap(3.0).px(6.0).h(HEIGHT).radius(RADIUS).clip_x()
        .border(1.0, if mine { t.accent_edge } else { t.kit.c.border_base })
}

/// The chip of reaction `key` on message `msg`: what its list is anchored
/// to.
pub fn chip_key(msg: &str, key: &str) -> String {
    format!("rx-{msg}-{key}")
}

/// Which chip's list is open, and where the pointer is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PeopleHover {
    pub pane: Option<Pane>,
    pub msg: String,
    pub key: String,
    pub chip: bool,
    pub list: bool,
    /// When a list last closed, on the poll clock (the instant window's
    /// start).
    pub last_closed: Option<f64>,
}

/// Draw the bundled or downloaded art for `key` at `size`. While waiting
/// for the image, reserve the same space as the
/// GPUI app's `reaction_face` (never the emoji font, whose pictures aren't
/// Teams', nor a custom emoji's key). A Fluent reaction's character (the
/// catalog's, `book`) stays in it, unseen, as what the face says.
pub fn face(key: &str, size: f32, book: &EmojiBook, media: &Media) -> El {
    face_with_fallback(key, size, book, media, Color::TRANSPARENT)
}

/// Like [`face`], but shows the Unicode emoji glyph in `fallback` instead of an
/// empty box when Fluent art is unavailable (offline or failed fetch). While a
/// CDN download is pending online, it stays transparent so the OS emoji font
/// never flashes before Fluent art arrives.
pub fn face_or_glyph(key: &str, size: f32, book: &EmojiBook, media: &Media, fallback: Color) -> El {
    let pic = reaction_pic(key);
    let color = if media.pending(&pic) { Color::TRANSPARENT } else { fallback };
    face_with_fallback(key, size, book, media, color)
}

fn face_with_fallback(key: &str, size: f32, book: &EmojiBook, media: &Media, fallback: Color) -> El {
    let slot = col().size(size, size).center().clip_x();
    let glyph = || text(book.glyph(key)).font(TextStyle::new(size * 0.94, 400.0).lh(size));
    match media.picture(&reaction_pic(key)) {
        Some(art) if key.contains(';') => {
            slot.child(el().role("image").label(emoji_name(key)).size(size, size).pixels_fit(art.pixels(), SurfaceFit::Fit))
        }
        Some(art) => slot.role("image").label(key).pixels_fit(art.pixels(), SurfaceFit::Fit).child(glyph().color(Color::TRANSPARENT)),
        None if key.contains(';') => slot,
        None => slot.child(glyph().color(fallback)),
    }
}

/// The chips under message `m` of `pane`; `instant`: a list closed a
/// moment ago, so a chip's opens without the pointer's rest.
pub fn view(pane: Pane, m: &MessageVm, me: &str, book: &EmojiBook, media: &Media, instant: bool, t: &Look) -> El {
    let rest = if instant { Duration::ZERO } else { OPEN_AFTER };
    let kit = &t.kit;
    let mut r = row().items_center().flex_wrap().gaps(4.0, 4.0);
    for (key, count, mine) in &m.reactions {
        let (msg, k, was_mine) = (m.id.clone(), key.clone(), *mine);
        let ink = if *mine { t.text } else { t.tertiary };
        let digits = RollingText::new(format!("rxn-{}-{}-{key}", pane.key(), m.id), count.to_string())
            .font(crate::look::META).color(ink).value(*count as f64).build(kit);
        let chip = Button::new(format!("{}, {count}", emoji_name(key)))
            .variant(ButtonVariant::Ghost)
            .control_size(ControlSize::Mini)
            .pressed(*mine)
            .leading(face(key, FACE, book, media))
            .label_with(move |_, _| digits)
            .on_press(move |s: &mut Teams, tx: &mut rune::Tx| {
                tx.instant();
                s.toggle_reaction(pane, &msg, &k, !was_mine);
            })
            .build(kit)
            .key(chip_key(&m.id, key));
        let mut chip = crate::chrome::keeps_focus(style(chip, *mine, t));
        // Nothing to learn from a list of just us.
        if m.reaction_users.get(key).is_some_and(|ids| ids.iter().any(|id| id != me)) {
            let (msg, k) = (m.id.clone(), key.clone());
            chip = chip
                .on_hover_change(move |s: &mut Teams, inside, tx| {
                    s.note_chip_hover(pane, &msg, &k, inside);
                    s.wake_for_timers(tx);
                })
                .hover_delays(rest, GRACE);
        }
        r = r.child(chip.shrink_by(0.0));
    }
    r
}

impl Teams {
    fn note_chip_hover(&mut self, pane: Pane, msg: &str, key: &str, inside: bool) {
        let h = &mut self.ui.reacts.people;
        let was_open = h.chip || h.list;
        let same = h.pane == Some(pane) && h.msg == msg && h.key == key;
        match (same, inside) {
            (true, _) => h.chip = inside,
            (false, true) => *h = PeopleHover { pane: Some(pane), msg: msg.to_owned(), key: key.to_owned(), chip: true, list: false, last_closed: h.last_closed },
            (false, false) => {}
        }
        self.people_list_gone(was_open);
    }

    fn note_people_list_hover(&mut self, inside: bool) {
        let h = &mut self.ui.reacts.people;
        let was_open = h.chip || h.list;
        h.list = inside;
        self.people_list_gone(was_open);
    }

    /// The pointer is off a list that was open and its chip: it closed,
    /// the instant window starting.
    fn people_list_gone(&mut self, was_open: bool) {
        let h = &self.ui.reacts.people;
        if was_open && !h.chip && !h.list {
            self.ui.reacts.people.last_closed = Some(self.hover_list_closed());
        }
    }

    /// A list of who reacted closed a moment ago: the next opens without
    /// the rest and without its entrance (the GPUI app's
    /// `reaction_hover.instant()`).
    pub fn people_list_instant(&self) -> bool {
        crate::profile::in_instant_window(self.ui.reacts.people.last_closed, self.ui.clock.now())
    }

    /// Who reacted with `key` to message `msg` of `pane`'s conversation,
    /// by id and name: us as "You".
    pub fn reacted(&self, pane: Pane, msg: &str, key: &str) -> Vec<(String, String)> {
        let model = self.m.read();
        let messages = model.panes[pane.ix()].conv.as_ref().map(|c| c.messages()).unwrap_or(&[]);
        let Some(ids) = messages.iter().find(|m| m.id == msg).and_then(|m| m.reaction_users.get(key)) else { return Vec::new() };
        if !ids.iter().any(|id| *id != model.me.id) {
            return Vec::new();
        }
        ids.iter()
            .map(|id| {
                let name = if *id == model.me.id { "You".to_owned() } else { model.sidebar.names.get(id).cloned().unwrap_or_else(|| "Unknown".into()) };
                (id.clone(), name)
            })
            .collect()
    }
}

/// The list over the chip whose list is open in `pane`, at the root of
/// the pane's transcript (out of its scroll's clip), anchored over the
/// chip and kept inside the window.
pub fn people_list(s: &Teams, pane: Pane, t: &Look) -> Option<El> {
    let h = &s.ui.reacts.people;
    if h.pane != Some(pane) || !(h.chip || h.list) {
        return None;
    }
    let people = s.reacted(pane, &h.msg, &h.key);
    if people.is_empty() {
        return None;
    }
    let media = &s.m.read().media;
    let k = &t.kit;
    let mut list = col().role("list").label("People who reacted")
        .gap(1.0)
        .child(row().gap(6.0).items_center().px(8.0).pt(4.0).pb(2.0).child(face(&h.key, 14.0, &s.m.read().emoji, media)).child(text(people.len().to_string()).font(k.ty.small).color(t.tertiary)));
    for (id, name) in &people {
        list = list.child(popup::person_row(id, name, "reacted-name", media, t));
    }
    // It arrives from the chip as the kit's popovers do, but not in the
    // instant window.
    let panel = popup::surface(t, list.padding(4.0), k.radius.lg).key("reaction-people");
    let anchor = chip_key(&h.msg, &h.key);
    let panel = if s.people_list_instant() {
        panel.anchored_fit(anchor, Side::Top, Align::Start, 2.0).transition(crate::chrome::instant())
    } else {
        crate::chrome::raised_in(k, panel, &anchor, Side::Top, Align::Start, 2.0)
    };
    let panel = panel
        .on_hover_change(|s: &mut Teams, inside, tx| {
            s.note_people_list_hover(inside);
            s.wake_for_timers(tx);
        })
        .hover_delays(Duration::ZERO, GRACE);
    Some(panel)
}
