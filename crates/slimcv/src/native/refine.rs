//! The mask brought to the frame's size along the picture's own edges: a
//! guided filter. Around the caller, at a quarter of the frame's size, the
//! mask is fitted as a straight-line function of the picture's three
//! planes over every 13 by 13 window; the fits are averaged, laid over
//! the picture at half size, and the result doubled and sharpened.
//!
//! Each step is the module's to the byte, so each keeps the order the
//! module sums in, which differs between the stretch of a row its code
//! takes several pixels at a time and the few pixels left over.

/// The rounded mean of two bytes, the module's only way of mixing them.
fn mean(a: u8, b: u8) -> u8 {
    ((a as u16 + b as u16 + 1) >> 1) as u8
}

/// A plane at half its size: each pixel the mean of the four it covers.
/// `src` is `w` by `h` with `stride` bytes a row.
pub fn halve(src: &[u8], stride: usize, w: usize, h: usize) -> Vec<u8> {
    let (dw, dh) = (w / 2, h / 2);
    let mut out = vec![0u8; dw * dh];
    // Sixteen at a time the module takes the rounded mean of two rounded
    // means; the rest of a row is the sum of four, halved twice.
    let paired = if dw > 15 { (dw - 15).div_ceil(16) * 16 } else { 0 };
    for (row, out) in out.chunks_exact_mut(dw).enumerate() {
        let top = &src[stride * (2 * row)..][..2 * dw];
        let bottom = &src[stride * (2 * row + 1).min(h - 1)..][..2 * dw];
        let mut fours = top.chunks_exact(2).zip(bottom.chunks_exact(2)).zip(out.iter_mut());
        for ((top, bottom), out) in fours.by_ref().take(paired) {
            *out = mean(mean(top[0], top[1]), mean(bottom[0], bottom[1]));
        }
        for ((top, bottom), out) in fours {
            *out = ((top[0] as u16 + top[1] as u16 + bottom[0] as u16 + bottom[1] as u16) >> 2) as u8;
        }
    }
    out
}

/// The two colour planes at half their size, apart: `uv` is `w` pairs by
/// `h` rows with `stride` bytes a row.
pub fn halve_chroma(uv: &[u8], stride: usize, w: usize, h: usize) -> (Vec<u8>, Vec<u8>) {
    let (dw, dh) = (w / 2, h / 2);
    let (mut u, mut v) = (vec![0u8; dw * dh], vec![0u8; dw * dh]);
    for row in 0..dh {
        let (top, bottom) = (&uv[stride * 2 * row..], &uv[stride * (2 * row + 1)..]);
        for x in 0..dw {
            let sum = |at: usize| ((top[at] as u16 + top[at + 2] as u16 + bottom[at] as u16 + bottom[at + 2] as u16) >> 2) as u8;
            u[row * dw + x] = sum(4 * x);
            v[row * dw + x] = sum(4 * x + 1);
        }
    }
    (u, v)
}

/// The mask as a straight-line function of the picture, fitted over the
/// window around each pixel: what to multiply the brightness and the two
/// colours by, and what to add.
pub struct Fit {
    pub y: Vec<f32>,
    pub u: Vec<f32>,
    pub v: Vec<f32>,
    pub plus: Vec<f32>,
}

/// The sum of `row` over the window of `radius` around each pixel, the
/// row's ends repeated outwards.
fn across(row: impl Fn(usize) -> i32, w: usize, radius: usize, out: &mut [i32], under: &[i32]) {
    let at = |x: isize| row(x.clamp(0, w as isize - 1) as usize);
    let r = radius as isize;
    let mut sum = (-r..=r).fold(0i32, |sum, x| sum.wrapping_add(at(x)));
    for x in 0..w as isize {
        if x > 0 {
            sum = sum.wrapping_add(at(x + r)).wrapping_sub(at(x - r - 1));
        }
        out[x as usize] = sum.wrapping_add(under[x as usize]);
    }
}

/// Fit `mask` to the planes `y`, `u` and `v` (all `w` by `h`) over windows
/// of `radius`. `give` is how far a window's fit may ignore the picture:
/// the module's setting, 1.5.
pub fn fit(mask: &[u8], y: &[u8], u: &[u8], v: &[u8], w: usize, h: usize, radius: usize, give: f32) -> Fit {
    // Thirteen sums a pixel, each of a window's row and of every row
    // above it: the three planes, the mask, the planes' squares, their
    // products with each other and with the mask.
    const SUMS: usize = 13;
    let mut table = vec![0i32; (h + 1) * SUMS * w];
    for row in 0..h {
        let (under, here) = table[row * SUMS * w..].split_at_mut(SUMS * w);
        let at = row * w;
        let planes: [&[u8]; 4] = [&y[at..], &u[at..], &v[at..], &mask[at..]];
        let one = |p: usize| move |x: usize| planes[p][x] as i32;
        let two = |p: usize, q: usize| move |x: usize| planes[p][x] as i32 * planes[q][x] as i32;
        let mut sum = |n: usize, of: &dyn Fn(usize) -> i32| across(of, w, radius, &mut here[n * w..][..w], &under[n * w..][..w]);
        sum(0, &one(0));
        sum(1, &one(1));
        sum(2, &one(2));
        sum(3, &one(3));
        sum(4, &two(0, 0));
        sum(5, &two(1, 1));
        sum(6, &two(2, 2));
        sum(7, &two(0, 1));
        sum(8, &two(0, 2));
        sum(9, &two(1, 2));
        sum(10, &two(3, 0));
        sum(11, &two(3, 1));
        sum(12, &two(3, 2));
    }
    let give = give * 256.0;
    let side = 2 * radius + 1;
    let mut fit = Fit { y: vec![0.0; w * h], u: vec![0.0; w * h], v: vec![0.0; w * h], plus: vec![0.0; w * h] };
    // Four pixels at a time the module makes each sum a float before it
    // takes the row above the window from the window's last; the pixels
    // left over it subtracts first.
    let fours = if w > 3 { (w - 3).div_ceil(4) * 4 } else { 0 };
    for row in 0..h {
        let rows = side.min(radius + 1 + row.min(h - 1 - row));
        let share = 1.0f32 / (rows * side) as f32;
        let last = &table[((row + radius).min(h - 1) + 1) * SUMS * w..][..SUMS * w];
        let before = &table[row.saturating_sub(radius) * SUMS * w..][..SUMS * w];
        for x in 0..w {
            let m = |n: usize| {
                let (last, before) = (last[n * w + x], before[n * w + x]);
                if x < fours { (last as f32 - before as f32) * share } else { share * (last.wrapping_sub(before) as u32 as f32) }
            };
            let v = m(2);
            let var_v = (m(6) - v * v) + give;
            let u = m(1);
            let var_u = (m(5) - u * u) + give;
            let uv = m(9) - v * u;
            let minor_y = var_v * var_u - uv * uv;
            let y = m(0);
            let var_y = (m(4) - y * y) + give;
            let yv = m(8) - v * y;
            let yu = m(7) - u * y;
            let minor_u = uv * yv - yu * var_v;
            let minor_v = uv * yu - yv * var_u;
            let scale = 1.0f32 / ((minor_y * var_y + minor_u * yu) + minor_v * yv);
            let by_u = scale * minor_u;
            let mean = m(3);
            let mask_u = m(11) - mean * u;
            let mask_y = m(10) - mean * y;
            let by_v = scale * minor_v;
            let mask_v = m(12) - mean * v;
            let fit_y = (by_u * mask_u + (mask_y * minor_y) * scale) + by_v * mask_v;
            let cross = scale * (yv * yu - uv * var_y);
            let fit_u = (by_u * mask_y + (mask_u * (var_v * var_y - yv * yv)) * scale) + cross * mask_v;
            let fit_v = (by_v * mask_y + cross * mask_u) + (scale * (var_u * var_y - yu * yu)) * mask_v;
            let at = row * w + x;
            fit.y[at] = fit_y;
            fit.u[at] = fit_u;
            fit.v[at] = fit_v;
            fit.plus[at] = mean - ((fit_u * u + fit_v * v) + fit_y * y);
        }
    }
    fit
}

/// A row's running sum: each place the sum of the row up to it.
fn running(row: &[f32], out: &mut [f32]) {
    let w = row.len();
    out[0] = row[0];
    let mut carry = 0.0f32;
    let mut x = 0;
    while w >= 4 && x < w & !3 {
        let v = &row[x..x + 4];
        let pairs = [v[0] + 0.0, v[1] + v[0], v[2] + v[1], v[3] + v[2]];
        out[x] = (pairs[0] + carry) + 0.0;
        out[x + 1] = (pairs[1] + carry) + 0.0;
        out[x + 2] = (pairs[2] + carry) + pairs[0];
        out[x + 3] = (pairs[3] + carry) + pairs[1];
        carry = out[x + 3];
        x += 4;
    }
    let from = x.max(1);
    let mut carry = out[from - 1];
    for x in from..w {
        carry = row[x] + carry;
        out[x] = carry;
    }
}

/// A plane's mean over the window of `radius` around each pixel, in
/// place; a window past the plane's edge is the part of it inside.
pub fn window_mean(plane: &mut [f32], w: usize, h: usize, radius: usize) {
    let r = radius as isize;
    let side = 2 * radius + 1;
    let wide = 1.0f32 / side as f32;
    let nothing = vec![0.0f32; w];
    let mut sums = vec![0.0f32; w * h];
    let mut held = vec![0.0f32; w];
    let mut out = vec![0.0f32; w];
    let edge = radius.min(w - 1);
    for row in -r..h as isize {
        let enters = row + r;
        if enters < h as isize {
            let at = enters as usize * w;
            running(&plane[at..at + w], &mut sums[at..at + w]);
        }
        let (above, below) = sums.split_at((enters.clamp(0, h as isize) as usize).min(h) * w);
        let enter: &[f32] = if enters < h as isize { &below[..w] } else { &nothing };
        let leave: &[f32] = if row > r { &above[(row - r - 1) as usize * w..][..w] } else { &nothing };
        let rows = side as isize;
        let tall = 1.0f32 / rows.min(r + 1 + row.min(h as isize - 1 - row)) as f32;
        let mut x = 0;
        while x <= edge {
            let right = (radius + x).min(w - 1);
            held[x] = (enter[right] + held[x]) - leave[right];
            out[x] = (held[x] * tall) / (right + 1) as f32;
            x += 1;
        }
        let whole = w as isize - 3 - r;
        while (x as isize) < whole {
            for x in x..x + 4 {
                held[x] = ((leave[x - radius - 1] - (leave[x + radius] + enter[x - radius - 1])) + enter[x + radius]) + held[x];
                out[x] = held[x] * (tall * wide);
            }
            x += 4;
        }
        while x < w {
            let right = (radius + x).min(w - 1);
            let left = x.saturating_sub(radius + 1);
            held[x] = ((enter[right] + held[x]) - (enter[left] + leave[right])) + leave[left];
            out[x] = (held[x] * tall) / (right - left) as f32;
            x += 1;
        }
        if row >= 0 {
            plane[row as usize * w..][..w].copy_from_slice(&out);
        }
    }
}

/// A plane at twice its size, each new pixel three parts the nearest old
/// one and one part the next, made of rounded means.
pub fn double(src: &[u8], stride: usize, w: usize, h: usize) -> Vec<u8> {
    let (dw, dh) = (2 * w, 2 * h);
    let mut out = vec![0u8; dw * dh];
    let alone = |row: &[u8], out: &mut [u8]| {
        out[0] = row[0];
        for (pair, out) in row.windows(2).zip(out[1..].chunks_exact_mut(2)) {
            let between = mean(pair[0], pair[1]);
            out[0] = mean(pair[0], between);
            out[1] = mean(pair[1], between);
        }
        out[dw - 1] = row[w - 1];
    };
    alone(&src[..w], &mut out[..dw]);
    for (row, lines) in out[dw..].chunks_exact_mut(2 * dw).take(h - 1).enumerate() {
        let (top, bottom) = (&src[stride * row..][..w], &src[stride * (row + 1)..][..w]);
        let (upper, lower) = lines.split_at_mut(dw);
        let ends = |x: usize, upper: &mut u8, lower: &mut u8| {
            let between = mean(top[x], bottom[x]);
            *upper = mean(top[x], between);
            *lower = mean(bottom[x], between);
        };
        ends(0, &mut upper[0], &mut lower[0]);
        ends(w - 1, &mut upper[dw - 1], &mut lower[dw - 1]);
        let pairs = top.windows(2).zip(bottom.windows(2)).zip(upper[1..].chunks_exact_mut(2).zip(lower[1..].chunks_exact_mut(2)));
        for ((top, bottom), (upper, lower)) in pairs {
            let (a, b, c, d) = (top[0], top[1], bottom[0], bottom[1]);
            let (left, right) = (mean(a, c), mean(b, d));
            let middle = mean(left, right);
            let above = mean(mean(a, b), middle);
            let under = mean(mean(c, d), middle);
            upper[0] = mean(mean(a, left), above);
            upper[1] = mean(mean(b, right), above);
            lower[0] = mean(mean(c, left), under);
            lower[1] = mean(mean(d, right), under);
        }
    }
    alone(&src[stride * (h - 1)..][..w], &mut out[(dh - 1) * dw..]);
    out
}

/// The fit laid over the picture at twice the fit's size: `mask` (`w` by
/// `h`) keeps the lesser of what it had and what the fit makes of the
/// picture there. `y` is `w` by `h`, `uv` as many pairs, each with its
/// stride.
pub fn lay(fit: &Fit, y: (&[u8], usize), uv: (&[u8], usize), mask: &mut [u8], w: usize, h: usize) {
    let fw = w / 2;
    // Sixteen at a time the module rounds to the nearest and sums in an
    // order of its own for each of four kinds of place; the rest of a row
    // it cuts off below the point.
    let sixteens = if w > 15 { (w - 15).div_ceil(16) * 16 } else { 0 };
    for row in 0..h {
        let (ys, uvs) = (&y.0[y.1 * row..], &uv.0[uv.1 * row..]);
        let at = (row / 2) * fw;
        for x in 0..w {
            let f = at + x / 2;
            let (by_y, by_u, by_v, plus) = (fit.y[f], fit.u[f], fit.v[f], fit.plus[f]);
            let (py, pu, pv) = (ys[x] as f32, uvs[2 * x] as f32, uvs[2 * x + 1] as f32);
            let made = if x < sixteens {
                let value = match (x % 16 < 8, x % 2 == 0) {
                    (true, true) => ((plus + by_u * pu) + by_y * py) + by_v * pv,
                    (true, false) => ((by_v * pv + plus) + by_u * pu) + by_y * py,
                    (false, true) => (plus + (by_u * pu + by_y * py)) + by_v * pv,
                    (false, false) => ((plus + by_y * py) + by_v * pv) + by_u * pu,
                };
                (value as f64).round_ties_even().clamp(0.0, 255.0) as u8
            } else {
                let value = ((by_u * pu + by_y * py) + plus) + by_v * pv;
                (value as i32).clamp(0, 255) as u8
            };
            let kept = &mut mask[row * w + x];
            *kept = (*kept).min(made);
        }
    }
}

/// How hard each of the module's seven sharpening levels pulls the mask
/// away from its middle.
const SHARPEN: [f32; 7] = [1.0, 1.5, 2.0, 3.25, 5.0, 8.0, 12.5];

/// The mask pulled away from `middle` towards 0 and 255, by the module's
/// level `level`.
pub fn sharpen(mask: &mut [u8], level: usize, middle: u8) {
    let by = SHARPEN[level.min(6)];
    let plus = ((128.0 - by * middle as f32) * 4.0) as i32;
    let times = (by * 4.0 + 0.5) as i32;
    for v in mask {
        *v = ((*v as i32 * times + plus) >> 2).clamp(0, 255) as u8;
    }
}

/// The caller's box in the frame with room around it, on a grid of four
/// pixels: left, top, width, height. Nothing where the box is empty.
fn crop(found: [i32; 4], pixels: i32, frame: (i32, i32)) -> Option<[usize; 4]> {
    let pad = if pixels > 0 { 8 } else { 0 };
    let span = |from: i32, len: i32, most: i32| {
        let end = from + len + pad;
        let over = end % 4;
        let end = (if over != 0 { end + 4 - over } else { end }).min(most).max(0);
        let start = from - pad;
        let start = (start - start % 4).max(0).min(most);
        (start, end - start)
    };
    let ((left, width), (top, height)) = (span(found[0], found[2], frame.0), span(found[1], found[3], frame.1));
    (width > 0 && height > 0).then_some([left as usize, top as usize, width as usize, height as usize])
}

/// The mask at the frame's size from the mask at a quarter of it
/// (`small`), along the frame's own edges around the caller, whose box in
/// the frame is `found` with `pixels` of the caller in it; nothing of the
/// caller anywhere else. The frame's sides are multiples of four.
pub fn full_mask(frame: &super::pre::Planes<'_>, small: &[u8], found: [i32; 4], pixels: i32) -> Vec<u8> {
    let (w, h) = (frame.width, frame.height);
    let mut mask = vec![0u8; w * h];
    let Some([left, top, cw, ch]) = crop(found, pixels, (w as i32, h as i32)) else { return mask };
    // The module's setting for the windows, 24 at 720 lines, a quarter of
    // it at the quarter size; less where the crop is too small for it.
    let asked = (24 * w.min(h) / 720 + 2) / 4;
    let most = ((ch / 4).min(cw / 4) / 2).max(1);
    let radius = if most > asked { asked } else { most - 1 };
    let bright = &frame.y[top * frame.y_stride + left..];
    let colours = &frame.uv[(top / 2) * frame.uv_stride + left..];
    let half = halve(bright, frame.y_stride, cw, ch);
    let quarter = halve(&half, cw / 2, cw / 2, ch / 2);
    let (u, v) = halve_chroma(colours, frame.uv_stride, cw / 2, ch / 2);
    let (qw, qh, small_w) = (cw / 4, ch / 4, w / 4);
    let small = &small[(top / 4) * small_w + left / 4..];
    let packed: Vec<u8> = (0..qh).flat_map(|row| small[row * small_w..][..qw].iter().copied()).collect();
    let mut fitted = fit(&packed, &quarter, &u, &v, qw, qh, radius, 1.5);
    for plane in [&mut fitted.y, &mut fitted.u, &mut fitted.v, &mut fitted.plus] {
        window_mean(plane, qw, qh, radius);
    }
    let mut at_half = double(&packed, qw, qw, qh);
    lay(&fitted, (&half, cw / 2), (colours, frame.uv_stride), &mut at_half, cw / 2, ch / 2);
    let mut whole = double(&at_half, cw / 2, cw / 2, ch / 2);
    sharpen(&mut whole, 3, 128);
    for row in 0..ch {
        mask[(top + row) * w + left..][..cw].copy_from_slice(&whole[row * cw..][..cw]);
    }
    mask
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flat_plane_stays_flat_through_every_step() {
        let flat = vec![200u8; 64 * 48];
        assert!(halve(&flat, 64, 64, 48).iter().all(|v| *v == 200));
        assert!(double(&flat, 64, 64, 48).iter().all(|v| *v == 200));
        let mut floats = vec![0.5f32; 64 * 48];
        window_mean(&mut floats, 64, 48, 6);
        assert!(floats.iter().all(|v| (v - 0.5).abs() < 1e-5));
    }

    #[test]
    fn a_mask_that_is_the_picture_is_fitted_exactly() {
        // The mask is the brightness plane itself, which a fit follows: one
        // times the brightness, nothing of the colours.
        let (w, h) = (48, 40);
        let y: Vec<u8> = (0..w * h).map(|i| ((i % w) * 5 + (i / w) * 3) as u8).collect();
        let u: Vec<u8> = (0..w * h).map(|i| ((i * 7) % 251) as u8).collect();
        let v: Vec<u8> = (0..w * h).map(|i| ((i * 13) % 241) as u8).collect();
        let fit = fit(&y, &y, &u, &v, w, h, 6, 0.0);
        let at = 20 * w + 24;
        assert!((fit.y[at] - 1.0).abs() < 1e-2, "{}", fit.y[at]);
        assert!(fit.u[at].abs() < 1e-2 && fit.v[at].abs() < 1e-2);
    }

    #[test]
    fn the_crop_is_the_box_with_eight_pixels_around_on_a_grid_of_four() {
        assert_eq!(crop([363, 0, 545, 720], 218727, (1280, 720)), Some([352, 0, 564, 720]));
        assert_eq!(crop([5, 3, 50, 50], 10, (1280, 720)), Some([0, 0, 64, 64]));
        assert_eq!(crop([0, 0, 0, 0], 0, (1280, 720)), None);
    }

    #[test]
    fn sharpening_keeps_the_middle_and_pushes_the_rest_out() {
        let mut mask = [0u8, 100, 128, 150, 255];
        sharpen(&mut mask, 3, 128);
        assert_eq!(mask, [0, 37, 128, 199, 255]);
    }
}
