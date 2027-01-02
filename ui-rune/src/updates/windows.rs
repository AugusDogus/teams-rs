use std::collections::BTreeMap;
use std::os::windows::fs::MetadataExt;
use std::path::Path;
use std::sync::Arc;
use std::{fs, io};

use rune_update::apply::{WindowsApplyArgs, parse_windows_apply_argv};
use rune_update::config::DEFAULT_HELPER_PREFIX;
use rune_update::engine::UpdateEngine;
use rune_update::machine::Target;
use rune_update::platform::{LastApplyFailure, Platform, Report};
use rune_update::store::FileUpdateStore;
use rune_update::windows::{WindowsOptions, WindowsPlatform, bundle, receipt, supervisor};
use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

const EXE: &str = "teams.exe";
const INVENTORY: &str = "teams-beta.json";

// Rune swaps a whole directory. An unsigned portable exe alone is not proof
// of ownership. Leave renamed folders, junctions and user files untouched.
fn inventory(dir: &Path) -> io::Result<BTreeMap<String, String>> {
    let invalid = || io::Error::other("Expected an intact Teams beta folder with no extra files");
    let meta = dir.symlink_metadata()?;
    if !meta.is_dir() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(invalid());
    }
    let mut names = Vec::new();
    for entry in dir.read_dir()? {
        let entry = entry?;
        let meta = entry.metadata()?;
        if !meta.is_file() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(invalid());
        }
        let name = entry.file_name().into_string().map_err(|_| invalid())?;
        if name != INVENTORY {
            if name != EXE && name != "LICENSE" && !name.ends_with(".dll") {
                return Err(invalid());
            }
            names.push(name);
        }
    }
    let files: BTreeMap<String, String> = serde_json::from_slice(&fs::read(dir.join(INVENTORY))?)?;
    if !files.contains_key(EXE) || !files.contains_key("LICENSE") || names.len() != files.len() || names.iter().any(|n| !files.contains_key(n)) {
        return Err(invalid());
    }
    Ok(files)
}

fn owned(root: &Path) -> bool {
    root.is_absolute() && root.ends_with("Teams") && inventory(root).is_ok()
}

pub(super) fn platform(exe: &Path, engine: Arc<UpdateEngine>) -> Option<Arc<dyn Platform>> {
    if !cfg!(target_arch = "x86_64") || !exe.ends_with(EXE) || !owned(exe.parent()?) {
        return None;
    }
    let options = WindowsOptions { preferred_targets: vec!["windows-x64-zst".into()], ..Default::default() };
    let platform = WindowsPlatform::build(
        exe, engine.config().clone(), engine.feed().clone(), engine.transport().clone(), Some(engine.store().clone()), None, options,
    )?;
    Some(Arc::new(Portable(platform)))
}

// Rune copies the staged executable into updates/ before spawning the
// supervisor. The PE loader also needs the new WebView2 and MinGW imports
// there, before main can run. Only use files from the verified payload.
fn prepare_helper(stage: &Path, updates: &Path) -> io::Result<()> {
    fs::create_dir_all(updates)?;
    for (name, sha) in inventory(stage)? {
        let path = stage.join(&name);
        if bundle::hash_file(&path)?.1 != sha {
            return Err(io::Error::other(format!("Staged file changed: {name}")));
        }
        if name.ends_with(".dll") {
            let mut tmp = tempfile::NamedTempFile::new_in(updates)?;
            io::copy(&mut fs::File::open(path)?, &mut tmp)?;
            tmp.persist(updates.join(name))?;
        }
    }
    Ok(())
}

struct Portable(Arc<WindowsPlatform>);

impl Platform for Portable {
    fn version(&self) -> &str { self.0.version() }
    fn check(&self) -> Result<Option<Target>, String> { self.0.check() }
    fn stage(&self, report: Report<'_>) -> Result<(), String> {
        self.0.stage(report)?;
        let stage = self.0.staged_dir().ok_or("Missing staged Windows update")?;
        prepare_helper(&stage, self.0.updates_dir()).map_err(|e| format!("Could not prepare the Windows update helper: {e}"))
    }
    fn install(&self) -> Result<(), String> {
        if !owned(self.0.root()) {
            return Err("The Teams folder changed. Check its contents before updating.".into());
        }
        self.0.install()
    }
    fn supports_install_on_quit(&self) -> bool { self.0.supports_install_on_quit() }
    fn installs_on_quit(&self) -> bool { self.0.installs_on_quit() }
    fn install_on_quit(&self) {
        if owned(self.0.root()) {
            self.0.install_on_quit();
        }
    }
    fn peek_last_apply_failure(&self) -> Option<LastApplyFailure> { self.0.peek_last_apply_failure() }
    fn clear_last_apply_failure(&self) { self.0.clear_last_apply_failure() }
    fn pending_version_digest(&self) -> Option<(String, Option<String>)> { self.0.pending_version_digest() }
    fn staged_digest(&self) -> Option<String> { self.0.staged_digest() }
    fn is_install_intact(&self) -> bool { self.0.is_install_intact() }
    fn stage_allows_external_fallback(&self) -> bool { false }
    fn cancel_in_flight(&self) { self.0.cancel_in_flight(); }
    fn resolve_feed_channel(
        &self,
        channel: &str,
        switch: rune_update::feed::ChannelSwitch,
        feed: Option<&Arc<dyn rune_update::feed::Feed>>,
    ) -> Option<Result<Arc<dyn rune_update::feed::Feed>, String>> {
        self.0.resolve_feed_channel(channel, switch, feed)
    }
    fn set_feed_channel(
        &self,
        channel: &str,
        switch: rune_update::feed::ChannelSwitch,
        feed: Option<Arc<dyn rune_update::feed::Feed>>,
    ) -> Result<(), String> {
        self.0.set_feed_channel(channel, switch, feed)
    }
}

fn valid_handoff(args: &WindowsApplyArgs, updates: &Path, exe: &Path) -> bool {
    let helper = updates.join(format!("{DEFAULT_HELPER_PREFIX}{}.exe", args.wait));
    if args.wait == 0 || args.updates != updates || args.exe != EXE || args.version != env!("CARGO_PKG_VERSION")
        || !exe.canonicalize().is_ok_and(|path| helper.canonicalize().is_ok_and(|expected| path == expected))
        || !owned(&args.root)
    {
        return false;
    }
    let store = FileUpdateStore::new(updates.join("state.json"));
    let Some(stage) = receipt::staged(&store) else { return false };
    stage.version == args.version
        && stage.sha256 == args.sha256
        && stage.staged_path(&args.root) == args.staged
        && inventory(&args.staged).is_ok()
        && bundle::hash_file(exe).is_ok_and(|(_, hash)| hash == stage.bundle.exe_sha256)
        && bundle::matches_id(&args.staged, EXE, None, &stage.bundle)
}

pub(super) fn early() {
    let argv = std::env::args_os().skip(1).collect::<Vec<_>>();
    let (Some(mut args), Some(updates), Ok(exe)) = (parse_windows_apply_argv(&argv), super::updates_dir(), std::env::current_exe()) else {
        std::process::exit(2);
    };
    if !valid_handoff(&args, &updates, &exe) {
        std::process::exit(2);
    }
    args.rest.clear();
    std::process::exit(supervisor::run_apply_args(&args, &Default::default()));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn package(dir: &Path, exe: &[u8]) {
        fs::create_dir(dir).unwrap();
        let mut files = BTreeMap::new();
        for (name, bytes) in [(EXE, exe), ("runtime.dll", b"runtime".as_slice()), ("LICENSE", b"license".as_slice())] {
            let path = dir.join(name);
            fs::write(&path, bytes).unwrap();
            files.insert(name, bundle::hash_file(&path).unwrap().1);
        }
        fs::write(dir.join(INVENTORY), serde_json::to_vec(&files).unwrap()).unwrap();
    }

    #[test]
    fn helper_requires_the_staged_release_and_an_intact_portable_folder() {
        let temp = tempfile::tempdir().unwrap();
        let updates = temp.path().join("updates");
        let root = temp.path().join("Teams");
        let sha256 = "a".repeat(64);
        let staged = temp.path().join(format!(".Teams.ready-{sha256}-1-1"));
        package(&root, b"previous");
        package(&staged, b"new");
        assert!(owned(&root));
        assert!(!owned(&staged));
        prepare_helper(&staged, &updates).unwrap();
        assert_eq!(fs::read(updates.join("runtime.dll")).unwrap(), b"runtime");
        let helper = updates.join(format!("{DEFAULT_HELPER_PREFIX}1.exe"));
        fs::copy(staged.join(EXE), &helper).unwrap();
        let version = env!("CARGO_PKG_VERSION");
        let store = FileUpdateStore::new(updates.join("state.json"));
        receipt::stage(&root, &staged, EXE, None, version, &sha256, &store).unwrap();
        let mut args = WindowsApplyArgs {
            root, staged, updates: updates.clone(), sha256, version: version.into(), exe: EXE.into(), wait: 1, ..Default::default()
        };
        assert!(valid_handoff(&args, &updates, &helper));
        args.relaunch = true;
        assert!(valid_handoff(&args, &updates, &helper));
        assert!(!valid_handoff(&args, &updates, &args.root.join(EXE)));
        fs::write(args.root.join("user.txt"), b"keep me").unwrap();
        assert!(!valid_handoff(&args, &updates, &helper));
        fs::write(args.staged.join("runtime.dll"), b"changed").unwrap();
        assert!(prepare_helper(&args.staged, &updates).is_err());
    }
}
