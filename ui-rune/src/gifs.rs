//! The GIF picker over the composer (the GPUI app's `gifs.rs`): a search
//! over Giphy through the official client's message extension (a POST
//! that only reads), a grid of three across of its animated previews, each
//! playing while in view, and a press that sends the GIF. A send changes
//! the service: an observer sends only to the notes chat, and elsewhere
//! changes nothing and says so. It is the layer stack's `Layer::GifPicker`.

use std::borrow::Cow;
use std::ops::Range;

use rune::{Align, Cursor, El, GrowthSpec, KeyEvent, ScrollSpec, Side, SurfaceFit, TextEdit, TextStyle, Tx, col, el, icon, row, text, text_input};
use teams_core::api::models::Gif;

use crate::icons;
use crate::layers::Layer;
use crate::look::{self, Look};
use crate::media::{Pic, Region};
use crate::gate::MessageWrite;
use crate::state::{Pane, Teams};
use crate::timers::Timer;

/// How long typing pauses before a search goes out, in seconds.
pub const SEARCH_DEBOUNCE: f64 = 0.350;
const TILE: f32 = 104.0;
const ROW_H: f32 = TILE + 4.0;
const PANEL_W: f32 = TILE * 3.0 + 4.0 * 2.0 + 12.0;
const NOTE: TextStyle = TextStyle::new(12.0, 400.0).lh(16.0);
const GIPHY: TextStyle = TextStyle::new(10.0, 400.0).lh(13.0);

/// The picker while open.
#[derive(Clone, Debug, PartialEq)]
pub struct GifPicker {
    /// The pane whose conversation a GIF goes to.
    pub pane: Pane,
    /// The key of the element it was opened from (the composer's GIF
    /// button), which it is anchored to.
    pub anchor: String,
    /// What the last search found.
    pub gifs: Vec<Gif>,
}

/// The picker's own state beside its layer slot.
#[derive(Default)]
pub struct GifUi {
    /// The search field.
    pub search: TextEdit,
    /// The latest search's number: an older answer is dropped.
    pub seq: u64,
}

impl Teams {
    /// Open the GIF picker for `pane`'s conversation under the element keyed
    /// `anchor`, with the keyboard in its empty search, and the trending
    /// GIFs asked for. Nothing opens without a conversation.
    pub fn open_gif_picker(&mut self, pane: Pane, anchor: String) {
        if self.open_id(pane).is_none() {
            return;
        }
        let search = &mut self.ui.gifs.search;
        *search = TextEdit::new("");
        search.focused = true;
        self.ui.layers.gif_picker = Some(GifPicker { pane, anchor, gifs: Vec::new() });
        self.search_gifs_now();
    }

    /// The search changed: it goes once typing pauses.
    fn gif_query_changed(&mut self) {
        self.ui.gifs.seq += 1;
        let at = self.ui.clock.now() + SEARCH_DEBOUNCE;
        self.ui.timers.arm(at, Timer::GifSearch(self.ui.gifs.seq));
    }

    /// Typing paused (`Timer::GifSearch`): search, if nothing was typed
    /// since and the picker is open.
    pub(crate) fn gif_search_due(&mut self, seq: u64) -> bool {
        if seq == self.ui.gifs.seq && self.ui.layers.gif_picker.is_some() {
            self.search_gifs_now();
        }
        false
    }

    fn search_gifs_now(&mut self) {
        self.ui.gifs.seq += 1;
        let seq = self.ui.gifs.seq;
        let query = self.ui.gifs.search.text.trim().to_owned();
        self.svc.spawn(move |client| async move { client.search_gifs(&query).await }, move |s: &mut Teams, result, _| s.on_gifs(seq, result));
    }

    /// Search `seq`'s answer: what the grid shows, unless a later search
    /// went or the picker closed. Whether the view changed.
    pub fn on_gifs(&mut self, seq: u64, result: anyhow::Result<Vec<Gif>>) -> bool {
        if seq != self.ui.gifs.seq {
            return false;
        }
        let Some(picker) = self.ui.layers.gif_picker.as_mut() else { return false };
        match result {
            Ok(gifs) => {
                picker.gifs = gifs;
                true
            }
            Err(e) => {
                log::warn!("gif search: {e:#}");
                false
            }
        }
    }

    /// `gif` pressed: the picker closes and it goes to the conversation,
    /// which is read again; where this copy may not write, nothing is sent
    /// and the toast says so.
    pub fn send_gif(&mut self, gif: Gif) {
        let Some(picker) = self.ui.layers.gif_picker.as_ref() else { return };
        let pane = picker.pane;
        let Some(conv) = self.open_id(pane) else { return };
        self.close_layer(Layer::GifPicker);
        if self.message_write(&conv) == MessageWrite::ReadOnly {
            self.refused_here("GIF not sent");
            return;
        }
        self.svc.spawn(
            move |client| async move { client.send_gif(&conv, &gif).await },
            move |s: &mut Teams, result, _| {
                if let Err(e) = result {
                    s.notify(format!("GIF not sent: {e:#}"));
                }
                s.load_messages(pane, true);
                true
            },
        );
    }

    /// A key in the focused search: Escape goes down the window's chain,
    /// which closes the picker.
    fn gif_key(&mut self, ev: &KeyEvent, tx: &mut Tx) -> bool {
        match ev.key {
            rune::Key::Escape => self.escape(tx),
            _ => false,
        }
    }

    /// The grid shows rows `rows`: their previews are wanted, and play.
    fn on_gif_rows(&mut self, rows: Range<usize>) -> bool {
        let Some(picker) = self.ui.layers.gif_picker.as_ref() else { return false };
        let tiles = rows.start * 3..(rows.end * 3).min(picker.gifs.len());
        let pics: Vec<Pic> = picker.gifs.get(tiles.start.min(tiles.end)..tiles.end).unwrap_or_default().iter().map(tile_pic).collect();
        for pic in &pics {
            self.want_picture(pic);
        }
        self.m.write().media.show(Region::GifPicker, pics.clone());
        self.m.write().media.show_animations(Region::GifPicker, pics);
        false
    }

    /// The picker closed: its previews may go, and stop.
    pub(crate) fn gif_picker_closed(&mut self) {
        self.m.write().media.show(Region::GifPicker, Vec::new());
        self.m.write().media.show_animations(Region::GifPicker, Vec::new());
        self.ui.gifs.search.focused = false;
    }
}

/// A GIF's tile: its animated WebP rendition, as the official grid plays.
fn tile_pic(gif: &Gif) -> Pic {
    Pic::Remote(gif.webp.clone())
}

/// The picker, while open.
pub fn view(s: &Teams, _size: [f32; 2]) -> Option<El> {
    let open = s.ui.layers.gif_picker.as_ref()?;
    let t = Look::current();
    let search = text_input(&s.ui.gifs.search, look::LABEL)
        .key("gif-search")
        .single_line()
        .grow(1.0)
        .min_w(0.0)
        .color(t.text)
        .placeholder("Search GIFs", t.secondary)
        .caret(t.text, t.selection)
        .on_edit(|s: &mut Teams| &mut s.ui.gifs.search)
        .on_input_change(|s: &mut Teams, _| s.gif_query_changed())
        .on_input_key(|s: &mut Teams, ev, tx| s.gif_key(ev, tx));
    let header = row()
        .px(10.0)
        .h(36.0)
        .gap(8.0)
        .items_center()
        .child(icon(&icons::component::SEARCH, 14.0).color(t.tertiary))
        .child(search)
        .child(text("GIPHY").font(GIPHY).color(t.ghost));
    let rows = open.gifs.len().div_ceil(3);
    let grid = if open.gifs.is_empty() {
        let note = if s.ui.gifs.search.text.trim().is_empty() { "Loading GIFs…" } else { "No GIFs for that" };
        col().key("gif-note").h(80.0).w_full().center().child(text(note).font(NOTE).color(t.tertiary))
    } else {
        let version = (open.gifs.len(), open.gifs.first().map(|g| g.url.clone()));
        let list = col()
            .key("gif-rows")
            .w_full()
            .growth(GrowthSpec::default())
            .virtual_rows(rows, ROW_H, |_: &Teams, i| Cow::Owned(format!("gif-row-{i}")), |s: &Teams, i| tile_row(s, i))
            .virtual_rows_version(version)
            .on_visible_rows(|s: &mut Teams, rows| s.on_gif_rows(rows));
        let h = (rows as f32 * ROW_H).min(340.0);
        let grid = col().key("gif-grid").w_full().h(h).scroll(ScrollSpec { stick_bottom: false }).child(list);
        let surface = crate::scrollbar::Surface::GifPicker;
        crate::scrollbar::framed(s, surface, col().w_full().h(h), crate::autoscroll::on_middle(s, surface, grid))
    };
    let panel = crate::float::glass(col().key("gif-picker").w(PANEL_W).radius(10.0), &t)
        .child(header)
        .child(el().w_full().h(1.0).fill(t.border))
        .child(col().padding(6.0).child(grid))
        .anchored(open.anchor.clone(), Side::Top, Align::Start, 4.0);
    Some(crate::float::popover("gif-picker-scrim", Layer::GifPicker, panel))
}

/// Row `i` of the grid: up to three tiles.
fn tile_row(s: &Teams, i: usize) -> El {
    let t = Look::current();
    let mut r = row().h(ROW_H).gap(4.0).pb(4.0);
    let Some(picker) = s.ui.layers.gif_picker.as_ref() else { return r };
    for (j, gif) in picker.gifs.iter().enumerate().skip(i * 3).take(3) {
        let pic = tile_pic(gif);
        let media = &s.m.read().media;
        let mut tile = col().key(format!("gif-{j}")).size(TILE, TILE).radius(6.0).clip_rounded(6.0).fill(t.inset).cursor(Cursor::Pointer);
        if let Some(frames) = media.animation(&pic) {
            tile = tile.role("image").label(gif.title.clone()).pixels_fit(&frames, SurfaceFit::Fill);
        } else if let Some(still) = media.picture(&pic) {
            tile = tile.role("image").label(gif.title.clone()).pixels_fit(still.pixels(), SurfaceFit::Fill);
        }
        let pick = gif.clone();
        r = r.child(tile.on_press_tx(move |s: &mut Teams, tx| {
            tx.instant();
            s.send_gif(pick.clone());
        }));
    }
    r
}
