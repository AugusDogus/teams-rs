//! The native macOS helper (sign-in and screen capture own Cocoa event
//! loops of their own, apart from GPUI): compiled with Swift, its path
//! given to `macos::helper` as `TEAMS_MACOS_HELPER`.

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    println!("cargo:rerun-if-changed=../../macos");
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").expect("Cargo OUT_DIR"));
    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        Ok("x86_64") => "x86_64",
        _ => panic!("unsupported macOS architecture"),
    };
    let helper = out.join("teams-macos");
    let sources = ["main.swift", "Login.swift", "LoginVerification.swift", "ScreenCapture.swift", "ParentLifetime.swift", "Segmentation.swift"].map(|f| format!("../../macos/{f}"));
    let status = std::process::Command::new("xcrun")
        .args(["swiftc", "-O", "-target", &format!("{arch}-apple-macos14.0")])
        .args(&sources)
        .arg("-o")
        .arg(&helper)
        .status()
        .expect("macOS builds require Xcode and its Swift compiler");
    assert!(status.success(), "compiling the macOS helper failed");
    println!("cargo:rustc-env=TEAMS_MACOS_HELPER={}", helper.display());
}
