//! ONNX Runtime opens its TensorRT for RTX provider from the directory the
//! executable is in (it is a separate shared object in the prebuilt bundle
//! `ort-sys` downloads), so the two provider libraries are copied beside
//! the helper binary at build time.

fn main() {
    println!("cargo:rerun-if-env-changed=TEAMS_ORT_LIBS");
    // A rerun-if directive replaces cargo's default rerun rule: name the sources back in.
    for path in ["build.rs", "../../build/ort_dylibs.rs", "src", "Cargo.toml"] {
        println!("cargo:rerun-if-changed={path}");
    }
    ort_dylibs::stage(&["libonnxruntime_providers_nv_tensorrt_rtx.so", "libonnxruntime_providers_shared.so"], &["libonnxruntime_providers_cuda.so"]);
}

#[path = "../../build/ort_dylibs.rs"]
mod ort_dylibs;
