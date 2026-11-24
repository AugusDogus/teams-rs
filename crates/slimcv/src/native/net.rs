//! The network's kernels, each adding in the order the module's own code
//! does, so a result is the module's to the last bit.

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

impl Tensor {
    pub fn new(h: usize, w: usize, c: usize) -> Self {
        Self { h, w, c, data: vec![0.; h * w * c] }
    }
}

/// The lane sums of `weights . input` over `cin` channels: lane j holds
/// channels j, j+4, j+8.. added in rising order.
#[inline]
fn lane_dot(weights: &[f32], input: &[f32], cin: usize) -> Lanes {
    let mut acc = [weights[0] * input[0], weights[1] * input[1], weights[2] * input[2], weights[3] * input[3]];
    let mut b = 4;
    while b < cin {
        for j in 0..4 {
            acc[j] = weights[b + j] * input[b + j] + acc[j];
        }
        b += 4;
    }
    acc
}

/// A 1x1 convolution: `weights` is `cout` rows of `cin`.
pub fn conv1x1(input: &Tensor, weights: &[f32], bias: &[f32], cout: usize, act: Activation) -> Tensor {
    let cin = input.c;
    let positions = input.h * input.w;
    let mut out = Tensor::new(input.h, input.w, cout);
    let odd = positions & 1;
    let at = |p: usize| &input.data[p * cin..(p + 1) * cin];
    for p in 0..positions {
        let x = at(p);
        // The first of a pair adds its halves and then the bias; a
        // position alone, and the second of a pair, the bias between them.
        let first_of_pair = p >= odd && (p - odd) % 2 == 0;
        for o in 0..cout {
            let lanes = lane_dot(&weights[o * cin..(o + 1) * cin], x, cin);
            let (even, odd_half) = (lanes[0] + lanes[1], lanes[2] + lanes[3]);
            let v = if first_of_pair { (even + odd_half) + bias[o] } else { (odd_half + bias[o]) + even };
            out.data[p * cout + o] = act.apply(v);
        }
    }
    out
}

/// A 3x3 depthwise convolution, one pixel of nothing around the picture.
/// `weights` is `[ky][kx][channel]`.
pub fn depthwise3x3(input: &Tensor, weights: &[f32], bias: &[f32], act: Activation) -> Tensor {
    let (h, w, c) = (input.h, input.w, input.c);
    let mut out = Tensor::new(h, w, c);
    let x = |row: usize, col: usize, ch: usize| input.data[(row * w + col) * c + ch];
    let k = |ky: usize, kx: usize, ch: usize| weights[(ky * 3 + kx) * c + ch];
    for ch in 0..c {
        let b = bias[ch];
        let mut put = |row: usize, col: usize, v: f32| out.data[(row * w + col) * c + ch] = act.apply(v);
        // The top row.
        put(0, 0, (((k(1, 1, ch) * x(0, 0, ch) + b) + k(1, 2, ch) * x(0, 1, ch)) + k(2, 1, ch) * x(1, 0, ch)) + k(2, 2, ch) * x(1, 1, ch));
        for col in 1..w - 1 {
            put(
                0,
                col,
                (((((x(0, col - 1, ch) * k(1, 0, ch) + b) + x(0, col, ch) * k(1, 1, ch)) + x(0, col + 1, ch) * k(1, 2, ch)) + x(1, col - 1, ch) * k(2, 0, ch)) + x(1, col, ch) * k(2, 1, ch)) + x(1, col + 1, ch) * k(2, 2, ch),
            );
        }
        put(0, w - 1, (((x(0, w - 2, ch) * k(1, 0, ch) + b) + x(0, w - 1, ch) * k(1, 1, ch)) + x(1, w - 2, ch) * k(2, 0, ch)) + x(1, w - 1, ch) * k(2, 1, ch));
        // The rows between.
        for row in 1..h - 1 {
            put(
                row,
                0,
                (((((x(row - 1, 0, ch) * k(0, 1, ch) + b) + x(row - 1, 1, ch) * k(0, 2, ch)) + x(row, 0, ch) * k(1, 1, ch)) + x(row, 1, ch) * k(1, 2, ch)) + x(row + 1, 0, ch) * k(2, 1, ch)) + x(row + 1, 1, ch) * k(2, 2, ch),
            );
            // The column to the left's share, made a column early.
            let column = |col: usize| (x(row, col, ch) * k(1, 0, ch) + x(row - 1, col, ch) * k(0, 0, ch)) + x(row + 1, col, ch) * k(2, 0, ch);
            let mut left = column(0);
            for col in 1..w - 1 {
                put(
                    row,
                    col,
                    ((((((left + b) + x(row - 1, col, ch) * k(0, 1, ch)) + x(row - 1, col + 1, ch) * k(0, 2, ch)) + x(row, col, ch) * k(1, 1, ch)) + x(row, col + 1, ch) * k(1, 2, ch)) + x(row + 1, col, ch) * k(2, 1, ch)) + x(row + 1, col + 1, ch) * k(2, 2, ch),
                );
                left = column(col);
            }
            put(row, w - 1, (((left + b) + x(row - 1, w - 1, ch) * k(0, 1, ch)) + x(row, w - 1, ch) * k(1, 1, ch)) + x(row + 1, w - 1, ch) * k(2, 1, ch));
        }
        // The bottom row.
        let r = h - 1;
        put(r, 0, (((k(0, 1, ch) * x(r - 1, 0, ch) + b) + k(0, 2, ch) * x(r - 1, 1, ch)) + k(1, 1, ch) * x(r, 0, ch)) + k(1, 2, ch) * x(r, 1, ch));
        for col in 1..w - 1 {
            put(
                r,
                col,
                (((((x(r - 1, col - 1, ch) * k(0, 0, ch) + b) + x(r - 1, col, ch) * k(0, 1, ch)) + x(r - 1, col + 1, ch) * k(0, 2, ch)) + x(r, col - 1, ch) * k(1, 0, ch)) + x(r, col, ch) * k(1, 1, ch)) + x(r, col + 1, ch) * k(1, 2, ch),
            );
        }
        put(r, w - 1, (((x(r - 1, w - 2, ch) * k(0, 0, ch) + b) + x(r - 1, w - 1, ch) * k(0, 1, ch)) + x(r, w - 2, ch) * k(1, 0, ch)) + x(r, w - 1, ch) * k(1, 1, ch));
    }
    out
}

/// A 3x3 depthwise convolution taking every second pixel each way: an
/// output pixel is centred on an odd row and column, and nothing is
/// below the last row or right of the last column.
pub fn depthwise3x3_stride2(input: &Tensor, weights: &[f32], bias: &[f32], act: Activation) -> Tensor {
    let (h, w, c) = (input.h, input.w, input.c);
    let mut out = Tensor::new(h / 2, w / 2, c);
    let ow = w / 2;
    let x = |row: usize, col: usize, ch: usize| input.data[(row * w + col) * c + ch];
    let k = |ky: usize, kx: usize, ch: usize| weights[(ky * 3 + kx) * c + ch];
    for ch in 0..c {
        let b = bias[ch];
        for j in 0..h / 2 {
            let d = 2 * j + 1;
            let below = d + 1 < h;
            for i in 0..ow {
                let col = 2 * i + 1;
                let right = col + 1 < w;
                let mut v = x(d - 1, col - 1, ch) * k(0, 0, ch) + b;
                v += x(d - 1, col, ch) * k(0, 1, ch);
                if right {
                    v += x(d - 1, col + 1, ch) * k(0, 2, ch);
                }
                v += x(d, col - 1, ch) * k(1, 0, ch);
                v += x(d, col, ch) * k(1, 1, ch);
                if right {
                    v += x(d, col + 1, ch) * k(1, 2, ch);
                }
                if below {
                    v += x(d + 1, col - 1, ch) * k(2, 0, ch);
                    v += x(d + 1, col, ch) * k(2, 1, ch);
                    if right {
                        v += x(d + 1, col + 1, ch) * k(2, 2, ch);
                    }
                }
                out.data[(j * ow + i) * c + ch] = act.apply(v);
            }
        }
    }
    out
}

/// Two pictures added value by value.
pub fn add(a: &Tensor, b: &Tensor, act: Activation) -> Tensor {
    // (The module adds its second input to its first: `b + a`.)
    Tensor { h: a.h, w: a.w, c: a.c, data: a.data.iter().zip(&b.data).map(|(x, y)| act.apply(y + x)).collect() }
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
        let lanes = lane_dot(weights, &input.data[p * cin..(p + 1) * cin], cin);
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
    Tensor { h: input.h, w: input.w, c, data: input.data.iter().enumerate().map(|(i, x)| act.apply(x * scale.data[i % c])).collect() }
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
}
