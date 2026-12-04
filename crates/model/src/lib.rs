//! The Teams client's UI model, apart from any UI framework: the sidebar's
//! chats and teams, a transcript's messages, the calendar's events, built
//! from the API's payloads, the message HTML made ready to draw, and the
//! palettes they are drawn in. The GPUI app names these at their old paths
//! through re-exports.

pub mod activity;
pub mod calendar;
pub mod call;
pub mod composer;
pub mod copy;
pub mod drafts;
pub mod emoji;
pub mod emoji_completion;
pub mod failure;
pub mod folders;
pub mod html;
pub mod keymap;
pub mod link;
pub mod motion;
pub mod new_event;
pub mod notify;
pub mod overlay;
pub mod preview;
pub mod reactions;
pub mod reminders;
pub mod resize;
pub mod send;
pub mod sheet;
pub mod sidebar;
pub mod stash;
pub mod streamer;
pub mod suggested;
pub mod sync;
pub mod theme;
pub mod typing;
mod types;
pub mod vm;
pub mod zoom;

pub use types::*;

// The backend's modules under the names the moved code has always used
// (`crate::api`, `crate::util`), as the app's crate root does.
use teams_core::{api, store, util};
