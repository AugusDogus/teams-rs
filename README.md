# teams-client

A native Linux desktop client for Microsoft Teams (the new `teams.cloud.microsoft`
web stack), built with [GPUI](https://github.com/zed-industries/zed) and
[gpui-component](https://github.com/longbridge/gpui-component).

It talks to the same middle-tier REST APIs the Teams web app uses. You sign in
once through an embedded WebKit window; the app extracts the MSAL refresh token
and from then on mints its own access tokens and calls the APIs directly. No
browser stays running, and no local proxy server is involved.

## Status

Working vertical slice, verified against the live service:

- Embedded WebKitGTK login; refresh token extracted from MSAL `localStorage`.
- Token manager: one refresh token → per-resource access tokens, cached and
  auto-refreshed; the rotating refresh token is persisted across restarts.
- Sidebar of all recent chats (1:1, group, meeting), newest first, with unread
  markers and a last-message preview.
- Real display names for 1:1 chats (batch profile lookup).
- Message transcript for the selected chat.
- Sending messages (Enter to send).

Not yet: real-time updates (Trouter/websocket), channels/teams browsing,
attachments and images, rich message formatting, reactions, presence, search.

## Architecture

```
src/
  main.rs            entry: load session or run login, start tokio + GPUI
  lib.rs             crate root, shared constants (client id, resources, region)
  auth/
    login.rs         embedded WebKitGTK sign-in; reads MSAL refresh token
    tokens.rs        TokenManager: refresh_token -> access tokens per resource
    session.rs       persisted session (refresh token, tenant, user id)
  api/
    client.rs        TeamsClient: updates (sidebar), messages, send, profiles
    models.rs        serde models for the middle-tier payloads
  ui/
    app.rs           GPUI app: sidebar + transcript + compose box
  util.rs            HTML-to-text and timestamp helpers
  bin/probe.rs       headless auth/API check (no GUI)
```

### Auth flow

The Teams web app is an MSAL public (SPA) client
(`5e3ce6c0-2b1f-4285-8d4b-75ee78787346`). After interactive login it holds a
refresh token and silently exchanges it for per-resource access tokens.

We replicate the silent step:

```
POST https://login.microsoftonline.com/{tenant}/oauth2/v2.0/token
Origin: https://teams.cloud.microsoft            # required: SPA cross-origin redemption
grant_type=refresh_token
client_id=5e3ce6c0-2b1f-4285-8d4b-75ee78787346
scope=<resource>/.default openid profile offline_access
refresh_token=<rt>
```

Each call returns a fresh access token *and a rotated refresh token* (we persist
the new one). Resource → endpoint mapping and other details are in
[`API_NOTES.md`](./API_NOTES.md).

### GPUI ↔ network bridge

GPUI runs single-threaded; `reqwest` needs a tokio reactor. Network calls run on
a background tokio runtime and results are handed back to the GPUI thread over a
`oneshot` channel, then applied inside `Entity::update`. See `AppRoot::spawn_api`.

## Build & run

Requires a Rust nightly toolchain (pinned in `rust-toolchain.toml`) and the
WebKitGTK / GTK 3 development libraries.

```sh
cargo build
cargo run
```

On first launch a sign-in window opens. Log in normally (password, MFA, etc.).
Once MSAL stores its tokens the window closes and the client starts. The session
is saved to `~/.config/teams-client/session.json`; delete that file to sign out.

### Headless auth/API check

`probe` exercises the auth + read paths without the GUI, given a refresh token
and tenant id in files (kept out of the repo):

```sh
cargo run --bin probe -- <refresh_token_file> <tenant_file> <user_object_id>
```

## Notes

- `session.json` holds a live refresh token; treat it like a password.
- The HAR used to design this is git-ignored and never committed.
