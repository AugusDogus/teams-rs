//! What has to be fetched before the camera can matte: the model's weights,
//! and on NVIDIA cards the TensorRT for RTX runtime. Neither ships with the
//! app (their licences aren't ours: the weights are for non-commercial use,
//! the runtime under NVIDIA's terms), so each is a pack the user accepts and
//! downloads once, verified by hash, into the app's data directory.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use sha2::{Digest, Sha256};

/// One thing to fetch.
#[derive(Clone, Copy, Debug)]
pub enum Source {
    /// A file kept as it comes, under `name`.
    File { name: &'static str, url: &'static str, sha256: &'static str, bytes: u64 },
    /// A Python wheel (a zip) of which only `members` are kept: each an
    /// entry path inside and the name it is kept under.
    Wheel { url: &'static str, sha256: &'static str, bytes: u64, members: &'static [(&'static str, &'static str)] },
}

impl Source {
    fn bytes(&self) -> u64 {
        match self {
            Source::File { bytes, .. } | Source::Wheel { bytes, .. } => *bytes,
        }
    }

    fn kept(&self) -> Vec<&'static str> {
        match self {
            Source::File { name, .. } => vec![name],
            Source::Wheel { members, .. } => members.iter().map(|(_, name)| *name).collect(),
        }
    }
}

/// A set of files under one licence, kept in one directory.
#[derive(Clone, Copy, Debug)]
pub struct Pack {
    /// The directory's name under the packs' root.
    pub id: &'static str,
    pub title: &'static str,
    pub licence: &'static str,
    pub licence_url: &'static str,
    pub sources: &'static [Source],
}

/// SAM2Matting SAM2.1-Tiny at 512, exported by `scripts/matting`.
pub const MODEL_FP16: Pack = Pack {
    id: "sam2matting-tiny-512-fp16",
    title: "SAM2Matting weights, half precision",
    licence: "CC BY-NC-SA 4.0, for non-commercial use",
    licence_url: "https://github.com/FudanCVL/SAM2Matting#%EF%B8%8F-license",
    sources: &[
        Source::File { name: "encoder.onnx", url: concat_url!("sam2matting-tiny-512-fp16-encoder.onnx"), sha256: "21a7d103191f9d8a566ba0941db27857db15edda2f96a90eb345372f2f0d171e", bytes: 58_157_762 },
        Source::File { name: "init.onnx", url: concat_url!("sam2matting-tiny-512-fp16-init.onnx"), sha256: "e4c983dcbd2e29d13430dd613a9364de9d523617e3b6591c57100271929d8e5e", bytes: 21_733_074 },
        Source::File { name: "decode.onnx", url: concat_url!("sam2matting-tiny-512-fp16-decode.onnx"), sha256: "7b755450e655d78308611657ac09476f582c3eb1d2c1e065e14f3528be1ff916", bytes: 21_826_019 },
        Source::File { name: "commit.onnx", url: concat_url!("sam2matting-tiny-512-fp16-commit.onnx"), sha256: "1a53029da9fd7db1b337351252b0780830ebad671ee3f4993b16764b80ca02e1", bytes: 13_144_082 },
    ],
};

pub const MODEL_FP32: Pack = Pack {
    id: "sam2matting-tiny-512-fp32",
    title: "SAM2Matting weights, full precision",
    licence: "CC BY-NC-SA 4.0, for non-commercial use",
    licence_url: "https://github.com/FudanCVL/SAM2Matting#%EF%B8%8F-license",
    sources: &[
        Source::File { name: "encoder.onnx", url: concat_url!("sam2matting-tiny-512-fp32-encoder.onnx"), sha256: "76cc64b38fe24566e19a68264d70b7651da202c8196459d0b0be020715437340", bytes: 115_613_728 },
        Source::File { name: "init.onnx", url: concat_url!("sam2matting-tiny-512-fp32-init.onnx"), sha256: "3558fb2f7f1871b6e74d094f1e2073a9cecaa848ed914575c5302e8313cd7715", bytes: 43_111_386 },
        Source::File { name: "decode.onnx", url: concat_url!("sam2matting-tiny-512-fp32-decode.onnx"), sha256: "9b152bf417a2ac809f5c018476aba03f5d93813d34ddab80a650a344cf7785e5", bytes: 43_176_612 },
        Source::File { name: "commit.onnx", url: concat_url!("sam2matting-tiny-512-fp32-commit.onnx"), sha256: "5acd09dcac94ad3226cdd71aaf175d70a4b9719bd9c05f8f2633de6336fac8cb", bytes: 26_181_831 },
    ],
};

/// The official Teams web client's own camera segmentation: its WebAssembly
/// module (Microsoft's SlimCV) and the script it is loaded with, from the
/// CDN the web client itself takes them from. The names are of one build
/// of the client; the script is only read, for the module's import names
/// (see the `teams-slimcv` crate).
pub const OFFICIAL_SEGMENTATION: Pack = Pack {
    id: "teams-web-segmentation-e65a9e76",
    title: "Microsoft Teams' own camera segmentation",
    licence: "Microsoft's, as the Teams web client ships it; fetched from Microsoft, not redistributed",
    licence_url: "https://www.microsoft.com/servicesagreement",
    sources: &[
        Source::File {
            name: "module.wasm",
            url: "https://teams.public.onecdn.static.microsoft/teams-modular-packages/hashed-assets/WasmCV-e65a9e764145d552.wasm",
            sha256: "ce8e385d76f7e7610b9704d843166ad658afc0672004f9bd1f91a0bd3787c595",
            bytes: 3_924_185,
        },
        Source::File {
            name: "loader.js",
            url: "https://teams.public.onecdn.static.microsoft/teams-modular-packages/hashed-assets/precompiled-wasmcv-web-worker-inner-3c1ce8a5c1364e66.js",
            sha256: "0f59bfeb07310f4734d970231dfe23a4f3f5e691147e85844f6ba3d0db153ed7",
            bytes: 62_192,
        },
    ],
};

/// TensorRT for RTX 1.4 and the CUDA 13 runtime it needs, from NVIDIA's own
/// wheels on PyPI (the version ONNX Runtime's provider was built against).
pub const NVIDIA_RUNTIME: Pack = Pack {
    id: "tensorrt-rtx-1.4",
    title: "NVIDIA TensorRT for RTX runtime",
    licence: "NVIDIA Software License Agreement",
    licence_url: "https://docs.nvidia.com/deeplearning/tensorrt-rtx/latest/getting-started/eula.html",
    sources: &[
        Source::Wheel {
            url: "https://files.pythonhosted.org/packages/13/ab/ca84f36b8e270937f9669c034c391a68392999c2225bc99bfd31379af80b/tensorrt_rtx_cu13_libs-1.4.0.76-py3-none-manylinux_2_28_x86_64.whl",
            sha256: "736d89b60514f997fc23c729534f2721c01b4791d8b88ae75a4c1f8e9fa4eda6",
            bytes: 86_507_520,
            members: &[
                ("tensorrt_rtx_libs/libtensorrt_rtx.so.1", "libtensorrt_rtx.so.1"),
                ("tensorrt_rtx_libs/libtensorrt_onnxparser_rtx.so.1", "libtensorrt_onnxparser_rtx.so.1"),
            ],
        },
        Source::Wheel {
            url: "https://files.pythonhosted.org/packages/e6/cb/b5959bff298d114338aaf4bface538ca9f2a721c439618fb252162f6192e/nvidia_cuda_runtime-13.4.49-py3-none-manylinux2014_x86_64.manylinux_2_17_x86_64.whl",
            sha256: "0b228cc646acda27e9b512b8b94417c3ff8b3d24a0ad9b1d6603dc6c2a908046",
            bytes: 2_097_152,
            members: &[("nvidia/cu13/lib/libcudart.so.13", "libcudart.so.13")],
        },
    ],
};

/// Where the model files are published: a release of the app's repository.
macro_rules! concat_url {
    ($file:literal) => {
        concat!("https://github.com/AugusDogus/teams-rs/releases/download/matting-2026-09-15/", $file)
    };
}
use concat_url;

impl Pack {
    /// The pack's directory under `root` (the packs' root, say the app's
    /// data directory plus `matting`).
    pub fn dir(&self, root: &Path) -> PathBuf {
        root.join(self.id)
    }

    /// The download's size, for the offer.
    pub fn bytes(&self) -> u64 {
        self.sources.iter().map(Source::bytes).sum()
    }

    /// Whether every file is in place (each was verified when it landed).
    pub fn ready(&self, root: &Path) -> bool {
        let dir = self.dir(root);
        self.sources.iter().flat_map(|s| s.kept()).all(|name| dir.join(name).is_file())
    }

    /// Fetch what is missing. `progress` hears the bytes done and the
    /// total now and then, and returns whether to go on.
    pub fn fetch(&self, root: &Path, progress: &mut dyn FnMut(u64, u64) -> bool) -> Result<()> {
        let dir = self.dir(root);
        std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        let total = self.bytes();
        let mut done = 0u64;
        // A connection that doesn't come up in twenty seconds, or a whole
        // file that takes over an hour, is given up rather than held open;
        // a cancel is seen at every megabyte while data flows.
        let client = reqwest::blocking::Client::builder()
            .user_agent("teams-client")
            .connect_timeout(std::time::Duration::from_secs(20))
            .timeout(std::time::Duration::from_secs(3600))
            .build()
            .context("the download client")?;
        // Part files are named per attempt: an attempt still stopping
        // mustn't unlink the next one's file.
        let attempt = format!("{}-{}", std::process::id(), std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
        for source in self.sources {
            if source.kept().iter().all(|name| dir.join(name).is_file()) {
                done += source.bytes();
                if !progress(done, total) {
                    anyhow::bail!("cancelled");
                }
                continue;
            }
            match source {
                Source::File { name, url, sha256, .. } => {
                    let part = dir.join(format!("{name}.{attempt}.part"));
                    download(&client, url, sha256, &part, &mut |got| progress(done + got, total))?;
                    std::fs::rename(&part, dir.join(name)).with_context(|| format!("keeping {name}"))?;
                }
                Source::Wheel { url, sha256, members, .. } => {
                    let part = dir.join(format!("wheel.{attempt}.part"));
                    download(&client, url, sha256, &part, &mut |got| progress(done + got, total))?;
                    let extracted = extract(&part, members, &dir);
                    let _ = std::fs::remove_file(&part);
                    extracted?;
                }
            }
            done += source.bytes();
        }
        log::info!("matting: pack {} ready in {}", self.id, dir.display());
        Ok(())
    }

    /// Remove the pack.
    pub fn remove(&self, root: &Path) -> Result<()> {
        let dir = self.dir(root);
        if dir.exists() {
            std::fs::remove_dir_all(&dir).with_context(|| format!("removing {}", dir.display()))?;
        }
        Ok(())
    }
}

/// `url` to `path`, its SHA-256 checked against `sha256`. `progress`
/// hears the bytes so far and returns whether to go on. Short of the
/// whole file nothing is left at `path`.
fn download(client: &reqwest::blocking::Client, url: &str, sha256: &str, path: &Path, progress: &mut dyn FnMut(u64) -> bool) -> Result<()> {
    let fetched = download_to(client, url, sha256, path, progress);
    if fetched.is_err() {
        let _ = std::fs::remove_file(path);
    }
    fetched
}

fn download_to(client: &reqwest::blocking::Client, url: &str, sha256: &str, path: &Path, progress: &mut dyn FnMut(u64) -> bool) -> Result<()> {
    let mut response = client.get(url).send().with_context(|| format!("fetching {url}"))?;
    anyhow::ensure!(response.status().is_success(), "fetching {url}: HTTP {}", response.status());
    let mut file = std::fs::File::create(path).with_context(|| format!("creating {}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let (mut got, mut since_report) = (0u64, 0u64);
    loop {
        let n = response.read(&mut buf).with_context(|| format!("reading {url}"))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).with_context(|| format!("writing {}", path.display()))?;
        hasher.update(&buf[..n]);
        got += n as u64;
        since_report += n as u64;
        if since_report >= 1 << 20 {
            since_report = 0;
            if !progress(got) {
                anyhow::bail!("cancelled");
            }
        }
    }
    file.flush().ok();
    drop(file);
    let digest = hex(&hasher.finalize());
    if digest != sha256 {
        anyhow::bail!("{url} doesn't match its published hash (got {digest}); the download was discarded");
    }
    Ok(())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The named members of the zip at `path` into `dir`.
fn extract(path: &Path, members: &[(&str, &str)], dir: &Path) -> Result<()> {
    let file = std::fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
    let mut zip = zip::ZipArchive::new(file).with_context(|| format!("reading {} as a zip", path.display()))?;
    for (inner, name) in members {
        let mut entry = zip.by_name(inner).with_context(|| format!("{inner} isn't in the wheel"))?;
        let out = dir.join(format!("{name}.{}.part", std::process::id()));
        let mut file = std::fs::File::create(&out).with_context(|| format!("creating {}", out.display()))?;
        std::io::copy(&mut entry, &mut file).with_context(|| format!("extracting {inner}"))?;
        drop(file);
        std::fs::rename(&out, dir.join(name)).with_context(|| format!("keeping {name}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_download_cut_off_leaves_no_part_file() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/f", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let _ = s.read(&mut [0u8; 1024]);
            s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\nshort").unwrap();
        });
        let path = std::env::temp_dir().join(format!("teams-cut-off-{}.part", std::process::id()));
        let client = reqwest::blocking::Client::builder().no_proxy().build().unwrap();
        assert!(download(&client, &url, "", &path, &mut |_| true).is_err());
        server.join().unwrap();
        assert!(!path.exists());
    }

    #[test]
    fn a_pack_is_ready_when_its_kept_files_exist() {
        let root = std::env::temp_dir().join(format!("teams-matting-pack-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        assert!(!NVIDIA_RUNTIME.ready(&root));
        let dir = NVIDIA_RUNTIME.dir(&root);
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["libtensorrt_rtx.so.1", "libtensorrt_onnxparser_rtx.so.1"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        assert!(!NVIDIA_RUNTIME.ready(&root));
        std::fs::write(dir.join("libcudart.so.13"), b"x").unwrap();
        assert!(NVIDIA_RUNTIME.ready(&root));
        assert_eq!(NVIDIA_RUNTIME.bytes(), 86_507_520 + 2_097_152);
        NVIDIA_RUNTIME.remove(&root).unwrap();
        assert!(!NVIDIA_RUNTIME.ready(&root));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_wheels_members_are_extracted() {
        let root = std::env::temp_dir().join(format!("teams-matting-zip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let wheel = root.join("w.whl");
        {
            let mut z = zip::ZipWriter::new(std::fs::File::create(&wheel).unwrap());
            z.start_file("a/lib.so", zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(b"lib").unwrap();
            z.start_file("a/other", zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(b"no").unwrap();
            z.finish().unwrap();
        }
        extract(&wheel, &[("a/lib.so", "lib.so")], &root).unwrap();
        assert_eq!(std::fs::read(root.join("lib.so")).unwrap(), b"lib");
        assert!(!root.join("other").exists());
        assert!(extract(&wheel, &[("missing", "m")], &root).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_release_urls_name_the_files() {
        for pack in [MODEL_FP16, MODEL_FP32] {
            for s in pack.sources {
                if let Source::File { name, url, .. } = s {
                    assert!(url.starts_with("https://github.com/AugusDogus/teams-rs/releases/download/"), "{url}");
                    assert!(url.ends_with(&format!("{}-{name}", pack.id)), "{url}");
                }
            }
        }
    }
}
