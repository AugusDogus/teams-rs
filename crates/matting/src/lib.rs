//! Person matting for the camera: which pixels of a frame are the caller,
//! with a soft edge through hair and motion, so the room behind them can be
//! blurred or replaced.
//!
//! The model is SAM2Matting (Fudan CVL, ECCV 2026: SAM 2's tracker kept
//! whole, with small matting heads on its features) in its SAM2.1-Tiny
//! variant, exported to four ONNX graphs by `scripts/matting` and run on
//! ONNX Runtime:
//!
//! - `encoder`: the frame (512×512, ImageNet-normalised) to SAM 2's three
//!   feature maps;
//! - `init`: those features and a first-frame prompt (a box and points on
//!   the person) to the tracker's first memory, object pointer and the
//!   frame's alpha;
//! - `decode`: those features and the memory bank (the first frame plus
//!   six more, and up to sixteen object pointers, each slot masked valid or
//!   not so the graphs have no dynamic shapes) to SAM's three candidate
//!   masks with their confidences, boxes and tokens, and a score that says
//!   whether the person is still in view;
//! - `commit`: the chosen candidate to the frame's memory, pointer and alpha.
//!
//! The choice between candidates and the admission of frames to the memory
//! are SAMURAI's (see [`sam2`]), a training-free change to SAM 2's tracking
//! that keeps it from drifting onto a distractor or a part. The first-frame
//! prompt comes from MediaPipe's selfie segmentation, a 460 KB model bundled
//! here: it knows what a person is, SAM 2 then tracks that person and the
//! matting heads refine the edge. [`engine::Engine`] drives it all,
//! re-anchoring when the person leaves and returns or when the tracked mask
//! and a fresh segmentation stop agreeing.
//!
//! [`pack`] fetches the weights (and, for NVIDIA cards, the TensorRT for RTX
//! runtime) on demand, [`protocol`] carries frames to and from the NVIDIA
//! helper process, which runs the same [`engine::Engine`] on a different
//! execution provider.

mod dump;
pub mod engine;
pub mod frame;
pub mod kalman;
pub mod pack;
pub mod prompt;
pub mod protocol;
pub mod refine;
pub mod sam2;

pub use engine::{Alpha, AlphaFrame, Engine};
pub use ort::ep::ExecutionProviderDispatch;

/// The square the graphs were exported for.
pub const SIDE: usize = 512;

/// Initialise ONNX Runtime for the process (once; later calls are no-ops).
pub fn init_runtime() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        ort::init().with_name("teams-matting").commit();
    });
}
