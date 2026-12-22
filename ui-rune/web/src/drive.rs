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
const DOCS: &[Document] = &[
    Document { folder: ROOT, name: "On-call rota.xlsx", data: Contents::Workbook(include_bytes!("../rota.xlsx")) },
    Document { folder: ROOT, name: "Incident template.md", data: Contents::Markdown(
        "# Incident report\n\nOwner:\nTime detected:\nService affected:\n\n## Impact\nWho was affected and for how long?\n\n## Timeline\nList the first alert, mitigation and recovery.\n\n## Follow-up\nAssign an owner and a due date to each task.\n"
    ) },
    Document { folder: REPORTS, name: "Search outage.md", data: Contents::Markdown(
        "# Search outage · October 27\n\nSearch was unavailable for 12 minutes.\nMessages continued to arrive.\n\n## Timeline\n09:02  Felix saw the first timeout.\n09:05  Clara paused indexing.\n09:14  The query queue drained.\n\n## Follow-up\nClara will split indexing into smaller batches.\nFelix will add a queue depth alert.\n"
    ) },
    Document { folder: GUIDES, name: "Search recovery.md", data: Contents::Markdown(
        "# Search recovery\n\n1. Check the age of the oldest queued query.\n2. Pause indexing if the queue keeps growing.\n3. Check that recent messages appear in search.\n4. Resume indexing one batch at a time.\n\nIf searches still time out, contact the primary\nengineer listed in the on-call rota.\n"
    ) },
];

pub fn entries(folder: &str) -> Vec<DriveEntry> {
    let entry = |name: &str, is_folder, size, child_count| DriveEntry {
        id: name.into(), name: name.into(), is_folder, size, child_count,
        modified: "2026-10-28T08:40:00Z".into(), web_url: String::new(), download_url: None,
    };
    let mut rows = Vec::new();
    if folder == ROOT {
        for name in [REPORTS, GUIDES] {
            rows.push(entry(name, true, 0, DOCS.iter().filter(|doc| doc.folder == name).count() as u64));
        }
    }
    rows.extend(DOCS.iter().filter(|doc| doc.folder == folder).map(|doc| entry(doc.name, false, doc.bytes().len() as u64, 0)));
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

pub fn save(url: &str) -> bool {
    let Some(doc) = DOCS.iter().find(|doc| url.strip_prefix("sample:") == Some(doc.name)) else { return false };
    download(doc.name, doc.bytes());
    true
}
