//! The GIF picker over the composer (the GPUI app's `gifs.rs`): a search
//! over Giphy through the official client's message extension (a POST
//! that only reads), a grid of three across of its animated previews, each
//! playing while in view, and a press that sends the GIF. A send changes
//! the service: an observer sends only to the notes chat, and elsewhere
//! changes nothing and says so. It is the layer stack's `Layer::GifPicker`.

use std::borrow::Cow;
use std::ops::Range;

use rune::{Align, El, GrowthSpec, KeyEvent, ScrollSpec, Side, SurfaceFit, TextEdit, Tx, col, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, TextInput};
use teams_core::api::models::Gif;

use crate::layers::Layer;
use crate::look::Look;
use crate::reactions::popup;
use crate::media::{Pic, Region};
use crate::gate::MessageWrite;
use crate::state::{Pane, Teams};
use crate::timers::Timer;

/// How long typing pauses before a search goes out, in seconds.
pub const SEARCH_DEBOUNCE: f64 = 0.350;
const TILE: f32 = 104.0;
const ROW_H: f32 = TILE + 4.0;
const PANEL_W: f32 = TILE * 3.0 + 4.0 * 2.0 + 12.0;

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
    /// How that search went, for the line in place of an empty grid.
    pub asked: Asked,
}

/// Where the picker's latest search is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    Waiting,
    Answered,
    Failed,
}

/// The picker's own state beside its layer slot.
#[derive(Default)]
pub struct GifUi {
    /// The search field.
    pub search: TextEdit,
    /// The latest search's number: an older answer is dropped.
    pub seq: u64,
    /// The rows of the grid on screen, as it last said.
    rows: Range<usize>,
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
        self.ui.layers.gif_picker = Some(GifPicker { pane, anchor, gifs: Vec::new(), asked: Asked::Waiting });
        self.search_gifs_now();
    }

    /// The search changed: it goes once typing pauses.
    fn gif_query_changed(&mut self) {
        self.ui.gifs.seq += 1;
        if let Some(picker) = self.ui.layers.gif_picker.as_mut() {
            picker.asked = Asked::Waiting;
        }
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            return self.search_gifs_now();
        }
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
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            self.on_gifs(seq, Ok(crate::web::gifs::search(&query)));
            return;
        }
        self.svc.spawn(move |client| async move { client.search_gifs(&query).await }, move |s: &mut Teams, result, _| s.on_gifs(seq, result));
    }

    fn retry_gifs(&mut self) {
        if let Some(picker) = self.ui.layers.gif_picker.as_mut() {
            picker.asked = Asked::Waiting;
        }
        self.search_gifs_now();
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
                picker.asked = Asked::Answered;
                // The grid says which rows it shows when they change, and
                // another search's answer is the same rows of other GIFs:
                // theirs are asked for here (a search over the trending
                // ones was a grid of empty tiles).
                self.on_gif_rows(self.ui.gifs.rows.clone());
                true
            }
            Err(e) => {
                log::warn!("gif search: {e:#}");
                // (Those shown answer other words.)
                picker.gifs.clear();
                picker.asked = Asked::Failed;
                true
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
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            return self.send_sample_gif(pane, &conv, &gif);
        }
        let html = format!(r#"<img src="{}" width="{}" height="{}" alt="{}">"#, gif.url, gif.width, gif.height, gif.title);
        let pending = self.show_pending(pane, &html, &[], &[]);
        let pending_done = pending.clone();
        let went = self.svc.spawn(
            move |client| async move { client.send_gif(&conv, &gif).await },
            move |s: &mut Teams, result, _| {
                if let Err(e) = result {
                    s.drop_pending(pane, &pending_done);
                    s.notify_private(format!("GIF not sent: {e:#}"), "GIF not sent. Try again.");
                }
                s.load_messages(pane, true);
                true
            },
        );
        if !went {
            self.drop_pending(pane, &pending);
        }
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
        self.ui.gifs.rows = rows.clone();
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

/// The picker, while open: on the kit's raised popover surface (the glass
/// while glass is on), arriving as the kit's popovers do, its search the
/// kit's plain field with Giphy's credit at its end.
pub fn view(s: &Teams, _size: [f32; 2]) -> Option<El> {
    let open = s.ui.layers.gif_picker.as_ref()?;
    let t = Look::current();
    let k = &t.kit;
    let search = TextInput::new(&s.ui.gifs.search)
        .plain()
        .width(None)
        .leading_icon(k.glyph.search)
        .leading_icon_size(14.0)
        .placeholder("Search GIFs")
        .label("Search GIFs")
        .trailing(text(if cfg!(target_arch = "wasm32") { "Larkspur" } else { "GIPHY" }).font(k.ty.small).color(t.ghost))
        .on_edit(|s: &mut Teams| &mut s.ui.gifs.search)
        .on_change(|s: &mut Teams, _: &mut Tx| s.gif_query_changed())
        .on_key(|s: &mut Teams, ev: &KeyEvent, tx: &mut Tx| s.gif_key(ev, tx))
        .build(k)
        .key("gif-search");
    let header = row().px(2.0).py(2.0).items_center().child(search);
    let rows = open.gifs.len().div_ceil(3);
    let grid = if open.gifs.is_empty() {
        let note = |words: &'static str| text(words).font(k.ty.text_xsmall).color(t.tertiary);
        let note = match open.asked {
            Asked::Waiting => crate::sidebar::loader(s, "gif-spinner", 14.0, &t).label("Searching for GIFs"),
            Asked::Answered => note("No GIFs for that"),
            Asked::Failed => col().items_center().gap(6.0).child(note("The GIFs could not be fetched.")).child(
                Button::new("Try again").variant(ButtonVariant::Ghost).control_size(ControlSize::Regular)
                    .on_press(|s: &mut Teams| s.retry_gifs()).build(k).key("gif-retry"),
            ),
        };
        col().key("gif-note").h(80.0).w_full().center().child(note)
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
    let panel = popup::surface(&t, col().key("gif-picker").w(PANEL_W), k.radius.lg)
        .child(header)
        .child(rune_kit::Divider::horizontal().build(k))
        .child(col().padding(6.0).child(grid));
    let panel = popup::raised_at(&t, panel, &open.anchor, Side::Top, Align::Start, 4.0);
    let modal = s.ui.forward.is_some() || s.ui.layers.modal_open();
    Some(popup::picker_backdrop("gif-picker-scrim", Layer::GifPicker, panel, modal))
}

/// Row `i` of the grid: up to three tiles.
fn tile_row(s: &Teams, i: usize) -> El {
    let t = Look::current();
    let mut r = row().h(ROW_H).gap(4.0).pb(4.0);
    let Some(picker) = s.ui.layers.gif_picker.as_ref() else { return r };
    for (j, gif) in picker.gifs.iter().enumerate().skip(i * 3).take(3) {
        let pic = tile_pic(gif);
        let media = &s.m.read().media;
        let round = t.kit.radius.md;
        let mut tile = col().size(TILE, TILE).radius(round).clip_rounded(round).fill(t.inset);
        if let Some(frames) = media.animation(&pic) {
            tile = tile.pixels_fit(&frames, SurfaceFit::Fill);
        } else if let Some(still) = media.picture(&pic) {
            tile = tile.pixels_fit(still.pixels(), SurfaceFit::Fill);
        }
        let pick = gif.clone();
        let label = if gif.title.trim().is_empty() { format!("Send GIF {}", j + 1) } else { format!("Send GIF, {}", gif.title) };
        let button = IconButton::from_el(tile).variant(IconButtonVariant::Ghost).side(TILE)
            .label(label)
            .on_press(move |s: &mut Teams, tx: &mut rune::Tx| {
                tx.instant();
                s.send_gif(pick.clone());
            })
            .build(&t.kit).key(format!("gif-{j}"));
        r = r.child(crate::chrome::keeps_focus(button));
    }
    r
}
