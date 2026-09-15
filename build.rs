use std::time::{SystemTime, UNIX_EPOCH};

#[path = "build/ort_dylibs.rs"]
mod ort_dylibs;

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        build_macos_helper();
    }
    // The camera matting's WebGPU provider loads Dawn as a shared object.
    println!("cargo:rerun-if-env-changed=TEAMS_ORT_LIBS");
    let dawn = if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") { "libwebgpu_dawn.dylib" } else { "libwebgpu_dawn.so" };
    ort_dylibs::stage(&[dawn], &[]);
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

fn build_macos_helper() {
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo OUT_DIR"));
    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        Ok("x86_64") => "x86_64",
        _ => panic!("unsupported macOS architecture"),
    };
    let helper = out.join("teams-macos");
    let status = std::process::Command::new("xcrun")
        .args(["swiftc", "-O", "-target", &format!("{arch}-apple-macos14.0")])
        .args(["macos/main.swift", "macos/Login.swift", "macos/LoginVerification.swift", "macos/ScreenCapture.swift", "macos/ParentLifetime.swift"])
        .arg("-o")
        .arg(&helper)
        .status()
        .expect("macOS builds require Xcode and its Swift compiler");
    assert!(status.success(), "compiling the macOS helper failed");
    println!("cargo:rustc-env=TEAMS_MACOS_HELPER={}", helper.display());
    // Privacy descriptions are also required when launching with cargo run.
    // Keep the bundle identifier out of command-line binaries. GPUI uses its
    // presence to decide whether UNUserNotificationCenter is safe to call.
    let plist = std::path::Path::new("macos/PrivacyInfo.plist")
        .canonicalize()
        .expect("macOS privacy metadata");
    println!("cargo:rustc-link-arg=-Wl,-sectcreate,__TEXT,__info_plist,{}", plist.display());
}
