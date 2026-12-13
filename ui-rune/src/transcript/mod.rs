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
pub(crate) mod members;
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
pub use parts::{reaction_face, repliers};
pub use receipts::{Reads, Receipt, SeenHover, receipt};
pub use typing::{Typing, TypingLine};

use crate::look::{self, Look};
use crate::state::{History, Pane, Teams};
use crate::sync::OLDER_WITHIN;

/// The list's estimate for a message not yet built.
const ROW_H: f32 = 64.0;
/// How far under the header what scrolls up fades out.
const TOP_FADE: f32 = 20.0;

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
    /// The calls recorded here have been read for a meeting's ended lines.
    #[cfg(feature = "calls")]
    recordings_listed: bool,
    /// The conversation whose members' presence and faces the members
    /// panel last asked for.
    members_asked: Option<String>,
    /// By [`Pane`]: the day of the first row below the transcript's fade.
    top_day: [Option<TopDay>; Pane::COUNT],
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

/// The room left over the composer at the pane's top, so the tabs on its
/// top edge (who is typing, the stash's) stay inside the pane.
const COMPOSER_HEADROOM: f32 = 28.0;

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
    let typing = s.m.read().typing.line(&conv.id, s.ui.clock.now());
    let body = match &conv.history {
        History::NotCached => {
            let note = match (&conv.net.failed, s.svc.online()) {
                (Some(failed), _) => format!("This chat's messages didn't load: {failed}"),
                (None, true) => "Loading messages…".to_owned(),
                (None, false) => "No messages cached for this chat: teams-client hasn't opened it on this computer.".to_owned(),
            };
            let words = text(note).font(look::NOTE).color(t.tertiary).wrap().selectable(true).selection_color(t.selection);
            col().key("transcript-note").w_full().grow(1.0).min_h(0.0).px(crate::composer::SIDE_PAD).pb(composer_h)
                .center().child(col().key("transcript-note-scroll").min_h(0.0).shrink().scroll(ScrollSpec { stick_bottom: false }).child(words))
        }
        History::Known(messages) => {
            // Room below the newest message, none above the oldest: with
            // padding on top, a page prepended while the reader is at the
            // very top moves what they read (rune re-anchors on the new row
            // whose bottom shows in that padding, by its estimated height).
            // Each row keeps its own room above.
            let tab = typing.is_some() || !s.m.read().compose.message_stash.entries.is_empty();
            let gap = row::composer_gap(messages.last(), s.m.read().prefs.own_bubbles.unwrap_or(false), tab);
            let rows = col()
                .key("messages")
                .w_full()
                .px(crate::composer::SIDE_PAD)
                .pb(composer_h + gap)
                .growth(GrowthSpec::default())
                .virtual_rows(
                    messages.len(),
                    ROW_H,
                    move |s: &Teams, i| Cow::Owned(row::message_key(s, pane, i)),
                    move |s: &Teams, i| row::build(s, pane, i),
                )
                .virtual_rows_version(p.rev)
                .on_visible_rows(move |s: &mut Teams, rows| s.on_transcript_rows(pane, rows))
                // Only the date ignores the strip covered by the pill.
                // Keep asking for pictures even for partially visible rows.
                .visible_rows_inset(30.0, 0.0)
                .on_visible_rows_detail(move |s: &mut Teams, rows| s.note_top_day(pane, rows.overlapping));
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
            let frame = col().w_full().grow(1.0).min_h(0.0);
            let mut area = crate::scrollbar::framed(s, surface, frame, crate::autoscroll::on_middle(s, surface, list));
            if !s.ui.at_bottom[pane.ix()] && !messages.is_empty() {
                area = area.child(jump_button(pane, composer_h, &t));
            }
            // Where a link goes, in full, while the pointer is on it.
            area = area.children(crate::html_view::link_tip(s, pane, composer_h, &t));
            // What scrolls up under the header fades out there rather
            // than being sliced by its edge.
            area = area.child(rune::el().key("top-fade").pin(Some(0.0), Some(0.0), Some(0.0), None).h(TOP_FADE).gradient(t.canvas, t.canvas.alpha(0.0)).inert());
            // The day of what is at the top, once its divider has
            // scrolled away: a heading gives the time alone, and this
            // says of which day. A pill by itself, on what floats, with
            // no band of its own: the messages scroll behind it. Shown
            // only while they do, held and faded with the scrollbar, so
            // at rest the line under it is whole (Augie, 2026-12-12).
            // Keep the pulse bound even with the divider in view. The
            // scroll that hides the divider lands before the pill mounts.
            let mut date = hrow().key("top-day-row").pin(Some(0.0), Some(6.0), Some(0.0), None).justify_center().inert();
            if let Some(bar) = s.ui.scrollbars.get(surface) {
                let fade = rune::Anim::new(rune::Curve::Spring(rune::Spring::new(0.28, 0.0)));
                date = date.live_opacity(bar.day.smooth_with(rune::Anim::INSTANT).rest_with(fade));
            }
            if let Some(day) = s.ui.transcript.top_day[pane.ix()].as_ref().and_then(|day| day.pinned(pane)) {
                let pill = parts::day_pill(day, &t).key("top-day").transition(crate::chrome::instant());
                date = date.child(crate::chrome::floating(&t, pill));
            }
            area = area.child(date);
            // Out of the list's clip: who reacted, over their chip.
            area.children(crate::reactions::chips::people_list(s, pane, &t))
        }
    };
    // Pinned to the pane's foot and no taller than the pane (its height a
    // frame behind): the banners over its box scroll where they are too
    // many, the box staying in view (`composer::view`).
    let pane_h = rune::memo::layout_size(pane.key()).map_or(0.0, |[_, h]| h);
    let composer = crate::composer::view(s, pane, typing, &t, floating).pin(Some(0.0), None, Some(0.0), Some(0.0));
    let composer = if pane_h > 0.0 { composer.max_h((pane_h - COMPOSER_HEADROOM).max(0.0)) } else { composer };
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
        .on_press(move |s: &mut Teams, tx: &mut Tx| s.list_to_end(crate::scrollbar::Surface::Transcript(pane), tx));
    let button = k.elevate(button, &k.elevation.floating).key("jump-to-latest");
    hrow().pin(Some(0.0), None, Some(0.0), Some(composer_h + 10.0)).justify_center().transition(rune::Transition::opacity()).motion(k.motion.overlay).child(button)
}

impl Teams {
    /// The call of conversation `conv` that ran from `start` to `end`, as
    /// recorded on this computer: the recording of that chat's that began
    /// within the meeting (the GPUI app's rule), by its id, and whether
    /// it has a transcript. (A call joined from the calendar is recorded
    /// without its chat's id: that one is known by the meeting's name.)
    #[cfg(feature = "calls")]
    pub(crate) fn call_recording(&self, conv: &str, start: chrono::DateTime<chrono::Local>, end: chrono::DateTime<chrono::Local>) -> Option<(String, bool)> {
        let model = self.m.read();
        let title = model.sidebar.find(conv).map(|chat| chat.title.as_str());
        let began = |iso: &str| chrono::DateTime::parse_from_rfc3339(iso).ok().map(|d| d.with_timezone(&chrono::Local));
        self.ui
            .recordings
            .entries
            .iter()
            .find(|entry| {
                let of_chat = match entry.thread.as_deref() {
                    Some(recorded_in) => recorded_in == conv,
                    None => title == Some(entry.title.as_str()),
                };
                of_chat && began(&entry.started).is_some_and(|began| began >= start - chrono::Duration::minutes(10) && began <= end)
            })
            .map(|entry| (entry.id.clone(), entry.has_transcript))
    }

    /// A build without calls reads no recordings.
    #[cfg(not(feature = "calls"))]
    pub(crate) fn call_recording(&self, _: &str, _: chrono::DateTime<chrono::Local>, _: chrono::DateTime<chrono::Local>) -> Option<(String, bool)> {
        None
    }

    /// A meeting line's Recording button: the Recordings view, with that
    /// recording open in it (the GPUI app's `show_recordings` and
    /// `open_recording`).
    pub(crate) fn open_call_recording(&mut self, id: &str) {
        self.view_button(teams_model::AppView::Recordings);
        #[cfg(feature = "calls")]
        self.open_recording(id);
        #[cfg(not(feature = "calls"))]
        let _ = id;
    }

    /// The calls recorded here are read once a transcript shows a
    /// meeting's ended line, for it to lead to its recording (the GPUI
    /// app reads them as its first transcript is drawn). Whether any were
    /// found.
    #[cfg(feature = "calls")]
    fn list_recordings_for_calls(&mut self, pane: Pane, rows: std::ops::Range<usize>) -> bool {
        if self.ui.transcript.recordings_listed {
            return false;
        }
        let ended = self.m.read().panes[pane.ix()].conv.as_ref().is_some_and(|c| c.messages().get(rows).unwrap_or_default().iter().any(|m| m.call_event.as_ref().is_some_and(|e| e.ended)));
        if !ended {
            return false;
        }
        self.ui.transcript.recordings_listed = true;
        if self.ui.recordings.entries.is_empty() {
            self.list_recordings();
        }
        !self.ui.recordings.entries.is_empty()
    }

    #[cfg(not(feature = "calls"))]
    fn list_recordings_for_calls(&mut self, _: Pane, _: std::ops::Range<usize>) -> bool {
        false
    }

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
        // The members listed beside it: their presence and faces.
        if pane == Pane::Main {
            self.ask_for_panel_members();
        }
        self.list_recordings_for_calls(pane, rows)
    }

    fn note_top_day(&mut self, pane: Pane, mut rows: std::ops::Range<usize>) -> bool {
        let day = rows.next().and_then(|top| {
            let model = self.m.read();
            let messages = model.panes[pane.ix()].conv.as_ref()?.messages();
            let first = messages.get(top)?;
            let label = teams_model::vm::day_label(&first.iso)?;
            let previous = top.checked_sub(1).and_then(|i| teams_model::vm::day_label(&messages[i].iso));
            let divider = (previous.as_ref() != Some(&label)).then(|| format!("m-{}", first.id));
            Some(TopDay { label, divider })
        });
        let kept = &mut self.ui.transcript.top_day[pane.ix()];
        let changed = *kept != day;
        *kept = day;
        changed
    }
}

#[derive(PartialEq)]
struct TopDay {
    label: String,
    /// Key of the row carrying the day's divider, if it is still first.
    divider: Option<String>,
}

impl TopDay {
    fn pinned(&self, pane: Pane) -> Option<&str> {
        if let Some(key) = &self.divider {
            // Observe only the crossing, not every pixel of a long message.
            let top = rune::memo::window_layout_with(pane.key(), |r| r[1])?;
            if !rune::memo::window_layout_in_with(pane.key(), key, move |r| r[1] < top - 4.0)? {
                return None;
            }
        }
        Some(&self.label)
    }
}

