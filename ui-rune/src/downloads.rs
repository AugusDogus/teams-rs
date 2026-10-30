//! Saving to Downloads, as the GPUI app's `download_file_card`,
//! `download_recording` and `download_transcript` do: a shared file, a
//! meeting's recording, its transcript. Each writes a file on this
//! computer, so only the live copy does it; an observer or an offline
//! window says so in the notice and fetches nothing.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use teams_core::api::{Change, TeamsClient};
use teams_core::util::FileCard;

use crate::notice::Held;
use crate::state::Teams;

/// `~/Downloads`, made when missing (else the home directory).
pub fn downloads_dir() -> PathBuf {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    let dir = home.join("Downloads");
    if std::fs::create_dir_all(&dir).is_err() {
        return home;
    }
    dir
}

/// `name` in `dir`, or `name (2)`, `name (3)`… when it is taken.
pub fn unique_path(dir: &Path, name: &str) -> PathBuf {
    let first = dir.join(name);
    if !first.exists() {
        return first;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) => (stem.to_owned(), format!(".{ext}")),
        None => (name.to_owned(), String::new()),
    };
    (2..).map(|n| dir.join(format!("{stem} ({n}){ext}"))).find(|p| !p.exists()).unwrap_or(first)
}

/// What the notice says of saving `name` where this copy writes no files.
fn not_here(name: &str, why: Held) -> String {
    match why {
        Held::Offline => format!("{name} wasn't saved: this window is offline, showing teams-client's cache, so nothing was fetched."),
        Held::Observer | Held::NotYet => {
            format!("{name} wasn't saved: this copy is read-only beside teams-client and writes no files. Save it from teams-client.")
        }
    }
}

impl Teams {
    /// Save what `fetch` writes to a free path for `name` in Downloads,
    /// the notice saying how it went (the GPUI app's status line). Only
    /// the live copy writes; the others say why not.
    pub fn save_to_downloads<F>(&mut self, name: String, fetch: impl FnOnce(Arc<TeamsClient>, PathBuf) -> F + Send + 'static)
    where
        F: Future<Output = anyhow::Result<PathBuf>> + Send + 'static,
    {
        if !self.svc.live() {
            let why = self.held(Change::Other).unwrap_or(Held::Observer);
            log::info!("download held ({why:?})");
            return self.notify(not_here(&name, why));
        }
        let path = unique_path(&downloads_dir(), &name);
        self.download_started(&name);
        let went = self.svc.spawn(move |client| fetch(client, path), |s: &mut Teams, result: anyhow::Result<PathBuf>, _| s.download_finished(result));
        if !went {
            self.download_finished(Err(anyhow::anyhow!("the network isn't running")));
        }
    }

    /// A save of `name` to Downloads went: the notice says so, and stays
    /// up until it is done (`Teams::notice_over`).
    pub fn download_started(&mut self, name: &str) {
        self.ui.menus.downloads_active += 1;
        self.notify(format!("Downloading {name}…"));
    }

    /// A save to Downloads ended, at `result`'s path or not: the notice
    /// says which, and goes in its own time once no other save is on its
    /// way.
    pub fn download_finished(&mut self, result: anyhow::Result<PathBuf>) -> bool {
        self.ui.menus.downloads_active = self.ui.menus.downloads_active.saturating_sub(1);
        match result {
            Ok(path) => self.notify(format!("Saved {}", path.display())),
            Err(e) => {
                log::warn!("download: {e:#}");
                self.notify(format!("Download failed: {}. Nothing was saved; try again.", crate::status::short(&e)));
            }
        }
        true
    }

    /// Save a shared file to Downloads, through the shares API so the
    /// link's own permissions apply.
    pub fn download_shared_file(&mut self, file: &FileCard) {
        let url = file.url.clone();
        self.save_to_downloads(file.name.clone(), move |client, path| async move {
            let (_, _, info) = client.share_link_item(&url).await?;
            client.download_to_file(&info.download_url, &path).await?;
            Ok(path)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_taken_name_gets_a_number() {
        let dir = std::env::temp_dir().join(format!("teams-rune-downloads-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(unique_path(&dir, "notes.vtt"), dir.join("notes.vtt"));
        std::fs::write(dir.join("notes.vtt"), "").unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(unique_path(&dir, "notes.vtt"), dir.join("notes (2).vtt"));
        std::fs::remove_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    }
}
