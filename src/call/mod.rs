//! Native Teams calling (in progress).
//!
//! A Teams call is signaling (HTTPS + Trouter WS, reverse-engineered here) plus
//! media (standard WebRTC: DTLS-SRTP, Opus/H264 — driven by `webrtc-rs`). See
//! `docs/native-calling.md` for the plan. This module owns the signaling: the
//! JSON envelope Teams wraps a WebRTC SDP offer in to join a call.

pub mod gst;
pub mod join;
pub mod media;
pub mod sdp;
pub mod session;
pub mod webrtc;

pub use join::{JoinParams, JoinRequest};
pub use session::{join_call, CallHandle, CallParticipant, CallState, Target};
