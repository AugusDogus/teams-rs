//! The NVIDIA matting helper: the same engine as the app's, on TensorRT for
//! RTX instead of WebGPU, in its own process. Frames come down standard
//! input and alphas go up standard output (see `teams_matting::protocol`);
//! the app starts it when an NVIDIA driver and the runtime pack are present
//! and falls back to its own WebGPU engine when it can't.
//!
//! ```text
//! teams-matting-nv --models DIR --runtime DIR --cache DIR [--side 512]
//! teams-matting-nv --probe --runtime DIR      exits 0 when the card and runtime work
//! ```

use std::io::{BufReader, BufWriter};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use teams_matting::{protocol, sam2, Engine, ExecutionProviderDispatch};

struct Args {
    models: Option<PathBuf>,
    runtime: PathBuf,
    cache: Option<PathBuf>,
    side: usize,
    probe: bool,
}

fn args() -> Result<Args> {
    let mut a = Args { models: None, runtime: PathBuf::new(), cache: None, side: teams_matting::SIDE, probe: false };
    let mut it = std::env::args().skip(1);
    while let Some(flag) = it.next() {
        match flag.as_str() {
            "--models" => a.models = Some(it.next().context("--models needs a directory")?.into()),
            "--runtime" => a.runtime = it.next().context("--runtime needs a directory")?.into(),
            "--cache" => a.cache = Some(it.next().context("--cache needs a directory")?.into()),
            "--side" => a.side = it.next().context("--side needs a number")?.parse().context("--side")?,
            "--probe" => a.probe = true,
            other => anyhow::bail!("unknown argument {other}"),
        }
    }
    anyhow::ensure!(a.runtime.is_dir(), "--runtime must name the directory holding libtensorrt_rtx.so.1");
    Ok(a)
}

/// Load the runtime's libraries into the process, global, so the provider
/// finds them by name when ONNX Runtime opens it (the app has them in its
/// data directory, not on the library path).
fn preload(runtime: &Path) -> Result<Vec<libloading::Library>> {
    let mut kept = Vec::new();
    for name in ["libcudart.so.13", "libtensorrt_rtx.so.1", "libtensorrt_onnxparser_rtx.so.1"] {
        let path = runtime.join(name);
        let lib = unsafe {
            libloading::os::unix::Library::open(Some(&path), libloading::os::unix::RTLD_NOW | libloading::os::unix::RTLD_GLOBAL)
                .with_context(|| format!("loading {}", path.display()))?
        };
        kept.push(libloading::Library::from(lib));
    }
    Ok(kept)
}

fn providers(cache: Option<&Path>) -> Vec<ExecutionProviderDispatch> {
    let mut ep = ort::ep::NVRTX::default();
    if let Some(cache) = cache {
        let _ = std::fs::create_dir_all(cache);
        ep = ep.with_runtime_cache_path(cache.to_string_lossy());
    }
    vec![ep.build().error_on_failure()]
}

fn run(a: Args) -> Result<()> {
    let _libs = preload(&a.runtime)?;
    teams_matting::init_runtime();
    if a.probe {
        // A session of the small model proves the card, the driver and the runtime agree.
        teams_matting::prompt::Prompt::load(&providers(a.cache.as_deref()), None).context("the probe session")?;
        return Ok(());
    }
    let models = a.models.context("--models is required")?;
    let started = std::time::Instant::now();
    // The built engines are kept beside the kernel cache: a session then
    // loads in a moment instead of the ten seconds TensorRT takes to build.
    let engines = a.cache.as_ref().map(|c| sam2::EngineCache { dir: c.join("engines") });
    let tracker = sam2::Tracker::load(&sam2::Files::in_dir(&models), a.side, &providers(a.cache.as_deref()), engines.as_ref())?;
    let prompt = teams_matting::prompt::Prompt::load(&providers(a.cache.as_deref()), engines.as_ref())?;
    let mut engine = Engine::new(tracker, prompt);
    engine.warm_up()?;
    log::info!("matting-nv: ready in {:.1} s", started.elapsed().as_secs_f32());

    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut input = BufReader::with_capacity(1 << 20, stdin.lock());
    let mut output = BufWriter::with_capacity(1 << 20, stdout.lock());
    let alpha_side = (a.side / 2) as u32;
    protocol::write_hello(&mut output, a.side as u32, alpha_side)?;
    let mut rgb = Vec::new();
    while let Some(message) = protocol::read_message(&mut input, &mut rgb)? {
        match message {
            protocol::Message::Reset => engine.reset(),
            protocol::Message::Frame(side) => {
                anyhow::ensure!(side as usize == engine.side(), "a frame of side {side} for an engine of {}", engine.side());
                let alpha = engine.alpha(&rgb)?;
                protocol::write_alpha(&mut output, alpha.side as u32, alpha.present, alpha.data)?;
            }
        }
    }
    Ok(())
}

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).target(env_logger::Target::Stderr).init();
    let code = match args().and_then(run) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("matting-nv: {e:#}");
            1
        }
    };
    // Straight out: TensorRT's teardown after CUDA's own is a crash at exit
    // (nothing of ours is left to save by then).
    unsafe { libc::_exit(code) }
}
