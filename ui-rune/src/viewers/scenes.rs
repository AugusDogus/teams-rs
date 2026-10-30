//! The viewers' scenes, from invented files: a message in the notes chat
//! sharing a text file and a workbook, both come; another sharing a
//! picture, come, and a PDF; the text file open over the window; the
//! workbook open, its cells scrolled sideways.

use std::rc::Rc;

use rune::Live;
use teams_model::MessageVm;
use teams_model::sheet::{Sheet, Workbook};

use super::{FilePreview, SheetViewer, TextViewer};
use crate::media::Pic;
use crate::state::{History, Pane, Teams};

/// The shared text file's link (nothing serves it).
pub const PLAN_URL: &str = "https://fixture.sharepoint.com/:t:/s/eng/rollout-plan.md";
/// The shared workbook's.
pub const SHEET_URL: &str = "https://fixture.sharepoint.com/:x:/s/eng/capacity.xlsx";
/// The shared picture's.
pub const PICTURE_URL: &str = "https://fixture.sharepoint.com/:i:/s/eng/fixture-diagram.png";
/// The shared PDF's.
pub const BRIEF_URL: &str = "https://fixture.sharepoint.com/:b:/s/eng/fixture-brief.pdf";
/// The message sharing them.
pub const SHARED_MSG: &str = "1761751000000";
/// The message sharing the picture and the PDF.
pub const PICTURE_MSG: &str = "1761751060000";

/// The text file: an invented rollout plan.
pub fn plan_text() -> String {
    let mut lines = vec!["# Fixture rollout plan".to_owned(), String::new(), "## Steps".to_owned()];
    for i in 1..=40 {
        lines.push(format!("{i}. Move the fixture ring {i} to the new build and watch it for a day."));
    }
    lines.push(String::new());
    lines.push("Owner: the fixture team.".to_owned());
    lines.join("\n")
}

/// The workbook: a sheet of invented numbers wider than the window, and
/// a short one.
pub fn capacity() -> Workbook {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let mut head = vec!["Team".to_owned(), "Lead".to_owned()];
    head.extend([2025, 2026].iter().flat_map(|y| MONTHS.iter().map(move |m| format!("{m} {y}"))));
    let width = head.len();
    let mut rows = vec![head];
    for r in 1..60 {
        let mut line = vec![format!("Fixture squad {r}"), format!("Lead {r}")];
        line.extend((0..width - 2).map(|m| ((r * 7 + m * 3) % 40 + 10).to_string()));
        rows.push(line);
    }
    let capacity = Sheet { name: "Capacity".to_owned(), width, rows, first_col: 0, first_row: 0, col_widths: Vec::new() };
    let notes = Sheet {
        name: "Notes".to_owned(),
        rows: vec![vec!["Numbers are invented.".to_owned()], vec!["Nothing here is real.".to_owned()]],
        width: 1,
        first_col: 0,
        first_row: 0,
        col_widths: Vec::new(),
    };
    Workbook { sheets: vec![capacity, notes] }
}

/// The notes chat with the message sharing both files, their cards come.
pub fn shared() -> Teams {
    let mut s = crate::scenes::notes();
    let message = serde_json::json!({
        "id": SHARED_MSG, "sender": "Alex Fixture", "sender_id": "fx-me", "html": "<p>The plan and the numbers.</p>",
        "time": "Oct 29, 9:20 AM", "iso": "2025-10-29T14:20:00.000Z", "from_me": true, "reactions": [], "images": [],
        "files": [
            {"name": "rollout-plan.md", "ext": "md", "url": PLAN_URL},
            {"name": "capacity.xlsx", "ext": "xlsx", "url": SHEET_URL},
        ],
    });
    if let Ok(m) = serde_json::from_value::<MessageVm>(message)
        && let Some(conv) = s.m.write().panes[Pane::Main.ix()].conv.as_mut()
        && let History::Known(messages) = &mut conv.history
    {
        messages.push(m);
    }
    s.m.write().panes[Pane::Main.ix()].rev += 1;
    let text = plan_text();
    let lines = Rc::new(text.lines().map(str::to_owned).collect());
    s.m.write().previews.insert(PLAN_URL, FilePreview::Text { text: Rc::from(text), lines, truncated: false });
    s.m.write().previews.insert(SHEET_URL, FilePreview::Sheet(Rc::new(capacity())));
    s
}

/// The notes chat with a message sharing a picture, come, and a PDF.
pub fn picture_and_pdf() -> Teams {
    let mut s = crate::scenes::notes();
    let message = serde_json::json!({
        "id": PICTURE_MSG, "sender": "Alex Fixture", "sender_id": "fx-me", "html": "<p>The diagram and the brief.</p>",
        "time": "Oct 29, 9:21 AM", "iso": "2025-10-29T14:21:00.000Z", "from_me": true, "reactions": [], "images": [],
        "files": [
            {"name": "fixture-diagram.png", "ext": "png", "url": PICTURE_URL},
            {"name": "fixture-brief.pdf", "ext": "pdf", "url": BRIEF_URL},
        ],
    });
    if let Ok(m) = serde_json::from_value::<MessageVm>(message)
        && let Some(conv) = s.m.write().panes[Pane::Main.ix()].conv.as_mut()
        && let History::Known(messages) = &mut conv.history
    {
        messages.push(m);
    }
    s.m.write().panes[Pane::Main.ix()].rev += 1;
    crate::scenes::with_pictures(s, vec![(Pic::SharedFile(PICTURE_URL.to_owned()), crate::fixture_art::landscape("fx-diagram", 960, 540))])
}

/// A picture's and a PDF's cards.
pub fn picture_cards_scene(s: &mut Teams) {
    *s = picture_and_pdf();
}

/// The shared files' cards.
pub fn cards_scene(s: &mut Teams) {
    *s = shared();
}

/// The text file open.
pub fn text_scene(s: &mut Teams) {
    *s = shared();
    if let Some(FilePreview::Text { text, lines, truncated }) = s.m.read().previews.get(PLAN_URL).cloned() {
        s.ui.layers.text_viewer = Some(TextViewer { title: "rollout-plan.md".to_owned(), ext: "md".to_owned(), url: PLAN_URL.to_owned(), text, lines, truncated });
    }
}

/// The workbook open, its cells 180 points along.
pub fn sheet_scene(s: &mut Teams) {
    *s = shared();
    s.ui.layers.sheet_viewer = Some(SheetViewer {
        title: "capacity.xlsx".to_owned(),
        ext: "xlsx".to_owned(),
        url: SHEET_URL.to_owned(),
        book: Rc::new(capacity()),
        sheet_ix: 0,
        x: Live::new([-180.0, 0.0]),
        max_x: Rc::new(std::cell::Cell::new(f32::MAX)),
    });
}
