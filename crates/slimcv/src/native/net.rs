//! The network's kernels, each adding in the order the module's own code
//! does, so a result is the module's to the last bit.

use wide::f32x4;

/// Four values handled together, as the module's 128-bit lanes are.
type Lanes = [f32; 4];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Activation {
    None,
    /// `x max x*slope`.
    Leaky(f32),
    Sigmoid,
    Relu,
    /// To `lo..=hi`: the smaller of x and hi, then the larger of that and lo.
    Clamp(f32, f32),
}

impl Activation {
    pub fn of(kind: i32, lo: f32, hi: f32) -> Self {
        match kind {
            1 => Activation::Leaky(lo),
            2 => Activation::Sigmoid,
            3 => Activation::Relu,
            4 => Activation::Clamp(lo, hi),
            _ => Activation::None,
        }
    }

    /// Every value of `values` through it.
    pub fn over(self, values: &mut [f32]) {
        match self {
            Activation::None => {}
            Activation::Clamp(lo, hi) => {
                for v in values {
                    let x = if *v < hi { *v } else { hi };
                    *v = if lo < x { x } else { lo };
                }
            }
            Activation::Relu => {
                for v in values {
                    *v = if *v > 0. { *v } else { 0. };
                }
            }
            other => {
                for v in values {
                    *v = other.apply(*v);
                }
            }
        }
    }

    #[inline]
    pub fn apply(self, x: f32) -> f32 {
        match self {
            Activation::None => x,
            Activation::Leaky(slope) => if x > x * slope { x } else { x * slope },
            Activation::Sigmoid => 1. / ((-x).exp() + 1.),
            Activation::Relu => if x > 0. { x } else { 0. },
            Activation::Clamp(lo, hi) => {
                let x = if x < hi { x } else { hi };
                if lo < x { x } else { lo }
            }
        }
    }
}

/// A picture of values: `h` rows of `w` pixels of `c` channels.
#[derive(Clone, Debug, Default)]
pub struct Tensor {
    pub h: usize,
    pub w: usize,
    pub c: usize,
    pub data: Vec<f32>,
}

thread_local! {
    /// Pictures done with, kept for the next ones' values: a network's
    /// layers make tens of megabytes of them a frame, and fresh memory for
    /// each cost more than the arithmetic.
    static SPARE: std::cell::RefCell<Vec<Vec<f32>>> = const { std::cell::RefCell::new(Vec::new()) };
}

impl Tensor {
    pub fn new(h: usize, w: usize, c: usize) -> Self {
        let mut data = SPARE.with_borrow_mut(|spare| spare.pop()).unwrap_or_default();
        data.clear();
        data.resize(h * w * c, 0.);
        Self { h, w, c, data }
    }

    /// Give the picture's memory back for another to use.
    pub fn done(self) {
        SPARE.with_borrow_mut(|spare| {
            if spare.len() < 64 {
                spare.push(self.data);
            }
        });
    }
}

/// The lane sums of `weights . input`: lane j holds channels j, j+4,
/// j+8.. added in rising order. Both are whole fours of channels.
#[inline(always)]
fn lane_dot(weights: &[f32], input: &[f32]) -> Lanes {
    let mut fours = weights.chunks_exact(4).zip(input.chunks_exact(4));
    let mut acc = [0f32; 4];
    if let Some((w, x)) = fours.next() {
        for j in 0..4 {
            acc[j] = w[j] * x[j];
        }
    }
    for (w, x) in fours {
        for j in 0..4 {
            acc[j] = w[j] * x[j] + acc[j];
        }
    }
    acc
}

/// A 1x1 convolution's weights laid out for the kernel: four outputs'
/// rows side by side, a four of channels at a time, so that a pixel's
/// channels are read once for the four of them.
#[derive(Clone, Debug)]
pub struct Rows {
    cin: usize,
    cout: usize,
    /// For each four outputs, for each four channels: the four rows' weights.
    fours: Vec<f32>,
    /// The rows left over, as they came.
    rest: Vec<f32>,
}

impl Rows {
    /// From `cout` rows of `cin` weights (a whole number of fours of channels).
    pub fn new(weights: &[f32], cout: usize, cin: usize) -> Self {
        let whole = cout / 4 * 4;
        let mut fours = Vec::with_capacity(whole * cin);
        for group in weights[..whole * cin].chunks_exact(4 * cin) {
            for four in 0..cin / 4 {
                for row in group.chunks_exact(cin) {
                    fours.extend_from_slice(&row[four * 4..][..4]);
                }
            }
        }
        Self { cin, cout, fours, rest: weights[whole * cin..cout * cin].to_vec() }
    }
}

/// A 1x1 convolution: `weights` is `cout` rows of `cin`.
pub fn conv1x1(input: &Tensor, weights: &[f32], bias: &[f32], cout: usize, act: Activation) -> Tensor {
    conv1x1_rows(input, &Rows::new(weights, cout, input.c), bias, act)
}

/// A 1x1 convolution with its weights laid out beforehand.
pub fn conv1x1_rows(input: &Tensor, rows: &Rows, bias: &[f32], act: Activation) -> Tensor {
    let (cin, cout) = (rows.cin, rows.cout);
    let positions = input.h * input.w;
    let mut out = Tensor::new(input.h, input.w, cout);
    let odd = positions & 1;
    // The first of a pair adds its halves and then the bias; a position
    // alone, and the second of a pair, the bias between them.
    let finish = |lanes: Lanes, bias: f32, first_of_pair: bool| {
        let (even, odd_half) = (lanes[0] + lanes[1], lanes[2] + lanes[3]);
        if first_of_pair { (even + odd_half) + bias } else { (odd_half + bias) + even }
    };
    for (p, (x, made)) in input.data.chunks_exact(cin).zip(out.data.chunks_exact_mut(cout)).enumerate() {
        let first_of_pair = p >= odd && (p - odd) % 2 == 0;
        let groups = rows.fours.chunks_exact(4 * cin).zip(made.chunks_exact_mut(4)).zip(bias.chunks_exact(4));
        for ((weights, made), bias) in groups {
            // Sixteen weights (four outputs' for four channels) and the
            // four channels, as whole arrays so that each four is one load.
            let part = |w: &[f32; 16], at: usize| f32x4::new([w[at], w[at + 1], w[at + 2], w[at + 3]]);
            let mut fours = weights.chunks_exact(16).zip(x.chunks_exact(4)).filter_map(|(w, x)| Some((<&[f32; 16]>::try_from(w).ok()?, f32x4::new(*<&[f32; 4]>::try_from(x).ok()?))));
            let Some((w, first)) = fours.next() else { continue };
            let mut acc = [part(w, 0) * first, part(w, 4) * first, part(w, 8) * first, part(w, 12) * first];
            for (w, x) in fours {
                acc[0] = part(w, 0) * x + acc[0];
                acc[1] = part(w, 4) * x + acc[1];
                acc[2] = part(w, 8) * x + acc[2];
                acc[3] = part(w, 12) * x + acc[3];
            }
            for ((value, lanes), bias) in made.iter_mut().zip(acc).zip(bias) {
                *value = finish(lanes.to_array(), *bias, first_of_pair);
            }
        }
        let whole = cout / 4 * 4;
        for ((value, row), bias) in made[whole..].iter_mut().zip(rows.rest.chunks_exact(cin)).zip(&bias[whole..]) {
            *value = finish(lane_dot(row, x), *bias, first_of_pair);
        }
    }
    act.over(&mut out.data);
    out
}

/// A 3x3 depthwise convolution, one pixel of nothing around the picture.
/// `weights` is `[ky][kx][channel]`.
pub fn depthwise3x3(input: &Tensor, weights: &[f32], bias: &[f32], act: Activation) -> Tensor {
    let (h, w, c) = (input.h, input.w, input.c);
    let mut out = Tensor::new(h, w, c);
    // A pixel's channels, and a tap's weights for them: every channel is
    // summed alike, so a pixel is done a tap at a time across them all.
    let x = |row: usize, col: usize| &input.data[(row * w + col) * c..][..c];
    let k = |ky: usize, kx: usize| &weights[(ky * 3 + kx) * c..][..c];
    let (top, last) = (0, h - 1);
    for row in 0..h {
        let (above, below) = (row > top, row < last);
        let line = &mut out.data[row * w * c..][..w * c];
        // The column to the left's share of a middle row's pixel, made a
        // column early.
        let mut left = vec![0f32; c];
        let column = |col: usize, left: &mut [f32]| {
            for ch in 0..c {
                left[ch] = (x(row, col)[ch] * k(1, 0)[ch] + x(row - 1, col)[ch] * k(0, 0)[ch]) + x(row + 1, col)[ch] * k(2, 0)[ch];
            }
        };
        for col in 0..w {
            let made = &mut line[col * c..][..c];
            let (before, after) = (col > 0, col + 1 < w);
            // What the pixel is begun with, then the taps that follow in
            // the order they are added.
            let mut taps: [Option<(usize, usize)>; 8] = [None; 8];
            let mut n = 0;
            let mut then = |ky: usize, kx: usize| {
                taps[n] = Some((ky, kx));
                n += 1;
            };
            if above && below && before {
                // A middle row past its first pixel: the column to the
                // left first, whole.
                for ch in 0..c {
                    made[ch] = left[ch] + bias[ch];
                }
                then(0, 1);
                if after {
                    then(0, 2);
                }
                then(1, 1);
                if after {
                    then(1, 2);
                }
                then(2, 1);
                if after {
                    then(2, 2);
                }
            } else {
                // The first tap there is, with the bias, then the rest
                // as they are read.
                let all = [(0, 0), (0, 1), (0, 2), (1, 0), (1, 1), (1, 2), (2, 0), (2, 1), (2, 2)];
                let mut there = all.into_iter().filter(|(ky, kx)| (*ky != 0 || above) && (*ky != 2 || below) && (*kx != 0 || before) && (*kx != 2 || after));
                if let Some((ky, kx)) = there.next() {
                    let (pixel, tap) = (x(row + ky - 1, col + kx - 1), k(ky, kx));
                    for ch in 0..c {
                        made[ch] = pixel[ch] * tap[ch] + bias[ch];
                    }
                }
                for (ky, kx) in there {
                    then(ky, kx);
                }
            }
            for (ky, kx) in taps.into_iter().flatten() {
                let (pixel, tap) = (x(row + ky - 1, col + kx - 1), k(ky, kx));
                for ch in 0..c {
                    made[ch] += pixel[ch] * tap[ch];
                }
            }
            if above && below && after {
                column(col, &mut left);
            }
        }
    }
    act.over(&mut out.data);
    out
}

/// A 3x3 depthwise convolution taking every second pixel each way: an
/// output pixel is centred on an odd row and column, and nothing is
/// below the last row or right of the last column.
pub fn depthwise3x3_stride2(input: &Tensor, weights: &[f32], bias: &[f32], act: Activation) -> Tensor {
    let (h, w, c) = (input.h, input.w, input.c);
    let mut out = Tensor::new(h / 2, w / 2, c);
    let ow = w / 2;
    let x = |row: usize, col: usize| &input.data[(row * w + col) * c..][..c];
    let k = |ky: usize, kx: usize| &weights[(ky * 3 + kx) * c..][..c];
    for j in 0..h / 2 {
        let d = 2 * j + 1;
        let below = d + 1 < h;
        for i in 0..ow {
            let col = 2 * i + 1;
            let right = col + 1 < w;
            let made = &mut out.data[(j * ow + i) * c..][..c];
            let (pixel, tap) = (x(d - 1, col - 1), k(0, 0));
            for ch in 0..c {
                made[ch] = pixel[ch] * tap[ch] + bias[ch];
            }
            let rest = [(0, 1), (0, 2), (1, 0), (1, 1), (1, 2), (2, 0), (2, 1), (2, 2)];
            for (ky, kx) in rest.into_iter().filter(|(ky, kx)| (*ky != 2 || below) && (*kx != 2 || right)) {
                let (pixel, tap) = (x(d + ky - 1, col + kx - 1), k(ky, kx));
                for ch in 0..c {
                    made[ch] += pixel[ch] * tap[ch];
                }
            }
        }
    }
    act.over(&mut out.data);
    out
}

/// Two pictures added value by value.
pub fn add(a: &Tensor, b: &Tensor, act: Activation) -> Tensor {
    // (The module adds its second input to its first: `b + a`.)
    let mut out = Tensor::new(a.h, a.w, a.c);
    for ((out, x), y) in out.data.iter_mut().zip(&a.data).zip(&b.data) {
        *out = y + x;
    }
    act.over(&mut out.data);
    out
}

/// Each pixel's channels of `a`, then of `b`.
pub fn concat(a: &Tensor, b: &Tensor) -> Tensor {
    let mut out = Tensor::new(a.h, a.w, a.c + b.c);
    for p in 0..a.h * a.w {
        let at = p * (a.c + b.c);
        out.data[at..at + a.c].copy_from_slice(&a.data[p * a.c..(p + 1) * a.c]);
        out.data[at + a.c..at + a.c + b.c].copy_from_slice(&b.data[p * b.c..(p + 1) * b.c]);
    }
    out
}

/// Each pixel repeated to a 2x2 block.
pub fn upsample_nearest(input: &Tensor) -> Tensor {
    let (h, w, c) = (input.h, input.w, input.c);
    let mut out = Tensor::new(h * 2, w * 2, c);
    for row in 0..h * 2 {
        for col in 0..w * 2 {
            let from = ((row / 2) * w + col / 2) * c;
            let to = (row * w * 2 + col) * c;
            out.data[to..to + c].copy_from_slice(&input.data[from..from + c]);
        }
    }
    out
}

/// The module's own sigmoid: the exponential by a short polynomial.
#[inline]
pub fn sigmoid(x: f32) -> f32 {
    const J: f32 = f32::from_bits(0x3f0e_147b);
    const K: f32 = f32::from_bits(0x3e12_6e98);
    let a = x.abs();
    let s = a * a;
    let p = (1. + a) + ((s * K) + J) * s;
    let e = if x <= 0. { p } else { 1. / p };
    1. / (e + 1.)
}

/// The last 1x1 convolution, to one channel, and the sigmoid over it.
pub fn conv1x1_to_mask(input: &Tensor, weights: &[f32], bias: f32) -> Tensor {
    let cin = input.c;
    let mut out = Tensor::new(input.h, input.w, 1);
    for (p, value) in out.data.iter_mut().enumerate() {
        let lanes = lane_dot(weights, &input.data[p * cin..(p + 1) * cin]);
        *value = sigmoid(((lanes[2] + lanes[3]) + bias) + (lanes[0] + lanes[1]));
    }
    out
}

/// Twice the size each way: a pixel between two is their mean, and the
/// last column and row repeat the ones before them.
pub fn upsample_mean(input: &Tensor, act: Activation) -> Tensor {
    let (h, w, c) = (input.h, input.w, input.c);
    let mut out = Tensor::new(h * 2, w * 2, c);
    let ow = w * 2;
    for row in 0..h {
        for col in 0..w {
            for ch in 0..c {
                let here = input.data[(row * w + col) * c + ch];
                out.data[(row * 2 * ow + col * 2) * c + ch] = here;
                out.data[(row * 2 * ow + col * 2 + 1) * c + ch] = if col + 1 < w { (here + input.data[(row * w + col + 1) * c + ch]) * 0.5 } else { here };
            }
        }
    }
    for row in 0..h {
        for i in 0..ow * c {
            let this = out.data[row * 2 * ow * c + i];
            out.data[(row * 2 + 1) * ow * c + i] = if row + 1 < h { (out.data[(row * 2 + 2) * ow * c + i] + this) * 0.5 } else { this };
        }
    }
    for v in &mut out.data {
        *v = act.apply(*v);
    }
    out
}

/// Each channel multiplied by its factor (`scale` is one pixel).
pub fn scale_channels(input: &Tensor, scale: &Tensor, act: Activation) -> Tensor {
    let c = input.c;
    let mut out = Tensor::new(input.h, input.w, c);
    for (out, pixel) in out.data.chunks_exact_mut(c).zip(input.data.chunks_exact(c)) {
        for ((out, x), by) in out.iter_mut().zip(pixel).zip(&scale.data) {
            *out = x * by;
        }
    }
    act.over(&mut out.data);
    out
}

/// A 1x1 convolution of a picture of fewer than four channels: each
/// output the bias and then a channel at a time. `weights` is `cout`
/// rows of the picture's channels.
pub fn conv1x1_few(input: &Tensor, weights: &[f32], bias: &[f32], cout: usize, act: Activation) -> Tensor {
    let cin = input.c;
    let mut out = Tensor::new(input.h, input.w, cout);
    for (pixel, made) in input.data.chunks_exact(cin).zip(out.data.chunks_exact_mut(cout)) {
        for (o, value) in made.iter_mut().enumerate() {
            let row = &weights[o * cin..][..cin];
            *value = act.apply(pixel.iter().zip(row).fold(bias[o], |sum, (x, k)| x * k + sum));
        }
    }
    out
}

/// A full 3x3 convolution of a four-channel picture taking every second
/// pixel each way: an output pixel is centred on an odd row and column,
/// and nothing is below the last row or right of the last column.
/// `weights` is `[output][ky][kx][channel]`.
pub fn conv3x3_stride2(input: &Tensor, weights: &[f32], bias: &[f32], cout: usize, act: Activation) -> Tensor {
    let (h, w) = (input.h, input.w);
    let mut out = Tensor::new(h / 2, w / 2, cout);
    let at = |row: usize, col: usize| -> Lanes {
        let p = &input.data[(row * w + col) * 4..][..4];
        [p[0], p[1], p[2], p[3]]
    };
    for row in 0..h / 2 {
        for col in 0..w / 2 {
            let (y, x) = (2 * row + 1, 2 * col + 1);
            let (below, right) = (y + 1 < h, x + 1 < w);
            let (top, mid) = ([at(y - 1, x - 1), at(y - 1, x)], [at(y, x - 1), at(y, x)]);
            for o in 0..cout {
                let k = |ky: usize, kx: usize, j: usize| weights[((o * 9) + ky * 3 + kx) * 4 + j];
                let mut lanes = [0f32; 4];
                for (j, lane) in lanes.iter_mut().enumerate() {
                    // Where the window is whole the row above goes in
                    // middle first; at an edge everything goes in as it
                    // is read, onto nothing.
                    *lane = match (below, right) {
                        (true, true) => {
                            let (top_right, mid_right, low) = (at(y - 1, x + 1), at(y, x + 1), [at(y + 1, x - 1), at(y + 1, x), at(y + 1, x + 1)]);
                            let sum = (top[1][j] * k(0, 1, j) + top[0][j] * k(0, 0, j)) + top_right[j] * k(0, 2, j);
                            let sum = ((k(1, 0, j) * mid[0][j] + sum) + k(1, 1, j) * mid[1][j]) + k(1, 2, j) * mid_right[j];
                            ((k(2, 0, j) * low[0][j] + sum) + k(2, 1, j) * low[1][j]) + k(2, 2, j) * low[2][j]
                        }
                        (true, false) => {
                            let low = [at(y + 1, x - 1), at(y + 1, x)];
                            (((((k(0, 0, j) * top[0][j] + 0.0) + k(0, 1, j) * top[1][j]) + k(1, 0, j) * mid[0][j]) + k(1, 1, j) * mid[1][j]) + k(2, 0, j) * low[0][j]) + k(2, 1, j) * low[1][j]
                        }
                        (false, true) => {
                            let (top_right, mid_right) = (at(y - 1, x + 1), at(y, x + 1));
                            (((((k(0, 0, j) * top[0][j] + 0.0) + k(0, 1, j) * top[1][j]) + k(0, 2, j) * top_right[j]) + k(1, 0, j) * mid[0][j]) + k(1, 1, j) * mid[1][j]) + k(1, 2, j) * mid_right[j]
                        }
                        (false, false) => (((k(0, 0, j) * top[0][j] + 0.0) + k(0, 1, j) * top[1][j]) + k(1, 0, j) * mid[0][j]) + k(1, 1, j) * mid[1][j],
                    };
                }
                out.data[(row * (w / 2) + col) * cout + o] = act.apply(((lanes[2] + lanes[3]) + bias[o]) + (lanes[0] + lanes[1]));
            }
        }
    }
    out
}

/// One pixel for the whole picture: each channel's mean, its values
/// added in reading order.
pub fn global_mean(input: &Tensor) -> Tensor {
    let c = input.c;
    let share = 1.0f32 / (input.w as f32 * input.h as f32);
    let mut out = Tensor::new(1, 1, c);
    for pixel in input.data.chunks_exact(c) {
        for (sum, x) in out.data.iter_mut().zip(pixel) {
            *sum = x + *sum;
        }
    }
    for sum in &mut out.data {
        *sum *= share;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(h: usize, w: usize, c: usize) -> Tensor {
        Tensor { h, w, c, data: (0..h * w * c).map(|i| (i % 13) as f32 * 0.25 - 1.0).collect() }
    }

    #[test]
    fn a_1x1_convolution_is_a_weighted_sum_of_each_pixels_channels() {
        let input = picture(2, 3, 4);
        let weights = [1.0, 0.0, 0.0, 0.0, 0.5, 0.5, 0.5, 0.5, 0.0, 0.0, 0.0, -1.0, 2.0, 0.0, 1.0, 0.0];
        let out = conv1x1(&input, &weights, &[0.0, 1.0, 0.0, 0.0], 4, Activation::None);
        for p in 0..6 {
            let x = &input.data[p * 4..p * 4 + 4];
            assert_eq!(out.data[p * 4], x[0]);
            assert_eq!(out.data[p * 4 + 1], (x[0] + x[1] + x[2] + x[3]) * 0.5 + 1.0);
            assert_eq!(out.data[p * 4 + 2], -x[3]);
            assert_eq!(out.data[p * 4 + 3], 2.0 * x[0] + x[2]);
        }
        // Held to its range where an activation says so.
        let clamped = conv1x1(&input, &weights, &[0.0; 4], 4, Activation::Clamp(0.0, 0.5));
        assert!(clamped.data.iter().all(|v| (0.0..=0.5).contains(v)));
    }

    #[test]
    fn a_depthwise_convolution_with_only_its_centre_set_is_the_picture() {
        let input = picture(4, 5, 2);
        let mut weights = vec![0.0; 18];
        weights[4 * 2] = 1.0;
        weights[4 * 2 + 1] = 1.0;
        assert_eq!(depthwise3x3(&input, &weights, &[0.0, 0.0], Activation::None).data, input.data);
        // Taking every second pixel, the centre is the odd rows and columns.
        let half = depthwise3x3_stride2(&input, &weights, &[0.0, 0.0], Activation::None);
        assert_eq!((half.h, half.w), (2, 2));
        assert_eq!(half.data[0], input.data[(5 + 1) * 2]);
        assert_eq!(half.data[(2 + 1) * 2 + 1], input.data[(3 * 5 + 3) * 2 + 1]);
    }

    #[test]
    fn pictures_are_joined_doubled_and_scaled() {
        let (a, b) = (picture(2, 2, 2), picture(2, 2, 1));
        let joined = concat(&a, &b);
        assert_eq!(&joined.data[..3], &[a.data[0], a.data[1], b.data[0]]);
        let doubled = upsample_nearest(&b);
        assert_eq!((doubled.h, doubled.w), (4, 4));
        assert_eq!([doubled.data[0], doubled.data[1], doubled.data[4], doubled.data[5]], [b.data[0]; 4]);
        let mean = upsample_mean(&b, Activation::None);
        assert_eq!(mean.data[1], (b.data[0] + b.data[1]) * 0.5);
        assert_eq!(mean.data[3], b.data[1]);
        assert_eq!(mean.data[4], (b.data[2] + b.data[0]) * 0.5);
        let scaled = scale_channels(&a, &Tensor { h: 1, w: 1, c: 2, data: vec![2.0, 0.0] }, Activation::None);
        assert_eq!(&scaled.data[..2], &[a.data[0] * 2.0, 0.0]);
        assert_eq!(add(&a, &a, Activation::None).data[3], a.data[3] + a.data[3]);
    }

    #[test]
    fn the_sigmoid_is_a_half_at_nothing_and_stays_between_none_and_all() {
        assert_eq!(sigmoid(0.0), 0.5);
        assert!(sigmoid(-20.0) < 0.01 && sigmoid(20.0) > 0.99);
        assert!((sigmoid(1.0) - 0.731).abs() < 0.01);
    }
    #[test]
    fn a_picture_of_three_channels_is_summed_a_channel_at_a_time() {
        let input = picture(2, 2, 3);
        let out = conv1x1_few(&input, &[1.0, 0.0, 0.0, 0.0, 2.0, -1.0], &[0.5, 0.0], 2, Activation::None);
        for p in 0..4 {
            let x = &input.data[p * 3..p * 3 + 3];
            assert_eq!(out.data[p * 2], x[0] + 0.5);
            assert_eq!(out.data[p * 2 + 1], 2.0 * x[1] - x[2]);
        }
    }

    #[test]
    fn a_stride_2_convolution_is_centred_on_odd_pixels_with_nothing_past_the_edge() {
        let input = picture(4, 6, 4);
        // One output that is the centre tap's first channel, one that is
        // every tap's.
        let mut weights = vec![0.0; 2 * 9 * 4];
        weights[4 * 4] = 1.0;
        for tap in 0..9 {
            weights[(9 + tap) * 4] = 1.0;
        }
        let out = conv3x3_stride2(&input, &weights, &[0.0, 0.0], 2, Activation::None);
        assert_eq!((out.h, out.w, out.c), (2, 3, 2));
        let x = |row: usize, col: usize| if row < 4 && col < 6 { input.data[(row * 6 + col) * 4] } else { 0.0 };
        for row in 0..2 {
            for col in 0..3 {
                let (y, c) = (2 * row + 1, 2 * col + 1);
                assert_eq!(out.data[(row * 3 + col) * 2], x(y, c));
                let all: f32 = (0..3).flat_map(|dy| (0..3).map(move |dx| (dy, dx))).map(|(dy, dx)| x(y + dy - 1, c + dx - 1)).sum();
                assert!((out.data[(row * 3 + col) * 2 + 1] - all).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn a_global_mean_is_each_channels_mean() {
        let input = picture(3, 4, 2);
        let out = global_mean(&input);
        assert_eq!((out.h, out.w, out.c), (1, 1, 2));
        for ch in 0..2 {
            let mean = (0..12).map(|p| input.data[p * 2 + ch]).sum::<f32>() / 12.0;
            assert!((out.data[ch] - mean).abs() < 1e-6);
        }
    }
}
