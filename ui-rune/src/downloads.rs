//! Saving to Downloads, as the GPUI app's `download_file_card`,
//! `download_recording` and `download_transcript` do: a shared file, a
//! meeting's recording, its transcript. Each writes a file on this
//! computer, so only the live copy does it; an observer or an offline
//! window says so in the notice and fetches nothing.

#[cfg(not(target_arch = "wasm32"))]
use std::future::Future;
#[cfg(not(target_arch = "wasm32"))]
use std::path::{Path, PathBuf};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::Arc;

#[cfg(not(target_arch = "wasm32"))]
use teams_core::api::{Change, TeamsClient};
#[cfg(not(target_arch = "wasm32"))]
use teams_core::util::FileCard;

#[cfg(not(target_arch = "wasm32"))]
use crate::notice::Held;
use crate::state::Teams;

/// Use the system's Downloads folder, including redirected Windows folders.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn downloads_dir() -> anyhow::Result<PathBuf> {
    let dir = if let Some(dirs) = rune::dirs::AppDirs::new("teams-client").filter(|d| d.is_rooted()) {
        dirs.downloads().ok_or_else(|| anyhow::anyhow!("isolated Downloads folder unavailable"))?.to_owned()
    } else {
        let dirs = directories::UserDirs::new().ok_or_else(|| anyhow::anyhow!("could not find the user profile"))?;
        dirs.download_dir().map(Path::to_owned).unwrap_or_else(|| dirs.home_dir().join("Downloads"))
    };
    Ok(dir)
}

#[cfg(not(target_arch = "wasm32"))]
fn start_download() -> anyhow::Result<tempfile::TempPath> {
    let dir = downloads_dir()?;
    std::fs::create_dir_all(&dir)?;
    Ok(tempfile::Builder::new().prefix(".teams-").suffix(".part").tempfile_in(dir)?.into_temp_path())
}

// A redirected folder can accept a colon as an ordinary filename character.
// In that case writing ":Zone.Identifier" would not mark the download.
#[cfg(windows)]
#[allow(unsafe_code, reason = "Win32 volume information query")]
fn supports_zone(path: &Path) -> std::io::Result<bool> {
    use std::os::windows::io::AsRawHandle;
    use std::ptr::null_mut;
    use windows_sys::Win32::{Storage::FileSystem::GetVolumeInformationByHandleW, System::SystemServices::FILE_NAMED_STREAMS};

    let file = std::fs::File::open(path)?;
    let mut flags = 0;
    // SAFETY: file lives through the call. Only the volume flags are requested.
    if unsafe { GetVolumeInformationByHandleW(file.as_raw_handle(), null_mut(), 0, null_mut(), null_mut(), &mut flags, null_mut(), 0) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(flags & FILE_NAMED_STREAMS != 0)
}

// Publish only a completed file. Preserve the Windows Internet zone across
// the rename and never overwrite a file that appeared during the download.
#[cfg(not(target_arch = "wasm32"))]
fn finish_download(temp: tempfile::TempPath, name: &str) -> anyhow::Result<PathBuf> {
    #[cfg(windows)]
    {
        use anyhow::Context;
        anyhow::ensure!(supports_zone(&temp).context("Windows could not check the Downloads folder's file system")?,
            "The Downloads folder cannot keep the Windows Internet zone marker. Use a Downloads folder on NTFS");
        let mut zone = temp.as_os_str().to_owned();
        zone.push(":Zone.Identifier");
        std::fs::write(zone, b"[ZoneTransfer]\r\nZoneId=3\r\n")
            .context("Windows could not mark this download as coming from the Internet. Use a Downloads folder on NTFS")?;
    }
    let dir = temp.parent().ok_or_else(|| anyhow::anyhow!("missing Downloads directory"))?;
    let path = unique_path(dir, name);
    temp.persist_noclobber(&path)?;
    Ok(path)
}

/// A file name for something named after a meeting: its title, what no
/// file name may hold as dashes ("Sprint 12: review"), and `ext`.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn titled(title: &str, ext: &str) -> String {
    let safe: String = title.chars().map(|c| if c.is_control() || r#"/\:*?"<>|"#.contains(c) { '-' } else { c }).collect();
    format!("{safe}.{ext}")
}

/// `name` in `dir`, or `name (2)`, `name (3)`… when it is taken.
#[cfg(not(target_arch = "wasm32"))]
pub fn unique_path(dir: &Path, name: &str) -> PathBuf {
    // An attachment name is untrusted. Never interpret it as a path, a
    // Windows drive or stream, or a DOS device (including CON.txt).
    let name = name.trim_end_matches([' ', '.']);
    let stem = name.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || ["COM", "LPT"].iter().any(|prefix| stem.strip_prefix(prefix).is_some_and(|s| {
            s.chars().count() == 1 && s.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '¹' | '²' | '³'))
        }));
    let name = if name.is_empty() || device || name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|']) || name.chars().any(char::is_control) {
        "download"
    } else {
        name
    };
    let first = dir.join(name);
    if !first.is_symlink() && !first.exists() {
        return first;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) => (stem.to_owned(), format!(".{ext}")),
        None => (name.to_owned(), String::new()),
    };
    (2..).map(|n| dir.join(format!("{stem} ({n}){ext}"))).find(|p| !p.is_symlink() && !p.exists()).unwrap_or(first)
}

/// What the notice says of saving `name` where this copy writes no files.
#[cfg(not(target_arch = "wasm32"))]
fn not_here(name: &str, why: Held) -> String {
    match why {
        Held::Offline => format!("{name} wasn't saved: this window is offline, so nothing was fetched. Save it from the live app."),
        Held::Observer | Held::NotYet => {
            format!("{name} wasn't saved: this copy is read-only and writes no files. Save it from the live app.")
        }
    }
}

/// Per-file tracking key for a shared file download.
pub(crate) fn shared_key(url: &str) -> String {
    format!("file:{url}")
}

/// Per-file tracking key for a meeting recording video download.
pub(crate) fn recording_key(href: &str) -> String {
    format!("rec-video:{href}")
}

/// Per-file tracking key for a meeting recording transcript download.
pub(crate) fn transcript_key(href: &str) -> String {
    format!("rec-vtt:{href}")
}

impl Teams {
    /// Whether the download identified by `key` is currently in progress.
    pub fn is_downloading(&self, key: &str) -> bool {
        self.ui.menus.downloads_in_flight.contains(key)
    }

    /// Whether any save to Downloads is currently in progress.
    pub fn has_downloads(&self) -> bool {
        !self.ui.menus.downloads_in_flight.is_empty()
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Teams {
    /// Save what `fetch` writes to a free path for `name` in Downloads,
    /// the notice saying how it went (the GPUI app's status line). Only
    /// the live copy writes; the others say why not.
    pub fn save_to_downloads<F>(&mut self, name: String, fetch: impl FnOnce(Arc<TeamsClient>, PathBuf) -> F + Send + 'static)
    where
        F: Future<Output = anyhow::Result<PathBuf>> + Send + 'static,
    {
        self.save_to_downloads_key(name.clone(), name, fetch);
    }

    /// Like [`Self::save_to_downloads`], keyed by `key` so each button tracks its
    /// own in-flight state and ignores duplicate clicks.
    pub fn save_to_downloads_key<F>(&mut self, key: String, name: String, fetch: impl FnOnce(Arc<TeamsClient>, PathBuf) -> F + Send + 'static)
    where
        F: Future<Output = anyhow::Result<PathBuf>> + Send + 'static,
    {
        if self.is_downloading(&key) {
            return;
        }
        if !self.svc.live() {
            let why = self.held(Change::Other).unwrap_or(Held::Observer);
            log::info!("download held ({why:?})");
            return self.notify_private(not_here(&name, why), not_here("The file", why));
        }
        self.download_key_started(&key, &name);
        let done_key = key.clone();
        let went = self.svc.spawn(move |client| async move {
            let temp = tokio::task::spawn_blocking(start_download).await??;
            fetch(client, temp.to_path_buf()).await?;
            tokio::task::spawn_blocking(move || finish_download(temp, &name)).await?
        }, move |s: &mut Teams, result: anyhow::Result<PathBuf>, _| s.download_key_finished(&done_key, result));
        if !went {
            self.download_key_finished(&key, Err(anyhow::anyhow!("the network isn't running")));
        }
    }

    /// A save of `name` to Downloads went: the notice says so with a spinner,
    /// and stays up until it is done (`Teams::notice_over`).
    pub fn download_started(&mut self, name: &str) {
        self.download_key_started(name, name);
    }

    /// Start tracking a download under `key`.
    pub(crate) fn download_key_started(&mut self, key: &str, name: &str) {
        self.ui.menus.downloads_in_flight.insert(key.to_owned());
        self.notify_loading(format!("Downloading {name}"), "Downloading file");
    }

    /// A save to Downloads ended, at `result`'s path or not: the notice
    /// says which, and goes in its own time once no other save is on its
    /// way.
    pub fn download_finished(&mut self, result: anyhow::Result<PathBuf>) -> bool {
        if let Some(any) = self.ui.menus.downloads_in_flight.iter().next().cloned() {
            self.ui.menus.downloads_in_flight.remove(&any);
        }
        self.finish_download_notice(result)
    }

    /// End tracking for `key` and update the notice.
    pub(crate) fn download_key_finished(&mut self, key: &str, result: anyhow::Result<PathBuf>) -> bool {
        self.ui.menus.downloads_in_flight.remove(key);
        self.finish_download_notice(result)
    }

    fn finish_download_notice(&mut self, result: anyhow::Result<PathBuf>) -> bool {
        match result {
            Ok(path) => self.notify_private(format!("Saved {}", path.display()), "Saved to Downloads"),
            Err(e) => {
                log::warn!("download: {e:#}");
                self.notify_private(
                    format!("Download failed: {}. Nothing was saved; try again.", crate::status::whole(&e)),
                    "Download failed. Nothing was saved. Try again.",
                );
            }
        }
        true
    }

    /// Save a shared file to Downloads, through the shares API so the
    /// link's own permissions apply.
    pub fn download_shared_file(&mut self, file: &FileCard) {
        let url = file.url.clone();
        let key = shared_key(&url);
        self.save_to_downloads_key(key, file.name.clone(), move |client, path| async move {
            let (_, _, info) = client.share_link_item(&url).await?;
            client.download_to_file(&info.download_url, &path).await?;
            Ok(path)
        });
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn a_meetings_title_keeps_its_words_and_extension() {
        let dir = std::env::temp_dir().join("teams-rune-download-test");
        assert_eq!(unique_path(&dir, &titled("Sprint 12: review?", "vtt")), dir.join("Sprint 12- review-.vtt"));
    }

    #[test]
    fn remote_names_stay_inside_downloads() {
        let dir = std::env::temp_dir().join("teams-rune-download-test");
        for name in ["../escape", r"C:\escape", r"..\file", "file:stream", "Lpt9.txt", "CON .jpg", "..", "nul. "] {
            assert_eq!(unique_path(&dir, name), dir.join("download"));
        }
    }

    #[test]
    fn a_completed_download_keeps_an_existing_file() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let file = tempfile::NamedTempFile::new_in(dir.path())?.into_temp_path();
        std::fs::write(&file, b"new")?;
        std::fs::write(dir.path().join("report.txt"), b"existing")?;
        #[cfg(windows)]
        if !supports_zone(&file)? {
            let error = finish_download(file, "report.txt").expect_err("never publish an unmarked download");
            assert!(error.to_string().contains("Internet zone marker"));
            assert_eq!(std::fs::read(dir.path().join("report.txt"))?, b"existing");
            assert_eq!(std::fs::read_dir(dir.path())?.count(), 1);
            return Ok(());
        }
        let path = finish_download(file, "report.txt")?;
        assert_eq!(std::fs::read(dir.path().join("report.txt"))?, b"existing");
        assert_eq!(std::fs::read(&path)?, b"new");
        #[cfg(windows)]
        assert!(std::fs::read_to_string(format!("{}:Zone.Identifier", path.display()))?.contains("ZoneId=3"));
        Ok(())
    }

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
