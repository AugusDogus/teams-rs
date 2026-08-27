use std::time::{SystemTime, UNIX_EPOCH};

fn main() {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let rev = std::process::Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|| "unknown".into());
    // No rerun-if-changed: cargo's default (any package file changed) keeps the
    // stamp honest on every rebuild. An explicit .git/HEAD dependency was wrong
    // — commits move refs/heads/<branch>, not HEAD, so the stamp went stale.
    println!("cargo:rustc-env=BUILD_STAMP={rev}@{secs}");
}
