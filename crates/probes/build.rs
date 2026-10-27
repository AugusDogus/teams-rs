//! The probes link the call crate, and with it the camera matting's ONNX
//! Runtime: its Dawn library staged beside them, as the app's build script
//! stages it beside the app.

#[path = "../../build/ort_dylibs.rs"]
mod ort_dylibs;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=../../build/ort_dylibs.rs");
    println!("cargo:rerun-if-env-changed=TEAMS_ORT_LIBS");
    let dawn = if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") { "libwebgpu_dawn.dylib" } else { "libwebgpu_dawn.so" };
    ort_dylibs::stage(&[dawn], &[]);
}
