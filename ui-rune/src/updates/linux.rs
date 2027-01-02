use std::path::Path;
use std::sync::Arc;

use rune_update::apply::{build_linux_apply_argv, parse_linux_apply_argv};
use rune_update::config::UpdaterConfig;
use rune_update::engine::UpdateEngine;
use rune_update::hooks::DefaultHooks;
use rune_update::linux::{self, InstallKind, Linux, LinuxUpdateConfig, appimage, receipt};
use rune_update::linux::receipt::StagedKind;
use rune_update::platform::Platform;

// Production and Nightly share one Linux install tree; accept receipts written
// by earlier Nightly tarballs alongside standard beta receipts.
fn linux_config(updater: &UpdaterConfig) -> LinuxUpdateConfig {
    LinuxUpdateConfig::from_updater(updater)
        .with_legacy_channel_alias("nightly", "beta")
        .with_legacy_channel_alias("dev", "beta")
}

pub(super) fn platform(exe: &Path, engine: Arc<UpdateEngine>) -> Option<Arc<dyn Platform>> {
    let cfg = linux_config(engine.config());
    let backend = Linux::with_engine(exe, cfg, engine, Arc::new(DefaultHooks))?;
    match backend.install_kind() {
        InstallKind::AppImageInPlace { path, .. } if running_image(exe, path) => Some(Arc::new(backend)),
        InstallKind::UnpackedInPlace { root, .. } if owned(root) => Some(Arc::new(backend)),
        _ => None,
    }
}

// An unrelated AppImage (for example a terminal) can pass its environment
// to a loose Teams executable. Only replace the image we launched from.
fn running_image(exe: &Path, dest: &Path) -> bool {
    let dir = std::env::var_os("APPDIR");
    let image = std::env::var_os("APPIMAGE");
    from_image(exe, dest, dir.as_deref().map(Path::new), image.as_deref().map(Path::new))
        && appimage::validate_appimage_header(dest).is_ok()
}

fn from_image(exe: &Path, dest: &Path, dir: Option<&Path>, image: Option<&Path>) -> bool {
    image == Some(dest) && dest.is_absolute()
        && dir.is_some_and(|root| root.is_absolute() && exe == root.join("usr/bin").join(super::APP))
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
    let (Some(mut args), Some(updates), Ok(exe)) = (parse_linux_apply_argv(&args), super::updates_dir(), std::env::current_exe()) else {
        std::process::exit(2);
    };
    let cfg = linux_config(&super::config(
        updates.clone(),
        crate::prefs::UpdateChannel::from_version(super::VERSION),
    ));
    let kind = if args.unpacked {
        if args.bin_name != super::APP || exe != args.dest.join("bin").join(super::APP) || !owned(&args.dest) {
            std::process::exit(2);
        }
        StagedKind::Unpacked
    } else {
        if !args.bin_name.is_empty() || !running_image(&exe, &args.dest) {
            std::process::exit(2);
        }
        StagedKind::AppImage
    };
    if args.wait == 0 || args.updates != updates
        || !receipt::read_staged_receipt(&updates).is_some_and(|stage| {
            stage.kind == kind
                && stage.version == args.version
                && stage.sha256 == args.sha256
                && stage.ready_dir(&updates).as_ref() == Some(&args.ready_dir)
                && stage.payload == args.staged_name
        })
    {
        std::process::exit(2);
    }
    // Never replay launch arguments (e.g. a meeting link) after updating.
    args.rest.clear();
    std::process::exit(linux::supervisor::run_with_argv(&build_linux_apply_argv(&args), super::data_dir(), Some(&cfg)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn appimage_updates_only_target_the_launching_image() {
        let root = Path::new("/tmp/mounted image");
        let image = Path::new("/home/user/My Teams.AppImage");
        let exe = root.join("usr/bin/teams");
        assert!(from_image(&exe, image, Some(root), Some(image)));
        assert!(!from_image(&exe, image, None, Some(image)));
        assert!(!from_image(&exe, image, Some(root), None));
        assert!(!from_image(&exe, Path::new("/home/user/other"), Some(root), Some(image)));
        assert!(!from_image(Path::new("/opt/teams/bin/teams"), image, Some(root), Some(image)));
    }

    #[test]
    fn unexpected_files_prevent_whole_directory_replacement() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("teams");
        fs::create_dir_all(root.join("bin")).unwrap();
        for file in ["bin/teams", "bin/libwebgpu_dawn.so", "LICENSE", "install.json"] {
            fs::write(root.join(file), []).unwrap();
        }
        assert!(owned(&root));
        for extra in ["notes.txt", "bin/other"] {
            fs::write(root.join(extra), []).unwrap();
            assert!(!owned(&root));
            fs::remove_file(root.join(extra)).unwrap();
        }
    }

    #[test]
    fn unpacked_install_stays_updatable_across_production_and_nightly_channels() {
        use crate::prefs::UpdateChannel;
        use rune_update::store::FileUpdateStore;
        use rune_update::transport::UreqTransport;

        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("teams");
        let updates = tmp.path().join("updates");
        fs::create_dir_all(root.join("bin")).unwrap();
        fs::create_dir_all(&updates).unwrap();
        let exe = root.join("bin/teams");
        fs::write(&exe, b"bin").unwrap();
        fs::write(root.join("bin/libwebgpu_dawn.so"), b"lib").unwrap();
        fs::write(root.join("LICENSE"), b"lic").unwrap();

        for receipt_channel in ["beta", "nightly"] {
            fs::write(
                root.join("install.json"),
                format!(r#"{{"schema":1,"channel":"{receipt_channel}","installed_at":0,"xdg_registered":false}}"#),
            )
            .unwrap();
            for selected in UpdateChannel::ALL {
                let cfg = super::super::config(updates.clone(), selected);
                let lcfg = linux_config(&cfg);
                assert_eq!(lcfg.effective_build_channel(), "beta");
                assert!(lcfg.receipt_matches_channel(receipt_channel));
                assert!(!lcfg.receipt_matches_channel("stable"));
                let store = Arc::new(FileUpdateStore::new(updates.join("state.json")));
                let engine = Arc::new(UpdateEngine::new(
                    cfg,
                    super::super::feed_for(selected),
                    Arc::new(UreqTransport::new()),
                    store,
                ));
                assert!(
                    platform(&exe, engine).is_some(),
                    "expected updatable platform for receipt={receipt_channel}, selected={selected:?}"
                );
            }
        }
    }
}
