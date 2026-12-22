//! The channel drive contains only bundled documents. The viewer and
//! the browser download read the same bytes, without a SharePoint URL.
use crate::{Teams, viewers::Fetched};
use teams_core::{api::models::DriveEntry, util::FileCard};
use wasm_bindgen::prelude::*;

#[wasm_bindgen(module = "/browser.js")]
extern "C" {
    #[wasm_bindgen(js_name = downloadSample)]
    pub(crate) fn download(name: &str, bytes: &[u8]);
}

struct Document {
    channels: &'static [&'static str],
    folder: &'static str,
    name: &'static str,
    data: Contents,
}

enum Contents {
    Markdown(&'static str),
    Workbook(&'static [u8]),
}

impl Document {
    fn bytes(&self) -> &'static [u8] {
        match self.data {
            Contents::Markdown(text) => text.as_bytes(),
            Contents::Workbook(bytes) => bytes,
        }
    }
}

const ROOT: &str = "fx-root";
const REPORTS: &str = "Postmortems";
const GUIDES: &str = "Runbooks";
const INCIDENTS: &str = crate::panel_scenes::INCIDENTS;
const ROTA: &str = "19:fx-ops-rota@thread.tacv2";
const ENGINEERING: &str = "19:fx-eng-general@thread.tacv2";
const OPERATIONS: &str = "19:fx-ops-general@thread.tacv2";
const BUILDS: &str = super::conversations::BUILDS;
const NIGHTLY: &str = "Nightly report.md";
const DOCS: &[Document] = &[
    Document { channels: &[INCIDENTS, ROTA], folder: ROOT, name: "On-call rota.xlsx", data: Contents::Workbook(include_bytes!("../rota.xlsx")) },
    Document { channels: &[INCIDENTS], folder: ROOT, name: "Incident template.md", data: Contents::Markdown(
        "# Incident report\n\nOwner:\nTime detected:\nService affected:\n\n## Impact\nWho was affected and for how long?\n\n## Timeline\nList the first alert, mitigation and recovery.\n\n## Follow-up\nAssign an owner and a due date to each task.\n"
    ) },
    Document { channels: &[INCIDENTS], folder: REPORTS, name: "Search outage.md", data: Contents::Markdown(
        "# Search outage\n\nSearch was unavailable for 12 minutes.\nMessages continued to arrive.\n\n## Timeline\n09:02  Felix saw the first timeout.\n09:05  Clara paused indexing.\n09:14  The query queue drained.\n\n## Follow-up\nClara will split indexing into smaller batches.\nFelix will add a queue depth alert.\n"
    ) },
    Document { channels: &[INCIDENTS], folder: GUIDES, name: "Search recovery.md", data: Contents::Markdown(
        "# Search recovery\n\n1. Check the age of the oldest queued query.\n2. Pause indexing if the queue keeps growing.\n3. Check that recent messages appear in search.\n4. Resume indexing one batch at a time.\n\nIf searches still time out, contact the primary\nengineer listed in the on-call rota.\n"
    ) },
    Document { channels: &[ENGINEERING, BUILDS], folder: ROOT, name: "Launch checklist.md", data: Contents::Markdown(
        "# Waitlist launch\n\nBefore Tuesday\n- Silas: test expired invitation links.\n- Sloane: check the signup page at phone width.\n- Felix: confirm the search queue alert.\n\nTuesday\n- Camille: invite the first fifty people in two batches.\n\nThursday\n- Review replies with Clara before opening the next batch.\n"
    ) },
    Document { channels: &[ENGINEERING, OPERATIONS], folder: ROOT, name: "Friday demos.md", data: Contents::Markdown(
        "# Friday in the studio\n\n13:00 Lunch in the courtyard\n14:00 Vivian · Returning visitors\n14:10 Sloane · Mobile agenda\n14:20 Felix · Search recovery\n14:30 Try the prototypes\n\nBring a phone or tablet. The prototypes will stay out until five.\n"
    ) },
    Document { channels: &[OPERATIONS], folder: ROOT, name: "Studio move.md", data: Contents::Markdown(
        "# Studio move\n\nBlue crates: cameras, microphones and recording stands.\nGreen crates: cables, adapters and chargers.\n\nLabel both ends of each cable. Leave the projector connected until after Friday’s demos.\n"
    ) },
    Document { channels: &[BUILDS], folder: ROOT, name: NIGHTLY, data: Contents::Markdown(
        "# Nightly build\n\nLinux, macOS and Windows builds passed.\n\nThe import completed in nine minutes. The queue stayed below the alert threshold.\n\n## Manual checks\n- Switch to the weekly agenda on a phone.\n- Open the event menu using only the keyboard.\n"
    ) },
    Document { channels: &[ROTA], folder: ROOT, name: "Handover.md", data: Contents::Markdown(
        "# Shift handover\n\n1. Check the queue and any open alerts.\n2. Write the last successful import time in Platform on-call.\n3. Confirm the next person has the pager.\n\nFriday cover: Celeste until five, then Rhys.\n"
    ) },
];

pub(super) fn nightly_report() -> FileCard {
    FileCard { name: NIGHTLY.into(), ext: "md".into(), url: format!("sample:{NIGHTLY}") }
}

pub(super) fn sample_file(url: &str) -> Option<&'static [u8]> {
    let name = url.strip_prefix("sample:")?;
    DOCS.iter().find(|doc| doc.name == name).map(Document::bytes)
}

pub fn entries(channel: &str, folder: &str) -> Vec<DriveEntry> {
    let entry = |name: &str, is_folder, size, child_count| DriveEntry {
        id: name.into(), name: name.into(), is_folder, size, child_count,
        modified: "2026-10-28T08:40:00Z".into(), web_url: String::new(), download_url: None,
    };
    let mut rows = Vec::new();
    let documents = || DOCS.iter().filter(|doc| doc.channels.contains(&channel));
    if folder == ROOT {
        for name in [REPORTS, GUIDES] {
            let count = documents().filter(|doc| doc.folder == name).count();
            if count > 0 {
                rows.push(entry(name, true, 0, count as u64));
            }
        }
    }
    rows.extend(documents().filter(|doc| doc.folder == folder).map(|doc| entry(doc.name, false, doc.bytes().len() as u64, 0)));
    rows
}

pub fn open(s: &mut Teams, entry: &DriveEntry, tx: &mut rune::Tx) {
    let Some(doc) = DOCS.iter().find(|doc| doc.name == entry.id) else {
        return s.notify("This sample file is missing. Try another document.");
    };
    let (ext, preview) = match doc.data {
        Contents::Markdown(text) => ("md", Fetched::Text { text: text.into(), truncated: false }),
        Contents::Workbook(bytes) => match teams_model::sheet::Workbook::parse(bytes.to_vec()) {
            Ok(book) => ("xlsx", Fetched::Sheet(book)),
            Err(_) => return s.notify("The sample spreadsheet couldn’t be opened. Try reloading the demo."),
        },
    };
    let file = FileCard { name: doc.name.into(), ext: ext.into(), url: format!("sample:{}", doc.name) };
    s.on_file_preview(&file.url, Ok(Some(preview)));
    s.open_file_card(&file, tx);
}
