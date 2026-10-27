//! Calls and media: joining and placing calls (signalling, WebRTC media,
//! camera, screen and audio), local recordings and their transcripts, and
//! audio playback.

// The backend's modules under the names this crate's code has always used
// (`crate::api`, `crate::store`, ...).
#[cfg(target_os = "macos")]
use teams_core::macos;
use teams_core::{api, auth, consts, store, util};

pub mod call;
pub mod player;
pub mod transcribe;
