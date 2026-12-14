//! Exercise disk writes in a fresh test process with private storage. The rest
//! of the suite keeps TEAMS_NO_PERSIST, including tests running concurrently.

pub(crate) fn storage_test(run: fn()) {
    const PROFILE: &str = "TEAMS_TEST_STORAGE_PROFILE";
    if let Some(profile) = std::env::var_os(PROFILE) {
        let root = std::path::PathBuf::from(profile);
        teams_core::store::set_dirs(root.join("cache"), root.join("data")).expect("private test storage");
        run();
        return;
    }
    let profile = tempfile::tempdir().expect("temporary storage profile");
    let result = std::process::Command::new(std::env::current_exe().expect("test executable"))
        .args(["--exact", std::thread::current().name().expect("test name")])
        .env(PROFILE, profile.path())
        .env("TEAMS_OFFLINE", "1")
        .env("TEAMS_OBSERVER", "1")
        .env_remove("TEAMS_NO_PERSIST")
        .output().expect("run storage test");
    let stdout = String::from_utf8_lossy(&result.stdout);
    assert!(result.status.success() && stdout.contains("1 passed"), "{stdout}{}", String::from_utf8_lossy(&result.stderr));
}
