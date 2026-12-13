//! A channel's Files tab, as the GPUI app's (`src/ui/app/files.rs`): its
//! SharePoint folder, listed through Graph's drive API (the official client
//! embeds a SharePoint page for this; the drive API is the plain way at the
//! same data). The top bar's Files opens it over the channel's transcript
//! and closes it again; the path along its top goes back up; a folder opens
//! in place, a file in the browser. Escape closes it, as does the channel
//! opening another conversation. Only reads: nothing here changes a file.

use rune::{El, ScrollSpec, Tx, col, el, icon, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, CopyButton, ListRow};
use teams_core::api::models::DriveEntry;
use teams_core::util::short_time;

use crate::icons;
use crate::look::Look;
use crate::state::{Pane, Teams};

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
        let Some(channel) = self.open_id(Pane::Main) else { return };
        let Some((Some(group), name)) = self.m.read().sidebar.find(&channel).map(|chat| (chat.group_id.clone(), chat.title.clone())) else { return };
        self.ui.files = Some(FilesPanel {
            channel_id: channel.clone(),
            drive_id: None,
            path: vec![Folder { name, item: String::new() }],
            entries: Vec::new(),
            listing: Listing::Loading,
        });
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            self.on_channel_folder(&channel, Ok(("fx-drive".into(), "fx-root".into(), crate::panel_scenes::fixture_drive())));
            return;
        }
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
        #[cfg(target_arch = "wasm32")]
        if !self.svc.online() {
            let rows = match item.as_str() {
                "fx-root" => crate::panel_scenes::fixture_drive(),
                "fx-folder-postmortems" => crate::panel_scenes::fixture_postmortems(),
                _ => Vec::new(),
            };
            self.on_folder_listed(&conv, &item, Ok(rows));
            return;
        }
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

/// The tab, while it shows: the path, its folders above the one open
/// small kit buttons, then the folder's entries.
pub fn view(s: &Teams, t: &Look) -> El {
    let Some(panel) = &s.ui.files else { return col().key("files").w_full().grow(1.0) };
    let k = &t.kit;
    let mut crumbs = row().key("files-path").w_full().h(39.0).px(16.0).gap(2.0).items_center();
    for (depth, folder) in panel.path.iter().enumerate() {
        let last = depth + 1 == panel.path.len();
        if depth > 0 {
            crumbs = crumbs.child(icon(k.glyph.caret_right, 12.0).color(k.c.icon_faint));
        }
        let key = format!("files-crumb-{depth}");
        crumbs = crumbs.child(if last {
            // Where the tab is: words, not a button. The first is the
            // channel, a title like any other in streamer mode.
            let label = if depth == 0 { t.name(&folder.name) } else { text(&folder.name) };
            row().key(key).px(6.0).child(label.font(k.ty.ui_medium).color(k.c.text_base))
        } else {
            // The first is the channel, a title: blurred in streamer mode,
            // drawn in the kit button's type and ink (`label_with`).
            let button = if depth == 0 {
                let (shown, blur) = (t.shown(&folder.name).into_owned(), t.name_blur());
                Button::new(shown.clone()).label_with(move |font, ink| rune::text(shown).blur(blur).font(font).color(ink))
            } else {
                Button::new(folder.name.clone())
            };
            button.variant(ButtonVariant::GhostMuted).control_size(ControlSize::Regular).on_press(move |s: &mut Teams| s.open_files_folder(depth + 1, None)).build(k).key(key)
        });
    }
    let note = |what: &str, color: rune::Color| col().key("files-note").px(10.0).py(12.0).child(text(what).font(k.ty.ui).color(color).wrap().w_full());
    let mut list = col().key("files-list").role("list").label("Files and folders").w_full().px(8.0).py(6.0);
    match &panel.listing {
        // What failed, whole (the service's answer with it), wrapped and
        // selectable, with a button that copies it.
        Listing::Failed(why) => {
            let copy = CopyButton::new(why.clone()).show_label(true).variant(ButtonVariant::GhostMuted)
                .control_size(ControlSize::Small).help("Copy what went wrong").build(k).key("files-note-copy");
            let words = text(why).key("files-note-text").font(k.ty.ui).color(k.c.danger.fg).wrap().w_full().selectable(true).selection_color(t.selection);
            list = list.child(col().key("files-note").px(10.0).py(12.0).gap(8.0).items_start().child(words).child(copy));
        }
        Listing::Loading if panel.entries.is_empty() => {
            let spinner = crate::sidebar::loader(s, "files-loading", 13.0, t);
            list = list.child(row().px(10.0).py(12.0).gap(8.0).items_center().child(spinner).child(text("Listing files…").font(k.ty.ui).color(k.c.text_faint)));
        }
        Listing::Listed if panel.entries.is_empty() => list = list.child(note("This folder is empty.", k.c.text_faint)),
        _ => {}
    }
    if !matches!(panel.listing, Listing::Failed(_)) {
        for entry in &panel.entries {
            list = list.child(entry_row(entry, t));
        }
    }
    let scroller = col().key("files-scroll").w_full().grow(1.0).min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(list);
    let scroller = crate::scrollbar::watch(s, crate::scrollbar::Surface::Plain(crate::scrollbar::Plain::Files), scroller);
    col().key("files").w_full().grow(1.0).min_h(0.0).child(crumbs).child(el().w_full().h(1.0).fill(k.c.border_muted)).child(scroller)
}

/// One entry: its icon, name, size (a folder's item count) and when it
/// last changed; lit under the pointer and while pressed as the kit's
/// rows are.
fn entry_row(entry: &DriveEntry, t: &Look) -> El {
    let k = &t.kit;
    let size = match (entry.is_folder, entry.child_count) {
        (true, 1) => "1 item".to_owned(),
        (true, n) => format!("{n} items"),
        (false, _) => human_size(entry.size),
    };
    let when = if entry.modified.is_empty() { String::new() } else { short_time(&entry.modified) };
    let (glyph, tint) = if entry.is_folder { (&icons::FOLDER, k.c.icon_accent) } else { (&icons::FILE, k.c.icon_muted) };
    let pressed = entry.clone();
    let meta = k.ty.small.features("'tnum' 1");
    let mut label = format!("{}, {size}", entry.name);
    if !when.is_empty() {
        label.push_str(&format!(", modified {when}"));
    }
    let name = entry.name.clone();
    ListRow::new(label)
        .key(format!("file-{}", entry.id))
        .leading(icon(glyph, 16.0).color(tint))
        .title_with(move |font, ink| text(name).font(font).color(ink).truncate().w_full())
        .trailing_accessory(col().w(90.0).child(text(size).font(meta).color(k.c.text_muted)))
        .trailing_accessory(col().w(130.0).child(text(when).font(meta).color(k.c.text_faint)))
        .on_press(move |s: &mut Teams, tx: &mut Tx| s.open_entry(&pressed, tx))
        .build(k)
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
