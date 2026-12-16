//! A call's video on screen. For one incoming camera on Linux, the video
//! processor can present tile-sized pixels (see `processor`). Otherwise
//! each source has a `NativeSurface` fed NV12, which Rune turns
//! to colour on the GPU (spike S1: 6 tiles at 30 fps, 1.5 bytes a pixel
//! uploaded instead of 4). A decoder's I420 is repacked to NV12 (the
//! chroma interleaved). Camera previews and AV1 still arrive in BGRA
//! and are converted here, off the UI thread.
//! BT.709 for HD, BT.601 at 576 lines or fewer, as rune's own default.
//!
//! A pump (`Pump`) reads a feed's latest frames, pushes each new one into
//! its slot's surface and keeps the board of slots and their sizes, which
//! the window copies on its poll: a tile changes from a face to video, or
//! back, only when a slot comes or goes, and a new frame alone redraws
//! without the view running again. Frames are converted and pushed with
//! the board unlocked, so the window's copy never waits on them, and a
//! slot whose surface hasn't drawn for a quarter of a second while frames
//! went to it (the window minimised or hidden) gets none until it draws
//! again, as the video player's do. In a window the pump is a thread of
//! its own; headless (tests, scenes) it is stepped by hand, so which
//! slots a test sees doesn't depend on a thread's timing.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use rune::NativeSurface;
use rune::native_surface::{ByteFrame, ColorInfo, Format, Matrix, Transfer};

#[cfg(all(target_os = "linux", feature = "calls"))]
pub(crate) mod processor;

/// Our camera's slot.
pub const LOCAL_PREVIEW: usize = 0;
/// Someone else's shared screen.
pub const REMOTE_SHARE: usize = usize::MAX - 1;
/// Our own shared screen, as sent.
pub const LOCAL_SHARE: usize = usize::MAX;

pub use teams_model::call::{SlotFrame as Frame, VideoPixels as Pixels};

/// What a pump reads: each video source's latest frame, by slot.
pub trait FrameFeed: Send + Sync {
    fn frames(&self) -> Vec<(usize, Frame)>;

    /// A live call can unpark the pump when a slot changes. Feeds
    /// without notifications (like the preview) are polled instead.
    fn watch_frames(&self, _pump: &Arc<std::thread::Thread>) -> Option<Vec<(usize, Frame)>> {
        None
    }
}

/// I420 to NV12: Y as it is, U and V interleaved. `None` when the planes
/// don't match the size.
pub fn i420_to_nv12(width: u32, height: u32, y: &[u8], u: &[u8], v: &[u8]) -> Option<[Vec<u8>; 2]> {
    let (w, h) = (width as usize, height as usize);
    let chroma = w.div_ceil(2) * h.div_ceil(2);
    if y.len() != w * h || u.len() != chroma || v.len() != chroma {
        return None;
    }
    let mut uv = vec![0u8; chroma * 2];
    let (uv_pairs, _) = uv.as_chunks_mut::<2>();
    let (uv_pairs, u, v) = (&mut uv_pairs[..chroma], &u[..chroma], &v[..chroma]);
    for i in 0..chroma {
        uv_pairs[i] = [u[i], v[i]];
    }
    Some([y.to_vec(), uv])
}

/// Strided I420 cropped to even `width` x `height` directly into NV12
/// without allocating intermediate cropped planes.
fn i420_to_nv12_strided(
    width: u32,
    height: u32,
    y_stride: usize,
    c_stride: usize,
    y: &[u8],
    u: &[u8],
    v: &[u8],
) -> Option<[Vec<u8>; 2]> {
    let (w, h) = (width as usize, height as usize);
    let (cw, ch) = (w / 2, h / 2);
    if w == 0 || h == 0 || y_stride < w || c_stride < cw {
        return None;
    }
    if y.len() < h.checked_mul(y_stride)? || u.len() < ch.checked_mul(c_stride)? || v.len() < ch.checked_mul(c_stride)? {
        return None;
    }
    let mut y_out = vec![0u8; w.checked_mul(h)?];
    for (src, dst) in y.chunks_exact(y_stride).take(h).zip(y_out.chunks_exact_mut(w)) {
        dst.copy_from_slice(&src[..w]);
    }
    let mut uv_out = vec![0u8; cw.checked_mul(ch)?.checked_mul(2)?];
    for ((src_u, src_v), dst_uv) in u
        .chunks_exact(c_stride)
        .take(ch)
        .zip(v.chunks_exact(c_stride).take(ch))
        .zip(uv_out.chunks_exact_mut(cw * 2))
    {
        let (pairs, _) = dst_uv.as_chunks_mut::<2>();
        let (pairs, su, sv) = (&mut pairs[..cw], &src_u[..cw], &src_v[..cw]);
        for i in 0..cw {
            pairs[i] = [su[i], sv[i]];
        }
    }
    Some([y_out, uv_out])
}

/// The matrix a picture `height` lines tall is coded in.
pub fn matrix_for(height: u32) -> Matrix {
    if height <= 576 { Matrix::Bt601 } else { Matrix::Bt709 }
}

/// Fixed-point (x65536) limited-range YCbCr coefficients for [`bgra_to_nv12`].
#[derive(Clone, Copy)]
struct YuvCoeffs {
    yr: i32,
    yg: i32,
    yb: i32,
    ur: i32,
    ug: i32,
    ub: i32,
    vr: i32,
    vg: i32,
    vb: i32,
}

impl YuvCoeffs {
    fn for_matrix(matrix: Matrix) -> Self {
        // Fixed point (x65536) of the luma weights and the chroma scales,
        // limited range: Y = 16 + 219 L, Cb/Cr = 128 + 224 (B-L)/(2(1-kb)) and
        // (R-L)/(2(1-kr)).
        let (kr, kb) = match matrix {
            Matrix::Bt601 => (0.299f32, 0.114f32),
            Matrix::Bt709 => (0.2126, 0.0722),
            Matrix::Bt2020 => (0.2627, 0.0593),
        };
        let kg = 1. - kr - kb;
        let fx = |x: f32| (x * 65536.).round() as i32;
        let (yr, yg, yb) = (fx(kr * 219. / 255.), fx(kg * 219. / 255.), fx(kb * 219. / 255.));
        let cb_scale = 224. / 255. / (2. * (1. - kb));
        let cr_scale = 224. / 255. / (2. * (1. - kr));
        let (ur, ug, ub) = (fx(-kr * cb_scale), fx(-kg * cb_scale), fx((1. - kb) * cb_scale));
        let (vr, vg, vb) = (fx((1. - kr) * cr_scale), fx(-kg * cr_scale), fx(-kb * cr_scale));
        Self { yr, yg, yb, ur, ug, ub, vr, vg, vb }
    }

    #[inline(always)]
    fn luma(self, r: i32, g: i32, b: i32) -> u8 {
        (16 + ((self.yr * r + self.yg * g + self.yb * b + 32768) >> 16)).clamp(0, 255) as u8
    }

    #[inline(always)]
    fn chroma(self, r: i32, g: i32, b: i32) -> [u8; 2] {
        let u = (128 + ((self.ur * r + self.ug * g + self.ub * b + 32768) >> 16)).clamp(0, 255) as u8;
        let v = (128 + ((self.vr * r + self.vg * g + self.vb * b + 32768) >> 16)).clamp(0, 255) as u8;
        [u, v]
    }
}

/// Convert two adjacent BGRA rows into two luma rows and one interleaved UV
/// row in a single pass, eliminating the second full-frame memory scan,
/// per-pixel edge branches and runtime chroma divisions.
#[inline(always)]
fn bgra_row_pair(row0: &[u8], row1: &[u8], y0: &mut [u8], y1: &mut [u8], uv: &mut [u8], w: usize, c: YuvCoeffs) {
    let pairs = w / 2;
    let (s0, _) = row0[..pairs * 8].as_chunks::<8>();
    let (s1, _) = row1[..pairs * 8].as_chunks::<8>();
    let (dy0, _) = y0[..pairs * 2].as_chunks_mut::<2>();
    let (dy1, _) = y1[..pairs * 2].as_chunks_mut::<2>();
    let (duv, _) = uv[..pairs * 2].as_chunks_mut::<2>();
    let (s0, s1) = (&s0[..pairs], &s1[..pairs]);
    let (dy0, dy1, duv) = (&mut dy0[..pairs], &mut dy1[..pairs], &mut duv[..pairs]);
    for i in 0..pairs {
        let p0 = s0[i];
        let p1 = s1[i];
        let (b00, g00, r00) = (i32::from(p0[0]), i32::from(p0[1]), i32::from(p0[2]));
        let (b01, g01, r01) = (i32::from(p0[4]), i32::from(p0[5]), i32::from(p0[6]));
        let (b10, g10, r10) = (i32::from(p1[0]), i32::from(p1[1]), i32::from(p1[2]));
        let (b11, g11, r11) = (i32::from(p1[4]), i32::from(p1[5]), i32::from(p1[6]));
        dy0[i] = [c.luma(r00, g00, b00), c.luma(r01, g01, b01)];
        dy1[i] = [c.luma(r10, g10, b10), c.luma(r11, g11, b11)];
        let (r, g, b) = ((r00 + r01 + r10 + r11) >> 2, (g00 + g01 + g10 + g11) >> 2, (b00 + b01 + b10 + b11) >> 2);
        duv[i] = c.chroma(r, g, b);
    }
    if w & 1 == 1 {
        let off = pairs * 8;
        let (b0, g0, r0) = (i32::from(row0[off]), i32::from(row0[off + 1]), i32::from(row0[off + 2]));
        let (b1, g1, r1) = (i32::from(row1[off]), i32::from(row1[off + 1]), i32::from(row1[off + 2]));
        y0[pairs * 2] = c.luma(r0, g0, b0);
        y1[pairs * 2] = c.luma(r1, g1, b1);
        let [u, v] = c.chroma((r0 + r1) >> 1, (g0 + g1) >> 1, (b0 + b1) >> 1);
        uv[pairs * 2] = u;
        uv[pairs * 2 + 1] = v;
    }
}

/// Packed strided BGRA to NV12 in limited ("video") range, in `matrix`,
/// each chroma sample the mean of its 2x2 block.
fn bgra_to_nv12_strided(w: usize, h: usize, stride: usize, bgra: &[u8], matrix: Matrix) -> Option<[Vec<u8>; 2]> {
    let row_bytes = w.checked_mul(4)?;
    if w == 0 || h == 0 || stride < row_bytes || bgra.len() < h.checked_mul(stride)? {
        return None;
    }
    let c = YuvCoeffs::for_matrix(matrix);
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let mut y = vec![0u8; w.checked_mul(h)?];
    let mut uv = vec![0u8; cw.checked_mul(ch)?.checked_mul(2)?];
    for cy in 0..(h / 2) {
        let r0 = cy * 2 * stride;
        let r1 = r0 + stride;
        let row0 = &bgra[r0..r0 + row_bytes];
        let row1 = &bgra[r1..r1 + row_bytes];
        let (y0, y1) = y[cy * 2 * w..(cy * 2 + 2) * w].split_at_mut(w);
        let uv_row = &mut uv[cy * cw * 2..(cy + 1) * cw * 2];
        bgra_row_pair(row0, row1, y0, y1, uv_row, w, c);
    }
    if h & 1 == 1 {
        let r = (h - 1) * stride;
        let row = &bgra[r..r + row_bytes];
        let y_row = &mut y[(h - 1) * w..h * w];
        let uv_row = &mut uv[(h / 2) * cw * 2..ch * cw * 2];
        let pairs = w / 2;
        let (s, _) = row[..pairs * 8].as_chunks::<8>();
        let (dy, _) = y_row[..pairs * 2].as_chunks_mut::<2>();
        let (duv, _) = uv_row[..pairs * 2].as_chunks_mut::<2>();
        let (s, dy, duv) = (&s[..pairs], &mut dy[..pairs], &mut duv[..pairs]);
        for i in 0..pairs {
            let p = s[i];
            let (b0, g0, r0) = (i32::from(p[0]), i32::from(p[1]), i32::from(p[2]));
            let (b1, g1, r1) = (i32::from(p[4]), i32::from(p[5]), i32::from(p[6]));
            dy[i] = [c.luma(r0, g0, b0), c.luma(r1, g1, b1)];
            duv[i] = c.chroma((r0 + r1) >> 1, (g0 + g1) >> 1, (b0 + b1) >> 1);
        }
        if w & 1 == 1 {
            let off = pairs * 8;
            let (b, g, r) = (i32::from(row[off]), i32::from(row[off + 1]), i32::from(row[off + 2]));
            y_row[pairs * 2] = c.luma(r, g, b);
            let [u, v] = c.chroma(r, g, b);
            uv_row[pairs * 2] = u;
            uv_row[pairs * 2 + 1] = v;
        }
    }
    Some([y, uv])
}

/// Packed BGRA to NV12 in limited ("video") range, in `matrix`, each
/// chroma sample the mean of its 2x2 block. `None` when the bytes don't
/// match the size.
pub fn bgra_to_nv12(width: u32, height: u32, bgra: &[u8], matrix: Matrix) -> Option<[Vec<u8>; 2]> {
    let (w, h) = (width as usize, height as usize);
    let stride = w.checked_mul(4)?;
    if w == 0 || h == 0 || bgra.len() != stride.checked_mul(h)? {
        return None;
    }
    bgra_to_nv12_strided(w, h, stride, bgra, matrix)
}

/// A frame as rune's surface takes it, NV12 in the matrix its size calls
/// for: odd sizes are cropped by a line or a column (NV12 needs both even).
pub fn to_byte_frame(frame: &Frame) -> Option<ByteFrame> {
    let (w, h) = (frame.width & !1, frame.height & !1);
    if w == 0 || h == 0 {
        return None;
    }
    let matrix = matrix_for(h);
    let planes = match &frame.pixels {
        Pixels::I420 { y, u, v } if w == frame.width && h == frame.height => i420_to_nv12(w, h, y, u, v)?,
        Pixels::I420 { y, u, v } => i420_to_nv12_strided(w, h, frame.width as usize, frame.width.div_ceil(2) as usize, y, u, v)?,
        Pixels::Bgra(bytes) if w == frame.width && h == frame.height => bgra_to_nv12(w, h, bytes, matrix)?,
        Pixels::Bgra(bytes) => bgra_to_nv12_strided(w as usize, h as usize, (frame.width as usize).checked_mul(4)?, bytes, matrix)?,
    };
    let transfer = if matrix == Matrix::Bt709 { Transfer::Bt709 } else { Transfer::Srgb };
    Some(ByteFrame { width: w, height: h, format: Format::Nv12Video, color: ColorInfo { matrix, transfer, gamut: rune::image::ColorGamut::Srgb }, planes })
}

/// One source on screen: its surface and the size of its last frame.
#[derive(Clone, Debug)]
pub struct SlotVideo {
    pub surface: NativeSurface,
    #[cfg(all(target_os = "linux", feature = "calls"))]
    tile: Option<Arc<processor::Tile>>,
    pub size: (u32, u32),
}

impl SlotVideo {
    pub(super) fn picture(&self, screen: rune::El) -> rune::El {
        #[cfg(all(target_os = "linux", feature = "calls"))]
        if let Some(tile) = &self.tile {
            return screen.pixels_fit(&tile.pixels, rune::SurfaceFit::Fill);
        }
        screen.native_surface(&self.surface, rune::SurfaceFit::Fill)
    }

    fn draws(&self) -> u64 {
        #[cfg(all(target_os = "linux", feature = "calls"))]
        if let Some(tile) = &self.tile {
            return tile.draws.load(Ordering::Relaxed);
        }
        self.surface.counts().0
    }

    fn native(&self) -> bool {
        #[cfg(all(target_os = "linux", feature = "calls"))]
        {
            self.tile.is_none()
        }
        #[cfg(not(all(target_os = "linux", feature = "calls")))]
        {
            true
        }
    }
}

/// The sources a pump has frames for, as the window last copied them.
#[derive(Clone, Debug, Default)]
pub struct Board {
    pub slots: BTreeMap<usize, SlotVideo>,
    /// Bumped when a slot comes or goes, resizes or changes renderer.
    pub rev: u64,
}

/// How long a surface goes undrawn while frames go to it before they
/// stop (the window minimised or hidden, the tile not drawn), as the video
/// player's sink does (`video::player`).
const UNSEEN: Duration = Duration::from_millis(250);
/// Poll interval while frames are arriving or slots are changing.
const ACTIVE_POLL: Duration = Duration::from_millis(4);
/// Poll interval once no frames have been pushed for [`UNSEEN`] (audio-only
/// call, minimised window, static screen), snapping back to [`ACTIVE_POLL`]
/// on the first frame or board change.
const IDLE_POLL: Duration = Duration::from_millis(32);

fn poll_interval(last_active: Instant, now: Instant) -> Duration {
    if now.saturating_duration_since(last_active) >= UNSEEN { IDLE_POLL } else { ACTIVE_POLL }
}

/// Whether `slot`'s surface has gone undrawn for [`UNSEEN`] while frames
/// went to it; its draws noted as they move.
fn is_unseen(drawn: &mut BTreeMap<usize, (u64, Instant)>, slot: usize, draws: u64, now: Instant) -> bool {
    match drawn.get(&slot) {
        Some(&(at, since)) if at == draws => now.saturating_duration_since(since) > UNSEEN,
        _ => {
            drawn.insert(slot, (draws, now));
            false
        }
    }
}

/// Pushes a feed's new frames into one surface per slot.
pub struct Pump {
    board: Arc<Mutex<Board>>,
    /// Mirror of `board.rev` so [`Feed::step`] checks for layout changes
    /// without locking `board`.
    rev: Arc<AtomicU64>,
    /// Pump-local mirror of `board.slots` (the pump is the sole writer),
    /// avoiding mutex locks on unchanged and steady-state frame polls.
    slots: BTreeMap<usize, SlotVideo>,
    seen: BTreeMap<usize, u64>,
    /// Each slot's surface's draws when they last moved, and when that
    /// was: a slot whose surface hasn't drawn for [`UNSEEN`] is pushed
    /// nothing (nor converted) until it draws again.
    drawn: BTreeMap<usize, (u64, Instant)>,
    wake: Option<rune::Waker>,
    /// Converting and pushing, in total and how many frames, for the log.
    spent: Duration,
    pushed: u64,
}

impl Pump {
    pub fn new(wake: Option<rune::Waker>) -> Pump {
        Pump {
            board: Arc::default(),
            rev: Arc::new(AtomicU64::new(0)),
            slots: BTreeMap::new(),
            seen: BTreeMap::new(),
            drawn: BTreeMap::new(),
            wake,
            spent: Duration::ZERO,
            pushed: 0,
        }
    }

    /// The board the window copies.
    pub fn board(&self) -> Arc<Mutex<Board>> {
        self.board.clone()
    }

    /// Push what is new in `frames`; a slot that has none any more goes.
    /// Whether the board changed (a slot came or went, or resized). The
    /// board is locked only when slots come, go or resize: unchanged polls
    /// and steady-state frames convert and push without taking the lock.
    pub fn step(&mut self, frames: Vec<(usize, Frame)>) -> bool {
        self.step_inner(frames, #[cfg(all(target_os = "linux", feature = "calls"))] &mut processor::Camera::Native).0
    }

    fn step_inner(
        &mut self,
        frames: Vec<(usize, Frame)>,
        #[cfg(all(target_os = "linux", feature = "calls"))] camera: &mut processor::Camera,
    ) -> (bool, bool) {
        let any_gone = self.slots.keys().any(|slot| !frames.iter().any(|(s, _)| s == slot));
        let any_fresh = frames.iter().any(|(slot, frame)| self.seen.get(slot) != Some(&frame.seq));
        if !any_gone && !any_fresh {
            return (false, false);
        }

        let mut changed = false;
        if any_gone {
            let Ok(mut board) = self.board.lock() else { return (false, false) };
            let gone: Vec<usize> = self.slots.keys().copied().filter(|slot| !frames.iter().any(|(s, _)| s == slot)).collect();
            for slot in gone {
                self.slots.remove(&slot);
                board.slots.remove(&slot);
                self.seen.remove(&slot);
                self.drawn.remove(&slot);
                changed = true;
            }
            if changed {
                board.rev += 1;
                self.rev.store(board.rev, Ordering::Release);
            }
        }

        let before = self.pushed;
        let mut came: Vec<(usize, SlotVideo)> = Vec::new();
        let mut checked_at: Option<Instant> = None;
        #[cfg(all(target_os = "linux", feature = "calls"))]
        match frames.len() {
            0 if matches!(camera, processor::Camera::Active(_)) => *camera = processor::Camera::New,
            2.. => *camera = processor::Camera::Native,
            _ => {}
        }
        for (slot, frame) in frames {
            if self.seen.get(&slot) == Some(&frame.seq) {
                continue;
            }
            // Nobody sees it: neither converted nor pushed (nor taken as
            // seen, so the latest goes once it is drawn again).
            if let Some(shown) = self.slots.get(&slot) {
                let now = *checked_at.get_or_insert_with(Instant::now);
                if is_unseen(&mut self.drawn, slot, shown.draws(), now) {
                    continue;
                }
            }
            self.seen.insert(slot, frame.seq);
            let started = Instant::now();
            let existing = self.slots.get(&slot);
            #[cfg(all(target_os = "linux", feature = "calls"))]
            if !matches!(slot, LOCAL_PREVIEW | REMOTE_SHARE | LOCAL_SHARE)
                && !matches!(camera, processor::Camera::Native)
                && matches!(frame.pixels, Pixels::I420 { .. })
            {
                let tile = existing.and_then(|v| v.tile.clone()).unwrap_or_default();
                if camera.push(&frame, &tile) {
                    let size = (frame.width, frame.height);
                    if existing.is_none_or(|v| v.size != size || v.native()) {
                        came.push((slot, SlotVideo { surface: NativeSurface::new(), size, tile: Some(tile) }));
                    }
                    self.note_frame(started);
                    continue;
                }
            }
            let Some(bytes) = to_byte_frame(&frame) else {
                log::debug!("video slot {slot}: a {}x{} frame doesn't match its bytes; skipped", frame.width, frame.height);
                continue;
            };
            let size = (bytes.width, bytes.height);
            let surface = existing.map(|v| v.surface.clone()).unwrap_or_default();
            if let Err(e) = surface.push_bytes(bytes, frame.seq) {
                log::warn!("video slot {slot}: the surface refused a {}x{} frame: {e}", size.0, size.1);
                continue;
            }
            if existing.is_none_or(|v| v.size != size || !v.native()) {
                came.push((slot, SlotVideo {
                    surface, size,
                    #[cfg(all(target_os = "linux", feature = "calls"))]
                    tile: None,
                }));
            }
            self.note_frame(started);
        }
        if !came.is_empty()
            && let Ok(mut board) = self.board.lock()
        {
            for (slot, video) in came {
                self.slots.insert(slot, video.clone());
                board.slots.insert(slot, video);
            }
            board.rev += 1;
            self.rev.store(board.rev, Ordering::Release);
            changed = true;
        }
        let active = changed || self.pushed != before;
        // A surface waker would fire inside each push_bytes, before new
        // slots are visible. Wake once with the whole batch ready instead.
        if active
            && let Some(wake) = &self.wake
        {
            wake();
        }
        (changed, active)
    }

    fn note_frame(&mut self, started: Instant) {
        self.spent += started.elapsed();
        self.pushed += 1;
        if self.pushed.is_multiple_of(300) {
            log::info!("video: {} frames converted and pushed, {:.2} ms each on average", self.pushed, self.spent.as_secs_f64() * 1000. / self.pushed as f64);
        }
    }

    /// Run until the feed goes or `stop` is set. Even with notifications,
    /// check at the idle interval for a new media session or a hidden
    /// surface becoming visible again.
    pub fn spawn(mut self, feed: Weak<dyn FrameFeed>, stop: Arc<AtomicBool>) -> Option<std::thread::JoinHandle<()>> {
        let spawned = std::thread::Builder::new().name("teams-rune-video".into()).spawn(move || {
            let mut last_active = Instant::now();
            let pump = Arc::new(std::thread::current());
            #[cfg(all(target_os = "linux", feature = "calls"))]
            let mut camera = processor::Camera::New;
            while !stop.load(Ordering::Acquire) {
                let Some(feed) = feed.upgrade() else { break };
                let watched = feed.watch_frames(&pump);
                let polling = watched.is_none();
                let frames = watched.unwrap_or_else(|| feed.frames());
                drop(feed);
                let (_, active) = self.step_inner(frames, #[cfg(all(target_os = "linux", feature = "calls"))] &mut camera);
                let now = Instant::now();
                if active {
                    last_active = now;
                }
                if stop.load(Ordering::Acquire) {
                    break;
                }
                std::thread::park_timeout(if polling { poll_interval(last_active, now) } else { IDLE_POLL });
            }
        });
        match spawned {
            Ok(handle) => Some(handle),
            Err(e) => {
                log::warn!("video: could not start a frame thread ({e}); pushing on window polls");
                None
            }
        }
    }
}

/// A pump running for one feed: on its thread in a window, stepped by
/// hand headless.
pub struct Feed {
    pub source: Arc<dyn FrameFeed>,
    pub board: Arc<Mutex<Board>>,
    rev: Arc<AtomicU64>,
    run: Running,
    /// The board's rev when [`Feed::step`] last looked.
    looked: u64,
}

enum Running {
    /// Headless: [`Feed::step`] pushes.
    ByHand(Pump),
    /// On its own thread until dropped (or [`Feed::stop`], which joins it).
    Thread { stop: Arc<AtomicBool>, thread: Option<std::thread::JoinHandle<()>> },
}

impl Feed {
    /// A pump for `source`: on a thread when there is a `wake` to tell
    /// the window with.
    pub fn start(source: Arc<dyn FrameFeed>, wake: Option<rune::Waker>) -> Feed {
        crate::quit::note_video();
        let pump = Pump::new(None);
        let mut feed = Feed {
            source,
            board: pump.board(),
            rev: pump.rev.clone(),
            run: Running::ByHand(pump),
            looked: 0,
        };
        if let Some(wake) = wake {
            feed.go_threaded(wake);
        }
        feed
    }

    /// Go on on a thread of its own with `wake` (the window's, given once
    /// it has one), keeping the surfaces it has.
    pub fn go_threaded(&mut self, wake: rune::Waker) {
        let Running::ByHand(fallback) = &mut self.run else { return };
        let mut pump = std::mem::replace(fallback, Pump::new(None));
        pump.wake = Some(wake);
        let stop = Arc::new(AtomicBool::new(false));
        if let Some(thread) = pump.spawn(Arc::downgrade(&self.source), stop.clone()) {
            self.run = Running::Thread { stop, thread: Some(thread) };
        } else {
            // A failed spawn drops its closure. Reattach the manual pump to
            // the same surfaces and revision that the window still reads.
            fallback.board = self.board.clone();
            fallback.rev = self.rev.clone();
            if let Ok(board) = self.board.lock() {
                fallback.slots.clone_from(&board.slots);
            }
        }
    }

    /// Push what is new now, headless (in a window the pump's thread
    /// does). Whether the board changed since the last step, by this push
    /// or on that thread, whose wake runs the window's poll but not its
    /// view: a view drawing the board from the feed runs again for it.
    pub fn step(&mut self) -> bool {
        if let Running::ByHand(pump) = &mut self.run {
            pump.step(self.source.frames());
        }
        let rev = self.rev.load(Ordering::Acquire);
        std::mem::replace(&mut self.looked, rev) != rev
    }

    /// The board as it is now.
    pub fn snapshot(&self) -> Board {
        self.board.lock().map(|b| b.clone()).unwrap_or_default()
    }
}

impl Feed {
    /// Stop the pump and wait for its thread to end, so nothing is pushed
    /// to the surfaces after (the app quitting, `quit.rs`).
    pub fn stop(mut self) {
        if let Running::Thread { stop, thread } = &mut self.run {
            stop.store(true, Ordering::Release);
            if let Some(thread) = thread.take() {
                thread.thread().unpark();
                if thread.join().is_err() {
                    log::warn!("video: the pump's thread panicked as it stopped");
                }
            }
        }
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        if let Running::Thread { stop, thread } = &self.run {
            stop.store(true, Ordering::Release);
            if let Some(thread) = thread {
                thread.thread().unpark();
            }
        }
    }
}

/// A moving test pattern per slot, made on demand at 30 frames a second by default
/// from when it was made: a synthetic source for the video scene and the
/// windowed measurement (no camera, no call). Each slot is tinted its own
/// way; bars scroll and a block bounces, so a stalled tile shows.
pub struct TestPattern {
    pub slots: Vec<(usize, u32, u32)>,
    fps: u32,
    started: Instant,
    cache: Mutex<BTreeMap<usize, Frame>>,
}

impl TestPattern {
    pub fn new(slots: Vec<(usize, u32, u32)>) -> TestPattern {
        TestPattern { slots, fps: 30, started: Instant::now(), cache: Mutex::new(BTreeMap::new()) }
    }

    /// One incoming camera matching the call harness's synthetic sender.
    pub(super) fn incoming(slot: usize) -> Self {
        Self { fps: 20, ..Self::new(vec![(slot, 960, 540)]) }
    }

    /// Frame `n` of `slot` (`i` its place), `w` by `h`, as a decoder
    /// hands it over: I420.
    pub fn draw(i: usize, n: u64, w: u32, h: u32) -> Pixels {
        let (w, h) = (w as usize, h as usize);
        let shift = (n as usize).wrapping_mul(4);
        let mut y = vec![16u8; w * h];
        for (row, line) in y.chunks_exact_mut(w).enumerate() {
            let off = row.wrapping_add(shift);
            for (x, p) in line.iter_mut().enumerate() {
                *p = 16 + (x.wrapping_add(off) & 0x7f) as u8;
            }
        }
        let side = (h / 4) & !1;
        let bounce = |t: usize, span: usize| if span == 0 { 0 } else if t % (2 * span) <= span { t % (2 * span) } else { 2 * span - t % (2 * span) };
        let (bx, by) = (bounce(n as usize * 9, w - side) & !1, bounce(n as usize * 5, h - side) & !1);
        for line in y.chunks_exact_mut(w).skip(by).take(side) {
            line[bx..bx + side].fill(235);
        }
        const TINTS: [(u8, u8); 6] = [(128, 128), (90, 170), (170, 90), (100, 100), (160, 160), (140, 110)];
        let (cb, cr) = TINTS[i % TINTS.len()];
        let n_c = w.div_ceil(2) * h.div_ceil(2);
        Pixels::I420 { y: Arc::new(y), u: Arc::new(vec![cb; n_c]), v: Arc::new(vec![cr; n_c]) }
    }
}

impl FrameFeed for TestPattern {
    fn frames(&self) -> Vec<(usize, Frame)> {
        let n = (self.started.elapsed().as_secs_f64() * f64::from(self.fps)) as u64 + 1;
        let Ok(mut cache) = self.cache.lock() else { return Vec::new() };
        self.slots
            .iter()
            .enumerate()
            .map(|(i, &(slot, w, h))| {
                let frame = match cache.get(&slot) {
                    Some(f) if f.seq == n => f.clone(),
                    _ => {
                        let f = Frame { width: w, height: h, seq: n, pixels: TestPattern::draw(i, n, w, h) };
                        cache.insert(slot, f.clone());
                        f
                    }
                };
                (slot, frame)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn i420_repacks_with_the_chroma_interleaved() {
        let y = vec![1, 2, 3, 4, 5, 6, 7, 8];
        let [y2, uv] = i420_to_nv12(4, 2, &y, &[10, 11], &[20, 21]).unwrap_or_default();
        assert_eq!(y2, y);
        assert_eq!(uv, [10, 20, 11, 21]);
        assert!(i420_to_nv12(4, 2, &y, &[10], &[20, 21]).is_none(), "a short plane is refused");
    }

    #[test]
    fn bgra_white_black_and_grey_land_on_videos_range() {
        let px = |b: u8, g: u8, r: u8| [b, g, r, 255];
        let frame: Vec<u8> = [px(255, 255, 255), px(255, 255, 255), px(0, 0, 0), px(0, 0, 0)].concat();
        let [y, uv] = bgra_to_nv12(2, 2, &frame, Matrix::Bt709).unwrap_or_default();
        assert_eq!(y, [235, 235, 16, 16]);
        // Grey has no colour: both chroma samples sit at the middle.
        assert_eq!(uv, [128, 128]);
        let red: Vec<u8> = [px(0, 0, 255); 4].concat();
        let [y, uv] = bgra_to_nv12(2, 2, &red, Matrix::Bt601).unwrap_or_default();
        assert_eq!(y, [81; 4], "BT.601 red's luma");
        assert!(uv[1] > 230 && uv[0] < 110, "red is high Cr, low Cb: {uv:?}");
        let [y, uv] = bgra_to_nv12(2, 2, &red, Matrix::Bt2020).unwrap_or_default();
        assert_eq!(y, [74; 4], "BT.2020 red's luma");
        assert_eq!(uv, [97, 240]);
    }

    #[test]
    fn hd_is_bt709_and_sd_bt601() {
        assert_eq!(matrix_for(720), Matrix::Bt709);
        assert_eq!(matrix_for(360), Matrix::Bt601);
        let frame = Frame { width: 1280, height: 720, seq: 1, pixels: TestPattern::draw(0, 1, 1280, 720) };
        let bytes = to_byte_frame(&frame).map(|b| (b.width, b.height, b.format, b.color.matrix, b.planes[1].len()));
        assert_eq!(bytes, Some((1280, 720, Format::Nv12Video, Matrix::Bt709, 1280 * 720 / 2)));
    }

    #[test]
    fn an_odd_frame_is_cropped_to_even() {
        let frame = Frame { width: 5, height: 3, seq: 1, pixels: Pixels::Bgra(Arc::new(vec![0; 5 * 3 * 4])) };
        assert_eq!(to_byte_frame(&frame).map(|b| (b.width, b.height, b.planes[0].len())), Some((4, 2, 8)));
    }

    #[test]
    fn a_pump_pushes_each_frame_once_and_drops_a_source_that_went() {
        let mut pump = Pump::new(None);
        let frame = |seq| Frame { width: 64, height: 36, seq, pixels: TestPattern::draw(0, seq, 64, 36) };
        assert!(pump.step(vec![(3, frame(1))]), "a new slot changes the board");
        let surface = pump.board().lock().map(|b| b.slots[&3].surface.clone()).ok();
        assert!(!pump.step(vec![(3, frame(1))]), "the same frame again changes nothing");
        assert!(!pump.step(vec![(3, frame(2))]), "a new frame alone doesn't change the board");
        assert_eq!(pump.board().lock().map(|b| b.slots[&3].size).ok(), Some((64, 36)));
        assert!(surface.and_then(|s| s.last_error()).is_none());
        assert!(pump.step(Vec::new()), "the source went");
        assert!(pump.board().lock().map(|b| b.slots.is_empty()).unwrap_or(false));
    }

    #[test]
    fn a_video_batch_wakes_once_for_all_its_frames_and_board_changes() {
        let wakes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let observed = wakes.clone();
        let mut pump = Pump::new(Some(Arc::new(move || {
            observed.fetch_add(1, Ordering::Relaxed);
        })));
        let batch = |seq, width| [1, 2].into_iter().map(|slot| {
            (slot, Frame { width, height: 36, seq, pixels: TestPattern::draw(slot, seq, width, 36) })
        }).collect();
        assert!(pump.step(batch(1, 64)));
        assert_eq!(wakes.load(Ordering::Relaxed), 1);
        assert!(!pump.step(batch(1, 64)), "the same frames need no wake");
        assert_eq!(wakes.load(Ordering::Relaxed), 1);
        assert!(!pump.step(batch(2, 64)), "fresh frames redraw without a layout change");
        assert_eq!(wakes.load(Ordering::Relaxed), 2);
        assert!(pump.step(batch(3, 128)));
        assert_eq!(wakes.load(Ordering::Relaxed), 3);
        assert!(pump.step(Vec::new()));
        assert_eq!(wakes.load(Ordering::Relaxed), 4);
    }

    #[test]
    fn a_slot_nobody_draws_is_neither_converted_nor_pushed() {
        // Headless, nothing draws the surfaces: as with the window
        // minimised. Frames go while the surface may yet draw them, then
        // stop; the board keeps the slot.
        let mut pump = Pump::new(None);
        let frame = |seq| Frame { width: 64, height: 36, seq, pixels: TestPattern::draw(0, seq, 64, 36) };
        pump.step(vec![(3, frame(1))]);
        pump.step(vec![(3, frame(2))]);
        assert_eq!(pump.pushed, 2);
        std::thread::sleep(UNSEEN + Duration::from_millis(50));
        assert!(!pump.step(vec![(3, frame(3))]));
        assert_eq!((pump.pushed, pump.seen.get(&3)), (2, Some(&2)), "frame 3 skipped, still to go once drawn");
        assert!(pump.board().lock().map(|b| b.slots.contains_key(&3)).unwrap_or(false));
    }

    #[test]
    fn fused_bgra_to_nv12_is_bit_exact_with_reference_across_even_and_odd_sizes() {
        fn reference(width: u32, height: u32, bgra: &[u8], matrix: Matrix) -> [Vec<u8>; 2] {
            let (w, h) = (width as usize, height as usize);
            let c = YuvCoeffs::for_matrix(matrix);
            let mut y = vec![0u8; w * h];
            for (src, dst) in bgra.as_chunks::<4>().0.iter().zip(y.iter_mut()) {
                *dst = c.luma(i32::from(src[2]), i32::from(src[1]), i32::from(src[0]));
            }
            let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
            let mut uv = vec![128u8; cw * ch * 2];
            for cy in 0..ch {
                for cx in 0..cw {
                    let (mut r, mut g, mut b, mut n) = (0, 0, 0, 0);
                    for (dy, dx) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                        let (py, px) = (cy * 2 + dy, cx * 2 + dx);
                        if py < h && px < w {
                            let i = (py * w + px) * 4;
                            b += i32::from(bgra[i]);
                            g += i32::from(bgra[i + 1]);
                            r += i32::from(bgra[i + 2]);
                            n += 1;
                        }
                    }
                    let [u, v] = c.chroma(r / n, g / n, b / n);
                    let i = (cy * cw + cx) * 2;
                    uv[i] = u;
                    uv[i + 1] = v;
                }
            }
            [y, uv]
        }

        for matrix in [Matrix::Bt601, Matrix::Bt709, Matrix::Bt2020] {
            for (w, h) in [(1, 1), (1, 3), (3, 1), (2, 2), (5, 3), (7, 6), (16, 10), (17, 13)] {
                let mut bgra = Vec::with_capacity((w * h * 4) as usize);
                for py in 0..h {
                    for px in 0..w {
                        let k = py * 31 + px * 17;
                        bgra.extend_from_slice(&[(k * 7) as u8, (k * 13 + 3) as u8, (k * 29 + 11) as u8, 255]);
                    }
                }
                assert_eq!(bgra_to_nv12(w, h, &bgra, matrix), Some(reference(w, h, &bgra, matrix)), "{matrix:?} {w}x{h}");
            }
        }
    }

    #[test]
    fn strided_odd_frame_cropping_matches_even_planes_for_bgra_and_i420() {
        let (fw, fh) = (7u32, 5u32);
        let mut bgra = Vec::with_capacity((fw * fh * 4) as usize);
        for py in 0..fh {
            for px in 0..fw {
                bgra.extend_from_slice(&[(px * 37) as u8, (py * 53) as u8, ((px + py) * 29) as u8, 255]);
            }
        }
        let cropped_bgra: Vec<u8> = bgra.chunks_exact(fw as usize * 4).take(4).flat_map(|row| row[..6 * 4].iter().copied()).collect();
        let got = to_byte_frame(&Frame { width: fw, height: fh, seq: 1, pixels: Pixels::Bgra(Arc::new(bgra)) });
        assert_eq!(got.as_ref().map(|b| &b.planes), bgra_to_nv12(6, 4, &cropped_bgra, Matrix::Bt601).as_ref());

        let (cw, ch) = (fw.div_ceil(2) as usize, fh.div_ceil(2) as usize);
        let y: Vec<u8> = (0..(fw * fh) as usize).map(|i| (i * 11) as u8).collect();
        let u: Vec<u8> = (0..cw * ch).map(|i| (i * 17 + 5) as u8).collect();
        let v: Vec<u8> = (0..cw * ch).map(|i| (i * 23 + 9) as u8).collect();
        let cropped_y: Vec<u8> = y.chunks_exact(fw as usize).take(4).flat_map(|r| r[..6].iter().copied()).collect();
        let cropped_u: Vec<u8> = u.chunks_exact(cw).take(2).flat_map(|r| r[..3].iter().copied()).collect();
        let cropped_v: Vec<u8> = v.chunks_exact(cw).take(2).flat_map(|r| r[..3].iter().copied()).collect();
        let got_i420 = to_byte_frame(&Frame {
            width: fw,
            height: fh,
            seq: 1,
            pixels: Pixels::I420 { y: Arc::new(y), u: Arc::new(u), v: Arc::new(v) },
        });
        assert_eq!(got_i420.as_ref().map(|b| &b.planes), i420_to_nv12(6, 4, &cropped_y, &cropped_u, &cropped_v).as_ref());
    }

    #[test]
    fn steady_state_frames_do_not_lock_the_board() {
        let mut pump = Pump::new(None);
        let frame = |seq| Frame { width: 64, height: 36, seq, pixels: TestPattern::draw(0, seq, 64, 36) };
        assert!(pump.step(vec![(3, frame(1))]));
        let board = pump.board();
        // Hold the board lock while unchanged and steady-state frames run:
        // neither path needs the board mutex, so neither blocks or deadlocks.
        let _guard = board.lock().unwrap_or_else(|e| e.into_inner());
        assert!(!pump.step(vec![(3, frame(1))]), "unchanged poll skips board lock");
        assert!(!pump.step(vec![(3, frame(2))]), "same-size fresh frame skips board lock");
        assert_eq!(pump.pushed, 2);
    }

    #[test]
    fn idle_poll_backs_off_after_unseen_and_empty_feed_stops_cleanly() {
        let now = Instant::now();
        assert_eq!(poll_interval(now, now), ACTIVE_POLL);
        assert_eq!(poll_interval(now, now + UNSEEN - Duration::from_millis(1)), ACTIVE_POLL);
        assert_eq!(poll_interval(now, now + UNSEEN), IDLE_POLL);

        struct EmptyFeed;
        impl FrameFeed for EmptyFeed {
            fn frames(&self) -> Vec<(usize, Frame)> {
                Vec::new()
            }
        }
        let wakes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let observed = wakes.clone();
        let feed = Feed::start(
            Arc::new(EmptyFeed),
            Some(Arc::new(move || {
                observed.fetch_add(1, Ordering::Relaxed);
            })),
        );
        std::thread::sleep(UNSEEN + Duration::from_millis(20));
        let stopping = Instant::now();
        feed.stop();
        assert!(stopping.elapsed() < Duration::from_secs(1), "stop unparks and joins promptly");
        assert_eq!(wakes.load(Ordering::Relaxed), 0, "an empty feed never wakes the window");
    }
}
