//! The alpha brought to the frame's size along the frame's own edges: a
//! guided filter (He, Sun and Tang, "Guided Image Filtering", 2010) in its
//! fast form (He and Sun, "Fast Guided Filter", 2015). The filter's linear
//! coefficients are found at the alpha's own resolution, against a grey
//! guide shrunk to it, and applied at the frame's, so the matte's edge
//! lands where the image's does, at full resolution, for a few box filters
//! on a small plane and a multiply-add a pixel. Bilinear enlargement alone
//! made a 256-wide matte into a soft, blobby outline on a 1280-wide frame.

use crate::frame;

/// The window's radius at the alpha's resolution, as a share of its side
/// (two at 256: some ten frame pixels at 1280). Wider windows spread a
/// faint halo of the room's brightness along the outline.
const RADIUS_SHARE: f32 = 1. / 128.;
/// The regulariser against the guide's variance (grey in 0..1): edges with
/// less contrast than about its root (a tenth of the range) are smoothed
/// over, not followed; tighter, and the filter picks up the room's texture
/// as flecks along the hair.
const EPS: f32 = 1e-2;

/// The filter's coefficients for the last alpha: at a frame pixel with
/// grey `i` (0..1), the refined alpha is `a * i + b`, `a` and `b` sampled
/// from these planes at the alpha's grid.
pub struct Coefficients<'a> {
    pub a: &'a [f32],
    pub b: &'a [f32],
    pub side: usize,
}

/// Grey of an RGB pixel, in 0..1 (Rec. 601 weights).
pub fn grey(r: u8, g: u8, b: u8) -> f32 {
    (0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b)) / 255.
}

/// The refiner's planes, kept between frames.
#[derive(Default)]
pub struct Refiner {
    side: usize,
    shrunk: Vec<u8>,
    guide: Vec<f32>,
    integral: Vec<f64>,
    mean_i: Vec<f32>,
    mean_p: Vec<f32>,
    corr_i: Vec<f32>,
    corr_ip: Vec<f32>,
    a: Vec<f32>,
    b: Vec<f32>,
    mean_a: Vec<f32>,
    mean_b: Vec<f32>,
    scratch: Vec<f32>,
}

impl Refiner {
    /// Fit `alpha` (`side` by `side`) to `rgb` (`w` by `h`): the
    /// coefficients are then in [`Self::coefficients`].
    pub fn fit(&mut self, alpha: &[f32], side: usize, rgb: &[u8], w: usize, h: usize) {
        self.side = side;
        frame::resize(rgb, w, h, side, side, &mut self.shrunk);
        self.guide.clear();
        self.guide.extend(self.shrunk.as_chunks::<3>().0.iter().map(|px| grey(px[0], px[1], px[2])));
        let r = ((side as f32 * RADIUS_SHARE).round() as usize).max(1);
        let n = side * side;
        // mean_I, mean_p, corr_I, corr_Ip
        box_filter(&self.guide, side, r, &mut self.integral, &mut self.mean_i);
        box_filter(&alpha[..n], side, r, &mut self.integral, &mut self.mean_p);
        self.scratch.clear();
        self.scratch.extend(self.guide.iter().map(|i| i * i));
        box_filter(&self.scratch, side, r, &mut self.integral, &mut self.corr_i);
        self.scratch.clear();
        self.scratch.extend(self.guide.iter().zip(&alpha[..n]).map(|(i, p)| i * p));
        box_filter(&self.scratch, side, r, &mut self.integral, &mut self.corr_ip);
        // a = cov(I, p) / (var(I) + eps); b = mean_p - a mean_I
        self.a.clear();
        self.b.clear();
        for k in 0..n {
            let var_i = self.corr_i[k] - self.mean_i[k] * self.mean_i[k];
            let cov_ip = self.corr_ip[k] - self.mean_i[k] * self.mean_p[k];
            let a = cov_ip / (var_i + EPS);
            self.a.push(a);
            self.b.push(self.mean_p[k] - a * self.mean_i[k]);
        }
        box_filter(&self.a, side, r, &mut self.integral, &mut self.mean_a);
        box_filter(&self.b, side, r, &mut self.integral, &mut self.mean_b);
    }

    pub fn coefficients(&self) -> Coefficients<'_> {
        Coefficients { a: &self.mean_a, b: &self.mean_b, side: self.side }
    }
}

/// The mean of `plane` over the window of radius `r` about each cell
/// (clipped at the edges, and the mean taken over what is inside), by a
/// summed-area table.
fn box_filter(plane: &[f32], side: usize, r: usize, integral: &mut Vec<f64>, out: &mut Vec<f32>) {
    let stride = side + 1;
    integral.clear();
    integral.resize(stride * stride, 0.);
    for y in 0..side {
        let mut row = 0f64;
        for x in 0..side {
            row += f64::from(plane[y * side + x]);
            integral[(y + 1) * stride + x + 1] = integral[y * stride + x + 1] + row;
        }
    }
    out.clear();
    out.reserve(side * side);
    for y in 0..side {
        let (y0, y1) = (y.saturating_sub(r), (y + r + 1).min(side));
        for x in 0..side {
            let (x0, x1) = (x.saturating_sub(r), (x + r + 1).min(side));
            let sum = integral[y1 * stride + x1] - integral[y0 * stride + x1] - integral[y1 * stride + x0] + integral[y0 * stride + x0];
            out.push((sum / ((y1 - y0) * (x1 - x0)) as f64) as f32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_box_filter_averages_its_window_and_clips_at_the_edges() {
        let side = 4;
        let plane: Vec<f32> = (0..16).map(|i| i as f32).collect();
        let (mut integral, mut out) = (Vec::new(), Vec::new());
        box_filter(&plane, side, 1, &mut integral, &mut out);
        // The corner sees a 2x2 window: 0, 1, 4, 5.
        assert!((out[0] - 2.5).abs() < 1e-6);
        // The middle sees 3x3 about 5: 0,1,2,4,5,6,8,9,10.
        assert!((out[5] - 5.).abs() < 1e-6);
    }

    #[test]
    fn a_soft_alpha_edge_snaps_to_the_guides_edge() {
        // A 16x16 alpha with a soft edge across the middle, over a frame
        // 64x64 whose sharp edge sits a little left of it: after the fit the
        // refined alpha at the frame's grey step flips where the frame does.
        let side = 16;
        let mut alpha = vec![0f32; side * side];
        for y in 0..side {
            for x in 0..side {
                alpha[y * side + x] = ((x as f32 - 6.) / 4.).clamp(0., 1.);
            }
        }
        let (w, h) = (64usize, 64usize);
        let mut rgb = vec![0u8; w * h * 3];
        for y in 0..h {
            for x in 0..w {
                let v = if x >= 30 { 220 } else { 20 };
                let o = (y * w + x) * 3;
                rgb[o..o + 3].copy_from_slice(&[v, v, v]);
            }
        }
        let mut refiner = Refiner::default();
        refiner.fit(&alpha, side, &rgb, w, h);
        let c = refiner.coefficients();
        let at = |x: usize| {
            let k = 8 * side + x * side / w;
            c.a[k] * grey(rgb[(32 * w + x) * 3], rgb[(32 * w + x) * 3 + 1], rgb[(32 * w + x) * 3 + 2]) + c.b[k]
        };
        // The refined alpha steps at the frame's edge (between columns 29
        // and 30) by far more than the soft ramp climbs in a pixel (0.06),
        // and is nothing to the left of it.
        assert!(at(28) < 0.05, "{}", at(28));
        assert!(at(30) - at(29) > 0.4, "{} to {}", at(29), at(30));
    }
}
