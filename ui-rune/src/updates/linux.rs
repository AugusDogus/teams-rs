use std::path::Path;
use std::sync::Arc;

use rune_update::apply::parse_linux_apply_argv;
use rune_update::engine::UpdateEngine;
use rune_update::hooks::DefaultHooks;
use rune_update::linux::{self, InstallKind, Linux, LinuxUpdateConfig, receipt};
use rune_update::platform::Platform;

pub(super) fn platform(exe: &Path, engine: Arc<UpdateEngine>) -> Option<Arc<dyn Platform>> {
    if !owned(exe.parent()?.parent()?) {
        return None;
    }
    let cfg = LinuxUpdateConfig::from_updater(engine.config());
    let backend = Linux::with_engine(exe, cfg, engine, Arc::new(DefaultHooks))?;
    matches!(backend.install_kind(), InstallKind::UnpackedInPlace { .. }).then(|| Arc::new(backend) as Arc<dyn Platform>)
}

// A swap replaces the whole tree. Refuse unexpected files, including
// anything added while a release was downloading.
fn owned(root: &Path) -> bool {
    fn contains_only(dir: &Path, names: &[&str]) -> bool {
        dir.read_dir().is_ok_and(|entries| {
            entries.into_iter().all(|entry| {
                entry.is_ok_and(|e| {
                    e.file_name().to_str().is_some_and(|name| {
                        names.contains(&name) && e.file_type().is_ok_and(|ty| if name == "bin" { ty.is_dir() } else { ty.is_file() })
                    })
                })
            })
        })
    }
    root.ends_with(super::APP)
        && contains_only(root, &["bin", "LICENSE", "install.json"])
        && contains_only(&root.join("bin"), &[super::APP, "libwebgpu_dawn.so"])
}

// Only the installed executable may apply its own recorded stage. Rune
// additionally validates ownership, inode identities and the atomic swap.
pub(super) fn early() {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    let (Some(args), Some(updates), Ok(exe)) = (parse_linux_apply_argv(&args), super::updates_dir(), std::env::current_exe()) else {
        std::process::exit(2);
    };
    let cfg = LinuxUpdateConfig::from_updater(&super::config(updates.clone()));
    if args.relaunch
        || !args.unpacked
        || args.wait == 0
        || args.bin_name != super::APP
        || args.updates != updates
        || !owned(&args.dest)
        || exe != args.dest.join("bin").join(super::APP)
        || !receipt::read_staged_receipt(&updates).is_some_and(|stage| {
            stage.kind == receipt::StagedKind::Unpacked
                && stage.version == args.version
                && stage.sha256 == args.sha256
                && stage.ready_dir(&updates).as_ref() == Some(&args.ready_dir)
                && stage.payload == args.staged_name
        })
    {
        std::process::exit(2);
    }
    linux::run_if_asked_with_config(super::data_dir, &cfg);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn unexpected_files_prevent_whole_directory_replacement() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("teams-rune");
        fs::create_dir_all(root.join("bin")).unwrap();
        for file in ["bin/teams-rune", "bin/libwebgpu_dawn.so", "LICENSE", "install.json"] {
            fs::write(root.join(file), []).unwrap();
        }
        assert!(owned(&root));
        for extra in ["notes.txt", "bin/other"] {
            fs::write(root.join(extra), []).unwrap();
            assert!(!owned(&root));
            fs::remove_file(root.join(extra)).unwrap();
        }
    }
}
