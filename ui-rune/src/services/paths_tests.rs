use super::*;
use rune::dirs::AppDirs;
use std::{fs, io};

#[test]
fn migration_preserves_recording_unknown_preferences_and_composer_state_after_cache_cleanup() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let dirs = AppDirs::rooted(root.path(), "teams-client");
    let legacy = dirs.cache().to_owned();
    fs::create_dir_all(legacy.join("stash/ab/0"))?;
    fs::write(legacy.join("stash/ab/0/file"), b"attachment")?;
    fs::write(legacy.join(PREFS), br#"{"record_calls":true,"future":42}"#)?;
    for &name in DATA.iter().filter(|&&name| name != "stash") {
        fs::write(legacy.join(name), name)?;
    }
    fs::write(legacy.join("sidebar.json"), "cached")?;
    let observer = Paths::open(legacy.clone(), &dirs, false)?;
    assert_eq!(observer.read_path(PREFS), legacy.join(PREFS));
    assert!(!dirs.config().exists() && !dirs.data().exists());
    let live = Paths::open(legacy.clone(), &dirs, true)?;
    assert_eq!(live.join("sidebar.json"), legacy.join("sidebar.json"));
    assert_eq!(live.join(PREFS), dirs.config().join(PREFS));
    assert_eq!(fs::read(live.join(PREFS))?, fs::read(legacy.join(PREFS))?);
    fs::remove_dir_all(&legacy)?;
    let again = Paths::open(legacy, &dirs, true)?;
    for &name in DATA.iter().filter(|&&name| name != "stash") {
        assert_eq!(fs::read_to_string(again.read_path(name))?, name);
    }
    assert_eq!(fs::read(again.join("stash").join("ab/0/file"))?, b"attachment");
    let (prefs, file) = crate::Prefs::read(&Cache::Disk(again.into()));
    assert_eq!(file, crate::PrefsFile::Read);
    assert!(prefs.record_calls);
    assert_eq!(prefs.extra["future"], 42);
    Ok(())
}

#[test]
fn existing_profile_wins_and_deleted_drafts_never_return() -> io::Result<()> {
    let root = tempfile::tempdir()?;
    let dirs = AppDirs::rooted(root.path(), "teams-client");
    let legacy = dirs.cache().to_owned();
    fs::create_dir_all(&legacy)?;
    fs::create_dir_all(dirs.config())?;
    fs::write(legacy.join(PREFS), br#"{"record_calls":true}"#)?;
    fs::write(dirs.config().join(PREFS), br#"{"record_calls":false}"#)?;
    fs::write(legacy.join("drafts.json"), "{}")?;
    let paths = Paths::open(legacy.clone(), &dirs, true)?;
    assert_eq!(fs::read(paths.join(PREFS))?, br#"{"record_calls":false}"#);
    fs::remove_file(paths.join("drafts.json"))?;
    for live in [false, true] {
        let paths = Paths::open(legacy.clone(), &dirs, live)?;
        assert!(!paths.read_path("drafts.json").exists());
    }
    Ok(())
}
