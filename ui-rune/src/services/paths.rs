//! A desktop profile has one disposable cache, user configuration and durable
//! composer data. Resolve it once before fonts, the window and its writer start.
use std::path::PathBuf;

use super::Cache;

const PREFS: &str = crate::prefs::FILE;
const STASH: &str = "stash.json";
const DATA: &[&str] = &[
    teams_model::drafts::FILE, "draft_replies.json", "suggested-in-box.json",
    "suggested-placed.json", STASH, "stash",
];

#[derive(Debug)]
pub struct Paths {
    cache: PathBuf,
    config: PathBuf,
    data: PathBuf,
    legacy_reads: bool,
}

impl Cache {
    /// A single directory supplied explicitly by a test or fixture.
    pub fn disk(dir: PathBuf) -> Self {
        Self::Disk(Paths { cache: dir.clone(), config: dir.clone(), data: dir, legacy_reads: false }.into())
    }
}

impl Paths {
    pub(crate) fn join(&self, name: &str) -> PathBuf {
        let root = if name == PREFS { &self.config } else if DATA.contains(&name) { &self.data } else { &self.cache };
        root.join(name)
    }

    pub(crate) fn read_path(&self, name: &str) -> PathBuf {
        let path = self.join(name);
        if self.legacy_reads && (name == PREFS || DATA.contains(&name)) && matches!(path.try_exists(), Ok(false)) {
            return self.cache.join(name);
        }
        path
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod desktop {
    use super::*;
    use rune::dirs::AppDirs;
    use std::{fs, io};
    use std::path::Path;
    use teams_core::store;

    // A completed import must never resurrect an old draft after a send or reset.
    const IMPORTED: &str = ".cache-import-v1";

    impl Cache {
        pub(crate) fn desktop(mode: &crate::Mode) -> Result<Self, String> {
            if rune::tooling::Args::parse().scene.is_some() {
                return Ok(Self::Fixtures(Default::default()));
            }
            let dirs = match mode {
                crate::Mode::Live { canary: Some(_), .. } => AppDirs::rooted(store::data_root(), "teams-client"),
                _ => AppDirs::new("teams-client")
                    .ok_or("Cannot locate your profile. Check your home directory and restart Teams.")?,
            };
            let cache = if dirs.is_rooted() { dirs.cache().to_owned() } else { store::cache_root() };
            let live = matches!(mode, crate::Mode::Live { .. }) && store::persists();
            Paths::open(cache, &dirs, live).map(|paths| Self::Disk(paths.into()))
                .map_err(|e| format!("Could not prepare Teams settings and drafts ({e}). The original files are intact. Check disk space and permissions, then restart Teams."))
        }
    }

    impl Paths {
        pub(crate) fn open(cache: PathBuf, dirs: &AppDirs, live: bool) -> io::Result<Self> {
            let mut paths = Self { cache, config: dirs.config().to_owned(), data: dirs.data().to_owned(), legacy_reads: false };
            let marker = paths.data.join(IMPORTED);
            if !live {
                paths.legacy_reads = !marker.try_exists()?;
                return Ok(paths);
            }
            fs::create_dir_all(&paths.config)?;
            fs::create_dir_all(&paths.data)?;
            if !marker.try_exists()? {
                // Publish the attachment tree before its index. If interrupted, the
                // next launch fills only missing files and finishes the import.
                if !paths.join(STASH).try_exists()? {
                    import(&paths.cache.join("stash"), &paths.join("stash"))?;
                }
                for name in DATA.iter().copied().filter(|name| *name != "stash").chain([PREFS]) {
                    import(&paths.cache.join(name), &paths.join(name))?;
                }
                store::write_atomic(&marker, b"1\n")?;
            }
            Ok(paths)
        }
    }

    // The source may be on another filesystem. Copy privately, never follow
    // symlinks or replace an existing file, and keep the originals for rollback.
    fn import(from: &Path, to: &Path) -> io::Result<()> {
        let source = match from.symlink_metadata() {
            Ok(meta) => meta,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(e),
        };
        if source.is_dir() {
            if to.try_exists()? && !to.symlink_metadata()?.is_dir() {
                return Err(io::Error::other(format!("expected a directory at {}", to.display())));
            }
            fs::create_dir_all(to)?;
            for child in fs::read_dir(from)? {
                let child = child?;
                import(&child.path(), &to.join(child.file_name()))?;
            }
        } else if !source.is_file() {
            return Err(io::Error::other(format!("unexpected file type at {}", from.display())));
        } else if !to.try_exists()? {
            let mut temp = tempfile::NamedTempFile::new_in(to.parent().ok_or_else(|| io::Error::other("missing profile folder"))?)?;
            io::copy(&mut fs::File::open(from)?, &mut temp)?;
            temp.as_file().sync_all()?;
            temp.persist_noclobber(to).map_err(|e| e.error)?;
        }
        Ok(())
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "paths_tests.rs"]
mod tests;
