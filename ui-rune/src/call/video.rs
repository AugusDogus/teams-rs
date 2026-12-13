//! A call's video on screen: one `NativeSurface` per source (our camera,
//! each remote camera's slot, a shared screen), fed NV12, which rune turns
//! to colour on the GPU (spike S1: 6 tiles at 30 fps, 1.5 bytes a pixel
//! uploaded instead of 4). A decoder's I420 is repacked to NV12 (the
//! chroma interleaved); the BGRA teams-call hands its UI today (what the
//! GPUI app draws) is converted here, at the edge, off the UI thread.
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
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use rune::NativeSurface;
use rune::native_surface::{ByteFrame, ColorInfo, Format, Matrix, Transfer};

/// Our camera's slot.
pub const LOCAL_PREVIEW: usize = 0;
/// Someone else's shared screen.
pub const REMOTE_SHARE: usize = usize::MAX - 1;
/// Our own shared screen, as sent.
pub const LOCAL_SHARE: usize = usize::MAX;

/// A decoded picture's pixels.
#[derive(Clone)]
pub enum Pixels {
    /// Packed BGRA, 4 bytes a pixel (teams-call's `VideoFrame`).
    Bgra(Arc<Vec<u8>>),
    /// Planar Y, U and V, U and V at half size each way (openh264's
    /// output), tightly packed.
    I420 { y: Arc<Vec<u8>>, u: Arc<Vec<u8>>, v: Arc<Vec<u8>> },
}

/// A source's latest picture.
#[derive(Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// Counts up per source, so a new frame is told from the last.
    pub seq: u64,
    pub pixels: Pixels,
}

/// What a pump reads: each video source's latest frame, by slot.
pub trait FrameFeed: Send + Sync {
    fn frames(&self) -> Vec<(usize, Frame)>;
}

/// I420 to NV12: Y as it is, U and V interleaved. `None` when the planes
/// don't match the size.
pub fn i420_to_nv12(width: u32, height: u32, y: &[u8], u: &[u8], v: &[u8]) -> Option<[Vec<u8>; 2]> {
    let (w, h) = (width as usize, height as usize);
    let chroma = w.div_ceil(2) * h.div_ceil(2);
    if y.len() != w * h || u.len() != chroma || v.len() != chroma {
        return None;
    }
    let mut uv = vec![0; chroma * 2];
    for ((pair, u), v) in uv.chunks_exact_mut(2).zip(u).zip(v) {
        pair[0] = *u;
        pair[1] = *v;
    }
    Some([y.to_vec(), uv])
}

/// The matrix a picture `height` lines tall is coded in.
pub fn matrix_for(height: u32) -> Matrix {
    if height <= 576 { Matrix::Bt601 } else { Matrix::Bt709 }
}

/// Packed BGRA to NV12 in limited ("video") range, in `matrix`, each
/// chroma sample the mean of its 2x2 block. `None` when the bytes don't
/// match the size.
pub fn bgra_to_nv12(width: u32, height: u32, bgra: &[u8], matrix: Matrix) -> Option<[Vec<u8>; 2]> {
    let (w, h) = (width as usize, height as usize);
    if bgra.len() != w * h * 4 || w == 0 || h == 0 {
        return None;
    }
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
    let mut y = vec![0u8; w * h];
    for (src, dst) in bgra.chunks_exact(4).zip(y.iter_mut()) {
        let (b, g, r) = (i32::from(src[0]), i32::from(src[1]), i32::from(src[2]));
        *dst = (16 + ((yr * r + yg * g + yb * b + 32768) >> 16)).clamp(0, 255) as u8;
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
            let (r, g, b) = (r / n, g / n, b / n);
            let i = (cy * cw + cx) * 2;
            uv[i] = (128 + ((ur * r + ug * g + ub * b + 32768) >> 16)).clamp(0, 255) as u8;
            uv[i + 1] = (128 + ((vr * r + vg * g + vb * b + 32768) >> 16)).clamp(0, 255) as u8;
        }
    }
    Some([y, uv])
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
        Pixels::I420 { y, u, v } => {
            let (fw, cw) = (frame.width as usize, frame.width.div_ceil(2) as usize);
            let y: Vec<u8> = y.chunks_exact(fw).take(h as usize).flat_map(|row| row[..w as usize].iter().copied()).collect();
            let crop = |p: &[u8]| -> Vec<u8> { p.chunks_exact(cw).take(h as usize / 2).flat_map(|row| row[..w as usize / 2].iter().copied()).collect() };
            i420_to_nv12(w, h, &y, &crop(u), &crop(v))?
        }
        Pixels::Bgra(bytes) if w == frame.width && h == frame.height => bgra_to_nv12(w, h, bytes, matrix)?,
        Pixels::Bgra(bytes) => {
            let fw = frame.width as usize * 4;
            let cropped: Vec<u8> = bytes.chunks_exact(fw).take(h as usize).flat_map(|row| row[..w as usize * 4].iter().copied()).collect();
            bgra_to_nv12(w, h, &cropped, matrix)?
        }
    };
    let transfer = if matrix == Matrix::Bt709 { Transfer::Bt709 } else { Transfer::Srgb };
    Some(ByteFrame { width: w, height: h, format: Format::Nv12Video, color: ColorInfo { matrix, transfer, gamut: rune::image::ColorGamut::Srgb }, planes })
}

/// One source on screen: its surface and the size of its last frame.
#[derive(Clone, Debug)]
pub struct SlotVideo {
    pub surface: NativeSurface,
    pub size: (u32, u32),
}

/// The sources a pump has frames for, as the window last copied them.
#[derive(Clone, Debug, Default)]
pub struct Board {
    pub slots: BTreeMap<usize, SlotVideo>,
    /// Bumped when a slot comes or goes, or its size changes.
    pub rev: u64,
}

/// How long a surface goes undrawn while frames go to it before they
/// stop (the window minimised or hidden, the tile not drawn), as the video
/// player's sink does (`video::player`).
const UNSEEN: Duration = Duration::from_millis(250);

/// Pushes a feed's new frames into one surface per slot.
pub struct Pump {
    board: Arc<Mutex<Board>>,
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
        Pump { board: Arc::default(), seen: BTreeMap::new(), drawn: BTreeMap::new(), wake, spent: Duration::ZERO, pushed: 0 }
    }

    /// The board the window copies.
    pub fn board(&self) -> Arc<Mutex<Board>> {
        self.board.clone()
    }

    /// Whether `slot`'s surface has gone undrawn for [`UNSEEN`] while
    /// frames went to it; its draws noted as they move.
    fn unseen(&mut self, slot: usize, surface: &NativeSurface) -> bool {
        let draws = surface.counts().0;
        match self.drawn.get(&slot) {
            Some(&(at, since)) if at == draws => since.elapsed() > UNSEEN,
            _ => {
                self.drawn.insert(slot, (draws, Instant::now()));
                false
            }
        }
    }

    /// Push what is new in `frames`; a slot that has none any more goes.
    /// Whether the board changed (a slot came or went, or resized). The
    /// board is locked only to read and change its slots: frames are
    /// converted and pushed outside it, so the window's copy of it never
    /// waits on a conversion.
    pub fn step(&mut self, frames: Vec<(usize, Frame)>) -> bool {
        let mut changed = false;
        // The slots gone, and the surfaces of those with a new frame.
        let fresh: Vec<(usize, Frame, Option<SlotVideo>)> = {
            let Ok(mut board) = self.board.lock() else { return false };
            let gone: Vec<usize> = board.slots.keys().copied().filter(|slot| !frames.iter().any(|(s, _)| s == slot)).collect();
            for slot in gone {
                board.slots.remove(&slot);
                self.seen.remove(&slot);
                self.drawn.remove(&slot);
                changed = true;
            }
            if changed {
                board.rev += 1;
            }
            let seen = &self.seen;
            frames.into_iter().filter(|(slot, frame)| seen.get(slot) != Some(&frame.seq)).map(|(slot, frame)| (slot, frame, board.slots.get(&slot).cloned())).collect()
        };
        let before = self.pushed;
        let mut came: Vec<(usize, SlotVideo)> = Vec::new();
        for (slot, frame, shown) in fresh {
            // Nobody sees it: neither converted nor pushed (nor taken as
            // seen, so the latest goes once it is drawn again).
            if let Some(shown) = &shown
                && self.unseen(slot, &shown.surface)
            {
                continue;
            }
            self.seen.insert(slot, frame.seq);
            let started = Instant::now();
            let Some(bytes) = to_byte_frame(&frame) else {
                log::debug!("video slot {slot}: a {}x{} frame doesn't match its bytes; skipped", frame.width, frame.height);
                continue;
            };
            let size = (bytes.width, bytes.height);
            let surface = shown.as_ref().map_or_else(NativeSurface::new, |s| s.surface.clone());
            // A new slot's surface has its first frame before the board
            // has it, so no tile is drawn empty.
            if let Err(e) = surface.push_bytes(bytes, frame.seq) {
                log::warn!("video slot {slot}: the surface refused a {}x{} frame: {e}", size.0, size.1);
                continue;
            }
            self.spent += started.elapsed();
            self.pushed += 1;
            if self.pushed % 300 == 0 {
                log::info!("video: {} frames converted and pushed, {:.2} ms each on average", self.pushed, self.spent.as_secs_f64() * 1000. / self.pushed as f64);
            }
            if shown.as_ref().is_none_or(|s| s.size != size) {
                came.push((slot, SlotVideo { surface, size }));
            }
        }
        if !came.is_empty()
            && let Ok(mut board) = self.board.lock()
        {
            for (slot, video) in came {
                match board.slots.get_mut(&slot) {
                    Some(entry) => entry.size = video.size,
                    None => {
                        board.slots.insert(slot, video);
                    }
                }
            }
            board.rev += 1;
            changed = true;
        }
        // A surface waker would fire inside each push_bytes, before new
        // slots are visible. Wake once with the whole batch ready instead.
        if (changed || self.pushed != before)
            && let Some(wake) = &self.wake
        {
            wake();
        }
        changed
    }

    /// Run on a thread of its own, reading `feed` every few milliseconds
    /// until it goes or `stop` is set.
    pub fn spawn(mut self, feed: Weak<dyn FrameFeed>, stop: Arc<AtomicBool>) -> Option<std::thread::JoinHandle<()>> {
        let spawned = std::thread::Builder::new().name("teams-rune-video".into()).spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                let Some(feed) = feed.upgrade() else { break };
                let frames = feed.frames();
                drop(feed);
                self.step(frames);
                std::thread::sleep(Duration::from_millis(4));
            }
        });
        match spawned {
            Ok(handle) => Some(handle),
            Err(e) => {
                log::warn!("video: no thread to push frames on ({e}); the tiles show faces");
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
        let pump = Pump::new(wake.clone());
        let board = pump.board();
        let run = match wake {
            Some(_) => {
                let stop = Arc::new(AtomicBool::new(false));
                match pump.spawn(Arc::downgrade(&source), stop.clone()) {
                    Some(thread) => Running::Thread { stop, thread: Some(thread) },
                    None => Running::ByHand(Pump::new(None)),
                }
            }
            None => Running::ByHand(pump),
        };
        Feed { source, board, run, looked: 0 }
    }

    /// Go on on a thread of its own with `wake` (the window's, given once
    /// it has one), keeping the surfaces it has.
    pub fn go_threaded(&mut self, wake: rune::Waker) {
        let Running::ByHand(pump) = &mut self.run else { return };
        let mut pump = std::mem::replace(pump, Pump::new(None));
        pump.wake = Some(wake);
        let stop = Arc::new(AtomicBool::new(false));
        if let Some(thread) = pump.spawn(Arc::downgrade(&self.source), stop.clone()) {
            self.run = Running::Thread { stop, thread: Some(thread) };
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
        let rev = self.board.lock().map(|b| b.rev).unwrap_or(self.looked);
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
            stop.store(true, Ordering::Relaxed);
            if let Some(thread) = thread.take()
                && thread.join().is_err()
            {
                log::warn!("video: the pump's thread panicked as it stopped");
            }
        }
    }
}

impl Drop for Feed {
    fn drop(&mut self) {
        if let Running::Thread { stop, .. } = &self.run {
            stop.store(true, Ordering::Relaxed);
        }
    }
}

/// A moving test pattern per slot, made on demand at 30 frames a second
/// from when it was made: a synthetic source for the video scene and the
/// windowed measurement (no camera, no call). Each slot is tinted its own
/// way; bars scroll and a block bounces, so a stalled tile shows.
pub struct TestPattern {
    pub slots: Vec<(usize, u32, u32)>,
    started: Instant,
    cache: Mutex<BTreeMap<usize, Frame>>,
}

impl TestPattern {
    pub fn new(slots: Vec<(usize, u32, u32)>) -> TestPattern {
        TestPattern { slots, started: Instant::now(), cache: Mutex::new(BTreeMap::new()) }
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
        let n = (self.started.elapsed().as_secs_f64() * 30.) as u64 + 1;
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
}
