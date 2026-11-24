//! What the module does before its network: the part of the picture it
//! looks at, brought down to the network's size and made its input.

use super::net::Tensor;

/// A picture as the module takes it: luma, and chroma interleaved (U then
/// V) at half the size each way.
pub struct Planes<'a> {
    pub y: &'a [u8],
    pub uv: &'a [u8],
    pub width: usize,
    pub height: usize,
    pub y_stride: usize,
    pub uv_stride: usize,
}

/// The part of the working picture the network is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
}

const THIRD_HIGH: f32 = f32::from_bits(0x3f55_5555); // 0.833333
const THIRD_LOW: f32 = f32::from_bits(0x3e2a_aaab); // 0.166667

/// The network's input for `region` of the picture seen at `work` (width,
/// height): each of its pixels the mean of nine samples of the picture,
/// as blue, green and red about zero, and a fourth channel left at zero.
pub fn input(planes: &Planes<'_>, work: (usize, usize), region: Region) -> Tensor {
    colours(planes, work, region, 4)
}

/// The same with `channels` to a pixel: three for the model that takes no
/// mask.
pub fn colours(planes: &Planes<'_>, work: (usize, usize), region: Region, channels: usize) -> Tensor {
    let mut out = Tensor::new(region.h, region.w, channels);
    let down_y = (planes.height & !1) as f32 / work.1 as f32;
    let down_x = (planes.width & !1) as f32 / work.0 as f32;
    for t in 0..region.h {
        let at = (region.y + t) as f32;
        let rows = [((at + THIRD_HIGH) * down_y) as i32 as usize, ((at + 0.5) * down_y) as i32 as usize, ((at + THIRD_LOW) * down_y) as i32 as usize];
        let chroma = rows.map(|row| planes.uv_stride * (row / 2));
        for i in 0..region.w {
            let at = (region.x + i) as f32;
            let cols = [((at + 0.5) * down_x) as i32 as usize, ((at + THIRD_LOW) * down_x) as i32 as usize, ((at + THIRD_HIGH) * down_x) as i32 as usize];
            let (mut luma, mut u, mut v) = (0u32, 0u32, 0u32);
            for (row, chroma) in rows.iter().zip(&chroma) {
                for col in cols {
                    luma += planes.y[row * planes.y_stride + col] as u32;
                    u += planes.uv[chroma + (col & !1)] as u32;
                    v += planes.uv[chroma + (col | 1)] as u32;
                }
            }
            let y = luma as f32 * 0.001010069390758872 + -1.1454499959945679;
            let u = u as f32 * 0.1111111119389534 + -128.0;
            let v = v as f32 * 0.1111111119389534 + -128.0;
            let red = (y + u * -2.1093750547152013e-05) + v * 0.012492968700826168;
            let green = (y + u * -0.0030570311937481165) + v * -0.006394531112164259;
            let blue = (u * 0.015830468386411667 + y) + v * 1.4062499758438207e-05;
            let pixel = &mut out.data[(t * region.w + i) * channels..][..channels];
            pixel[0] = blue;
            pixel[1] = green;
            pixel[2] = red;
        }
    }
    out
}

/// The input's fourth channel: the mask the frame before left, over the
/// same region, held to 0..1.
pub fn previous_mask(input: &mut Tensor, previous: &Tensor, work: (usize, usize), region: Region) {
    if previous.h == 0 || previous.w == 0 {
        return;
    }
    let (to_x, to_y) = (1.0 / work.0 as f32, 1.0 / work.1 as f32);
    for s in 0..input.h {
        let row = ((region.y as f32 + s as f32) * previous.h as f32 * to_y) as i32 as usize;
        for l in 0..input.w {
            let col = ((region.x as f32 + l as f32) * previous.w as f32 * to_x) as i32 as usize;
            let y = previous.data[(row * previous.w + col) * previous.c];
            let y = if y < 1.0 { y } else { 1.0 };
            input.data[(s * input.w + l) * 4 + 3] = if y > 0.0 { y } else { 0.0 };
        }
    }
}
