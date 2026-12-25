//! A spreadsheet shared in a chat, read for a look at its cells here
//! rather than in the browser: every sheet's cells as text, laid out as
//! the grid the viewer draws. Reading only; the file is never written.

use anyhow::{Context, Result};
use calamine::{Data, Reader};

/// One sheet: its cells as text, `width` columns wide, with the column
/// and row the first cell sits at (a sheet need not start at A1).
#[derive(Debug, Clone, PartialEq)]
pub struct Sheet {
    pub name: String,
    pub rows: Vec<Vec<String>>,
    pub width: usize,
    pub first_col: u32,
    pub first_row: u32,
    /// Each column's width as the file sets it, in px, by column index
    /// from 0 (xlsx only); `None` where the file says nothing.
    pub col_widths: Vec<Option<f32>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Workbook {
    pub sheets: Vec<Sheet>,
}

/// Cells kept per sheet: a list with more is cut, and says so.
pub const ROW_CAP: usize = 5_000;
pub const COL_CAP: usize = 64;

impl Workbook {
    /// Every sheet of an xlsx, xlsm, xlsb, xls or ods file's bytes.
    pub fn parse(bytes: Vec<u8>) -> Result<Self> {
        // The column widths come from the xlsx's own XML, which calamine
        // does not read; a file of another kind has none.
        let mut file_widths = xlsx_column_widths(&bytes).unwrap_or_default();
        let mut book = calamine::open_workbook_auto_from_rs(std::io::Cursor::new(bytes)).context("opening the workbook")?;
        let mut sheets = Vec::new();
        for name in book.sheet_names() {
            let range = book.worksheet_range(&name).with_context(|| format!("reading sheet {name}"))?;
            let (first_row, first_col) = range.start().unwrap_or((0, 0));
            let width = range.width().min(COL_CAP);
            let rows: Vec<Vec<String>> = range.rows().take(ROW_CAP).map(|row| row.iter().take(COL_CAP).map(cell_text).collect()).collect();
            let col_widths = file_widths.remove(&name).map(|w| w.widths(first_col, width)).unwrap_or_else(|| vec![None; width]);
            sheets.push(Sheet { name, rows, width, first_col, first_row, col_widths });
        }
        Ok(Self { sheets })
    }

    /// Whether any sheet was cut at the caps.
    pub fn truncated(&self) -> bool {
        self.sheets.iter().any(|s| s.rows.len() >= ROW_CAP || s.width >= COL_CAP)
    }
}

/// A cell as a person would read it: numbers without a stray `.0`, dates
/// as dates, times as times.
pub fn cell_text(cell: &Data) -> String {
    match cell {
        Data::Empty => String::new(),
        Data::String(s) => s.clone(),
        Data::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
        Data::Int(i) => i.to_string(),
        Data::Float(f) if f.fract() == 0.0 && f.abs() < 1e15 => format!("{}", *f as i64),
        Data::Float(f) => format!("{f}"),
        // A length of time ([h]:mm), days and all.
        Data::DateTime(d) if d.is_duration() => {
            // (Seconds are left off, as Excel leaves them; a whole minute
            // can come a hair short of itself.)
            let minutes = (d.as_f64().abs() * 24. * 60. + 1e-6) as u64;
            format!("{}{}:{:02}", if d.as_f64() < 0. && minutes > 0 { "-" } else { "" }, minutes / 60, minutes % 60)
        }
        // A time of day is a date of day nought.
        Data::DateTime(d) => match d.as_datetime() {
            Some(dt) if (0.0..1.0).contains(&d.as_f64()) => dt.format("%H:%M").to_string(),
            Some(dt) if dt.time() == chrono::NaiveTime::MIN => dt.format("%Y-%m-%d").to_string(),
            Some(dt) => dt.format("%Y-%m-%d %H:%M").to_string(),
            None => d.to_string(),
        },
        Data::DateTimeIso(s) | Data::DurationIso(s) => s.clone(),
        Data::Error(e) => format!("#{e:?}"),
    }
}

/// What a sheet's XML says about its columns: the default width and the
/// `<col>` spans, in Excel's character units.
#[derive(Debug, Default, Clone, PartialEq)]
struct ColumnSpec {
    default: Option<f32>,
    /// `(first, last, width)`, 1-based and inclusive, as the file has them.
    spans: Vec<(u32, u32, f32)>,
}

impl ColumnSpec {
    /// Widths for `count` columns from `first` (0-based), in px.
    fn widths(&self, first: u32, count: usize) -> Vec<Option<f32>> {
        (0..count as u32)
            .map(|ix| {
                let col = first + ix + 1;
                let chars = self.spans.iter().find(|(a, b, _)| (*a..=*b).contains(&col)).map(|(_, _, w)| *w).or(self.default)?;
                Some(excel_width_px(chars))
            })
            .collect()
    }
}

/// Excel's column width (characters of the default font) in px: the
/// screen width Excel itself uses at 100% with Calibri 11.
fn excel_width_px(chars: f32) -> f32 {
    (chars * 7. + 5.).max(24.)
}

/// Each sheet's column spec, by sheet name, from the xlsx's XML: the
/// workbook names its sheets and their parts, each part its columns.
fn xlsx_column_widths(bytes: &[u8]) -> Option<std::collections::HashMap<String, ColumnSpec>> {
    use std::io::Read;
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).ok()?;
    let read = |archive: &mut zip::ZipArchive<std::io::Cursor<&[u8]>>, name: &str| -> Option<String> {
        let mut text = String::new();
        archive.by_name(name).ok()?.read_to_string(&mut text).ok()?;
        Some(text)
    };
    let workbook = read(&mut archive, "xl/workbook.xml")?;
    let rels = read(&mut archive, "xl/_rels/workbook.xml.rels")?;
    let mut out = std::collections::HashMap::new();
    for (name, rel_id) in workbook_sheets(&workbook) {
        let Some(target) = rel_target(&rels, &rel_id) else { continue };
        let part = if let Some(abs) = target.strip_prefix('/') { abs.to_string() } else { format!("xl/{target}") };
        if let Some(xml) = read(&mut archive, &part) {
            out.insert(name, sheet_columns(&xml));
        }
    }
    Some(out)
}

fn attr(e: &quick_xml::events::BytesStart<'_>, key: &str) -> Option<String> {
    // Office XML is UTF-8 1.0 throughout; the reader's own decoder would
    // say the same.
    e.attributes()
        .flatten()
        .find(|a| a.key.local_name().as_ref() == key.as_bytes())
        .and_then(|a| a.decoded_and_normalized_value(quick_xml::XmlVersion::Implicit1_0, quick_xml::Reader::from_str("").decoder()).ok())
        .map(|v| v.into_owned())
}

/// `(sheet name, relationship id)` for each sheet, in the workbook's order.
fn workbook_sheets(xml: &str) -> Vec<(String, String)> {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut out = Vec::new();
    loop {
        match reader.read_event() {
            Ok(quick_xml::events::Event::Start(e)) | Ok(quick_xml::events::Event::Empty(e)) if e.local_name().as_ref() == b"sheet" => {
                if let (Some(name), Some(id)) = (attr(&e, "name"), attr(&e, "id")) {
                    out.push((name, id));
                }
            }
            Ok(quick_xml::events::Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

/// The part a workbook relationship points at.
fn rel_target(xml: &str, rel_id: &str) -> Option<String> {
    let mut reader = quick_xml::Reader::from_str(xml);
    loop {
        match reader.read_event() {
            Ok(quick_xml::events::Event::Start(e)) | Ok(quick_xml::events::Event::Empty(e)) if e.local_name().as_ref() == b"Relationship" => {
                if attr(&e, "Id").as_deref() == Some(rel_id) {
                    return attr(&e, "Target");
                }
            }
            Ok(quick_xml::events::Event::Eof) | Err(_) => return None,
            _ => {}
        }
    }
}

/// A sheet part's column widths.
fn sheet_columns(xml: &str) -> ColumnSpec {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut spec = ColumnSpec::default();
    loop {
        match reader.read_event() {
            Ok(quick_xml::events::Event::Start(e)) | Ok(quick_xml::events::Event::Empty(e)) => match e.local_name().as_ref() {
                b"sheetFormatPr" => spec.default = attr(&e, "defaultColWidth").and_then(|w| w.parse().ok()),
                b"col" => {
                    let span = (attr(&e, "min").and_then(|v| v.parse().ok()), attr(&e, "max").and_then(|v| v.parse().ok()), attr(&e, "width").and_then(|v| v.parse().ok()));
                    if let (Some(a), Some(b), Some(w)) = span {
                        spec.spans.push((a, b, w));
                    }
                }
                // The columns come before the cells; nothing after them matters.
                b"sheetData" => break,
                _ => {}
            },
            Ok(quick_xml::events::Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    spec
}

impl Sheet {
    /// Each column's width as a viewer lays it out: the file's own where
    /// it sets one (so the sheet looks as its author left it), else
    /// enough for the longest cell in the first rows, within reason.
    pub fn column_widths(&self) -> Vec<f32> {
        let mut widths = vec![64f32; self.width];
        for row in self.rows.iter().take(300) {
            for (ix, cell) in row.iter().enumerate().take(self.width) {
                let want = 16. + cell.chars().count() as f32 * 7.2;
                widths[ix] = widths[ix].max(want.min(320.));
            }
        }
        for (ix, w) in widths.iter_mut().enumerate() {
            if let Some(Some(set)) = self.col_widths.get(ix) {
                *w = *set;
            }
        }
        widths
    }
}

/// A column's letters, as the sheet's header has them: 0 is A, 25 Z, 26 AA.
pub fn column_letters(mut ix: u32) -> String {
    let mut out = Vec::new();
    loop {
        out.push(b'A' + (ix % 26) as u8);
        if ix < 26 {
            break;
        }
        ix = ix / 26 - 1;
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_workbooks_sheets_come_out_as_text() {
        let book = Workbook::parse(include_bytes!("../../../assets/test/mini.xlsx").to_vec()).expect("a workbook");
        assert_eq!(book.sheets.len(), 2);
        let first = &book.sheets[0];
        assert_eq!(first.name, "Priorities");
        assert_eq!(first.width, 4);
        assert_eq!(first.rows[0], vec!["Task", "Owner", "Due", "Points"]);
        assert_eq!(first.rows[1][0], "Ship the MCP");
        assert_eq!(first.rows[1][2], "2025-12-14", "a date cell reads as a date");
        assert_eq!(first.rows[1][3], "3.5");
        assert_eq!(first.rows[2], vec!["Fix join", "", "", "2"]);
        assert_eq!(book.sheets[1].rows[0][0], "Nothing yet");
        assert!(!book.truncated());
        // The file's column widths: A set, B the sheet's default, C and D a shared span.
        assert_eq!(first.col_widths, vec![Some(215.), Some(75.), Some(92.5), Some(92.5)]);
        assert_eq!(book.sheets[1].col_widths, vec![None], "a sheet that says nothing has none");
        assert_eq!(first.column_widths(), vec![215., 75., 92.5, 92.5], "the file's widths are the viewer's");
        assert_eq!(book.sheets[1].column_widths(), vec![16. + 11. * 7.2], "a sheet without them fits its text");
    }

    #[test]
    fn a_column_span_covers_its_columns_and_the_default_the_rest() {
        let spec = ColumnSpec { default: Some(8.43), spans: vec![(2, 3, 20.)] };
        let w = spec.widths(0, 4);
        assert_eq!(w[0], Some(excel_width_px(8.43)));
        assert_eq!(w[1], Some(145.));
        assert_eq!(w[2], Some(145.));
        assert_eq!(w[3], Some(excel_width_px(8.43)));
        assert_eq!(ColumnSpec::default().widths(0, 2), vec![None, None]);
    }

    #[test]
    fn columns_are_lettered_like_excel() {
        assert_eq!(column_letters(0), "A");
        assert_eq!(column_letters(25), "Z");
        assert_eq!(column_letters(26), "AA");
        assert_eq!(column_letters(27), "AB");
        assert_eq!(column_letters(701), "ZZ");
        assert_eq!(column_letters(702), "AAA");
    }

    #[test]
    fn numbers_lose_a_stray_fraction() {
        assert_eq!(cell_text(&Data::Float(2.0)), "2");
        assert_eq!(cell_text(&Data::Float(2.5)), "2.5");
        assert_eq!(cell_text(&Data::Bool(true)), "TRUE");
    }

    #[test]
    fn a_time_is_a_time_and_a_length_keeps_its_days() {
        use calamine::{ExcelDateTime, ExcelDateTimeType::{DateTime, TimeDelta}};
        let cell = |v, kind| cell_text(&Data::DateTime(ExcelDateTime::new(v, kind, false)));
        assert_eq!(cell(0.375, DateTime), "09:00");
        assert_eq!(cell(1.25, TimeDelta), "30:00");
        assert_eq!(cell(-0.0625, TimeDelta), "-1:30");
        assert_eq!(cell(45943.5, DateTime), "2025-10-13 12:00");
        assert_eq!(cell(45943., DateTime), "2025-10-13");
    }
}
