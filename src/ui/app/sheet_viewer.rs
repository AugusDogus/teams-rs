//! A spreadsheet shared in a chat, looked at here: the card shows the
//! first rows of its first sheet as a small grid, and a click opens the
//! workbook over the chat with a tab per sheet, lettered columns, numbered
//! rows, and the rows as a virtual list so a long sheet opens at once.
//! Reading only: editing stays with the browser's Open.

use super::media::TEXT_H;
use super::*;
use crate::sheet::{column_letters, Sheet, Workbook};

const ROW_H: f32 = 26.;
const HEAD_H: f32 = 26.;
const NUM_W: f32 = 44.;
const CARD_ROWS: usize = 7;
const CARD_COLS: usize = 5;

/// Each column's width: the file's own where it sets one (so the sheet
/// is laid out as its author left it), else enough for the longest cell
/// in the first rows, within reason.
fn column_widths(sheet: &Sheet) -> Vec<f32> {
    let mut widths = vec![64f32; sheet.width];
    for row in sheet.rows.iter().take(300) {
        for (ix, cell) in row.iter().enumerate().take(sheet.width) {
            let want = 16. + cell.chars().count() as f32 * 7.2;
            widths[ix] = widths[ix].max(want.min(320.));
        }
    }
    for (ix, w) in widths.iter_mut().enumerate() {
        if let Some(Some(set)) = sheet.col_widths.get(ix) {
            *w = *set;
        }
    }
    widths
}

fn cell(t: &Theme, text: String, w: f32, h: f32, strong: bool) -> gpui::Div {
    div()
        .w(px(w))
        .h(px(h))
        .flex_none()
        .px(px(8.))
        .flex()
        .items_center()
        .border_r_1()
        .border_b_1()
        .border_color(t.border)
        .text_size(px(12.5))
        .when(strong, |d| d.font_weight(FontWeight::SEMIBOLD).text_color(t.text_secondary).bg(t.inset))
        .when(!strong, |d| d.text_color(t.text))
        .overflow_hidden()
        // A cell is one line here, as an unwrapped cell is in Excel: a
        // break in its text would spill into the row below.
        .child(div().truncate().child(text.replace(['\n', '\r'], " ")))
}

impl AppRoot {
    pub(super) fn open_sheet_viewer(&mut self, view: SheetViewer) {
        self.sheet_viewer = Some(view);
        uniform_target(&self.viewer_scroll).set_offset(gpui::point(px(0.), px(0.)));
        self.sheet_scroll.set_offset(gpui::point(px(0.), px(0.)));
    }

    /// The card's grid: the first sheet's first rows and columns.
    pub(super) fn render_sheet_card(&self, book: &Workbook, t: &Theme) -> AnyElement {
        let Some(sheet) = book.sheets.first() else {
            return div().w_full().h(px(TEXT_H)).flex().items_center().justify_center().text_size(px(12.)).text_color(t.text_tertiary).child("An empty workbook").into_any_element();
        };
        let widths = column_widths(sheet);
        let cols = sheet.width.min(CARD_COLS);
        let mut grid = v_flex().w_full().h(px(TEXT_H)).overflow_hidden().rounded(px(6.)).border_1().border_color(t.border).bg(t.inset.opacity(0.4));
        for (r, row) in sheet.rows.iter().take(CARD_ROWS).enumerate() {
            let mut line = h_flex().flex_none();
            for c in 0..cols {
                let text = row.get(c).cloned().unwrap_or_default();
                line = line.child(cell(t, text, widths[c].min(180.), 24., r == 0));
            }
            grid = grid.child(line);
        }
        let more = sheet.rows.len() > CARD_ROWS || sheet.width > cols || book.sheets.len() > 1;
        if more {
            let note = match book.sheets.len() {
                1 => format!("{} rows · {} columns", sheet.rows.len(), sheet.width),
                n => format!("{} rows · {} columns · {n} sheets", sheet.rows.len(), sheet.width),
            };
            grid = grid.child(div().px(px(8.)).py(px(3.)).text_size(px(11.)).text_color(t.text_tertiary).child(note));
        }
        grid.into_any_element()
    }

    /// The workbook over the chat.
    pub(super) fn render_sheet_viewer(&self, view: &SheetViewer, cx: &mut Context<Self>) -> AnyElement {
        let t = Theme::current(cx);
        let hover_bg = t.overlay;
        let card = crate::util::FileCard { name: view.title.clone(), ext: view.ext.clone(), url: view.url.clone() };
        let (open_url, download) = (view.url.clone(), card);
        let button = |id: &'static str, label: &'static str, glyph: &'static str| {
            div()
                .id(id)
                .h(px(28.))
                .px(px(10.))
                .rounded(px(7.))
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.5))
                .text_color(t.text)
                .bg(t.sidebar_item_background)
                .hover(move |d| d.bg(hover_bg))
                .cursor_pointer()
                .active(|d| d.opacity(0.75))
                .child(icon(glyph, 13., t.text_secondary))
                .child(label)
        };
        let book = view.workbook.clone();
        let sheet_ix = view.sheet_ix.min(book.sheets.len().saturating_sub(1));
        let sheet = book.sheets.get(sheet_ix).cloned().unwrap_or(Sheet { name: String::new(), rows: Vec::new(), width: 0, first_col: 0, first_row: 0, col_widths: Vec::new() });
        let widths: std::rc::Rc<Vec<f32>> = std::rc::Rc::new(column_widths(&sheet));
        let sheet = std::rc::Rc::new(sheet);
        let cells_w: f32 = widths.iter().sum();
        // Each scroller takes its own axis of the wheel only: a list that
        // scrolls one way otherwise takes the other axis's delta as its
        // own, which moved the sheet both ways on a plain wheel.
        fn one_axis<E: gpui::Styled>(mut el: E) -> E {
            el.style().restrict_scroll_to_axis = Some(true);
            el
        }
        // The column letters, above the rows and scrolled sideways with
        // them (the same handle).
        let mut head = h_flex().flex_none().w(px(cells_w));
        for (c, w) in widths.iter().enumerate() {
            head = head.child(cell(&t, column_letters(sheet.first_col + c as u32), *w, HEAD_H, true));
        }
        let rows = {
            let sheet = sheet.clone();
            let widths = widths.clone();
            one_axis(
                gpui::uniform_list("sheet-viewer-rows", sheet.rows.len(), move |range, _, cx| {
                    let t = Theme::current(cx);
                    range
                        .map(|r| {
                            let mut line = h_flex().flex_none().w(px(cells_w));
                            for (c, w) in widths.iter().enumerate() {
                                line = line.child(cell(&t, sheet.rows[r].get(c).cloned().unwrap_or_default(), *w, ROW_H, false));
                            }
                            line
                        })
                        .collect::<Vec<_>>()
                })
                .track_scroll(&self.viewer_scroll),
            )
            .w(px(cells_w))
            .h_full()
        };
        // The row numbers: a gutter that stays put sideways, scrolled
        // down in step with the rows (its offset set to theirs each frame).
        let viewer_target = uniform_target(&self.viewer_scroll);
        uniform_target(&self.sheet_gutter_scroll).set_offset(gpui::point(px(0.), viewer_target.offset().y));
        let gutter = {
            let sheet = sheet.clone();
            one_axis(
                gpui::uniform_list("sheet-viewer-gutter", sheet.rows.len(), move |range, _, cx| {
                    let t = Theme::current(cx);
                    range.map(|r| cell(&t, (sheet.first_row + r as u32 + 1).to_string(), NUM_W, ROW_H, true)).collect::<Vec<_>>()
                })
                .track_scroll(&self.sheet_gutter_scroll),
            )
            .w(px(NUM_W))
            .h_full()
        };
        let gutter_col = v_flex().flex_none().w(px(NUM_W)).h_full().child(cell(&t, String::new(), NUM_W, HEAD_H, true)).child(div().flex_1().min_h_0().child(gutter));
        // The cells scroll sideways in a box of their own.
        let grid = one_axis(
            div()
                .id("sheet-viewer-scroll")
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_x_scroll()
                .track_scroll(&self.sheet_scroll)
                .child(v_flex().w(px(cells_w)).h_full().child(head).child(div().flex_1().min_h_0().w(px(cells_w)).child(rows))),
        );
        // The vertical scrollbar sits at the panel's edge, beside what
        // scrolls, not inside it; the wheel's up and down feed the rows.
        let body = div()
            .relative()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .on_scroll_wheel(cx.listener(|this, e: &gpui::ScrollWheelEvent, window, cx| {
                this.viewer_smooth.on_wheel(&uniform_target(&this.viewer_scroll), e, window.viewport_size(), true);
                cx.notify();
            }))
            .child(h_flex().size_full().child(gutter_col).child(grid))
            .child(crate::ui::scrollbar::vertical(&viewer_target, &self.viewer_bar));
        // A tab per sheet, the open one lit.
        let mut tabs = h_flex().gap(px(4.)).items_center().px(px(12.)).h(px(36.)).flex_none().border_b_1().border_color(t.border);
        for (ix, s) in book.sheets.iter().enumerate() {
            let on = ix == sheet_ix;
            tabs = tabs.child(
                div()
                    .id(SharedString::from(format!("sheet-tab-{ix}")))
                    .h(px(26.))
                    .px(px(10.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .text_size(px(12.5))
                    .cursor_pointer()
                    .when(on, |d| d.bg(t.overlay).text_color(t.text).font_weight(FontWeight::SEMIBOLD))
                    .when(!on, |d| d.text_color(t.text_secondary).hover(move |d| d.bg(hover_bg)))
                    .child(s.name.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(v) = this.sheet_viewer.as_mut() {
                            v.sheet_ix = ix;
                        }
                        uniform_target(&this.viewer_scroll).set_offset(gpui::point(px(0.), px(0.)));
                        this.sheet_scroll.set_offset(gpui::point(px(0.), px(0.)));
                        cx.notify();
                    })),
            );
        }
        let note = if book.truncated() { format!("first {} rows", crate::sheet::ROW_CAP) } else { format!("{} rows · {} columns", sheet.rows.len(), sheet.width) };
        // The whole window, less the modal's margin: a sheet wants the room.
        let panel = v_flex()
            .id("sheet-viewer-panel")
            .size_full()
            .rounded(px(12.))
            .bg(t.raised)
            .border_1()
            .border_color(t.border_strong)
            .occlude()
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                h_flex()
                    .px(px(16.))
                    .h(px(48.))
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(t.border)
                    .child(
                        h_flex()
                            .gap(px(10.))
                            .items_center()
                            .min_w_0()
                            .child(icon("file", 16., t.accent))
                            .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).truncate().child(view.title.clone()))
                            .child(div().text_size(px(12.)).text_color(t.text_tertiary).child(note)),
                    )
                    .child(
                        h_flex()
                            .gap(px(6.))
                            .child(button("sheet-viewer-open", "Edit in browser", "video").on_click(move |_, _, cx| cx.open_url(&open_url)))
                            .child(button("sheet-viewer-dl", "Download", "download").on_click(cx.listener(move |this, _, _, cx| this.download_file_card(&download, cx))))
                            .child(
                                div()
                                    .id("sheet-viewer-close")
                                    .size(px(26.))
                                    .rounded(px(6.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(move |d| d.bg(hover_bg))
                                    .child(icon("x", 14., t.text_secondary))
                                    .on_click(cx.listener(|this, _, _, cx| this.close_layer(overlay::Layer::SheetViewer, cx))),
                            ),
                    ),
            )
            .when(book.sheets.len() > 1, |d| d.child(tabs))
            .child(body);
        overlay::Overlay::modal("sheet-viewer").render(panel.into_any_element(), overlay::Layer::SheetViewer, cx)
    }
}
