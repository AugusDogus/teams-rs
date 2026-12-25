//! The Teams client's backend: sign-in and tokens, the middle-tier and
//! Graph APIs, the realtime push channel, meeting notes, and the on-disk
//! store. Nothing here draws; the app and the call crate build on it.

pub mod api;
pub mod clock;
#[cfg(not(target_arch = "wasm32"))]
pub mod auth;
#[cfg(target_arch = "wasm32")]
#[path = "auth/offline.rs"]
pub mod auth;
pub mod draft_feed;
#[cfg(not(target_arch = "wasm32"))]
pub mod expiry;
#[cfg(unix)]
pub mod link_handoff;
#[cfg(not(target_arch = "wasm32"))]
pub mod logging;
pub mod notes;
pub mod openvsx;
pub mod realtime;
pub mod recordings;
pub mod store;
pub mod util;

/// Constants derived from the captured Teams web session.
pub mod consts {
    /// Public (SPA) client id used by the Teams web app.
    pub const CLIENT_ID: &str = "5e3ce6c0-2b1f-4285-8d4b-75ee78787346";
    /// Origin header required for SPA cross-origin token redemption.
    pub const ORIGIN: &str = "https://teams.cloud.microsoft";
    /// OAuth redirect URI the Teams SPA registers (used for silent re-auth).
    pub const REDIRECT_URI: &str = "https://teams.cloud.microsoft/v2/authv2";
    /// Base URL for all Teams middle-tier APIs.
    pub const API_BASE: &str = "https://teams.cloud.microsoft";
    /// Region segment in API paths.
    pub const REGION: &str = "amer";

    /// OAuth resource for the chat service (`/api/chatsvc`).
    pub const RES_CHATSVC: &str = "https://ic3.teams.office.com/.default";
    /// OAuth resource for the chat service aggregator (`/api/csa`, sidebar).
    pub const RES_CSA: &str = "https://chatsvcagg.teams.microsoft.com/.default";
    /// OAuth resource for user/profile middle tier (`/api/mt`).
    pub const RES_MT: &str = "https://api.spaces.skype.com/.default";
    /// OAuth resource for substrate search (people search).
    pub const RES_SUBSTRATE: &str = "https://substrate.office.com/.default";
    /// OAuth resource for the presence service (`/ups`: availability, status
    /// message, work location).
    pub const RES_PRESENCE: &str = "https://presence.teams.microsoft.com/.default";
    /// OAuth resource for Microsoft Graph (calendars, event details, RSVPs).
    pub const RES_GRAPH: &str = "https://graph.microsoft.com/.default";
    /// The meeting collab service (notes, whiteboard, tasks of a meeting): the
    /// web client's audience for teams.cloud.microsoft/api/mcps.
    pub const RES_COLLAB: &str = "6bc3b958-689b-49f5-9006-36d165f30e00/.default";
    /// ODSP's push channel: the token a Loop container's live op stream
    /// socket is opened with (captured 2026-09-17).
    pub const RES_PUSHCHANNEL: &str = "https://pushchannel.1drv.ms/.default";
    /// Outlook Web (OWA), which the web client's calendar is: its RSVP goes
    /// through OWA's `RespondToCalendarEvent`.
    pub const RES_OUTLOOK: &str = "https://outlook.office.com/.default";
    /// The notification settings service (`/api/nss/`), which holds a
    /// channel's per-user notification choices (captured 2026-10-06).
    pub const RES_UIS: &str = "https://uis.teams.microsoft.com/.default";
}

#[cfg(target_os = "macos")]
pub mod macos;
