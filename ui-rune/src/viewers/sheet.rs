//! A workbook, as the GPUI app's `sheet_viewer.rs` shows one: a card's
//! small grid of its first sheet's first rows, and over the window a tab
//! per sheet, lettered columns and numbered rows, the rows a list built
//! only where it shows, so a long sheet opens at once. The row numbers
//! stay at the left while the cells scroll sideways, the letters above
//! scrolling with the cells and staying while the rows scroll down; the
//! wheel moves one way at a time (sideways when the gesture is mostly
//! sideways, or with Shift; otherwise down), as the GPUI app's scrollers
//! each take one axis. Sideways is a live offset the wheel moves without
//! drawing the rows again. Reading only: Edit in browser opens the file
//! there.

use std::borrow::Cow;

use rune::{El, GrowthSpec, ScrollSpec, TextStyle, Tx, WheelEvent, col, el, icon, memo, row, text};
use anomaly_rune_ui::Segmented;
use teams_core::util::FileCard;
use teams_model::sheet::{ROW_CAP, Sheet, Workbook, column_letters};

use super::card::PREVIEW_H;
use super::text::{DIALOG_HEADER, button};
use super::{SheetViewer, open_in_browser};
use crate::chrome::Dialog;
use crate::icons;
use crate::look::Look;
use crate::state::Teams;

const ROW_H: f32 = 26.0;
const HEAD_H: f32 = 26.0;
/// The row numbers' width.
const NUM_W: f32 = 44.0;
const CARD_ROWS: usize = 7;
const CARD_COLS: usize = 5;
const CELL: TextStyle = TextStyle::new(12.5, 400.0).lh(16.0);
const CELL_STRONG: TextStyle = TextStyle::new(12.5, 600.0).lh(16.0);
const SMALL: TextStyle = TextStyle::new(12.0, 400.0).lh(16.0);
const NOTE: TextStyle = TextStyle::new(11.0, 400.0).lh(14.0);

/// A cell, `w` by `h`, ruled at its right and foot in the table's rule; a
/// header's (`strong`) on the table's head (rune-kit's `MarkdownStyle::
/// from_kit` recipe, as `Look` keeps it). One line, as an unwrapped cell is in Excel.
fn cell(t: &Look, words: &str, w: f32, h: f32, strong: bool) -> El {
    let words = text(words.replace(['\n', '\r'], " ")).font(if strong { CELL_STRONG } else { CELL }).color(if strong { t.secondary } else { t.text });
    let c = row()
        .w(w)
        .h(h)
        .px(8.0)
        .items_center()
        .child(words.truncate().shrink().min_w(0.0))
        .child(el().w(1.0).pin(None, Some(0.0), Some(0.0), Some(0.0)).fill(t.table_rule))
        .child(el().h(1.0).pin(Some(0.0), None, Some(0.0), Some(0.0)).fill(t.table_rule));
    if strong { c.fill(t.table_head) } else { c }
}

/// The card's grid: the first sheet's first rows and columns, and how
/// much more there is.
pub fn card_grid(book: &Workbook, t: &Look) -> El {
    let Some(sheet) = book.sheets.first() else {
        return col().w_full().h(PREVIEW_H).center().child(text("An empty workbook").font(SMALL).color(t.tertiary));
    };
    let widths = sheet.column_widths();
    let cols = sheet.width.min(CARD_COLS);
    let mut grid = col().key("sheet-card").w_full().h(PREVIEW_H).radius(t.kit.radius.md).clip_rounded(t.kit.radius.md).border(1.0, t.table_rule).fill(t.table);
    for (r, line) in sheet.rows.iter().take(CARD_ROWS).enumerate() {
        let mut cells = row().clip_x();
        for (c, width) in widths.iter().take(cols).enumerate() {
            cells = cells.child(cell(t, line.get(c).map_or("", String::as_str), width.min(180.0), 24.0, r == 0));
        }
        grid = grid.child(cells);
    }
    if sheet.rows.len() > CARD_ROWS || sheet.width > cols || book.sheets.len() > 1 {
        let note = match book.sheets.len() {
            1 => format!("{} rows · {} columns", sheet.rows.len(), sheet.width),
            n => format!("{} rows · {} columns · {n} sheets", sheet.rows.len(), sheet.width),
        };
        grid = grid.child(text(note).key("sheet-card-note").font(NOTE).color(t.tertiary).px(8.0).py(3.0));
    }
    grid
}

/// The sheet showing.
fn shown(v: &SheetViewer) -> Option<&Sheet> {
    v.book.sheets.get(v.sheet_ix.min(v.book.sheets.len().saturating_sub(1)))
}

/// The viewer, the window less the modal's margin.
pub fn view(s: &Teams, v: &SheetViewer, size: [f32; 2]) -> El {
    let t = Look::current();
    let empty = Sheet { name: String::new(), rows: Vec::new(), width: 0, first_col: 0, first_row: 0, col_widths: Vec::new() };
    let sheet = shown(v).unwrap_or(&empty);
    let widths = sheet.column_widths();
    let cells_w: f32 = widths.iter().sum();
    // How far the cells may go sideways: what the viewport leaves of
    // them unseen, as last laid out (the view runs again when it changes).
    let seen = rune::memo::layout_size("sheet-rows").map_or(0.0, |[w, _]| w - NUM_W);
    let max = (cells_w - seen).max(0.0);
    v.max_x.set(max);
    if -v.x.get()[0] > max {
        v.x.set([-max, 0.0]);
    }

    let mut letters = row().live_offset(&v.x);
    for (c, w) in widths.iter().enumerate() {
        letters = letters.child(cell(&t, &column_letters(sheet.first_col + c as u32), *w, HEAD_H, true));
    }
    let head = row()
        .key("sheet-head")
        .w_full()
        .h(HEAD_H)
        .child(cell(&t, "", NUM_W, HEAD_H, true))
        .child(el().grow(1.0).min_w(0.0).h(HEAD_H).clip_rounded(0.0).child(letters))
        .on_wheel(|s: &mut Teams, e: WheelEvent, _: &mut Tx| s.sheet_wheel(&e));
    let rows = col()
        .key("sheet-rows-list")
        .w_full()
        .growth(GrowthSpec::default())
        .virtual_rows(sheet.rows.len(), ROW_H, |_: &Teams, i| Cow::Owned(format!("r{i}")), sheet_row);
    let list = col()
        .key("sheet-rows")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec { stick_bottom: false })
        // Its wheel goes to the sheet's columns first (`Teams::smooth_wheel`).
        .child(rows);
    let surface = crate::scrollbar::Surface::SheetViewer;
    let list = crate::scrollbar::framed(s, surface, col().w_full().grow(1.0).min_h(0.0), crate::autoscroll::on_middle(s, surface, list));
    let grid = col().key("sheet-grid").w_full().grow(1.0).min_h(0.0).child(head).child(list);

    let k = &t.kit;
    // A tab per sheet, a kit segmented control, while there is more than
    // one.
    let names: Vec<&str> = v.book.sheets.iter().map(|s| s.name.as_str()).collect();
    let tabs = (names.len() > 1).then(|| {
        let picker = Segmented::new("sheet-tabs", &names, Some(v.sheet_ix)).label("Worksheet").fit().on_pick(|s: &mut Teams, ix: usize, tx: &mut Tx| s.show_sheet(ix, tx)).build(t.paint());
        row().w_full().px(16.0).pb(10.0).child(picker)
    });
    let note = if v.book.truncated() { format!("first {ROW_CAP} rows") } else { format!("{} rows · {} columns", sheet.rows.len(), sheet.width) };
    let url = v.url.clone();
    let file = FileCard { name: v.title.clone(), ext: v.ext.clone(), url: v.url.clone() };
    let downloading = s.is_downloading(&crate::downloads::shared_key(&file.url));
    let actions = row()
        .w_full()
        .px(16.0)
        .pb(10.0)
        .gap(6.0)
        .items_center()
        .child(icon(&icons::FILE, 16.0).color(k.c.icon_accent))
        .child(text(note).key("sheet-viewer-note").font(k.ty.text_xsmall).color(k.c.text_faint))
        .child(el().grow(1.0))
        .children((!cfg!(target_arch = "wasm32")).then(|| button("Edit in browser", &icons::GLOBE).on_press(move |_: &mut Teams, tx: &mut Tx| open_in_browser(&url, tx)).build(t.paint()).key("sheet-viewer-open")))
        .child(button("Download", &icons::DOWNLOAD).busy(downloading).on_press(move |s: &mut Teams| s.download_shared_file(&file)).build(t.paint()).key("sheet-viewer-dl"));
    let rule = || rune_kit::Divider::horizontal().build(k);
    let content = col().key("sheet-viewer").w_full().h(size[1] - 48.0 - DIALOG_HEADER).child(actions).children(tabs).child(rule()).child(grid);
    Dialog::private_title("sheet-viewer", &v.title, &t, Teams::dismiss_top_layer).width(size[0] - 48.0).child(content).build(&t)
}

/// Row `i` of the sheet showing: its number, which stays, then its cells,
/// moved sideways by the viewer's offset.
fn sheet_row(s: &Teams, i: usize) -> El {
    let t = Look::current();
    let Some(v) = s.ui.layers.sheet_viewer.as_ref() else { return el() };
    let Some(sheet) = shown(v) else { return el() };
    let book = std::rc::Rc::as_ptr(&v.book) as usize;
    memo(format!("r{i}"), (book, v.sheet_ix, i, t.rev), || {
        let widths = sheet.column_widths();
        let line = sheet.rows.get(i);
        let mut cells = row().live_offset(&v.x);
        for (c, w) in widths.iter().enumerate() {
            cells = cells.child(cell(&t, line.and_then(|l| l.get(c)).map_or("", String::as_str), *w, ROW_H, false));
        }
        row()
            .w_full()
            .h(ROW_H)
            .child(cell(&t, &(sheet.first_row as usize + i + 1).to_string(), NUM_W, ROW_H, true).key("n"))
            .child(el().grow(1.0).min_w(0.0).h(ROW_H).clip_rounded(0.0).child(cells))
    })
}

impl Teams {
    /// A wheel over the sheet: a gesture mostly sideways, or with Shift,
    /// moves the cells sideways (taken); any other scrolls the rows.
    pub fn sheet_wheel(&mut self, e: &WheelEvent) -> bool {
        let Some(v) = self.ui.layers.sheet_viewer.as_ref() else { return false };
        let sideways = if e.mods.shift && e.dx == 0.0 { e.dy } else { e.dx };
        if sideways == 0.0 || (!e.mods.shift && e.dx.abs() <= e.dy.abs()) {
            return false;
        }
        let at = (-v.x.get()[0] - sideways).clamp(0.0, v.max_x.get());
        v.x.set([-at, 0.0]);
        true
    }

    /// Show sheet `ix`, from its first row and column.
    pub fn show_sheet(&mut self, ix: usize, tx: &mut Tx) {
        if let Some(v) = self.ui.layers.sheet_viewer.as_mut() {
            v.sheet_ix = ix;
            v.x.set([0.0, 0.0]);
            self.ui.scrollbars.stop(crate::scrollbar::Surface::SheetViewer);
            tx.scroll_to_instant("sheet-rows", 0.0, 0.0);
        }
    }
}
