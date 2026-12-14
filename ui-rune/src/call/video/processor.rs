//! One camera on a mostly static stage. The VA video engine scales the
//! decoder's planes directly to the visible tile. Rune blits the result
//! with the name and speaker ring, without a full-window GPU swapchain.

#![allow(unsafe_code, reason = "VA video processor FFI")]

use std::ffi::{c_int, c_void};
use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::ptr::NonNull;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use super::{Frame, Matrix, Pixels, matrix_for};
use crate::state::Teams;

type Size = (u32, u32);

// VA applies the YCbCr matrix. Rune also converts the HD transfer curve
// to sRGB. Match its shader without evaluating a power per channel.
static HD_TO_SRGB: LazyLock<[u8; 256]> = LazyLock::new(|| std::array::from_fn(|v| {
    let linear = rune::native_surface::linear(v as f32 / 255.0, rune::native_surface::Transfer::Bt709);
    (rune::color::srgb_encode(linear) * 255.0).round() as u8
}));

unsafe extern "C" {
    fn teams_vpp_open(fd: c_int, w: u32, h: u32, tw: u32, th: u32) -> *mut c_void;
    fn teams_vpp_frame(p: *mut c_void, y: *const u8, u: *const u8, v: *const u8, out: *mut u8, hd: c_int) -> c_int;
    fn teams_vpp_close(p: *mut c_void);
}

pub(super) struct Processor {
    handle: NonNull<c_void>,
    _device: File,
    source: Size,
    target: Size,
    spare: Vec<u8>,
}

impl Drop for Processor {
    fn drop(&mut self) {
        // SAFETY: we own the context, and its device stays open through teardown.
        unsafe { teams_vpp_close(self.handle.as_ptr()) }
    }
}

impl Processor {
    fn new((w, h): Size, (tw, th): Size) -> Option<Self> {
        for i in 128..144 {
            let Ok(device) = OpenOptions::new().read(true).write(true).open(format!("/dev/dri/renderD{i}")) else { continue };
            // SAFETY: the descriptor is live. The constructor checks dimensions and
            // releases partial allocations on unsupported devices.
            let handle = unsafe { teams_vpp_open(device.as_raw_fd(), w, h, tw, th) };
            if let Some(handle) = NonNull::new(handle) {
                log::info!("video: VA-API camera processing {w}x{h} to {tw}x{th}");
                return Some(Self { handle, _device: device, source: (w, h), target: (tw, th), spare: Vec::new() });
            }
        }
        None
    }

    fn push(&mut self, frame: &Frame, tile: &Tile) -> bool {
        let Pixels::I420 { y, u, v } = &frame.pixels else { return false };
        let (w, h) = self.source;
        let n = (w * h) as usize;
        if (frame.width, frame.height) != self.source || y.len() != n || u.len() != n / 4 || v.len() != n / 4 {
            return false;
        }
        let (tw, th) = self.target;
        self.spare.resize((tw * th * 4) as usize, 0);
        let hd = matrix_for(h) == Matrix::Bt709;
        // SAFETY: open accepted even input dimensions at most 4096. The
        // plane lengths above and the output length match this context.
        // No slice pointer is retained once the synchronous call returns.
        let status = unsafe {
            teams_vpp_frame(self.handle.as_ptr(), y.as_ptr(), u.as_ptr(), v.as_ptr(), self.spare.as_mut_ptr(), hd.into())
        };
        if status != 0 {
            log::warn!("video: VA-API processing failed ({status}), switching to the native surface");
            return false;
        }
        if hd {
            let lut = &*HD_TO_SRGB;
            for [r, g, b, _] in self.spare.as_chunks_mut::<4>().0 {
                *r = lut[*r as usize];
                *g = lut[*g as usize];
                *b = lut[*b as usize];
            }
        }
        self.spare = tile.pixels.replace(tw, th, std::mem::take(&mut self.spare));
        true
    }
}

#[derive(Debug, Default)]
pub(super) struct Tile {
    pub pixels: rune::Pixels,
    pub draws: AtomicU64,
    size: AtomicU64,
    gpu: AtomicBool,
}

impl Tile {
    fn target(&self, source: Size) -> Size {
        let packed = self.size.load(Ordering::Relaxed);
        if packed == 0 { source } else { ((packed >> 32) as u32, packed as u32) }
    }
}

/// Watch only the window that actually presented this camera. A hidden
/// window stops advancing the count, just like NativeSurface::counts.
pub(crate) fn drawn(rt: &rune::Runtime<Teams>) {
    if !rt.state.call_drawn_here() { return }
    let m = rt.state.m.read();
    let Some(call) = &m.call.call else { return };
    for p in &call.roster {
        let Some(slot) = p.video_slot.and_then(|id| m.call.ui.video.slots.get(&id)) else { continue };
        let Some(tile) = &slot.tile else { continue };
        if rt.render_tier().is_some_and(|tier| !tier.is_cpu()) {
            tile.gpu.store(true, Ordering::Relaxed);
        }
        let Some(([_, _, w, h], opacity)) = rt.presented(&format!("call-tile-video-{}", p.id)) else { continue };
        if opacity <= 0.0 || w <= 0.0 || h <= 0.0 { continue }
        let scale = rt.input_scale();
        let w = (w * scale).round() as u64;
        let h = (h * scale).round() as u64;
        tile.size.store((w << 32) | h, Ordering::Relaxed);
        tile.draws.fetch_add(1, Ordering::Relaxed);
    }
}

/// The context never leaves the video thread. A driver that rejects a
/// format hands this feed back to Rune's native surface permanently.
#[derive(Default)]
pub(super) enum Camera {
    #[default]
    New,
    Active(Processor),
    Native,
}

impl Camera {
    pub fn push(&mut self, frame: &Frame, tile: &Tile) -> bool {
        if tile.gpu.load(Ordering::Relaxed) {
            *self = Self::Native;
            return false;
        }
        let source = (frame.width, frame.height);
        let target = tile.target(source);
        if !matches!(self, Self::Active(p) if p.source == source && p.target == target) {
            let Some(p) = Processor::new(source, target) else {
                *self = Self::Native;
                return false;
            };
            *self = Self::Active(p);
        }
        if let Self::Active(p) = self && p.push(frame, tile) {
            return true;
        }
        *self = Self::Native;
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::call::video::{LOCAL_PREVIEW, Pump, SlotVideo, TestPattern, to_byte_frame};
    use std::sync::Arc;

    #[test]
    fn stage_tracks_display_pixels_and_hands_back_to_native_on_gpu() {
        let tile = Tile::default();
        assert_eq!(tile.target((960, 540)), (960, 540));
        tile.size.store((672 << 32) | 414, Ordering::Relaxed);
        assert_eq!(tile.target((960, 540)), (672, 414));
        let frame = Frame { width: 32, height: 32, pixels: TestPattern::draw(0, 1, 32, 32), seq: 1 };
        let mut camera = Camera::New;
        tile.gpu.store(true, Ordering::Relaxed);
        assert!(!camera.push(&frame, &tile));
        assert!(matches!(camera, Camera::Native));
    }

    #[test]
    fn multiple_sources_stay_on_native_surfaces() {
        let frame = Frame { width: 32, height: 32, pixels: TestPattern::draw(0, 1, 32, 32), seq: 1 };
        let mut pump = Pump::new(None);
        let mut camera = Camera::New;
        assert_eq!(pump.step_inner(vec![(LOCAL_PREVIEW, frame.clone()), (1, frame)], &mut camera), (true, true));
        assert!(matches!(camera, Camera::Native));
        assert_eq!(pump.slots.len(), 2);
        assert!(pump.slots.values().all(|v| v.native()));
    }

    #[test]
    fn gpu_handover_publishes_the_native_surface_even_at_the_same_size() {
        let mut pump = Pump::new(None);
        let tile = Arc::new(Tile::default());
        tile.gpu.store(true, Ordering::Relaxed);
        let slot = SlotVideo {
            surface: rune::NativeSurface::new(),
            tile: Some(tile),
            size: (32, 32),
        };
        pump.slots.insert(1, slot.clone());
        pump.board.lock().expect("board").slots.insert(1, slot);
        let mut camera = Camera::New;
        let frame = |seq| Frame { width: 32, height: 32, pixels: TestPattern::draw(0, seq, 32, 32), seq };
        assert_eq!(pump.step_inner(vec![(1, frame(1))], &mut camera), (true, true));
        assert!(pump.board.lock().expect("board").slots[&1].native());
        assert_eq!(pump.step_inner(vec![(1, frame(2))], &mut camera), (false, true));
    }

    #[test]
    #[ignore = "needs a VA-API render node with user-pointer surfaces"]
    fn hardware_tile_matches_rune_at_sd_and_hd() {
        for (width, height) in [(960, 540), (1280, 720)] {
            let mut processor = Processor::new((width, height), (337, 207)).expect("VA video processing unavailable");
            let tile = Tile::default();
            for [y, u, v] in [[16, 128, 128], [126, 128, 128], [235, 128, 128], [81, 90, 240], [145, 54, 34], [41, 240, 110]] {
                let n = (width * height) as usize;
                let pixels = Pixels::I420 { y: Arc::new(vec![y; n]), u: Arc::new(vec![u; n / 4]), v: Arc::new(vec![v; n / 4]) };
                let frame = Frame { width, height, pixels, seq: 1 };
                let bytes = to_byte_frame(&frame).expect("valid reference frame");
                let reference = rune::native_surface::nv12_reference(y, u, v, bytes.format, bytes.color)
                    .map(|c| (rune::color::srgb_encode(c) * 255.0).round() as u8);
                assert!(processor.push(&frame, &tile));
                let (w, h, rgba) = tile.pixels.to_rgba().expect("published tile");
                assert_eq!((w, h), (337, 207));
                for pixel in rgba.as_chunks::<4>().0 {
                    assert_eq!(pixel[3], 255);
                    assert!(pixel.iter().zip(reference).all(|(a, b)| a.abs_diff(b) <= 3), "{pixel:?} vs {reference:?}");
                }
            }
            let mut frame = Frame { width, height, pixels: TestPattern::draw(1, 1, width, height), seq: 2 };
            if let Pixels::I420 { u, .. } = &mut frame.pixels {
                Arc::make_mut(u).pop();
            }
            assert!(!processor.push(&frame, &tile));
        }
    }
}
