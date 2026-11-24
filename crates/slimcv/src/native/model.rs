//! The module's two networks read out of the module file itself: its
//! data holds an archive of models ("SLIM_ARCHIVE_1_0"), each a list of
//! layers with their weights ("SLIM_MODEL_2_0_0"). Nothing of the module
//! runs for this; the file is only read.
//!
//! The first model is the one that finds the caller: a picture of blue,
//! green, red and the mask before in, a mask out. The second looks at a
//! whole frame now and then and gives 208 numbers the first multiplies a
//! layer's channels by.

use anyhow::{bail, ensure, Context as _, Result};

use super::net::{self, Activation, Rows, Tensor};

const ARCHIVE: &[u8; 16] = b"SLIM_ARCHIVE_1_0";
const MODEL: &[u8; 16] = b"SLIM_MODEL_2_0_0";

/// The module's memory as its data segments leave it, read from the
/// WebAssembly file: the archive is spread over many segments there.
fn memory_image(wasm: &[u8]) -> Result<Vec<u8>> {
    ensure!(wasm.len() > 8 && &wasm[..4] == b"\0asm", "the camera module's file is not a WebAssembly module");
    let mut at = 8;
    let mut image = Vec::new();
    while at < wasm.len() {
        let id = wasm[at];
        at += 1;
        let size = read(wasm, &mut at)? as usize;
        let end = at.checked_add(size).filter(|end| *end <= wasm.len()).context("a section of the camera module's file runs past its end")?;
        if id == 11 {
            let mut p = at;
            for _ in 0..read(wasm, &mut p)? {
                match read(wasm, &mut p)? {
                    0 => {
                        // An address as `i32.const n; end`.
                        ensure!(wasm.get(p) == Some(&0x41), "a data segment of the camera module is placed in a way this reader does not know");
                        p += 1;
                        let to = read_signed(wasm, &mut p)? as usize;
                        ensure!(wasm.get(p) == Some(&0x0b), "a data segment of the camera module is placed in a way this reader does not know");
                        p += 1;
                        let len = read(wasm, &mut p)? as usize;
                        let bytes = wasm.get(p..p + len).context("a data segment of the camera module runs past the file's end")?;
                        if image.len() < to + len {
                            image.resize(to + len, 0);
                        }
                        image[to..to + len].copy_from_slice(bytes);
                        p += len;
                    }
                    1 => {
                        let len = read(wasm, &mut p)? as usize;
                        p += len;
                    }
                    kind => bail!("the camera module has a data segment of kind {kind}, which this reader does not know"),
                }
            }
        }
        at = end;
    }
    ensure!(!image.is_empty(), "the camera module's file has no data in it");
    Ok(image)
}

/// An unsigned LEB128 number.
fn read(wasm: &[u8], at: &mut usize) -> Result<u64> {
    let (mut value, mut shift) = (0u64, 0);
    loop {
        let byte = *wasm.get(*at).context("a number in the camera module's file runs past its end")?;
        *at += 1;
        value |= u64::from(byte & 0x7f) << shift;
        shift += 7;
        if byte & 0x80 == 0 {
            return Ok(value);
        }
        ensure!(shift < 64, "a number in the camera module's file is too long");
    }
}

/// A signed LEB128 number.
fn read_signed(wasm: &[u8], at: &mut usize) -> Result<i64> {
    let (mut value, mut shift) = (0i64, 0);
    loop {
        let byte = *wasm.get(*at).context("a number in the camera module's file runs past its end")?;
        *at += 1;
        value |= i64::from(byte & 0x7f) << shift;
        shift += 7;
        if byte & 0x80 == 0 {
            if shift < 64 && byte & 0x40 != 0 {
                value -= 1 << shift;
            }
            return Ok(value);
        }
        ensure!(shift < 64, "a number in the camera module's file is too long");
    }
}

/// Where a layer takes a picture from.
#[derive(Clone, Copy, Debug, PartialEq)]
enum From {
    Layer(usize),
    /// One of the pictures the model is given.
    Given(usize),
}

#[derive(Debug)]
enum Kind {
    Conv1x1,
    Conv1x1Few,
    ToMask,
    Depthwise,
    DepthwiseStride2,
    Conv3x3Stride2,
    Add,
    Concat,
    Nearest,
    Mean,
    GlobalMean,
    Scale,
    /// A clamp the layer before has taken into itself: its picture is
    /// that layer's.
    Same,
}

#[derive(Debug)]
struct Layer {
    kind: Kind,
    from: From,
    other: Option<From>,
    cout: usize,
    act: Activation,
    weights: Vec<f32>,
    bias: Vec<f32>,
    /// A 1x1 convolution's weights as its kernel takes them.
    rows: Option<Rows>,
}

/// One network: its layers in the order they run.
#[derive(Debug)]
pub struct Model {
    layers: Vec<Layer>,
    given: usize,
    out: usize,
    /// For each layer, the last layer that reads its picture.
    last_read: Vec<usize>,
}

/// The two networks the camera's background runs on.
#[derive(Debug)]
pub struct Models {
    /// Finds the caller.
    pub caller: Model,
    /// Looks at the whole frame, for the first.
    pub scene: Model,
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn int(&mut self) -> Result<i32> {
        let b = self.bytes.get(self.at..self.at + 4).context("a model in the camera module's file is cut short")?;
        self.at += 4;
        Ok(i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn count(&mut self, most: usize, what: &str) -> Result<usize> {
        let n = self.int()?;
        usize::try_from(n).ok().filter(|n| *n <= most).with_context(|| format!("a model in the camera module's file says {n} for {what}, which cannot be right"))
    }

    /// A list of numbers: how many, how wide each, and them; none at all
    /// is said with a count of nothing.
    fn floats(&mut self) -> Result<Vec<f32>> {
        let n = self.count(1 << 26, "a layer's weights")?;
        if n == 0 {
            return Ok(Vec::new());
        }
        ensure!(self.int()? == 32, "a model in the camera module's file keeps its weights in a width this reader does not know");
        let b = self.bytes.get(self.at..self.at + n * 4).context("a model in the camera module's file is cut short")?;
        self.at += n * 4;
        Ok(b.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect())
    }
}

impl Model {
    fn parse(bytes: &[u8]) -> Result<Self> {
        ensure!(bytes.get(..16) == Some(MODEL.as_slice()), "a model in the camera module's file is of a kind this reader does not know");
        let mut r = Reader { bytes, at: 16 };
        let count = r.count(1000, "its layers")?;
        let given = r.count(1000, "its inputs")?;
        ensure!(r.count(1000, "its outputs")? == 1, "a model in the camera module's file has more than one output");
        r.at += 12;
        let from = |n: i32| -> Result<From> {
            match usize::try_from(n) {
                Ok(layer) => Ok(From::Layer(layer)),
                Err(_) => usize::try_from(given as i32 + n).map(From::Given).ok().with_context(|| format!("a layer of a model in the camera module's file reads from input {n} of {given}")),
            }
        };
        let mut layers: Vec<Layer> = Vec::with_capacity(count);
        for index in 0..count {
            let mut f = [0i32; 16];
            for v in &mut f {
                *v = r.int()?;
            }
            let [kind, _, _, in1, in2, cout, cin, kh, _, stride, _, _, _, groups, act, _] = f;
            let unknown = || format!("layer {index} of a model in the camera module's file is of a shape this port does not know: {f:?}");
            let size = |n: i32| usize::try_from(n).ok().filter(|n| (1..=4096).contains(n)).with_context(unknown);
            let (cout, cin, groups) = (size(cout)?, size(cin)?, size(groups)?);
            let (weights, bias) = if kind == 13 {
                let limits = r.floats()?;
                ensure!(r.int()? == 0, unknown());
                (limits, Vec::new())
            } else {
                (r.floats()?, r.floats()?)
            };
            let act = match act {
                0 => Activation::None,
                2 => Activation::Sigmoid,
                3 => Activation::Relu,
                _ => bail!(unknown()),
            };
            let (kind, weights, other) = match kind {
                0 => {
                    let depthwise = groups == cin && cin == cout && cin > 1;
                    let conv = match (kh, stride, groups) {
                        (1, 1, 1) if cout == 1 && act == Activation::Sigmoid => Kind::ToMask,
                        (1, 1, 1) if cin % 4 == 0 => Kind::Conv1x1,
                        (1, 1, 1) if cin < 4 => Kind::Conv1x1Few,
                        (3, 1, _) if depthwise => Kind::Depthwise,
                        (3, 2, _) if depthwise => Kind::DepthwiseStride2,
                        (3, 2, 1) if cin == 4 => Kind::Conv3x3Stride2,
                        _ => bail!(unknown()),
                    };
                    ensure!(weights.len() == cout * (cin / groups) * if kh == 3 { 9 } else { 1 } && bias.len() == cout, unknown());
                    // The file keeps a 3x3 kernel a channel at a time, the
                    // kernels here take it a tap at a time.
                    let weights = match conv {
                        Kind::Depthwise | Kind::DepthwiseStride2 => (0..9).flat_map(|tap| (0..cin).map(move |c| c * 9 + tap)).map(|i| weights[i]).collect(),
                        Kind::Conv3x3Stride2 => (0..cout).flat_map(|o| (0..9).flat_map(move |tap| (0..cin).map(move |c| (o * cin + c) * 9 + tap))).map(|i| weights[i]).collect(),
                        _ => weights,
                    };
                    (conv, weights, None)
                }
                3 => (Kind::Add, weights, Some(from(in2)?)),
                5 => (Kind::Concat, weights, Some(from(in2)?)),
                8 => (Kind::Mean, weights, None),
                9 => (Kind::GlobalMean, weights, None),
                13 => {
                    // A clamp is taken into the layer it follows.
                    let From::Layer(before) = from(in1)? else { bail!(unknown()) };
                    let [lo, hi] = weights[..] else { bail!(unknown()) };
                    let layer = layers.get_mut(before).filter(|layer| layer.act == Activation::None && !matches!(layer.kind, Kind::Same)).with_context(unknown)?;
                    layer.act = Activation::Clamp(lo, hi);
                    (Kind::Same, Vec::new(), None)
                }
                14 => (Kind::Nearest, weights, None),
                21 => (Kind::Scale, weights, Some(from(in2)?)),
                _ => bail!(unknown()),
            };
            let from = from(in1)?;
            for from in [Some(from), other].into_iter().flatten() {
                ensure!(!matches!(from, From::Layer(n) if n >= index), unknown());
            }
            let rows = matches!(kind, Kind::Conv1x1).then(|| Rows::new(&weights, cout, cin));
            layers.push(Layer { kind, from, other, cout, act, weights, bias, rows });
        }
        // After the layers, what the model is given and what it gives:
        // 40 bytes each, the layer an output comes from after its name.
        r.at += given * 40 + 8;
        let out = r.count(count - 1, "its output's layer")?;
        let mut model = Self { layers, given, out, last_read: vec![0; count] };
        for index in 0..count {
            let layer = &model.layers[index];
            for from in [Some(layer.from), layer.other].into_iter().flatten() {
                if let (From::Layer(n), false) = (from, matches!(layer.kind, Kind::Same)) {
                    let made_by = model.maker(n);
                    model.last_read[made_by] = index;
                }
            }
        }
        let kept = model.maker(out);
        model.last_read[kept] = usize::MAX;
        Ok(model)
    }

    /// The model's answer to `given`, the pictures it takes in order.
    pub fn run(&self, given: &[&Tensor]) -> Result<Tensor> {
        ensure!(given.len() == self.given, "a model of the camera module takes {} pictures and was given {}", self.given, given.len());
        let mut made: Vec<Option<Tensor>> = Vec::with_capacity(self.layers.len());
        for (index, layer) in self.layers.iter().enumerate() {
            let picture = |from: From| self.picture(&made, given, from).with_context(|| format!("layer {index} of a model of the camera module reads a picture that was not made"));
            let input = picture(layer.from)?;
            let other = layer.other.map(picture).transpose()?;
            let (w, b, act) = (&layer.weights[..], &layer.bias[..], layer.act);
            let out = match (&layer.kind, other) {
                (Kind::Same, _) => None,
                (Kind::Conv1x1, _) => Some(match &layer.rows {
                    Some(rows) => net::conv1x1_rows(input, rows, b, act),
                    None => net::conv1x1(input, w, b, layer.cout, act),
                }),
                (Kind::Conv1x1Few, _) => Some(net::conv1x1_few(input, w, b, layer.cout, act)),
                (Kind::ToMask, _) => Some(net::conv1x1_to_mask(input, w, b[0])),
                (Kind::Depthwise, _) => Some(net::depthwise3x3(input, w, b, act)),
                (Kind::DepthwiseStride2, _) => Some(net::depthwise3x3_stride2(input, w, b, act)),
                (Kind::Conv3x3Stride2, _) => Some(net::conv3x3_stride2(input, w, b, layer.cout, act)),
                (Kind::Nearest, _) => Some(net::upsample_nearest(input)),
                (Kind::Mean, _) => Some(net::upsample_mean(input, act)),
                (Kind::GlobalMean, _) => Some(net::global_mean(input)),
                (Kind::Add, Some(other)) => Some(net::add(input, other, act)),
                (Kind::Concat, Some(other)) => Some(net::concat(input, other)),
                (Kind::Scale, Some(other)) => Some(net::scale_channels(input, other, act)),
                (Kind::Add | Kind::Concat | Kind::Scale, None) => bail!("layer {index} of a model of the camera module has one picture where it takes two"),
            };
            made.push(out);
            // A picture nothing later reads gives its memory to the next.
            for from in [Some(layer.from), layer.other].into_iter().flatten() {
                if let From::Layer(n) = from {
                    let n = self.maker(n);
                    if self.last_read[n] == index {
                        if let Some(done) = made[n].take() {
                            done.done();
                        }
                    }
                }
            }
        }
        let out = self.maker(self.out);
        made.swap_remove(out).context("a model of the camera module made no answer")
    }

    /// The layer whose picture layer `n`'s is: itself, or the one a clamp
    /// was taken into.
    fn maker(&self, mut n: usize) -> usize {
        while let (Kind::Same, From::Layer(before)) = (&self.layers[n].kind, self.layers[n].from) {
            n = before;
        }
        n
    }

    fn picture<'a>(&self, made: &'a [Option<Tensor>], given: &[&'a Tensor], from: From) -> Option<&'a Tensor> {
        match from {
            From::Given(n) => given.get(n).copied(),
            From::Layer(n) => made[self.maker(n)].as_ref(),
        }
    }
}

impl Models {
    /// Read from the module's file (`module.wasm` of the pack).
    pub fn read(wasm: &[u8]) -> Result<Self> {
        let image = memory_image(wasm)?;
        // The archive's name is in the module's text too, as a plain
        // string; the archive itself is the one a model follows where it
        // says its first is.
        let mut found = None;
        for at in image.windows(16).enumerate().filter(|(_, w)| *w == ARCHIVE.as_slice()).map(|(at, _)| at) {
            let mut r = Reader { bytes: &image[at..], at: 16 };
            let (Ok(count), Ok(first)) = (r.int(), r.int()) else { continue };
            if count == 2 && usize::try_from(first).is_ok_and(|first| image.get(at + first..at + first + 16) == Some(MODEL.as_slice())) {
                found = Some(at);
            }
        }
        let at = found.context("the camera module's file has no archive of models where one was looked for: it is not the build this port was written from")?;
        let mut r = Reader { bytes: &image[at..], at: 20 };
        let mut model = || -> Result<Model> {
            let (from, len) = (r.count(1 << 28, "a model's place")?, r.count(1 << 28, "a model's length")?);
            Model::parse(image.get(at + from..at + from + len).context("a model in the camera module's file runs past the file's data")?)
        };
        let (caller, scene) = (model()?, model()?);
        ensure!(caller.given == 2 && scene.given == 1, "the models in the camera module's file take {} and {} pictures, not the two and one this port was written for", caller.given, scene.given);
        Ok(Self { caller, scene })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ints(values: &[i32]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    fn floats(values: &[f32]) -> Vec<u8> {
        let mut bytes = ints(&[values.len() as i32, 32]);
        bytes.extend(values.iter().flat_map(|v| v.to_le_bytes()));
        bytes
    }

    /// A model of one 1x1 convolution of four channels, doubled, and the
    /// clamp to 0..1 that follows it.
    fn doubling() -> Vec<u8> {
        let mut bytes = MODEL.to_vec();
        bytes.extend(ints(&[2, 1, 1, 0, 0, 220930]));
        bytes.extend(ints(&[0, 0, 0, -1, -1, 4, 4, 1, 1, 1, 1, 0, 0, 1, 0, 0]));
        let twice: Vec<f32> = (0..16).map(|i| if i % 5 == 0 { 2.0 } else { 0.0 }).collect();
        bytes.extend(floats(&twice));
        bytes.extend(floats(&[0.0; 4]));
        bytes.extend(ints(&[13, 0, 1, 0, -1, 4, 4, 0, 0, 0, 0, 0, 0, 1, 0, 0]));
        bytes.extend(floats(&[0.0, 1.0]));
        bytes.extend(ints(&[0]));
        // What it is given, then what it gives: the clamp's picture.
        bytes.extend(ints(&[0, 0, -1, 2, 1, 4, 1, 16, 16, 0]));
        bytes.extend(ints(&[0, 0, 1, 2, 1, 4, 0, 0, 0, 0]));
        bytes
    }

    #[test]
    fn a_model_runs_with_its_clamp_taken_into_the_layer_before() {
        let model = Model::parse(&doubling()).expect("a model");
        let given = Tensor { h: 1, w: 2, c: 4, data: vec![0.1, 0.2, 0.3, 0.4, 0.6, -0.5, 0.25, 0.0] };
        let out = model.run(&[&given]).expect("an answer");
        assert_eq!(out.data, [0.2, 0.4, 0.6, 0.8, 1.0, 0.0, 0.5, 0.0]);
        assert!(model.run(&[]).is_err(), "it takes one picture");
    }

    #[test]
    fn a_layer_of_a_shape_not_known_is_refused_by_its_number() {
        let mut bytes = doubling();
        // A 5x5 kernel where the 1x1 was.
        bytes[16 + 24 + 7 * 4] = 5;
        let error = format!("{:#}", Model::parse(&bytes).expect_err("no such kernel"));
        assert!(error.contains("layer 0") && error.contains("does not know"), "{error}");
    }

    #[test]
    fn data_segments_land_at_their_addresses() {
        let mut wasm = b"\0asm\x01\0\0\0".to_vec();
        // The data section: two segments, at 5 and at 300 (a two-byte address).
        let body = [&[2u8][..], &[0, 0x41, 5, 0x0b, 3, 7, 8, 9], &[0, 0x41, 0xac, 0x02, 0x0b, 2, 1, 2]].concat();
        wasm.extend([11, body.len() as u8]);
        wasm.extend(body);
        let image = memory_image(&wasm).expect("an image");
        assert_eq!(image.len(), 302);
        assert_eq!((&image[5..8], &image[300..]), (&[7u8, 8, 9][..], &[1u8, 2][..]));
        assert!(memory_image(b"not a module").is_err());
    }

    #[test]
    fn a_file_without_the_archive_says_it_is_another_build() {
        let wasm = [&b"\0asm\x01\0\0\0"[..], &[11, 10, 1, 0, 0x41, 0, 0x0b, 4, 1, 2, 3, 4]].concat();
        let error = format!("{:#}", Models::read(&wasm).expect_err("no archive"));
        assert!(error.contains("not the build"), "{error}");
    }
}
