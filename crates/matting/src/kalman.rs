//! SAMURAI's Kalman filter on the person's box: the constant-velocity
//! filter of SORT and DeepSORT over the box's centre, aspect ratio and
//! height, whose predicted box scores SAM 2's candidate masks by how well
//! they follow the motion so far. A port of SAMURAI's
//! `sam2/utils/kalman_filter.py`, with its weights.

/// A box as `[x1, y1, x2, y2]`, inclusive pixel indices; all zeros when empty.
pub type Rect = [f64; 4];

/// The state: centre x, centre y, aspect (w/h), height, and their velocities.
#[derive(Clone, Debug)]
pub struct Track {
    pub mean: [f64; 8],
    pub cov: [[f64; 8]; 8],
}

const STD_POSITION: f64 = 1. / 20.;
const STD_VELOCITY: f64 = 1. / 160.;

/// `[x1, y1, x2, y2]` to `[cx, cy, a, h]` (a height of zero counts as one).
pub fn xyxy_to_xyah(b: Rect) -> [f64; 4] {
    let [x1, y1, x2, y2] = b;
    let h = if y2 - y1 == 0. { 1. } else { y2 - y1 };
    [(x1 + x2) / 2., (y1 + y2) / 2., (x2 - x1) / h, h]
}

pub fn xyah_to_xyxy(m: [f64; 4]) -> Rect {
    let [cx, cy, a, h] = m;
    [cx - a * h / 2., cy - h / 2., cx + a * h / 2., cy + h / 2.]
}

/// Intersection over union of two boxes; zero against an empty box.
pub fn iou(a: Rect, b: Rect) -> f64 {
    if b == [0.; 4] {
        return 0.;
    }
    let inter = (a[2].min(b[2]) - a[0].max(b[0])).max(0.) * (a[3].min(b[3]) - a[1].max(b[1])).max(0.);
    let union = (a[2] - a[0]) * (a[3] - a[1]) + (b[2] - b[0]) * (b[3] - b[1]) - inter;
    if union != 0. {
        inter / union
    } else {
        0.
    }
}

fn diag8(v: [f64; 8]) -> [[f64; 8]; 8] {
    let mut m = [[0.; 8]; 8];
    for (i, row) in m.iter_mut().enumerate() {
        row[i] = v[i] * v[i];
    }
    m
}

impl Track {
    /// A track from a first box `[cx, cy, a, h]`, its velocities zero.
    pub fn initiate(m: [f64; 4]) -> Self {
        let h = m[3];
        let std = [2. * STD_POSITION * h, 2. * STD_POSITION * h, 1e-2, 2. * STD_POSITION * h, 10. * STD_VELOCITY * h, 10. * STD_VELOCITY * h, 1e-5, 10. * STD_VELOCITY * h];
        Self { mean: [m[0], m[1], m[2], m[3], 0., 0., 0., 0.], cov: diag8(std) }
    }

    /// One step of constant-velocity motion.
    pub fn predict(&mut self) {
        let h = self.mean[3];
        let std = [STD_POSITION * h, STD_POSITION * h, 1e-2, STD_POSITION * h, STD_VELOCITY * h, STD_VELOCITY * h, 1e-5, STD_VELOCITY * h];
        let q = diag8(std);
        // F = I with dt=1 coupling position to velocity.
        let mut mean = self.mean;
        for (position, velocity) in mean[..4].iter_mut().zip(&self.mean[4..]) {
            *position += velocity;
        }
        // cov' = F cov F^T + Q
        let f = |i: usize, j: usize| -> f64 {
            if i == j || j == i + 4 {
                1.
            } else {
                0.
            }
        };
        let mut fc = [[0.; 8]; 8];
        for (i, row) in fc.iter_mut().enumerate() {
            for (j, cell) in row.iter_mut().enumerate() {
                *cell = (0..8).map(|k| f(i, k) * self.cov[k][j]).sum();
            }
        }
        let mut cov = [[0.; 8]; 8];
        for (i, row) in cov.iter_mut().enumerate() {
            for (j, cell) in row.iter_mut().enumerate() {
                *cell = (0..8).map(|k| fc[i][k] * f(j, k)).sum::<f64>() + q[i][j];
            }
        }
        self.mean = mean;
        self.cov = cov;
    }

    /// The predicted box.
    pub fn predicted(&self) -> Rect {
        xyah_to_xyxy([self.mean[0], self.mean[1], self.mean[2], self.mean[3]])
    }

    /// Correct the track by a measured box `[cx, cy, a, h]`.
    pub fn update(&mut self, z: [f64; 4]) {
        let h = self.mean[3];
        let r = [STD_POSITION * h, STD_POSITION * h, 1e-1, STD_POSITION * h];
        // Projected: mean_p = H mean (the first four), S = cov[:4,:4] + R
        let mut s = [[0.; 4]; 4];
        for (i, row) in s.iter_mut().enumerate() {
            row.copy_from_slice(&self.cov[i][..4]);
            row[i] += r[i] * r[i];
        }
        // K = cov H^T S^-1: solve S K^T = (cov H^T)^T = cov[:4, :] (rows 0..4)
        let s_inv = invert4(s);
        let mut k = [[0.; 4]; 8]; // 8x4
        for (i, row) in k.iter_mut().enumerate() {
            for (j, cell) in row.iter_mut().enumerate() {
                *cell = (0..4).map(|m| self.cov[i][m] * s_inv[m][j]).sum();
            }
        }
        let innovation = [z[0] - self.mean[0], z[1] - self.mean[1], z[2] - self.mean[2], z[3] - self.mean[3]];
        for (mean, gains) in self.mean.iter_mut().zip(&k) {
            *mean += gains.iter().zip(&innovation).map(|(k, d)| k * d).sum::<f64>();
        }
        // cov' = cov - K S K^T
        let mut ks = [[0.; 4]; 8];
        for (i, row) in ks.iter_mut().enumerate() {
            for (j, cell) in row.iter_mut().enumerate() {
                *cell = (0..4).map(|m| k[i][m] * s[m][j]).sum();
            }
        }
        for (i, row) in self.cov.iter_mut().enumerate() {
            for (j, cell) in row.iter_mut().enumerate() {
                *cell -= ks[i].iter().zip(&k[j]).map(|(a, b)| a * b).sum::<f64>();
            }
        }
    }
}

/// The inverse of a symmetric positive-definite 4x4 (Gauss-Jordan; the
/// matrices here are small and well conditioned).
fn invert4(a: [[f64; 4]; 4]) -> [[f64; 4]; 4] {
    let mut m = [[0.; 8]; 4];
    for (i, row) in m.iter_mut().enumerate() {
        row[..4].copy_from_slice(&a[i]);
        row[4 + i] = 1.;
    }
    for col in 0..4 {
        let pivot = (col..4).max_by(|&x, &y| m[x][col].abs().partial_cmp(&m[y][col].abs()).unwrap()).unwrap_or(col);
        m.swap(col, pivot);
        let p = m[col][col];
        if p == 0. {
            continue;
        }
        for x in m[col].iter_mut() {
            *x /= p;
        }
        let pivot_row = m[col];
        for (i, row) in m.iter_mut().enumerate() {
            if i != col {
                let f = row[col];
                for (x, p) in row.iter_mut().zip(&pivot_row) {
                    *x -= f * p;
                }
            }
        }
    }
    let mut inv = [[0.; 4]; 4];
    for (row, augmented) in inv.iter_mut().zip(&m) {
        row.copy_from_slice(&augmented[4..]);
    }
    inv
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boxes_convert_both_ways_and_measure_overlap() {
        let b = [10., 20., 50., 100.];
        let m = xyxy_to_xyah(b);
        assert_eq!(m, [30., 60., 0.5, 80.]);
        assert_eq!(xyah_to_xyxy(m), b);
        assert_eq!(xyxy_to_xyah([1., 5., 3., 5.])[3], 1., "a flat box has height one");
        assert!((iou([0., 0., 10., 10.], [5., 0., 15., 10.]) - 1. / 3.).abs() < 1e-9);
        assert_eq!(iou([0., 0., 10., 10.], [0.; 4]), 0.);
    }

    /// The numbers SAMURAI's Python filter gives for the same steps.
    #[test]
    fn the_filter_matches_samurais() {
        let mut t = Track::initiate(xyxy_to_xyah([100., 100., 200., 300.]));
        assert_eq!(t.mean[..4], [150., 200., 0.5, 200.]);
        t.predict();
        assert_eq!(t.mean[..4], [150., 200., 0.5, 200.]);
        t.update(xyxy_to_xyah([110., 104., 210., 306.]));
        let expect = [158.6777, 204.3388, 0.4999, 201.7355, 2.0661, 1.0331, 0., 0.4132];
        for i in 0..8 {
            assert!((t.mean[i] - expect[i]).abs() < 1e-3, "mean[{i}] {} vs {}", t.mean[i], expect[i]);
        }
        t.predict();
        t.update(xyxy_to_xyah([120., 108., 220., 312.]));
        let expect = [167.9332, 208.9666, 0.4996, 203.5866, 5.0237, 2.5118, 0., 1.0047];
        for i in 0..8 {
            assert!((t.mean[i] - expect[i]).abs() < 1e-3, "mean[{i}] {} vs {}", t.mean[i], expect[i]);
        }
        let p = t.predicted();
        let expect = [117.075, 107.173, 218.792, 310.76];
        for i in 0..4 {
            assert!((p[i] - expect[i]).abs() < 1e-2, "box[{i}] {} vs {}", p[i], expect[i]);
        }
    }
}
