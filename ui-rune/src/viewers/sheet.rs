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

use rune::{Color, Cursor, El, GrowthSpec, ScrollSpec, TextStyle, Tx, WheelEvent, col, el, icon, memo, row, text};
use teams_core::util::FileCard;
use teams_model::sheet::{ROW_CAP, Sheet, Workbook, column_letters};

use super::card::PREVIEW_H;
use super::text::{button, close};
use super::{SheetViewer, open_in_browser};
use crate::icons;
use crate::layers::Layer;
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
const TITLE: TextStyle = TextStyle::new(14.0, 600.0).lh(20.0);
const SMALL: TextStyle = TextStyle::new(12.0, 400.0).lh(16.0);
const NOTE: TextStyle = TextStyle::new(11.0, 400.0).lh(14.0);

/// A cell, `w` by `h`, ruled at its right and foot; a header's (`strong`)
/// on the inset ground. One line, as an unwrapped cell is in Excel.
fn cell(t: &Look, words: &str, w: f32, h: f32, strong: bool) -> El {
    let words = text(words.replace(['\n', '\r'], " ")).font(if strong { CELL_STRONG } else { CELL }).color(if strong { t.secondary } else { t.text });
    let c = row()
        .w(w)
        .h(h)
        .px(8.0)
        .items_center()
        .child(words.truncate().shrink().min_w(0.0))
        .child(el().w(1.0).pin(None, Some(0.0), Some(0.0), Some(0.0)).fill(t.border))
        .child(el().h(1.0).pin(Some(0.0), None, Some(0.0), Some(0.0)).fill(t.border));
    if strong { c.fill(t.inset) } else { c }
}

/// The card's grid: the first sheet's first rows and columns, and how
/// much more there is.
pub fn card_grid(book: &Workbook, t: &Look) -> El {
    let Some(sheet) = book.sheets.first() else {
        return col().w_full().h(PREVIEW_H).center().child(text("An empty workbook").font(SMALL).color(t.tertiary));
    };
    let widths = sheet.column_widths();
    let cols = sheet.width.min(CARD_COLS);
    let ground = Color { a: t.inset.a * 0.4, ..t.inset };
    let mut grid = col().key("sheet-card").w_full().h(PREVIEW_H).radius(6.0).clip_rounded(6.0).border(1.0, t.border).fill(ground);
    for (r, line) in sheet.rows.iter().take(CARD_ROWS).enumerate() {
        let mut cells = row();
        for c in 0..cols {
            cells = cells.child(cell(t, line.get(c).map_or("", String::as_str), widths[c].min(180.0), 24.0, r == 0));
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
        .on_wheel(|s: &mut Teams, e: WheelEvent, _: &mut Tx| s.sheet_wheel(&e))
        .child(rows);
    let surface = crate::scrollbar::Surface::SheetViewer;
    let list = crate::scrollbar::framed(s, surface, col().w_full().grow(1.0).min_h(0.0), crate::autoscroll::on_middle(s, surface, list));
    let grid = col().key("sheet-grid").w_full().grow(1.0).min_h(0.0).child(head).child(list);

    let mut tabs = row().key("sheet-tabs").w_full().h(36.0).px(12.0).gap(4.0).items_center();
    for (ix, s) in v.book.sheets.iter().enumerate() {
        let on = ix == v.sheet_ix;
        let mut tab = row().key(format!("sheet-tab-{ix}")).h(26.0).px(10.0).items_center().radius(6.0).cursor(Cursor::Pointer);
        tab = if on {
            tab.fill(t.overlay).child(text(&s.name).font(TextStyle { weight: 600.0, ..super::text::BUTTON }).color(t.text))
        } else {
            tab.hover(t.overlay).child(text(&s.name).font(super::text::BUTTON).color(t.secondary))
        };
        tabs = tabs.child(tab.on_press_tx(move |s: &mut Teams, tx: &mut Tx| s.show_sheet(ix, tx)));
    }
    let note = if v.book.truncated() { format!("first {ROW_CAP} rows") } else { format!("{} rows · {} columns", sheet.rows.len(), sheet.width) };
    let url = v.url.clone();
    let file = FileCard { name: v.title.clone(), ext: v.ext.clone(), url: v.url.clone() };
    let header = row()
        .w_full()
        .h(48.0)
        .px(16.0)
        .gap(12.0)
        .items_center()
        .justify_between()
        .child(
            row()
                .gap(10.0)
                .items_center()
                .min_w(0.0)
                .shrink()
                .child(icon(&icons::FILE, 16.0).color(t.accent))
                .child(text(&v.title).font(TITLE).color(t.text).truncate().shrink())
                .child(text(note).key("sheet-viewer-note").font(SMALL).color(t.tertiary)),
        )
        .child(
            row()
                .gap(6.0)
                .child(button("sheet-viewer-open", "Edit in browser", &icons::VIDEO, &t).on_press_tx(move |_: &mut Teams, tx: &mut Tx| open_in_browser(&url, tx)))
                .child(button("sheet-viewer-dl", "Download", &icons::DOWNLOAD, &t).on_press(move |s: &mut Teams| s.download_shared_file(&file)))
                .child(close("sheet-viewer-close", Layer::SheetViewer, &t)),
        );
    let rule = || el().w_full().h(1.0).fill(t.border);
    let mut panel = col()
        .w(size[0] - 48.0)
        .h(size[1] - 48.0)
        .radius(12.0)
        .clip_rounded(12.0)
        .fill(t.raised)
        .border(1.0, t.border_strong)
        .child(header)
        .child(rule());
    if v.book.sheets.len() > 1 {
        panel = panel.child(tabs).child(rule());
    }
    crate::menu::modal("sheet-viewer", panel.child(grid), false)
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
            tx.scroll_to_instant("sheet-rows", 0.0, 0.0);
        }
    }
}
