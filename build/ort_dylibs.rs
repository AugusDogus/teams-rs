//! Shared by the app's, the probes' and the NVIDIA helper's build scripts:
//! the shared objects ONNX Runtime's prebuilt bundle keeps beside its
//! static library (Dawn for WebGPU, the provider libraries for TensorRT for
//! RTX) copied next to the binary being built, which is where the runtime
//! looks for them, and an rpath of the binary's own directory so `dlopen`
//! by name finds them there too.
//!
//! `ort-sys` unpacks its bundles under `~/.cache/ort.pyke.io/dfbin/<target>/`;
//! `TEAMS_ORT_LIBS` names a directory to take them from instead (a
//! packaging step, say).

use std::path::{Path, PathBuf};

/// Copy `names` (all of them, from one bundle holding none of `avoid`)
/// beside the binary. Missing bundles are a warning, not an error: the
/// first build after a fresh `ort-sys` download may run before the bundle
/// is unpacked, and the next build completes the copy.
pub fn stage(names: &[&str], avoid: &[&str]) {
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "macos" && std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("x86_64") {
        return; // No ONNX Runtime on Intel Macs: the app segments with Apple Vision.
    }
    let origin = if target_os == "macos" { "@executable_path" } else { "$ORIGIN" };
    // The binary's own directory and its parent: examples and tests sit one below.
    println!("cargo:rustc-link-arg=-Wl,-rpath,{origin}:{origin}/..");
    let Some(profile_dir) = profile_dir() else {
        println!("cargo:warning=ort dylibs: the profile directory wasn't found from OUT_DIR; copy them beside the binary yourself");
        return;
    };
    let Some(source) = bundle_dir(names, avoid) else {
        println!("cargo:warning=ort dylibs: no unpacked ONNX Runtime bundle holds {names:?}; rebuild once ort-sys has downloaded it, or set TEAMS_ORT_LIBS");
        return;
    };
    for name in names {
        let (from, to) = (source.join(name), profile_dir.join(name));
        let same = match (from.metadata(), to.metadata()) {
            (Ok(a), Ok(b)) => a.len() == b.len(),
            _ => false,
        };
        if !same {
            if let Err(e) = std::fs::copy(&from, &to) {
                println!("cargo:warning=ort dylibs: copying {} to {}: {e}", from.display(), to.display());
            }
        }
    }
}

/// The directory the binary lands in: the parent of the `build` directory
/// this script's output sits under (`target/<profile>/build/<pkg>/<hash>/out`
/// or, in older layouts, `target/<profile>/build/<pkg>-<hash>/out`).
fn profile_dir() -> Option<PathBuf> {
    let out = PathBuf::from(std::env::var_os("OUT_DIR")?);
    out.ancestors().find(|p| p.file_name().is_some_and(|n| n == "build")).and_then(Path::parent).map(Path::to_path_buf)
}

fn bundle_dir(names: &[&str], avoid: &[&str]) -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("TEAMS_ORT_LIBS") {
        return Some(PathBuf::from(dir));
    }
    let home = std::env::var_os("HOME")?;
    let target = std::env::var("TARGET").ok()?;
    let root = PathBuf::from(home).join(".cache/ort.pyke.io/dfbin").join(target);
    let mut candidates: Vec<(std::time::SystemTime, PathBuf)> = std::fs::read_dir(root)
        .ok()?
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|dir| names.iter().all(|n| dir.join(n).is_file()) && !avoid.iter().any(|n| dir.join(n).exists()))
        .map(|dir| (dir.metadata().and_then(|m| m.modified()).unwrap_or(std::time::UNIX_EPOCH), dir))
        .collect();
    candidates.sort();
    candidates.pop().map(|(_, dir)| dir)
}
