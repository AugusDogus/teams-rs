use std::path::Path;
use std::sync::Arc;

use rune_update::apply::{MacosApplyArgs, parse_macos_apply_argv};
use rune_update::engine::UpdateEngine;
use rune_update::hooks::DefaultHooks;
use rune_update::macos::{self, MacPlatform, MacUpdateConfig, bundle, receipt};
use rune_update::platform::Platform;

use super::BUNDLE_ID;

pub(super) fn platform(exe: &Path, engine: Arc<UpdateEngine>) -> Option<Arc<dyn Platform>> {
    // Match the running slice, including an Intel app running under Rosetta.
    let target = match std::env::consts::ARCH {
        "aarch64" => "macos-arm64-zst",
        "x86_64" => "macos-x64-zst",
        _ => return None,
    };
    let options = MacUpdateConfig { preferred_targets: vec![target.to_owned()], ..Default::default() };
    let platform = MacPlatform::with_engine(exe, engine.config().clone(), options, engine, Arc::new(DefaultHooks))?;
    Some(Arc::new(platform))
}

// Rune launches the *new* executable from the verified stage on quit. Its
// supervisor replaces dest and removes ready_dir, so bind both paths to
// this app and its stage receipt before passing it any command-line values.
fn valid_handoff(args: &MacosApplyArgs, updates: &Path, exe: &Path) -> bool {
    if args.wait == 0 || args.updates != updates || args.exe_rel != Path::new("Contents/MacOS/teams") {
        return false;
    }
    let Some(stage) = receipt::read_staged_receipt(updates) else { return false };
    stage.version == args.version
        && args.version == env!("CARGO_PKG_VERSION")
        && stage.sha256 == args.sha256
        && stage.ready_dir(updates).as_ref() == Some(&args.ready_dir)
        && args.staged.parent().is_some_and(|p| p == args.ready_dir.join("unpacked"))
        && receipt::file_id(exe) == Some((stage.exe_dev, stage.exe_ino))
        && receipt::verify_quick_stage(&args.ready_dir, &args.staged, &args.exe_rel, stage.meta(), BUNDLE_ID, &args.version).is_ok()
        && args.dest.canonicalize().is_ok_and(|path| path == args.dest)
        && args.dest.extension().is_some_and(|ext| ext == "app")
        && !args.dest.starts_with(&args.ready_dir)
        && bundle::read_plist_identity(&args.dest).is_ok_and(|(id, _)| id == BUNDLE_ID)
}

pub(super) fn early() {
    let args = std::env::args_os().skip(1).collect::<Vec<_>>();
    let (Some(mut args), Some(updates), Ok(exe)) = (parse_macos_apply_argv(&args), super::updates_dir(), std::env::current_exe()) else {
        std::process::exit(2);
    };
    if !valid_handoff(&args, &updates, &exe) {
        std::process::exit(2);
    }
    args.rest.clear();
    std::process::exit(macos::run_supervisor(&args, &Default::default(), super::data_dir()));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn only_the_staged_executable_may_replace_a_teams_bundle() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let updates = root.join("updates");
        let sha256 = "a".repeat(64);
        let name = format!("ready-{sha256}-1-1");
        let ready_dir = updates.join(&name);
        receipt::ensure_private_dir(&ready_dir).unwrap();
        let staged = ready_dir.join("unpacked/Teams.app");
        let dest = root.join("Teams.app");
        let version = env!("CARGO_PKG_VERSION");
        let exe_rel = Path::new("Contents/MacOS/teams");
        for (app, ver) in [(&dest, "0.0.1"), (&staged, version)] {
            fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
            fs::write(app.join(exe_rel), b"test").unwrap();
            fs::write(
                app.join("Contents/Info.plist"),
                format!(
                    "<plist><dict><key>CFBundleIdentifier</key><string>{BUNDLE_ID}</string>\
                 <key>CFBundleShortVersionString</key><string>{ver}</string></dict></plist>"
                ),
            )
            .unwrap();
        }
        let exe = staged.join(exe_rel);
        let meta = receipt::staged_meta(&staged, &exe).unwrap();
        receipt::write_staged_receipt(&updates, &updates, &name, meta, version, &sha256).unwrap();
        let mut args = MacosApplyArgs {
            wait: 1,
            updates: updates.clone(),
            ready_dir,
            staged,
            dest,
            version: version.into(),
            exe_rel: exe_rel.into(),
            sha256,
            ..Default::default()
        };
        assert!(valid_handoff(&args, &updates, &exe));
        args.relaunch = true;
        assert!(valid_handoff(&args, &updates, &exe));
        assert!(!valid_handoff(&args, &updates, &args.dest.join(exe_rel)));
        assert!(!valid_handoff(&MacosApplyArgs { dest: root.clone(), ..args.clone() }, &updates, &exe));
        args.ready_dir = root;
        assert!(!valid_handoff(&args, &updates, &exe));
    }
}
