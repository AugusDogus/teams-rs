//! The Teams client's backend: sign-in and tokens, the middle-tier and
//! Graph APIs, the realtime push channel, meeting notes, and the on-disk
//! store. Nothing here draws; the app and the call crate build on it.

pub mod api;
pub mod auth;
pub mod draft_feed;
pub mod logging;
pub mod notes;
pub mod openvsx;
pub mod realtime;
pub mod recordings;
