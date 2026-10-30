//! A channel's Files tab, as the GPUI app's (`src/ui/app/files.rs`): its
//! SharePoint folder, listed through Graph's drive API (the official client
//! embeds a SharePoint page for this; the drive API is the plain way at the
//! same data). The top bar's Files opens it over the channel's transcript
//! and closes it again; the path along its top goes back up; a folder opens
//! in place, a file in the browser. Escape closes it, as does the channel
//! opening another conversation. Only reads: nothing here changes a file.

use rune::{Cursor, El, ScrollSpec, TextStyle, Tx, col, el, icon, row, text};
use teams_core::api::models::DriveEntry;
use teams_core::util::short_time;

use crate::icons;
use crate::look::Look;
use crate::state::{Pane, Teams};

const CRUMB: TextStyle = TextStyle::new(13.0, 400.0).lh(18.0);
const CRUMB_HERE: TextStyle = TextStyle::new(13.0, 600.0).lh(18.0);
const NAME: TextStyle = TextStyle::new(13.0, 400.0).lh(18.0);
const META: TextStyle = TextStyle::new(11.5, 400.0).lh(15.0);
const NOTE: TextStyle = TextStyle::new(13.0, 400.0).lh(18.0);

/// The open channel's folder, and where in it the tab is.
#[derive(Clone, Debug, PartialEq)]
pub struct FilesPanel {
    pub channel_id: String,
    /// The channel's drive, once the folder has been found.
    pub drive_id: Option<String>,
    /// The folders opened from the channel's own, each by name and item
    /// id (the first is the channel's, its id empty until it is found).
    pub path: Vec<Folder>,
    /// The folder's entries as last listed: a folder being opened keeps
    /// the last one's until its own come.
    pub entries: Vec<DriveEntry>,
    pub listing: Listing,
}

/// A folder on the tab's path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    pub name: String,
    pub item: String,
}

/// Where the listing of the folder at the path's end is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Listing {
    /// On its way.
    Loading,
    /// [`FilesPanel::entries`] are the folder's.
    Listed,
    /// It didn't come: why, as the tab says it.
    Failed(String),
}

/// What the tab says offline, where nothing is asked of Graph.
const OFFLINE: &str = "This window is offline, showing teams-client's cache, which keeps no channel's files.";

impl Teams {
    /// The top bar's Files on the channel open in the main pane: the tab
    /// opens on the channel's folder, or closes (the GPUI app's
    /// `toggle_channel_files`).
    pub fn toggle_channel_files(&mut self) {
        if self.ui.files.take().is_some() {
            return;
        }
        let Some(channel) = self.open_id(Pane::Main).map(str::to_owned) else { return };
        let Some(chat) = self.m.sidebar.find(&channel) else { return };
        let (Some(group), name) = (chat.group_id.clone(), chat.title.clone()) else { return };
        self.ui.files = Some(FilesPanel {
            channel_id: channel.clone(),
            drive_id: None,
            path: vec![Folder { name, item: String::new() }],
            entries: Vec::new(),
            listing: Listing::Loading,
        });
        let conv = channel.clone();
        let went = self.svc.spawn(
            move |client| async move {
                let (drive, root) = client.channel_files_folder(&group, &channel).await?;
                let entries = client.drive_children(&drive, &root).await?;
                anyhow::Ok((drive, root, entries))
            },
            move |s: &mut Teams, result, _| s.on_channel_folder(&conv, result),
        );
        if !went && let Some(panel) = self.ui.files.as_mut() {
            panel.listing = Listing::Failed(OFFLINE.to_owned());
        }
    }

    /// The channel's folder and its entries, for the tab opened on
    /// `channel`. A tab closed or opened on another channel meanwhile
    /// ignores it.
    pub fn on_channel_folder(&mut self, channel: &str, result: anyhow::Result<(String, String, Vec<DriveEntry>)>) -> bool {
        let Some(panel) = self.ui.files.as_mut().filter(|p| p.channel_id == channel && p.path.len() == 1) else { return false };
        match result {
            Ok((drive, root, entries)) => {
                panel.drive_id = Some(drive);
                if let Some(first) = panel.path.first_mut() {
                    first.item = root;
                }
                panel.entries = entries;
                panel.listing = Listing::Listed;
            }
            Err(e) => {
                log::warn!("files of {channel}: {e:#}");
                panel.listing = Listing::Failed(format!(
                    "Couldn't list the channel's files: {}. Nothing changed; close Files and open it again to retry.",
                    crate::status::short(&e)
                ));
            }
        }
        true
    }

    /// Open a folder in the tab, or go back up the path to the one at
    /// `depth` (the GPUI app's `open_files_folder`).
    pub fn open_files_folder(&mut self, depth: usize, folder: Option<Folder>) {
        let Some(panel) = self.ui.files.as_mut() else { return };
        let Some(drive) = panel.drive_id.clone() else { return };
        panel.path.truncate(depth);
        if let Some(f) = folder {
            panel.path.push(f);
        }
        let Some(item) = panel.path.last().map(|f| f.item.clone()) else { return };
        panel.listing = Listing::Loading;
        let (conv, listed) = (panel.channel_id.clone(), item.clone());
        let went = self.svc.spawn(
            move |client| async move { client.drive_children(&drive, &item).await },
            move |s: &mut Teams, result, _| s.on_folder_listed(&conv, &listed, result),
        );
        if !went && let Some(panel) = self.ui.files.as_mut() {
            panel.listing = Listing::Failed(OFFLINE.to_owned());
        }
    }

    /// The entries of folder `item` of `channel`'s tab. A tab that has
    /// moved on to another folder meanwhile ignores them.
    pub fn on_folder_listed(&mut self, channel: &str, item: &str, result: anyhow::Result<Vec<DriveEntry>>) -> bool {
        let Some(panel) = self.ui.files.as_mut().filter(|p| p.channel_id == channel && p.path.last().is_some_and(|f| f.item == item)) else { return false };
        match result {
            Ok(entries) => {
                panel.entries = entries;
                panel.listing = Listing::Listed;
            }
            Err(e) => {
                log::warn!("folder {item} of {channel}: {e:#}");
                panel.listing =
                    Listing::Failed(format!("Couldn't open the folder: {}. Nothing changed; go back up the path and open it again to retry.", crate::status::short(&e)));
            }
        }
        true
    }

    /// An entry pressed: a folder opens in the tab, a file in the browser.
    fn open_entry(&mut self, entry: &DriveEntry, tx: &mut Tx) {
        let depth = self.ui.files.as_ref().map_or(0, |p| p.path.len());
        if entry.is_folder {
            return self.open_files_folder(depth, Some(Folder { name: entry.name.clone(), item: entry.id.clone() }));
        }
        if entry.web_url.is_empty() {
            return;
        }
        if let Err(e) = tx.open_url(&entry.web_url) {
            log::warn!("a channel file's link didn't open: {e}");
        }
    }
}

/// The tab, while it shows: the path, then the folder's entries.
pub fn view(s: &Teams, t: &Look) -> El {
    let Some(panel) = &s.ui.files else { return col().key("files").w_full().grow(1.0) };
    let mut crumbs = row().key("files-path").w_full().h(39.0).px(16.0).gap(4.0).items_center();
    for (depth, folder) in panel.path.iter().enumerate() {
        let last = depth + 1 == panel.path.len();
        if depth > 0 {
            crumbs = crumbs.child(icon(&icons::CHEVRON_RIGHT, 12.0).color(t.ghost));
        }
        // The first is the channel, a title like any other in streamer mode.
        let label = if depth == 0 { t.name(&folder.name) } else { text(&folder.name) };
        let label = label.font(if last { CRUMB_HERE } else { CRUMB }).color(if last { t.text } else { t.secondary });
        let crumb = row().key(format!("files-crumb-{depth}")).px(6.0).py(3.0).radius(5.0).child(label);
        crumbs = crumbs.child(match last {
            true => crumb,
            false => crumb.hover(t.overlay).cursor(Cursor::Pointer).on_press(move |s: &mut Teams| s.open_files_folder(depth + 1, None)),
        });
    }
    let note = |what: &str, color: rune::Color| col().key("files-note").px(10.0).py(12.0).child(text(what).font(NOTE).color(color).wrap().w_full());
    let mut list = col().key("files-list").w_full().px(8.0).py(6.0);
    match &panel.listing {
        Listing::Failed(why) => list = list.child(note(why, t.danger)),
        Listing::Loading if panel.entries.is_empty() => {
            let spinner = icon(&icons::LOADER_CIRCLE, 13.0).key("files-loading").color(t.tertiary).looping(rune::LoopSpec::rotation(1.0));
            list = list.child(row().px(10.0).py(12.0).gap(8.0).items_center().child(spinner).child(text("Listing files…").font(NOTE).color(t.tertiary)));
        }
        Listing::Listed if panel.entries.is_empty() => list = list.child(note("This folder is empty.", t.tertiary)),
        _ => {}
    }
    if !matches!(panel.listing, Listing::Failed(_)) {
        for entry in &panel.entries {
            list = list.child(entry_row(entry, t));
        }
    }
    let scroller = col().key("files-scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(list);
    col().key("files").w_full().grow(1.0).min_h(0.0).child(crumbs).child(el().w_full().h(1.0).fill(t.border)).child(scroller)
}

/// One entry: its icon, name, size (a folder's item count) and when it
/// last changed.
fn entry_row(entry: &DriveEntry, t: &Look) -> El {
    let size = match (entry.is_folder, entry.child_count) {
        (true, 1) => "1 item".to_owned(),
        (true, n) => format!("{n} items"),
        (false, _) => human_size(entry.size),
    };
    let when = if entry.modified.is_empty() { String::new() } else { short_time(&entry.modified) };
    let (glyph, tint) = if entry.is_folder { (&icons::FOLDER, t.accent) } else { (&icons::FILE, t.secondary) };
    let pressed = entry.clone();
    row()
        .key(format!("file-{}", entry.id))
        .w_full()
        .h(40.0)
        .px(10.0)
        .gap(10.0)
        .items_center()
        .radius(7.0)
        .hover(t.overlay)
        .cursor(Cursor::Pointer)
        .child(icon(glyph, 16.0).color(tint))
        .child(text(&entry.name).font(NAME).color(t.text).truncate().grow(1.0).shrink().min_w(0.0))
        .child(col().w(90.0).child(text(size).font(META).color(t.tertiary)))
        .child(col().w(130.0).child(text(when).font(META).color(t.ghost)))
        .on_press_tx(move |s: &mut Teams, tx| s.open_entry(&pressed, tx))
}

/// A size as people read it: "512 B", "1.5 KB", "2.0 MB".
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut u = 0;
    while v >= 1024. && u < UNITS.len() - 1 {
        v /= 1024.;
        u += 1;
    }
    if u == 0 { format!("{bytes} B") } else { format!("{v:.1} {}", UNITS[u]) }
}

#[cfg(test)]
mod tests {
    use super::human_size;

    #[test]
    fn sizes_read_as_people_read_them() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(1536), "1.5 KB");
        assert_eq!(human_size(2 * 1024 * 1024), "2.0 MB");
    }
}
