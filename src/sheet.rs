//! A spreadsheet shared in a chat, read for a look at its cells here
//! rather than in the browser: every sheet's cells as text, laid out as
//! the grid the viewer draws. Reading only; the file is never written.

use anyhow::{Context, Result};
use calamine::{Data, Reader};

/// One sheet: its cells as text, `width` columns wide, with the column
/// and row the first cell sits at (a sheet need not start at A1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sheet {
    pub name: String,
    pub rows: Vec<Vec<String>>,
    pub width: usize,
    pub first_col: u32,
    pub first_row: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Workbook {
    pub sheets: Vec<Sheet>,
}

/// Cells kept per sheet: a list with more is cut, and says so.
pub const ROW_CAP: usize = 5_000;
pub const COL_CAP: usize = 64;

impl Workbook {
    /// Every sheet of an xlsx, xlsm, xlsb, xls or ods file's bytes.
    pub fn parse(bytes: Vec<u8>) -> Result<Self> {
        let mut book = calamine::open_workbook_auto_from_rs(std::io::Cursor::new(bytes)).context("opening the workbook")?;
        let mut sheets = Vec::new();
        for name in book.sheet_names() {
            let range = book.worksheet_range(&name).with_context(|| format!("reading sheet {name}"))?;
            let (first_row, first_col) = range.start().unwrap_or((0, 0));
            let width = range.width().min(COL_CAP);
            let rows: Vec<Vec<String>> = range.rows().take(ROW_CAP).map(|row| row.iter().take(COL_CAP).map(cell_text).collect()).collect();
            sheets.push(Sheet { name, rows, width, first_col, first_row });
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
        Data::DateTime(d) => match d.as_datetime() {
            Some(dt) if d.is_datetime() && dt.time() == chrono::NaiveTime::MIN => dt.format("%Y-%m-%d").to_string(),
            Some(dt) if d.is_datetime() => dt.format("%Y-%m-%d %H:%M").to_string(),
            Some(dt) => dt.format("%H:%M").to_string(),
            None => d.to_string(),
        },
        Data::DateTimeIso(s) | Data::DurationIso(s) => s.clone(),
        Data::Error(e) => format!("#{e:?}"),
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
        let book = Workbook::parse(include_bytes!("../assets/test/mini.xlsx").to_vec()).expect("a workbook");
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
}
