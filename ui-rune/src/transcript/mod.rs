//! A pane's transcript: the open chat's messages as the GPUI app draws
//! them (`row`), in a virtual list anchored to the bottom, one memo per
//! message, under the top bar. Nearing the top of what is loaded
//! asks for the page before it. Once it isn't following its newest
//! message, a button goes back to it (the GPUI app's, shown while the list
//! isn't following its tail; the kit's, keeping the composer's keyboard). The composer floats over the list's foot
//! (`crate::composer`), the typing line over it, and the list keeps its
//! height clear below the last message, as the GPUI app's does. The
//! transcript is one selection, copied in the GPUI app's format (`copy`).

mod address;
pub(crate) mod body;
mod copy;
mod icons;
mod jump;
mod link_cards;
mod links;
mod parts;
mod receipts;
mod row;
pub(crate) mod scenes;
mod stand_in;
mod typing;

use std::borrow::Cow;
use std::cell::RefCell;
use std::rc::Rc;

use rune::{El, GrowthSpec, ScrollSpec, Tx, col, row as hrow, text};

pub use copy::CopyBook;
pub use jump::{CONTEXT as JUMP_CONTEXT, FLASH, Flash, Jump};
pub use parts::reaction_face;
pub use receipts::{Reads, Receipt, SeenHover, receipt};
pub use typing::{Typing, TypingLine};

use crate::look::{self, Look};
use crate::state::{History, Pane, Teams};
use crate::sync::OLDER_WITHIN;

/// The list's estimate for a message not yet built.
const ROW_H: f32 = 64.0;

/// The transcripts' state that only the window holds.
#[derive(Default)]
pub struct TranscriptUi {
    /// By [`Pane`]: a jump to a message under way.
    pub jumps: [Option<Jump>; Pane::COUNT],
    /// By [`Pane`]: the jumped-to message's flash.
    pub flash: [Option<Flash>; Pane::COUNT],
    /// By [`Pane`]: the "Seen by" list the pointer rested on the label of.
    pub seen_by: [Option<SeenHover>; Pane::COUNT],
    /// By [`Pane`]: when its "Seen by" list last closed, on the poll
    /// clock (the instant window's start).
    pub seen_closed: [Option<f64>; Pane::COUNT],
    /// By [`Pane`]: the rows its list last said were in view.
    pub rows: [std::ops::Range<usize>; Pane::COUNT],
    /// By [`Pane`]: whether its animations play, as its transcript was
    /// last found drawn (`Teams::sync_transcript_animations`).
    pub playing: [bool; Pane::COUNT],
    /// By [`Pane`]: what a copy reads, as of the messages' revision.
    books: RefCell<[Option<(BookKey, Rc<CopyBook>)>; Pane::COUNT]>,
    /// By [`Pane`]: where its transcript was last laid out in the window,
    /// for a file drag's hit test (`file_drop`).
    pub zones: [Option<[f32; 4]>; Pane::COUNT],
    /// A file drag over the window that rune doesn't hear (Wayland's,
    /// `file_drop`), while it is over it.
    pub drag: Option<crate::file_drop::FileDrag>,
    /// By [`Pane`]: the pictures, lone emoji and recording cards its
    /// selection reaches (`stand_in`), and how.
    pub stand_ins: [stand_in::Lit; Pane::COUNT],
    pub reach: [stand_in::Reach; Pane::COUNT],
    /// The words last copied out of a message here (a selection's copy,
    /// the menu's Copy and Copy message): pasted into a box, they are
    /// being quoted (`Teams::paste_into_composer`).
    pub copied: Rc<RefCell<Option<String>>>,
}

/// What a copy book was made from.
#[derive(Clone, PartialEq, Eq)]
struct BookKey {
    rev: u64,
    conv: String,
    names: usize,
    me: String,
    /// In streamer mode: the sidebar's rev, which the known names follow.
    streamer: Option<u64>,
}

impl Teams {
    /// What copying `sel` in `pane`'s transcript would put on the
    /// clipboard: the transcript's copy of it, or its text as drawn.
    pub(crate) fn selection_text(&self, pane: Pane, sel: &rune::TextSelection) -> String {
        copy::copy(&self.copy_book(pane), &self.ui.transcript.stand_ins[pane.ix()], sel).unwrap_or_else(|| sel.text().to_owned())
    }

    /// `text` was copied out of a message (by a menu's row; a selection's
    /// own copy notes itself).
    pub fn note_copied_from_message(&self, text: &str) {
        *self.ui.transcript.copied.borrow_mut() = Some(text.to_owned());
    }

    /// The copy book of `pane`'s conversation, made again when its
    /// messages changed.
    fn copy_book(&self, pane: Pane) -> Rc<CopyBook> {
        let p = &self.m.read().panes[pane.ix()];
        let conv = p.conv.as_ref();
        let key = BookKey {
            rev: p.rev,
            conv: conv.map(|c| c.id.clone()).unwrap_or_default(),
            names: self.m.read().sidebar.names.len(),
            me: self.m.read().me.name.clone(),
            streamer: self.m.read().prefs.streamer_mode.then_some(self.m.read().sidebar.rev),
        };
        let mut books = self.ui.transcript.books.borrow_mut();
        if let Some((k, book)) = &books[pane.ix()]
            && *k == key
        {
            return book.clone();
        }
        let messages = conv.map(|c| c.messages()).unwrap_or(&[]);
        let book = Rc::new(if key.streamer.is_some() {
            CopyBook::redacted(messages, &self.m.read().me.name, &self.m.read().sidebar.names, &self.known_names(pane))
        } else {
            CopyBook::new(messages, &self.m.read().me.name, &self.m.read().sidebar.names)
        });
        books[pane.ix()] = Some((key, book.clone()));
        book
    }
}

/// `pane`'s transcript and its composer; kit overlays they build go into
/// `floating`.
pub fn view(s: &Teams, pane: Pane, floating: &mut Vec<El>) -> El {
    let t = Look::current();
    let p = &s.m.read().panes[pane.ix()];
    let column = col().key(pane.key()).w_full().grow(1.0).min_h(0.0);
    let Some(conv) = &p.conv else {
        return column;
    };
    // The composer's height, a frame behind (settled in the same commit),
    // kept clear below the last message.
    let composer_h = rune::memo::layout_size(&crate::composer::key_path(pane)).map_or(0.0, |[_, h]| h);
    let body = match &conv.history {
        History::NotCached => {
            let note = match (&conv.net.failed, s.svc.online()) {
                (Some(failed), _) => format!("This chat's messages didn't load: {failed}"),
                (None, true) => "Loading messages…".to_owned(),
                (None, false) => "No messages cached for this chat: teams-client hasn't opened it on this computer.".to_owned(),
            };
            col().key("transcript-note").w_full().grow(1.0).center().child(text(note).font(look::NOTE).color(t.tertiary))
        }
        History::Known(messages) => {
            // Room below the newest message, none above the oldest: with
            // padding on top, a page prepended while the reader is at the
            // very top moves what they read (rune re-anchors on the new row
            // whose bottom shows in that padding, by its estimated height).
            // Each row keeps its own room above.
            let rows = col()
                .key("messages")
                .w_full()
                .px(crate::composer::SIDE_PAD)
                .pb(composer_h + 24.0)
                .growth(GrowthSpec::default())
                .virtual_rows(
                    messages.len(),
                    ROW_H,
                    move |s: &Teams, i| Cow::Owned(row::message_key(s, pane, i)),
                    move |s: &Teams, i| row::build(s, pane, i),
                )
                .virtual_rows_version(p.rev)
                .on_visible_rows(move |s: &mut Teams, rows| s.on_transcript_rows(pane, rows));
            let rows = crate::autoscroll::text_column(rows);
            let book = s.copy_book(pane);
            let lit = s.ui.transcript.stand_ins[pane.ix()].clone();
            let copied = s.ui.transcript.copied.clone();
            let list = col()
                .key("transcript")
                .w_full()
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec { stick_bottom: true })
                .on_at_bottom(move |s: &mut Teams, at| s.ui.at_bottom[pane.ix()] = at)
                .selection_group(true)
                .selection_copy(move |sel| {
                    let text = copy::copy(&book, &lit, sel);
                    *copied.borrow_mut() = Some(text.clone().unwrap_or_else(|| sel.text().to_owned()));
                    text
                })
                // The stand-ins it reaches, lit whole as the GPUI app's:
                // those it selects some of, and the one a drag's end is in.
                .on_selection_change(move |s: &mut Teams, change, tx| s.transcript_selection_changed(pane, change, tx))
                .on_pointer_move_local(move |s: &mut Teams, p, tx| s.transcript_pointer_moved(pane, (p.window_x, p.window_y), tx))
                .child(rows);
            // Its scrollbar over its right edge, and middle-click autoscroll
            // (its rows a `text_column`, so dragging still selects).
            let surface = crate::scrollbar::Surface::Transcript(pane);
            let list = crate::scrollbar::watch(s, surface, crate::autoscroll::on_middle(s, surface, list));
            // Unkeyed, so the viewport's key path stays `pane-main/transcript`.
            let mut area = col().w_full().grow(1.0).min_h(0.0).child(list).children(crate::scrollbar::track(s, surface));
            if !s.ui.at_bottom[pane.ix()] && !messages.is_empty() {
                area = area.child(jump_button(pane, composer_h, &t));
            }
            // Where a link goes, in full, while the pointer is on it.
            area = area.children(crate::html_view::link_tip(s, pane, composer_h, &t));
            // Out of the list's clip: who reacted, over their chip.
            area.children(crate::reactions::chips::people_list(s, pane, &t))
        }
    };
    let typing = s.m.read().typing.line(&conv.id, s.ui.clock.now());
    let composer = crate::composer::view(s, pane, typing, &t, floating).pin(Some(0.0), None, Some(0.0), Some(0.0));
    // Files dropped on the pane stage on its composer; while they are
    // dragged over it, its drop zone over everything.
    column
        .child(body)
        .child(composer)
        .children(crate::composer::toast(s, pane, composer_h + 12.0, &t))
        .children(crate::composer::drop_zone(s, pane, &t))
        .on_drop_files(move |s: &mut Teams, files, _| s.drop_files(pane, files))
        .on_drop_hover(move |s: &mut Teams, over, _| s.light_drop_zone(pane, over))
        // Where it is, for the drags rune doesn't hear; nothing drawn changes.
        .on_layout_tx(move |s: &mut Teams, rect, tx| {
            s.note_pane_zone(pane, rect);
            tx.live_only();
        })
}

/// The button back to the newest message, centred over the list's foot,
/// above the composer (`composer_h` tall), fading in and out where it
/// shows: an opaque disc under the floating shadow (`chrome::chip`), as
/// the GPUI app's is a chip the messages don't show through (the kit's
/// neutral button, which it was, is a wash). A press leaves the composer
/// typing.
fn jump_button(pane: Pane, composer_h: f32, t: &Look) -> El {
    let k = &t.kit;
    let button = crate::chrome::chip(t, k.glyph.chevron_down, 36.0, "Jump to the newest message")
        .radius(18.0)
        .border(1.0, k.c.border_muted)
        .on_press_tx(move |s: &mut Teams, tx: &mut Tx| s.list_to_end(crate::scrollbar::Surface::Transcript(pane), tx));
    let button = k.elevate(button, &k.elevation.floating).key("jump-to-latest");
    hrow().pin(Some(0.0), None, Some(0.0), Some(composer_h + 10.0)).justify_center().transition(rune::Transition::opacity()).motion(k.motion.overlay).child(button)
}

impl Teams {
    /// The rows `rows` of `pane`'s transcript are in view: their pictures
    /// are wanted, and once the reader has left its newest and nears the
    /// oldest loaded, the page before is asked for (only then: a short
    /// chat shows its first row from the start, and would page its whole
    /// history in).
    fn on_transcript_rows(&mut self, pane: Pane, rows: std::ops::Range<usize>) -> bool {
        self.want_message_pictures(pane, rows.clone());
        self.want_file_previews(pane, rows.clone());
        if rows.start < OLDER_WITHIN && !self.ui.at_bottom[pane.ix()] {
            self.load_older(pane);
        }
        false
    }
}
