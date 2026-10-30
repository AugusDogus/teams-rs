//! A shared text file or spreadsheet, looked at here as the GPUI app shows
//! one (`media.rs`'s file cards, `render_text_viewer`, `sheet_viewer.rs`):
//! a message's card for the file shows its first lines, or its first
//! sheet's first rows, once they have come, and a press opens the whole
//! file over the window, a text file's lines in a list (`text`), a
//! workbook a sheet at a time with its row numbers frozen at the left
//! (`sheet`). What a card shows is fetched once per file when its message
//! is in view: the file's sharing link resolved through the shares API,
//! then its bytes, both reads (teams-core's `share_link_item` and
//! `fetch_public`), up to teams-model's caps; a workbook is read on the
//! network's thread. Reading only: Open in browser hands the file's link
//! to the browser, and saving it to Downloads isn't in this copy yet.
//! Other files keep their chip (`transcript::parts::file_chip`).

pub mod card;
pub mod scenes;
pub mod sheet;
pub mod text;

use std::cell::Cell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use rune::{Live, Tx};
use teams_core::util::FileCard;
use teams_model::preview::PreviewKind;
use teams_model::sheet::Workbook;

use crate::state::{Pane, Teams};

pub use scenes::{cards_scene, sheet_scene, text_scene};

/// What a file's card shows of it, by the file's link.
#[derive(Clone, Debug)]
pub enum FilePreview {
    Loading,
    /// A text file: its text and its lines (split once, for the card and
    /// the viewer), and whether it was cut at teams-model's cap.
    Text { text: Rc<str>, lines: Rc<Vec<String>>, truncated: bool },
    /// A workbook: its sheets' cells.
    Sheet(Rc<Workbook>),
    /// Nothing to show (too big, unreadable, not fetched): why.
    Unavailable(String),
}

/// A file as it came: a text file's text, a workbook read, or why a
/// workbook couldn't be.
pub enum Fetched {
    Text { text: String, truncated: bool },
    Sheet(Workbook),
    Unreadable(String),
}

/// The cards' previews, by file link.
#[derive(Debug, Default)]
pub struct Previews {
    by_url: HashMap<String, FilePreview>,
    /// Bumped on every change, for the rows that draw cards.
    pub rev: u64,
}

impl Previews {
    pub fn get(&self, url: &str) -> Option<&FilePreview> {
        self.by_url.get(url)
    }

    /// Put `preview` in for `url` (a scene's, or a test's, or what came).
    pub fn insert(&mut self, url: &str, preview: FilePreview) {
        self.by_url.insert(url.to_owned(), preview);
        self.rev += 1;
    }
}

/// A text file open over the window.
#[derive(Clone, Debug)]
pub struct TextViewer {
    pub title: String,
    pub ext: String,
    pub url: String,
    pub text: Rc<str>,
    pub lines: Rc<Vec<String>>,
    pub truncated: bool,
}

/// A workbook open over the window: the sheet showing, and how far its
/// cells are scrolled sideways (`x`, moved by the wheel without drawing
/// the rows again; the row numbers stay), at most `max_x`, which the view
/// sets as it lays the sheet out.
#[derive(Clone)]
pub struct SheetViewer {
    pub title: String,
    pub ext: String,
    pub url: String,
    pub book: Rc<Workbook>,
    pub sheet_ix: usize,
    pub x: Live<[f32; 2]>,
    pub max_x: Rc<Cell<f32>>,
}

impl std::fmt::Debug for SheetViewer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SheetViewer").field("title", &self.title).field("sheet_ix", &self.sheet_ix).field("x", &self.x.get()).finish()
    }
}

/// The kinds a card shows here: text-like files and workbooks.
pub fn shown_kind(file: &FileCard) -> Option<PreviewKind> {
    PreviewKind::of(&file.ext).filter(|k| matches!(k, PreviewKind::Text | PreviewKind::Sheet))
}

impl Teams {
    /// Rows `rows` of `pane`'s transcript are in view: what their files'
    /// cards show is asked for, once per file. Offline nothing is asked:
    /// the card says so.
    pub(crate) fn want_file_previews(&mut self, pane: Pane, rows: Range<usize>) {
        let Some(conv) = self.m.panes[pane.ix()].conv.as_ref() else { return };
        let messages = conv.messages();
        let shown = rows.start.min(messages.len())..rows.end.min(messages.len());
        let wanted: Vec<(String, PreviewKind)> = messages[shown]
            .iter()
            .flat_map(|m| m.files.iter())
            .filter(|f| !f.url.is_empty() && self.m.previews.get(&f.url).is_none())
            .filter_map(|f| Some((f.url.clone(), shown_kind(f)?)))
            .collect();
        for (url, kind) in wanted {
            self.fetch_file_preview(url, kind);
        }
    }

    fn fetch_file_preview(&mut self, url: String, kind: PreviewKind) {
        let (key, done_key) = (url.clone(), url.clone());
        let asked = self.svc.spawn(
            move |client| async move {
                let (_, _, info) = client.share_link_item(&url).await?;
                if info.size > kind.cap() {
                    return Ok(None);
                }
                let bytes = client.fetch_public(&info.download_url).await?;
                Ok(Some(match kind {
                    PreviewKind::Sheet => match Workbook::parse(bytes) {
                        Ok(book) => Fetched::Sheet(book),
                        Err(e) => Fetched::Unreadable(format!("{e:#}")),
                    },
                    _ => {
                        let (text, truncated) = teams_model::preview::text_of(&bytes);
                        Fetched::Text { text, truncated }
                    }
                }))
            },
            move |s: &mut Teams, result, _| s.on_file_preview(&done_key, result),
        );
        let preview = if asked { FilePreview::Loading } else { FilePreview::Unavailable("Not fetched: this window is offline".to_owned()) };
        self.m.previews.insert(&key, preview);
    }

    /// What a card's file came as (`None`: over the cap). Whether it
    /// changed what is drawn.
    pub fn on_file_preview(&mut self, url: &str, result: anyhow::Result<Option<Fetched>>) -> bool {
        let preview = match result {
            Ok(Some(Fetched::Text { text, truncated })) => {
                let lines = Rc::new(text.lines().map(str::to_owned).collect());
                FilePreview::Text { text: Rc::from(text), lines, truncated }
            }
            Ok(Some(Fetched::Sheet(book))) => FilePreview::Sheet(Rc::new(book)),
            Ok(Some(Fetched::Unreadable(why))) => FilePreview::Unavailable(format!("Couldn't read the spreadsheet: {why}")),
            Ok(None) => FilePreview::Unavailable("Too big to show here".to_owned()),
            Err(e) => {
                log::warn!("a shared file's preview didn't come: {e:#}");
                FilePreview::Unavailable(format!("Couldn't fetch: {e:#}"))
            }
        };
        self.m.previews.insert(url, preview);
        true
    }

    /// A press on `file`'s card: a text file opens over the window, a
    /// workbook too, anything else (one not come yet among them) in the
    /// browser, as the GPUI app's card does.
    pub fn open_file_card(&mut self, file: &FileCard, tx: &mut Tx) {
        match self.m.previews.get(&file.url).cloned() {
            Some(FilePreview::Text { text, lines, truncated }) => {
                self.ui.layers.text_viewer = Some(TextViewer { title: file.name.clone(), ext: file.ext.clone(), url: file.url.clone(), text, lines, truncated });
            }
            Some(FilePreview::Sheet(book)) => {
                self.ui.layers.sheet_viewer = Some(SheetViewer {
                    title: file.name.clone(),
                    ext: file.ext.clone(),
                    url: file.url.clone(),
                    book,
                    sheet_ix: 0,
                    x: Live::new([0.0, 0.0]),
                    max_x: Rc::default(),
                });
            }
            _ => open_in_browser(&file.url, tx),
        }
    }

    /// Download, which this copy doesn't do yet.
    pub fn download_file(&mut self) {
        self.notify("Saving a file to Downloads isn't in this copy yet, so nothing was saved. Open it in the browser to save it, or save it from teams-client.");
    }

}

/// Hand a file's link to the browser.
pub(crate) fn open_in_browser(url: &str, tx: &mut Tx) {
    if url.is_empty() {
        return;
    }
    if let Err(e) = tx.open_url(url) {
        log::info!("a shared file's link wasn't opened: {e}");
    }
}
