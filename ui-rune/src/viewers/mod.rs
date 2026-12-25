//! A file shared in a message, looked at here as the GPUI app shows one
//! (`media.rs`'s file cards, `render_text_viewer`, `sheet_viewer.rs`):
//! every file has a card with its name, its kind and Save to Downloads
//! (`card`); a text file's shows its first lines, a workbook's its first
//! sheet's first rows, a picture's the picture, once they have come, and a
//! press opens the whole file over the window, a text file's lines in a
//! list (`text`), a workbook a sheet at a time with its row numbers
//! frozen at the left (`sheet`), a picture in the lightbox; any other
//! file goes to the browser. What a card shows is fetched once per file
//! when its message is in view: the file's sharing link resolved through
//! the shares API, then its bytes, both reads (teams-core's
//! `share_link_item` and `fetch_download`), up to teams-model's caps; a
//! workbook is read on the network's thread, a picture is the pictures'
//! (`Pic::SharedFile`). Open in browser hands the file's link to the
//! browser; Download saves it to Downloads, in the live copy alone
//! (`downloads.rs`). A file still going up is a chip
//! (`transcript::parts::file_chip`); a video plays in its own card
//! (`video`).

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
    /// A picture, decoded (the pictures' own, `Pic::SharedFile`).
    Picture(crate::media::Picture),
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
    /// When a fetch failed that may go through later (the poll clock).
    failed_at: HashMap<String, f64>,
    /// Bumped on every change, for the rows that draw cards.
    pub rev: u64,
}

impl Previews {
    pub fn get(&self, url: &str) -> Option<&FilePreview> {
        self.by_url.get(url)
    }

    /// Put `preview` in for `url` (a scene's, or a test's, or what came).
    pub fn insert(&mut self, url: &str, preview: FilePreview) {
        self.failed_at.remove(url);
        self.by_url.insert(url.to_owned(), preview);
        self.rev += 1;
    }

    /// Whether `url` is to be asked for: never asked, or failed a while ago.
    fn wanted(&self, url: &str, now: f64) -> bool {
        !self.by_url.contains_key(url) || self.failed_at.get(url).is_some_and(|at| now - at >= crate::media::RETRY_AFTER)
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

/// The kinds whose cards' previews are fetched here: text-like files and
/// workbooks (a picture is the pictures', a video the player's).
pub fn shown_kind(file: &FileCard) -> Option<PreviewKind> {
    PreviewKind::of(&file.ext).filter(|k| matches!(k, PreviewKind::Text | PreviewKind::Sheet))
}

/// Whether `file` is a picture its card shows.
pub fn is_picture(file: &FileCard) -> bool {
    PreviewKind::of(&file.ext) == Some(PreviewKind::Image)
}

impl Teams {
    /// Rows `rows` of `pane`'s transcript are in view: what their files'
    /// cards show is asked for, once per file (again a while after a fetch
    /// that failed, as a picture is). Offline nothing is asked:
    /// the card says so.
    pub(crate) fn want_file_previews(&mut self, pane: Pane, rows: Range<usize>) {
        let now = self.ui.clock.now();
        let wanted: Vec<(String, PreviewKind)> = {
            let m = self.m.read();
            let Some(conv) = m.panes[pane.ix()].conv.as_ref() else { return };
            let messages = conv.messages();
            let shown = rows.start.min(messages.len())..rows.end.min(messages.len());
            messages[shown]
                .iter()
                .flat_map(|msg| msg.files.iter())
                .filter(|f| !f.url.is_empty() && m.previews.wanted(&f.url, now))
                .filter_map(|f| Some((f.url.clone(), shown_kind(f)?)))
                .collect()
        };
        for (url, kind) in wanted {
            self.fetch_file_preview(url, kind);
        }
    }

    fn fetch_file_preview(&mut self, url: String, kind: PreviewKind) {
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() && (url.starts_with("attachment:") || url.starts_with("sample:")) {
            return self.preview_sample_file(&url, kind);
        }
        let (key, done_key) = (url.clone(), url.clone());
        let asked = self.svc.spawn(
            move |client| async move {
                let (_, _, info) = client.share_link_item(&url).await?;
                if info.size > kind.cap() {
                    return Ok(None);
                }
                let bytes = client.fetch_download(&info.download_url, &info.name, info.size, kind.cap()).await?;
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
        self.m.write().previews.insert(&key, preview);
    }

    /// What a card's file came as (`None`: over the cap). Whether it
    /// changed what is drawn.
    pub fn on_file_preview(&mut self, url: &str, result: anyhow::Result<Option<Fetched>>) -> bool {
        let failed = result.is_err();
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
        let now = self.ui.clock.now();
        let previews = &mut self.m.write().previews;
        previews.insert(url, preview);
        if failed {
            previews.failed_at.insert(url.to_owned(), now);
        }
        true
    }

    /// What `file`'s card shows of it: a text file's or a workbook's
    /// preview as it stands, a picture as the pictures have it (offline
    /// none is fetched), nothing for any other kind.
    pub fn file_preview(&self, file: &FileCard) -> Option<FilePreview> {
        if shown_kind(file).is_some() {
            return Some(self.m.read().previews.get(&file.url).cloned().unwrap_or(FilePreview::Loading));
        }
        if !is_picture(file) {
            return None;
        }
        let (media, pic) = (&self.m.read().media, crate::media::Pic::SharedFile(file.url.clone()));
        Some(match media.picture(&pic) {
            Some(picture) => FilePreview::Picture(picture),
            None if media.none_there(&pic) => FilePreview::Unavailable("Too big to show here".to_owned()),
            None if media.missing(&pic) => FilePreview::Unavailable("Couldn't fetch the picture; it is asked for again later".to_owned()),
            None if !self.svc.online() => FilePreview::Unavailable("Not fetched: this window is offline".to_owned()),
            None => FilePreview::Loading,
        })
    }

    /// A press on `file`'s card: a text file opens over the window, a
    /// workbook too, a picture in the lightbox, anything else (one not
    /// come yet among them) in the browser, as the GPUI app's card does.
    pub fn open_file_card(&mut self, file: &FileCard, tx: &mut Tx) {
        if is_picture(file) && self.m.read().media.picture(&crate::media::Pic::SharedFile(file.url.clone())).is_some() {
            return self.open_lightbox_on(crate::media::lightbox::Viewed::File(file.url.clone()));
        }
        let preview = self.m.read().previews.get(&file.url).cloned();
        match preview {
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
            #[cfg(target_arch = "wasm32")]
            _ if file.url.starts_with("attachment:") => self.download_shared_file(file),
            _ => open_in_browser(&file.url, tx),
        }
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

#[cfg(test)]
mod preview_tests {
    use super::*;

    #[test]
    fn a_failed_preview_is_asked_for_again_later() {
        let mut rt = crate::testing::runtime(scenes::shared());
        crate::testing::settle(&mut rt);
        rt.update_if(|s, _| s.on_file_preview(scenes::PLAN_URL, Err(anyhow::anyhow!("timed out"))));
        rt.frame(crate::media::RETRY_AFTER + 1.0);
        rt.update(|s, _| s.want_file_previews(Pane::Main, 0..usize::MAX));
        // Offline the new request is refused at once, which shows it was made.
        assert!(matches!(rt.state.m.read().previews.get(scenes::PLAN_URL), Some(FilePreview::Unavailable(why)) if why.contains("offline")));
    }
}
