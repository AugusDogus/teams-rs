//! The Teams client's UI model, apart from any UI framework: the sidebar's
//! chats and teams, a transcript's messages, the calendar's events, built
//! from the API's payloads, the message HTML made ready to draw, and the
//! palettes they are drawn in. The GPUI app names these at their old paths
//! through re-exports.

pub mod failure;
pub mod copy;
pub mod html;
pub mod link;
pub mod motion;
pub mod overlay;
pub mod reactions;
pub mod resize;
pub mod sidebar;
pub mod stash;
pub mod suggested;
pub mod theme;
mod types;
pub mod vm;

pub use types::*;

// The backend's modules under the names the moved code has always used
// (`crate::api`, `crate::util`), as the app's crate root does.
use teams_core::{api, store, util};
