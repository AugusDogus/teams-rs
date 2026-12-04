# teams-client

A native Linux and macOS desktop client for Microsoft Teams (the new `teams.cloud.microsoft`
web stack). The [Rune](https://github.com/anomalyco/rune) app in `ui-rune/` is the
focus of development. The original [GPUI](https://github.com/zed-industries/zed)
app remains available as a fallback.

It talks to the same middle-tier REST APIs the Teams web app uses. You sign in
once through an embedded WebKit window; the app captures login cookies and uses
them to obtain a refresh token, mint access tokens, and call the APIs directly. No
browser stays running, and no local proxy server is involved.

## Rune development

Build with `scripts/remote-build.sh --rune` and run the tests with
`scripts/remote-build.sh --rune test`. To render an offline fixture, run
`scripts/rune-snap.sh /tmp/teams-chat.png --scene chat`. See the
[Rune app guide](ui-rune/docs/app.md) for UI behavior and the upstream pin log.

## GPUI status

Working client, verified against the live service:

- Embedded WebKit login (WebKitGTK on Linux, WKWebView on macOS); the session
  is minted from the captured login cookies.
- Token manager: one refresh token → per-resource access tokens, cached and
  auto-refreshed; the rotating refresh token is persisted across restarts.
- **Sidebar with folders**: Pinned, Favorites, and custom groups (e.g. "Larkspur",
  "Groups", "Ask Larkspur") parsed from the conversation-folder hierarchy, plus a
  Recent section. Collapsible sections, unread markers, initials avatars, and a
  single-line message preview. Virtualized (`v_virtual_list`) for 800+ chats.
- Real display names for 1:1 chats (batch profile lookup).
- **Message transcript** with sender, timestamp, and auto-scroll to newest.
- **Sending messages** (Enter to send).
- **Teams & channels browsing** (Teams tab): joined teams and their channels;
  selecting a channel opens its message transcript.
- **Calendar** (Calendar tab): next 7 days as an agenda with times, location,
  organizer, and an online-meeting badge.
- **Teams & channels** folded into the chat sidebar (matching the official app,
  not a separate tab). Shows *all* channels per team (joined plus the rest, via
  the delta's `availableChannels`), expandable per team.
- **Rich messages**: bodies render as HTML (`TextView`) with links, @mentions,
  formatting, blockquotes, and emoji (Unicode).
- **Calendar** with Work-week / Week / Month grid views and prev/next/today
  navigation; events show as time-ordered chips (month shows chips per day).
- **Search**: filter chats and channels by name or preview.
- **Real-time push via Trouter**: a WebSocket to `go.trouter.teams.microsoft.com`
  (socket.io framing) authenticated with the ic3 token and registered with the
  registrar; the open conversation refreshes the instant a message arrives.
  Polling remains as a backstop.
- **Dark mode** by default, with a light/dark toggle.
- **Scrollbars** on the sidebar and transcript.
- **Inline images and files**: AMS images fetched with the token, image and
  file upload (files go to OneDrive), video playback of shared recordings and
  meeting transcripts.
- **Reactions**, **threaded channel replies**, **edit**, **delete**, **forward**,
  **quote-reply**, @mentions with a picker, emoji picker, bulleted and
  numbered lists.
- **Presence**: your status and note, others' status in the sidebar and chat
  header.
- **Calls and meetings**: join from the calendar or a chat's live banner,
  audio, camera, screen share, roster and dominant speaker.
- **Camera backgrounds** (blur or a picture): the caller matted out by
  SAM2Matting on the GPU, on WebGPU anywhere or TensorRT for RTX on NVIDIA
  cards; the weights and runtime are fetched on first use under their own
  licences (see `scripts/matting/README.md`).
- **Desktop notifications** with the Teams sound, muting, pinning, hiding,
  mark unread, custom sidebar sections.
- **Server-side message search** and people search.

Not yet: incoming call ringing, typing indicators, the activity feed, link
previews, group membership management, a GIF picker, channel Files tabs.

### A note on gpui-component usage

The client uses gpui-component broadly: `TextView` (HTML messages), `Button`,
`Input`, `Scrollbar`, `VirtualListScrollHandle`/`v_virtual_list`, theming, and
layout helpers. The sidebar is built on `v_virtual_list` rather than the
`Sidebar` component specifically because it must virtualize 800+ chats; the
`Sidebar` menu renders all items eagerly, which would not scale here.

### Optional launch env vars (dev)

Frame diagnostics: `TEAMS_DEBUG_FRAMES=1` logs frames per second (and the
time spent building each frame) to `~/.cache/teams-client/reflow.log` once a
second, logs every frame that arrived late (with a red flash across the top
of the window while it happens), and outlines the sidebar and composer in
orange for a moment whenever they re-render (they are cached views, so that
should be rare while only the transcript moves). Built with `--features frame-profiler` it adds gpui's own numbers
(draw time, interval between presented frames, invalidation-to-present) and
`TEAMS_DEBUG_FRAMES=overlay` shows gpui's on-screen frame-time overlay.
`GPUI_DRAW_TIMING=1` prints the draw phases (layout, prepaint, paint) to
stderr, and `GPUI_PRESENT_MODE=fifo` (or `mailbox`, `immediate`) overrides
the swapchain present mode, both via small gpui patches in `patches/`.
`RUST_LOG=teams_client::ui::scroll=trace` logs each trackpad fling's starting
velocity, distance and duration (momentum needs the Wayland backend: the
`zed-wayland-axis-stop.patch` gpui patch reports the fingers lifting).

- `TEAMS_NO_NOTIFY=1` — no desktop notifications or sounds (headless runs).
- `TEAMS_VIEW=chat|teams|calendar|activity|settings-<page>` — initial tab, or a Settings page (`settings-general`, `settings-appearance`, `settings-calls`, `settings-agents`).
- `TEAMS_DEBUG_TYPING=<name>[,<name>…]` — those names typing in the chat `TEAMS_OPEN` opens, for screenshots of the typing line.
- `TEAMS_OPEN=<conversationId>` — open a conversation on launch.
- `WEBKIT_DISABLE_DMABUF_RENDERER` — set automatically for the login window;
  override if your compositor needs different behavior.

## Architecture

```
src/
  main.rs            entry: load session or run login, start tokio + GPUI
  lib.rs             crate root, shared constants (client id, resources, region)
  auth/
    login.rs         embedded WebKitGTK sign-in; captures the login cookies
    tokens.rs        TokenManager: refresh_token -> access tokens per resource
    session.rs       persisted session (refresh token, tenant, user id)
  api/
    client.rs        TeamsClient: updates (sidebar), messages, send, profiles
    models.rs        serde models for the middle-tier payloads
  ui/
    app.rs           GPUI app: nav, folder sidebar, transcript, calendar, search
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

Requires the Rust nightly toolchain pinned in `rust-toolchain.toml`.

### Linux

Install the WebKitGTK / GTK 3, ALSA, and PipeWire development libraries, plus
CMake, pkg-config, Meson, and Ninja for the native media dependencies.

```sh
scripts/vendor-zed.sh   # once: fetch the pinned zed revision + apply patches/
scripts/vendor-gpui-component.sh
cargo build
cargo run
```

The camera's background effects run their model on ONNX Runtime, whose
prebuilt bundle `ort-sys` downloads at build time; its WebGPU support
(`libwebgpu_dawn.so`) is copied beside the binary by `build.rs`. On an NVIDIA
card the effect runs faster through TensorRT for RTX in a helper process,
built separately (its ONNX Runtime bundle is a different one) and found
beside the app's binary:

```sh
cargo build -p teams-matting-nv --release   # target/release/teams-matting-nv
cp target/release/teams-matting-nv target/release/libonnxruntime_providers_*.so target/debug/   # for a debug app
```

Without it the app mattes on WebGPU. Either way the weights (and, for the
helper, NVIDIA's runtime) are downloaded the first time a background is
picked, after a dialog naming their licences.

`gpui` is built from `vendor/zed` (the same revision `Cargo.lock` pins) with
the small patches in `patches/` applied; `Cargo.toml`'s `[patch]` section
does the redirect. Re-run the script if the pinned revision or a patch
changes.

On first launch a sign-in window opens. Log in normally (password, MFA, etc.).
Once MSAL stores its tokens the window closes and the client starts. The session
is saved to `~/.config/teams-client/session.json`; delete that file to sign out.

To get a launcher entry and the Microsoft Teams icon in your dock, taskbar and
alt-tab (the window's app id `teams-client` maps to the desktop entry):

```sh
scripts/install-desktop.sh            # uses target/release or target/debug
```

The icon files are Microsoft's own (`assets/branding`). Linux uses the Teams
web app's PWA icons. The macOS icon is copied from `AppIcon.icns` in the native
Microsoft Teams app (version `26004.403.4267.4118`), including its rounded
background and Dock padding. The Microsoft Teams name and logo are Microsoft
trademarks.

### macOS

Requires macOS 14 Sonoma or later, Xcode with its command line tools selected
(`xcode-select -p`), and Homebrew. Native Intel and Apple Silicon builds use the
same commands:

```sh
brew install cmake pkg-config meson ninja
cargo install cargo-bundle --version 0.11.0 --locked
scripts/vendor-zed.sh
scripts/vendor-gpui-component.sh
scripts/bundle-macos.sh
open "target/debug/Microsoft Teams.app"
```

Use `scripts/bundle-macos.sh release` to produce an optimized `.app`, a versioned
DMG with an Applications shortcut, and a `.sha256` checksum in `target/release/`.
Use `scripts/bundle-macos.sh debug --dmg` to exercise the same packaging with a
development build. Build natively on each architecture; artifact names identify
`arm64` or `x86_64`. Cargo target-directory overrides are respected.

Packaging uses pinned `cargo-bundle` and the metadata in `Cargo.toml`. It reuses
the Swift helper compiled by `crates/core/build.rs` for WKWebView sign-in and ScreenCaptureKit,
bundles non-system libraries, and checks their architecture, minimum macOS
version, and library paths. Version and source revision are recorded inside the
app. Completed artifacts replace previous builds only after verification.

Transcripts of recorded calls are made by NVIDIA's Parakeet through
transcribe.cpp: on the GPU with Metal on Apple Silicon, on the processor on an
Intel Mac (an Intel Mac's AMD Radeon computes garbage with ggml's Metal
kernels, and its processor is quick enough for this model), so an Intel build
needs nothing of Vulkan's.

Apps are ad hoc signed locally; no Apple account, certificate, or notarization
credentials are needed. Downloaded builds may require approval in macOS Privacy
& Security because they are not notarized. `cargo run` also works for development.
Packaging regression checks run with `python3 -B -m unittest discover -s macos/tests`.

Audio uses CoreAudio and cameras use AVFoundation. Allow microphone and camera
access when prompted. Screen sharing opens the macOS system source picker.
Transcription uses Metal. Intel Mac camera backgrounds use Apple's built-in
Vision person segmentation pinned to the discrete GPU (never the CPU; with no
discrete GPU the effects stay off), with no model download. Apple Silicon and Linux
retain the existing SAM2Matting backends.
If access was denied, review System Settings > Privacy & Security. Notifications
are handled by GPUI's macOS backend. Launch the bundle for a stable app identity.

The session and login cookies live in
`~/Library/Application Support/gg.augie.teams-client/`. Sign out in the app to
remove both, or delete `session.json` and `cookies.txt` there. The macOS login
window uses a temporary WebKit data store so signing out clears its credentials.

### Linux screenshots (agent-friendly)

Capturing the running UI here is non-trivial: the app needs a GPU (Vulkan), but
the desktop session is Wayland, which blocks headless screen grabs, and XWayland
is rootless (nothing to grab). The reliable path is a throwaway **Xvfb** — a real
framebuffer that NVIDIA Vulkan still presents to — grabbed with **ffmpeg**:

```sh
scripts/shot.sh out.png [wait_secs]
# open a specific chat / view first:
TEAMS_OPEN='19:...@unq.gbl.spaces' scripts/shot.sh out.png
TEAMS_VIEW=calendar scripts/shot.sh out.png
```

Requires `Xvfb` and `ffmpeg`. The script launches the app on `:99`, waits for it
to load, grabs one frame, and exits.

### Headless auth/API check

`probe` exercises the auth + read paths without the GUI, given a refresh token
and tenant id in files (kept out of the repo):

```sh
cargo run --bin probe -- <refresh_token_file> <tenant_file> <user_object_id>
```

## MCP server

While the app runs it serves MCP over Streamable HTTP on loopback, so an
agent can read the signed-in account through the app itself: the chats and
teams, a conversation's messages, message search, a picture from a message,
the calendar, and the mailbox (folders, a folder's messages, search, one
message with its body as text, an attachment). Reads only, by design: the
Graph token has no Mail.Send and no send tool exists. Nothing answers when
the app is closed.

An agent signs in once, the way MCP clients sign in to any HTTP server
(OAuth with PKCE, the app being its own authorization server): add the URL
to the client, start its sign-in, and a card in the app asks whether to let
that agent in. The token it gets never expires and survives restarts of the
app; Settings lists the agents let in, each with a Remove that revokes its
token at once.

```sh
claude mcp add --transport http teams http://127.0.0.1:7325/mcp   # then /mcp in Claude Code to sign in
codex mcp add teams --url http://127.0.0.1:7325/mcp && codex mcp login teams
# opencode: {"type": "remote", "url": "http://127.0.0.1:7325/mcp"} under "mcp", then `opencode mcp auth teams`
```

`TEAMS_MCP_PORT` moves the port.

## Design & license

The visual design (graphite palette, sidebar with New/Search/Calendar action
rows, collapse toggle, settings footer, message bubbles, composer) follows
[Waku](https://github.com/egoist/waku). The color palette in `src/theme.rs` is
vendored and adapted from Waku. Because Waku is **GPL-3.0-only**, this project is
also licensed **GPL-3.0-only** (see `LICENSE`).

## Notes

- `session.json` holds a live refresh token; treat it like a password.
- The HAR used to design this is git-ignored and never committed.
