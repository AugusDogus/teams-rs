//! The native port against the module itself: with reference data dumped
//! from the running module (`scripts/slimcv`: `golden.js`, `flatten.js`,
//! `pre-golden.js`), the network's input is made from the planes and
//! compared with the module's, each of the network's nodes is run on the
//! inputs the module had and compared with its output, and the whole
//! network is run from its first input.
//!
//! ```text
//! native_check GOLDEN_DIR
//! ```
use teams_slimcv::native::model::Models;
use teams_slimcv::native::net::{self, Activation, Tensor};
use teams_slimcv::native::{blur, post, pre, refine};

/// The input the network is given, made from the planes, against the module's.
fn check_pre(dir: &str) {
    let Ok(text) = std::fs::read_to_string(format!("{dir}/pre.txt")) else { return };
    let v: Vec<usize> = text.split_whitespace().map(|x| x.parse().expect("a number")).collect();
    let read = |name: &str| std::fs::read(format!("{dir}/{name}")).expect(name);
    let floats = |bytes: Vec<u8>| -> Vec<f32> { bytes.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect() };
    let (y, uv) = (read("pre-y.bin"), read("pre-uv.bin"));
    let planes = pre::Planes { y: &y, uv: &uv, width: v[0], height: v[1], y_stride: v[2], uv_stride: v[3] };
    let region = pre::Region { x: v[5], y: v[6], w: v[7], h: v[8] };
    let work = (v[9], v[10]);
    let previous = Tensor { h: v[11], w: v[12], c: v[13], data: floats(read("pre-prev.bin")) };
    let want = floats(read("pre-t0.bin"));
    let started = std::time::Instant::now();
    let mut input = pre::input(&planes, work, region);
    pre::previous_mask(&mut input, &previous, work, region);
    let took = started.elapsed();
    let mut same = [0usize; 4];
    for (i, (a, b)) in input.data.iter().zip(&want).enumerate() {
        if a.to_bits() == b.to_bits() {
            same[i % 4] += 1;
        }
    }
    let pixels = input.h * input.w;
    let worst = input.data.iter().zip(&want).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
    println!("the network's input {}x{}x{}: blue {}, green {}, red {}, previous mask {} of {pixels} pixels bit-exact; worst difference {worst:e} ({:.2} ms)", input.h, input.w, input.c, same[0], same[1], same[2], same[3], took.as_secs_f64() * 1000.);
}

/// The mask's clean-up at the working size, step by step, against the module's.
fn check_post(dir: &str) {
    let read = |name: &str| std::fs::read(format!("{dir}/post-{name}.bin"));
    let (Ok(mask), Ok(bytes), Ok(before), Ok(after), Ok(soft)) = (read("mask-f32"), read("u8a"), read("hist-before"), read("gu-in"), read("gu-out")) else { return };
    let mask: Vec<f32> = mask.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
    let (w, h) = (176, 96);
    let same = |a: &[u8], b: &[u8]| format!("{} of {} bytes the module's", a.iter().zip(b).filter(|(a, b)| a == b).count(), b.len());
    let ours = post::to_bytes(&mask);
    println!("the mask as bytes: {}", same(&ours, &bytes));
    let mut steady = post::Steady::default();
    steady.mix(&before, w, h, 0.05);
    let mixed = steady.mix(&bytes, w, h, 0.05).to_vec();
    println!("steadied over time: {}", same(&mixed, &after));
    println!("softened: {}", same(&post::soften(&after, w, h), &soft));
    let found = post::person_box(&soft, w, h);
    println!("the caller's box: {found:?}, in the frame {:?}", found.scaled((w as i32, h as i32), (1280, 720)));
    if let (Ok(small), Ok(large)) = (read("xg-in"), read("xg-out")) {
        println!("the softened mask is what is resized: {}", small == soft);
        println!("resized to 320x180: {}", same(&post::resize(&small, w, h, 320, 180), &large));
    }
}

/// The guided filter that brings the mask to the frame's size, step by
/// step, each on what the module had and against what it made
/// (`gs-golden.js`).
fn check_refine(dir: &str) {
    let read = |name: &str| std::fs::read(format!("{dir}/gs-{name}.bin"));
    let floats = |name: &str| -> Vec<f32> { read(name).unwrap_or_default().chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect() };
    let Ok(crop) = read("halve0-src") else { return };
    let bytes = |name: &str| read(name).unwrap_or_default();
    let same = |a: &[u8], b: &[u8]| format!("{} of {} bytes the module's", a.iter().zip(b).filter(|(a, b)| a == b).count(), b.len());
    let exact = |a: &[f32], b: &[f32]| format!("{} of {} bit-exact, worst difference {:e}", a.iter().zip(b).filter(|(a, b)| a.to_bits() == b.to_bits()).count(), b.len(), a.iter().zip(b).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max));
    // The crop around the caller is 564x720 in these frames.
    let (w, h) = (564, crop.len() / 564);
    let half = refine::halve(&crop, w, w, h);
    println!("the crop halved: {}", same(&half, &bytes("halve0-dst")));
    let quarter = refine::halve(&bytes("halve1-src"), w / 2, w / 2, h / 2);
    println!("halved again: {}", same(&quarter, &bytes("halve1-dst")));
    let (qw, qh) = (w / 4, h / 4);
    let (u, v) = refine::halve_chroma(&bytes("apply-uv"), w, w / 2, h / 2);
    println!("the colours halved: {}, {}", same(&u, &bytes("gf-u")), same(&v, &bytes("gf-v")));
    let started = std::time::Instant::now();
    let fit = refine::fit(&bytes("gf-mask"), &bytes("gf-y"), &bytes("gf-u"), &bytes("gf-v"), qw, qh, 6, 1.5);
    let took = started.elapsed();
    println!("the fit ({:.2} ms): brightness {}", took.as_secs_f64() * 1000., exact(&fit.y, &floats("gf-c0")));
    println!("  colours {}; {}", exact(&fit.u, &floats("gf-c1")), exact(&fit.v, &floats("gf-c2")));
    println!("  what is added {}", exact(&fit.plus, &floats("gf-c3")));
    for n in 0..4 {
        let mut plane = floats(&format!("box{n}-in"));
        refine::window_mean(&mut plane, qw, qh, 6);
        println!("the fit averaged, plane {n}: {}", exact(&plane, &floats(&format!("box{n}-out"))));
    }
    println!("the mask doubled: {}", same(&refine::double(&bytes("up0-src"), qw, qw, qh), &bytes("up0-dst")));
    let averaged = refine::Fit { y: floats("apply-c0"), u: floats("apply-c1"), v: floats("apply-c2"), plus: floats("apply-c3") };
    let mut mask = bytes("apply-in");
    refine::lay(&averaged, (&bytes("apply-y"), w / 2), (&bytes("apply-uv"), w), &mut mask, w / 2, h / 2);
    println!("the fit laid over the picture: {}", same(&mask, &bytes("apply-out")));
    println!("doubled again: {}", same(&refine::double(&bytes("up1-src"), w / 2, w / 2, h / 2), &bytes("up1-dst")));
    let mut mask = bytes("contrast-in");
    refine::sharpen(&mut mask, 3, 128);
    println!("sharpened: {}", same(&mask, &bytes("contrast-out")));
}

/// The blur, step by step and whole, against the module's (`blur-golden.js`).
fn check_blur(dir: &str, tag: &str) {
    let read = |name: &str| std::fs::read(format!("{dir}/{tag}-{name}.bin"));
    let Ok(text) = std::fs::read_to_string(format!("{dir}/{tag}.json")) else { return };
    // The frame's size is the one pair of numbers after "frame".
    let size: Vec<usize> = text.split("\"frame\":[").nth(1).and_then(|rest| rest.split(']').next()).map(|pair| pair.split(',').filter_map(|n| n.parse().ok()).collect()).unwrap_or_default();
    let [w, h] = size[..] else { return };
    let bytes = |name: &str| read(name).unwrap_or_default();
    let same = |a: &[u8], b: &[u8]| format!("{} of {} bytes the module's", a.iter().zip(b).filter(|(a, b)| a == b).count(), b.len());
    let (y, uv, mask) = (bytes("in-y"), bytes("in-uv"), bytes("mask"));
    let frame = pre::Planes { y: &y, uv: &uv, width: w, height: h, y_stride: w, uv_stride: w };
    println!("the blur of a {w}x{h} frame ({tag})");
    let half = refine::halve(&mask, w, w, h);
    println!("  the mask halved: {}", same(&half, &bytes("half-mask")));
    let small = blur::shrink(&frame, &half, w / 2, 4);
    let (sw, sh) = (small.w, small.h);
    println!("  the small frame {sw}x{sh}: brightness {}", same(&small.y, &bytes("pass0-src")));
    println!("    colours {}; {}", same(&small.u, &bytes("pass1-src")), same(&small.v, &bytes("pass2-src")));
    println!("    the room's share {}", same(&small.room, &bytes("pass3-weights")));
    println!("  clear of the caller: {}", same(&blur::clear(&bytes("pass3-weights"), sw, sh), &bytes("pass0-weights")));
    for n in 0..6 {
        let made = blur::spread(&bytes(&format!("pass{n}-src")), &bytes(&format!("pass{n}-weights")), sw, sh);
        println!("  spread, pass {n}: {}", same(&made, &bytes(&format!("pass{n}-dst"))));
    }
    for n in 0..3 {
        let src = bytes(&format!("smooth{n}-src"));
        let (w, h) = (w >> 3, h >> 3);
        println!("  smoothed, plane {n}: {}", same(&blur::smooth(&src, w, h), &bytes(&format!("smooth{n}-dst"))));
    }
    let started = std::time::Instant::now();
    let Some(out) = blur::blur(&frame, &mask) else { return println!("  a frame of this size is not blurred here") };
    let took = started.elapsed();
    println!("  the whole blur ({:.2} ms): brightness {}", took.as_secs_f64() * 1000., same(&out.y, &bytes("out-y")));
    println!("    colours {}", same(&out.uv, &bytes("out-uv")));
}

fn main() {
    for tag in ["blur", "blur-1080", "blur-360"] {
        check_blur(&std::env::args().nth(1).unwrap_or_else(|| "golden".into()), tag);
    }
    check_refine(&std::env::args().nth(1).unwrap_or_else(|| "golden".into()));
    check_post(&std::env::args().nth(1).unwrap_or_else(|| "golden".into()));
    check_pre(&std::env::args().nth(1).unwrap_or_else(|| "golden".into()));
    let dir = std::env::args().nth(1).unwrap_or_else(|| "golden".into());
    if let Some(module) = std::env::args().nth(2) {
        check_models(&dir, &module);
    }
    check_nodes(&dir, "first");
    check_nodes(&dir, "net");
}

/// The two models read from the module's file and run whole, against the
/// module's own answers on the first frame (`first-golden.js`: the scene
/// model's 71 nodes, then the caller model's 138) and on a later one.
fn check_models(dir: &str, module: &str) {
    let started = std::time::Instant::now();
    let models = match std::fs::read(module).map_err(anyhow::Error::from).and_then(|wasm| Models::read(&wasm)) {
        Ok(models) => models,
        Err(e) => return println!("the models could not be read from {module}: {e:#}"),
    };
    println!("the models read from the module's file ({:.1} ms)", started.elapsed().as_secs_f64() * 1000.);
    let lines = |name: &str| -> Option<(Vec<Vec<i64>>, Vec<u8>)> {
        let text = std::fs::read_to_string(format!("{dir}/{name}.txt")).ok()?;
        Some((text.lines().map(|l| l.split(' ').map(|x| x.parse().expect("a number")).collect()).collect(), std::fs::read(format!("{dir}/{name}.bin")).ok()?))
    };
    let tensor = |v: &[i64], bin: &[u8], at: usize| Tensor { h: v[at + 1] as usize, w: v[at + 2] as usize, c: v[at + 3] as usize, data: bin[v[at + 4] as usize..][..v[at + 5] as usize].chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect() };
    let exact = |a: &Tensor, b: &Tensor| format!("{}x{}x{}: {} of {} values the module's, worst difference {:e}", a.h, a.w, a.c, a.data.iter().zip(&b.data).filter(|(a, b)| a.to_bits() == b.to_bits()).count(), b.data.len(), a.data.iter().zip(&b.data).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max));
    if let Some((first, bin)) = lines("first") {
        let started = std::time::Instant::now();
        match models.scene.run(&[&tensor(&first[0], &bin, 49)]) {
            Ok(scene) => {
                println!("the scene model, whole ({:.1} ms): {}", started.elapsed().as_secs_f64() * 1000., exact(&scene, &tensor(&first[70], &bin, 61)));
                let started = std::time::Instant::now();
                match models.caller.run(&[&tensor(&first[71], &bin, 49), &scene]) {
                    Ok(mask) => println!("the caller model on the first frame, whole ({:.1} ms): {}", started.elapsed().as_secs_f64() * 1000., exact(&mask, &tensor(&first[first.len() - 1], &bin, 61))),
                    Err(e) => println!("the caller model did not run: {e:#}"),
                }
            }
            Err(e) => println!("the scene model did not run: {e:#}"),
        }
    }
    if let Some((net, bin)) = lines("net") {
        let scale = net.iter().find(|v| v[0] == 863).map(|v| tensor(v, &bin, 55));
        if let Some(scale) = scale {
            match models.caller.run(&[&tensor(&net[0], &bin, 49), &scale]) {
                Ok(mask) => println!("the caller model on a later frame's region: {}", exact(&mask, &tensor(&net[net.len() - 1], &bin, 61))),
                Err(e) => println!("the caller model did not run: {e:#}"),
            }
        }
    }
}

/// Each node the module ran (`NAME.txt` and `NAME.bin`), on the inputs
/// the module had and against its output; for `net`, the network chained
/// from its first input too.
fn check_nodes(dir: &str, name: &str) {
    let (Ok(bin), Ok(text)) = (std::fs::read(format!("{dir}/{name}.bin")), std::fs::read_to_string(format!("{dir}/{name}.txt"))) else { return };
    println!("every node of {name}:");
    let floats = |off: usize, bytes: usize| -> Vec<f32> { bin[off..off + bytes].chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect() };
    let (mut exact, mut near, mut wrong, mut skipped) = (0, 0, 0, 0);
    let mut report: std::collections::BTreeMap<String, (u32, u32, f32, f64)> = Default::default();
    for (n, line) in text.lines().enumerate() {
        let v: Vec<i64> = line.split(' ').map(|x| x.parse().expect("a number")).collect();
        let func = v[0];
        let ints = &v[1..25];
        let fl = |i: usize| f32::from_bits(v[25 + i] as u32);
        let tensor = |at: usize| -> Option<Tensor> { (v[at] != 0).then(|| Tensor { h: v[at + 1] as usize, w: v[at + 2] as usize, c: v[at + 3] as usize, data: floats(v[at + 4] as usize, v[at + 5] as usize) }) };
        let (in1, in2, want) = (tensor(49), tensor(55), tensor(61).expect("an output"));
        let (weights, bias) = (floats(v[67] as usize, v[68] as usize), floats(v[69] as usize, v[70] as usize));
        let in1 = in1.expect("an input");
        let started = std::time::Instant::now();
        let (name, got) = match (func, ints[11]) {
            (924, 9) => (format!("conv1x1 act{}", ints[12]), Some(net::conv1x1(&in1, &weights, &bias, ints[15] as usize, Activation::of(ints[12] as i32, fl(18), fl(19))))),
            (924, 13) => (format!("depthwise act{}", ints[12]), Some(net::depthwise3x3(&in1, &weights, &bias, Activation::of(ints[12] as i32, fl(18), fl(19))))),
            (924, 14) => (format!("depthwise/2 act{}", ints[12]), Some(net::depthwise3x3_stride2(&in1, &weights, &bias, Activation::of(ints[12] as i32, fl(18), fl(19))))),
            (870, _) => (format!("add act{}", ints[8]), in2.as_ref().map(|b| net::add(&in1, b, Activation::of(ints[8] as i32, fl(10), fl(11))))),
            (905, _) => ("concat".to_string(), in2.as_ref().map(|b| net::concat(&in1, b))),
            (892, _) => ("upsample nearest".to_string(), Some(net::upsample_nearest(&in1))),
            (924, 22) => ("last conv + sigmoid".to_string(), Some(net::conv1x1_to_mask(&in1, &weights, bias[0]))),
            (924, 20) => (format!("conv1x1 of few channels act{}", ints[12]), Some(net::conv1x1_few(&in1, &weights, &bias, ints[15] as usize, Activation::of(ints[12] as i32, fl(18), fl(19))))),
            (924, 15) => (format!("conv3x3/2 act{}", ints[12]), Some(net::conv3x3_stride2(&in1, &weights, &bias, ints[15] as usize, Activation::of(ints[12] as i32, fl(18), fl(19))))),
            (900, _) => ("global mean".to_string(), Some(net::global_mean(&in1))),
            (866, _) if ints[11] == 0 => ("upsample mean".to_string(), Some(net::upsample_mean(&in1, Activation::of(ints[8] as i32, fl(12), fl(13))))),
            (863, _) => ("scale channels".to_string(), in2.as_ref().map(|b| net::scale_channels(&in1, b, Activation::of(ints[8] as i32, fl(10), fl(11))))),
            (f, k) => (format!("f{f} kind {k} (not ported)"), None),
        };
        let took = started.elapsed().as_secs_f64() * 1000.;
        let entry = report.entry(name.clone()).or_insert((0, 0, 0., 0.));
        entry.0 += 1;
        entry.3 += took;
        let Some(got) = got else { skipped += 1; continue };
        assert_eq!((got.h, got.w, got.c), (want.h, want.w, want.c), "node {n} ({name}): shape");
        let same = got.data.iter().zip(&want.data).all(|(a, b)| a.to_bits() == b.to_bits());
        let worst = got.data.iter().zip(&want.data).map(|(a, b)| (a - b).abs()).fold(0f32, f32::max);
        if same {
            exact += 1;
            entry.1 += 1;
        } else if worst < 1e-4 {
            near += 1;
        } else {
            wrong += 1;
            if wrong <= 6 {
                let at = got.data.iter().zip(&want.data).position(|(a, b)| (a - b).abs() >= 1e-4).unwrap_or(0);
                println!("node {n} ({name}) {}x{}x{}: worst {worst}, first at value {at} (pixel {}, channel {}): ours {} theirs {}", want.h, want.w, want.c, at / want.c, at % want.c, got.data[at], want.data[at]);
            }
        }
        entry.2 = entry.2.max(worst);
    }
    for (name, (count, exact, worst, took)) in &report {
        println!("{name:<28} {count:>3} nodes, {exact:>3} bit-exact, worst difference {worst:e}, {took:.2} ms");
    }
    println!("{exact} bit-exact, {near} within 1e-4, {wrong} wrong, {skipped} not ported yet");
    if name != "net" {
        return;
    }
    // The whole network from its first input, each node fed what ours made.
    let mut made: std::collections::HashMap<i64, Tensor> = Default::default();
    let mut last = None;
    let (mut chained_exact, mut chained) = (0, 0);
    let started = std::time::Instant::now();
    for line in text.lines() {
        let v: Vec<i64> = line.split(' ').map(|x| x.parse().expect("a number")).collect();
        let ints = &v[1..25];
        let fl = |i: usize| f32::from_bits(v[25 + i] as u32);
        let golden = |at: usize| Tensor { h: v[at + 1] as usize, w: v[at + 2] as usize, c: v[at + 3] as usize, data: floats(v[at + 4] as usize, v[at + 5] as usize) };
        // What no node made comes from the module: the picture, and the model's own constants.
        let input = |at: usize, made: &std::collections::HashMap<i64, Tensor>| made.get(&v[at]).cloned().unwrap_or_else(|| golden(at));
        let (weights, bias) = (floats(v[67] as usize, v[68] as usize), floats(v[69] as usize, v[70] as usize));
        let in1 = input(49, &made);
        let act = |kind: i64, lo: f32, hi: f32| Activation::of(kind as i32, lo, hi);
        let out = match (v[0], ints[11]) {
            (924, 9) => net::conv1x1(&in1, &weights, &bias, ints[15] as usize, act(ints[12], fl(18), fl(19))),
            (924, 13) => net::depthwise3x3(&in1, &weights, &bias, act(ints[12], fl(18), fl(19))),
            (924, 14) => net::depthwise3x3_stride2(&in1, &weights, &bias, act(ints[12], fl(18), fl(19))),
            (924, 22) => net::conv1x1_to_mask(&in1, &weights, bias[0]),
            (870, _) => net::add(&in1, &input(55, &made), act(ints[8], fl(10), fl(11))),
            (905, _) => net::concat(&in1, &input(55, &made)),
            (892, _) => net::upsample_nearest(&in1),
            (866, _) => net::upsample_mean(&in1, act(ints[8], fl(12), fl(13))),
            (863, _) => net::scale_channels(&in1, &input(55, &made), act(ints[8], fl(10), fl(11))),
            (f, k) => panic!("f{f} kind {k} is not ported"),
        };
        chained += 1;
        if out.data.iter().zip(&golden(61).data).all(|(a, b)| a.to_bits() == b.to_bits()) {
            chained_exact += 1;
        }
        last = Some((out.clone(), golden(61)));
        made.insert(v[61], out);
    }
    let took = started.elapsed();
    if let Some((ours, theirs)) = last {
        let same = ours.data.iter().zip(&theirs.data).filter(|(a, b)| a.to_bits() == b.to_bits()).count();
        println!("chained from the first input: {chained_exact} of {chained} nodes bit-exact; the final mask {}x{}: {same} of {} values identical ({:.1} ms, with the reference data's parsing)", ours.h, ours.w, ours.data.len(), took.as_secs_f64() * 1000.);
    }
}
