//! The official Teams web client's camera segmentation, done here.
//!
//! The web client cuts the caller out of the camera's picture with a
//! WebAssembly module (Microsoft's SlimCV: a small network on the CPU that
//! answers every frame, its mask cleaned and brought to the frame's size,
//! and the blur or the picture laid in). This crate does that work twice
//! over: [`native`] is the module's work written in Rust, which gives the
//! module's own bytes and reads its file only for the networks' weights;
//! and [`Segmenter`] here runs the module itself, as it is, on Wasmtime.
//! Either way a frame goes in and the composited frame and its mask come
//! out, the same ones the official client would show.
//!
//! Nothing of Microsoft's is in this repository. The module and the script
//! that loads it are fetched from the official client's CDN by the app;
//! the script is only read ([`glue`]), to learn which of the module's
//! single-letter imports is which.

mod glue;
pub mod native;

use std::collections::HashMap;
use std::time::Instant;

use anyhow::{bail, ensure, Context as _, Result};
use wasmtime::{Caller, Engine, Extern, ExternType, Func, FuncType, Instance, Linker, Memory, Module, Store, Table, Val, ValType};

pub use glue::{Glue, Import};

/// What is done with the room, in the module's own numbers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Blur = 1,
    /// The room replaced by the picture last given ([`Segmenter::set_background`]).
    Replacement = 16,
}

/// The module's name for a frame of four bytes a pixel, red first.
const RGBA: f64 = 4.;
/// The bound class the web client drives.
const API: &str = "SegmentationApi";

/// A bound method: the function that calls it and what it is called with.
#[derive(Clone, Copy)]
struct Method {
    invoker: u32,
    context: u32,
}

/// What the module handed back for a frame.
#[derive(Clone, Copy)]
struct Handed {
    mask: u32,
    frame: u32,
    width: u32,
    height: u32,
    error: i32,
}

/// The host's side of the module.
struct Host {
    /// The export that is the module's memory.
    memory: String,
    /// Bound classes by their type, and the class each method is of.
    classes: HashMap<u32, String>,
    constructors: HashMap<u32, Method>,
    methods: HashMap<(u32, String), Method>,
    handed: Option<Handed>,
    /// The module's standard output, up to its last line end.
    line: Vec<u8>,
    started: Instant,
    random: u64,
}

/// Wasmtime's errors (a type of its own) as this crate's.
fn ours<T>(result: wasmtime::Result<T>) -> Result<T> {
    result.map_err(|e| anyhow::anyhow!("{e:#}"))
}

/// The module's memory and the host's state, both at once.
fn parts<'a>(caller: &'a mut Caller<'_, Host>) -> Result<(&'a mut [u8], &'a mut Host)> {
    let name = caller.data().memory.clone();
    let memory = caller.get_export(&name).and_then(Extern::into_memory).context("the module has no memory")?;
    Ok(memory.data_and_store_mut(caller))
}

fn u32_at(memory: &[u8], at: u32) -> Result<u32> {
    let at = at as usize;
    let bytes = memory.get(at..at + 4).context("a pointer outside the module's memory")?;
    Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn put(memory: &mut [u8], at: u32, bytes: &[u8]) -> Result<()> {
    let at = at as usize;
    memory.get_mut(at..at + bytes.len()).context("a pointer outside the module's memory")?.copy_from_slice(bytes);
    Ok(())
}

/// The C string at `at`.
fn string_at(memory: &[u8], at: u32) -> Result<String> {
    let rest = memory.get(at as usize..).context("a string outside the module's memory")?;
    let end = rest.iter().position(|b| *b == 0).context("a string with no end")?;
    Ok(String::from_utf8_lossy(&rest[..end]).into_owned())
}

fn int(value: &Val) -> u32 {
    match value {
        Val::I32(v) => *v as u32,
        Val::I64(v) => *v as u32,
        _ => 0,
    }
}

/// A function type as [`Glue::import`] reads it.
fn signature(ty: &FuncType) -> String {
    let letter = |t: ValType| match t {
        ValType::I32 => 'i',
        ValType::I64 => 'j',
        ValType::F32 => 'f',
        ValType::F64 => 'd',
        _ => '?',
    };
    let mut s: String = ty.params().map(letter).collect();
    s.push('>');
    s.extend(ty.results().map(letter));
    s
}

/// What the host does for one import.
fn serve(import: Import, mut caller: Caller<'_, Host>, args: &[Val], results: &mut [Val]) -> Result<()> {
    let mut answer = 0i32;
    match import {
        // (type, pointer type, const pointer type, base, ..., name, ...)
        Import::RegisterClass => {
            let (memory, host) = parts(&mut caller)?;
            let name = string_at(memory, int(&args[10]))?;
            host.classes.insert(int(&args[0]), name);
        }
        // (class, argument count, argument types, signature, invoker, constructor)
        Import::ClassConstructor => {
            let method = Method { invoker: int(&args[4]), context: int(&args[5]) };
            caller.data_mut().constructors.insert(int(&args[0]), method);
        }
        // (class, name, argument count, argument types, signature, invoker, context, ...)
        Import::ClassFunction => {
            let (memory, host) = parts(&mut caller)?;
            let name = string_at(memory, int(&args[1]))?;
            host.methods.insert((int(&args[0]), name), Method { invoker: int(&args[5]), context: int(&args[6]) });
        }
        // (which script, its arguments' types, the arguments): the one
        // script the module has hands a frame's result to the page, as
        // (mask, frame, width, height, error). Each argument is read as
        // its type says: `i` and `p` four bytes, the rest eight, aligned.
        Import::InlineScript => {
            let (memory, host) = parts(&mut caller)?;
            let (mut types, mut at) = (int(&args[1]), int(&args[2]));
            let mut values = Vec::new();
            loop {
                let kind = *memory.get(types as usize).context("an argument list outside the module's memory")?;
                if kind == 0 {
                    break;
                }
                types += 1;
                if kind == b'i' || kind == b'p' {
                    values.push(u32_at(memory, at)?);
                    at += 4;
                } else {
                    at = at.next_multiple_of(8);
                    values.push(u32_at(memory, at)?);
                    at += 8;
                }
            }
            if let [mask, frame, width, height, error] = values[..] {
                host.handed = Some(Handed { mask, frame, width, height, error: error as i32 });
            }
        }
        Import::Now => {
            results[0] = Val::F64((caller.data().started.elapsed().as_secs_f64() * 1000.).to_bits());
            return Ok(());
        }
        // (clock, precision, where the nanoseconds go)
        Import::ClockTime => {
            let nanos = match int(&args[0]) {
                0 => std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0),
                _ => caller.data().started.elapsed().as_nanos() as u64,
            };
            let (memory, _) = parts(&mut caller)?;
            put(memory, int(&args[2]), &nanos.to_le_bytes())?;
        }
        // (descriptor, vectors, how many, where the count goes)
        Import::Write => {
            let (memory, host) = parts(&mut caller)?;
            let mut written = 0u32;
            for n in 0..int(&args[2]) {
                let (at, len) = (u32_at(memory, int(&args[1]) + 8 * n)?, u32_at(memory, int(&args[1]) + 8 * n + 4)?);
                host.line.extend_from_slice(memory.get(at as usize..(at + len) as usize).context("output outside the module's memory")?);
                written += len;
            }
            while let Some(end) = host.line.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = host.line.drain(..=end).collect();
                log::info!("slimcv: {}", String::from_utf8_lossy(&line).trim_end());
            }
            put(memory, int(&args[3]), &written.to_le_bytes())?;
        }
        // (where, how many)
        Import::Entropy => {
            let (memory, host) = parts(&mut caller)?;
            let (at, len) = (int(&args[0]) as usize, int(&args[1]) as usize);
            for byte in memory.get_mut(at..at + len).context("a buffer outside the module's memory")? {
                // (xorshift: nothing here wants more than variety.)
                host.random ^= host.random << 13;
                host.random ^= host.random >> 7;
                host.random ^= host.random << 17;
                *byte = host.random as u8;
            }
        }
        // (where the count goes, where the size goes)
        Import::EnvironSizes => {
            let (memory, _) = parts(&mut caller)?;
            put(memory, int(&args[0]), &0u32.to_le_bytes())?;
            put(memory, int(&args[1]), &0u32.to_le_bytes())?;
        }
        Import::Abort => bail!("the module aborted"),
        Import::Answer(n) => answer = n,
    }
    if let Some(result) = results.first_mut() {
        *result = Val::I32(answer);
    }
    Ok(())
}

/// The module, loaded and ready for frames.
pub struct Segmenter {
    store: Store<Host>,
    memory: Memory,
    table: Table,
    /// The bound class's type, and the object made of it.
    class: u32,
    api: u32,
    effect: Option<Effect>,
}

impl Segmenter {
    /// Load `module` (the WebAssembly file) with what `loader` (the script
    /// the official client loads it with) says of its imports, start it as
    /// that script does, and make its segmentation object.
    pub fn load(module: &[u8], loader: &str) -> Result<Self> {
        let glue = Glue::parse(loader)?;
        let engine = Engine::default();
        let module = ours(Module::new(&engine, module)).context("compiling the module")?;
        let mut linker = Linker::new(&engine);
        for import in module.imports() {
            let ExternType::Func(ty) = import.ty() else { bail!("the module imports {}, which is no function", import.name()) };
            let does = glue.import(import.name(), &signature(&ty))?;
            ours(linker.func_new(import.module(), import.name(), ty, move |caller, args, results| serve(does, caller, args, results).map_err(|e| wasmtime::Error::msg(format!("{e:#}")))))?;
        }
        let export = |want: fn(&ExternType) -> bool, what: &str| module.exports().find(|e| want(&e.ty())).map(|e| e.name().to_string()).with_context(|| format!("the module exports no {what}"));
        let memory_name = export(|t| matches!(t, ExternType::Memory(_)), "memory")?;
        let table_name = export(|t| matches!(t, ExternType::Table(_)), "table")?;
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(1) | 1;
        let host = Host { memory: memory_name.clone(), classes: HashMap::new(), constructors: HashMap::new(), methods: HashMap::new(), handed: None, line: Vec::new(), started: Instant::now(), random: seed };
        let mut store = Store::new(&engine, host);
        let instance = ours(linker.instantiate(&mut store, &module)).context("instantiating the module")?;
        let memory = instance.get_memory(&mut store, &memory_name).context("the module's memory")?;
        let table = instance.get_table(&mut store, &table_name).context("the module's table")?;
        // As the script starts it: whatever else it exports that takes and
        // gives nothing (its stack's set-up) first, then its constructors
        // (which bind its classes), then main.
        let nullary: Vec<String> = module
            .exports()
            .filter(|e| matches!(e.ty(), ExternType::Func(ty) if ty.params().len() == 0 && ty.results().len() == 0))
            .map(|e| e.name().to_string())
            .filter(|name| *name != glue.ctors)
            .collect();
        for name in nullary.iter().chain([&glue.ctors]) {
            ours(Self::export(&instance, &mut store, name)?.call(&mut store, &[], &mut [])).with_context(|| format!("running the module's {name}"))?;
        }
        let mut exit = [Val::I32(0)];
        ours(Self::export(&instance, &mut store, &glue.main)?.call(&mut store, &[Val::I32(0), Val::I32(0)], &mut exit)).context("running the module's main")?;
        let class = store.data().classes.iter().find(|(_, name)| *name == API).map(|(ty, _)| *ty).with_context(|| format!("the module binds no {API}"))?;
        let constructor = *store.data().constructors.get(&class).with_context(|| format!("{API} has no constructor"))?;
        let mut segmenter = Self { store, memory, table, class, api: 0, effect: None };
        segmenter.api = segmenter.invoke(constructor, None, &[])? as u32;
        ensure!(segmenter.api != 0, "{API} was not made");
        let ready = segmenter.call("GetInitializationResult", &[])?;
        ensure!(ready == 0., "the module's segmentation did not initialise (its error {ready})");
        Ok(segmenter)
    }

    fn export(instance: &Instance, store: &mut Store<Host>, name: &str) -> Result<Func> {
        instance.get_func(store, name).with_context(|| format!("the module exports no function {name}"))
    }

    /// Call a bound function through its invoker: its context, the object
    /// (a method's), then `args`, each as the invoker's type has it.
    fn invoke(&mut self, method: Method, this: Option<u32>, args: &[f64]) -> Result<f64> {
        let func = match self.table.get(&mut self.store, method.invoker as u64) {
            Some(entry) => entry.as_func().flatten().copied().context("an invoker that is no function")?,
            None => bail!("an invoker outside the module's table"),
        };
        let ty = func.ty(&self.store);
        let given: Vec<f64> = [method.context as f64].into_iter().chain(this.map(f64::from)).chain(args.iter().copied()).collect();
        ensure!(ty.params().len() == given.len(), "an invoker of {} arguments was given {}", ty.params().len(), given.len());
        let params: Vec<Val> = ty
            .params()
            .zip(&given)
            .map(|(ty, value)| match ty {
                ValType::I64 => Val::I64(*value as i64),
                ValType::F32 => Val::F32((*value as f32).to_bits()),
                ValType::F64 => Val::F64(value.to_bits()),
                _ => Val::I32(*value as i64 as i32),
            })
            .collect();
        let mut results: Vec<Val> = ty.results().map(|_| Val::I32(0)).collect();
        ours(func.call(&mut self.store, &params, &mut results))?;
        Ok(match results.first() {
            Some(Val::I32(v)) => *v as u32 as f64,
            Some(Val::I64(v)) => *v as f64,
            Some(Val::F32(bits)) => f32::from_bits(*bits) as f64,
            Some(Val::F64(bits)) => f64::from_bits(*bits),
            _ => 0.,
        })
    }

    /// Call one of the segmentation object's methods by its name.
    fn call(&mut self, name: &str, args: &[f64]) -> Result<f64> {
        let method = *self.store.data().methods.get(&(self.class, name.to_string())).with_context(|| format!("{API} has no {name}"))?;
        self.invoke(method, Some(self.api), args).with_context(|| format!("calling {API}.{name}"))
    }

    /// Whether the module's object has a method of this name.
    fn has(&self, name: &str) -> bool {
        self.store.data().methods.contains_key(&(self.class, name.to_string()))
    }

    /// What is done with the room from the next frame on.
    pub fn set_effect(&mut self, effect: Effect) -> Result<()> {
        if self.effect != Some(effect) {
            // (The second argument is a soft focus's strength, which
            // neither effect here uses; the web client sends a half.)
            self.call("SetVideoEffect", &[effect as u32 as f64, 0.5])?;
            self.effect = Some(effect);
        }
        Ok(())
    }

    /// Segment every `every`th frame the module is given (the web client
    /// sets 2, and lets the mask stand for the frame between).
    pub fn set_frame_sub_sample(&mut self, every: u32) -> Result<()> {
        if self.has("SetVideoFrameSubSample") {
            self.call("SetVideoFrameSubSample", &[every as f64])?;
        }
        Ok(())
    }

    /// The picture [`Effect::Replacement`] puts behind the caller: `rgba`,
    /// `width` by `height`, four bytes a pixel.
    pub fn set_background(&mut self, rgba: &[u8], width: usize, height: usize) -> Result<()> {
        ensure!(rgba.len() == width * height * 4, "a background of {} bytes is not {width}x{height}", rgba.len());
        let at = self.call("GetBackgroundPointer", &[width as f64, height as f64])? as u32;
        ensure!(at != 0, "the module gave no room for a {width}x{height} background");
        put(self.memory.data_mut(&mut self.store), at, rgba)?;
        // (0: the picture's colour as it is, no alpha of its own.)
        self.call("UpdateBackground", &[0.])?;
        Ok(())
    }

    /// One frame through the module: `rgba` (`width` by `height`, four
    /// bytes a pixel) comes back in `out` with the effect applied, and the
    /// caller's mask (a byte a pixel, 255 the caller) in `mask`.
    pub fn process(&mut self, rgba: &[u8], width: usize, height: usize, out: &mut Vec<u8>, mask: &mut Vec<u8>) -> Result<()> {
        ensure!(rgba.len() == width * height * 4, "a frame of {} bytes is not {width}x{height}", rgba.len());
        let (w, h) = (width as f64, height as f64);
        let at = self.call("GetFramePointer", &[RGBA, w, h, w, h])? as u32;
        ensure!(at != 0, "the module gave no room for a {width}x{height} frame");
        put(self.memory.data_mut(&mut self.store), at, rgba)?;
        self.store.data_mut().handed = None;
        let failed = self.call("SegmentFrame", &[])?;
        ensure!(failed == 0., "the module could not segment the frame (its error {failed})");
        let handed = self.store.data_mut().handed.take().context("the module segmented the frame and handed nothing back")?;
        ensure!(handed.error == 0, "the module handed back an error for the frame ({})", handed.error);
        ensure!((handed.width as usize, handed.height as usize) == (width, height), "the module handed back {}x{} for a {width}x{height} frame", handed.width, handed.height);
        let memory = self.memory.data(&self.store);
        let slice = |at: u32, len: usize| memory.get(at as usize..at as usize + len).context("a result outside the module's memory");
        out.clear();
        out.extend_from_slice(slice(handed.frame, width * height * 4)?);
        mask.clear();
        mask.extend_from_slice(slice(handed.mask, width * height)?);
        Ok(())
    }

    /// The module's own count of what the last frame took it, in
    /// milliseconds: the segmentation, and the effect laid in.
    pub fn durations(&mut self) -> Result<(f64, f64)> {
        let effect = self.effect.map_or(0., |e| e as u32 as f64);
        Ok((self.call("GetSegmentationDuration", &[])?, self.call("GetEffectsDuration", &[effect])?))
    }
}
