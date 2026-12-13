//! Native Teams calling.
//!
//! A Teams call is signaling (HTTPS + Trouter WS, reverse-engineered here,
//! `session`) plus media (standard WebRTC: DTLS-SRTP + Opus, driven by the
//! pure-Rust plane in `media`). `join` is the JSON envelope Teams wraps a
//! WebRTC SDP offer in; `sdp` translates between standard SDP and Teams' NGC
//! dialect. See `docs/native-calling.md`.

#[cfg(target_os = "macos")]
mod camera_permission;
pub mod av1;
pub mod background;
pub mod join;
pub mod lookup;
pub mod mcp;
pub mod media;
pub mod peek;
pub mod record;
#[cfg_attr(target_os = "macos", path = "screen_macos.rs")]
#[cfg_attr(windows, path = "screen_windows.rs")]
pub mod screen;
pub mod sdp;
pub mod session;
pub mod turn;
pub mod video_caps;
pub mod warm;

pub use join::{JoinParams, JoinRequest, MeetingContext};
pub use peek::{start_roster_peek, PeekTarget, RosterPeek};
pub use session::{join_call, parse_incoming, stub_call, CallHandle, CallParticipant, CallState, IncomingCall, Target};
pub use warm::CallingSession;
