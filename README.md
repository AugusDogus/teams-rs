# teams-client

A native Linux, macOS and Windows desktop client for Microsoft Teams (the new `teams.cloud.microsoft`
web stack). The [Rune](https://github.com/anomalyco/rune) app in `ui-rune/` is the
focus of development. The original [GPUI](https://github.com/zed-industries/zed)
app remains available as a fallback.

It talks to the same middle-tier REST APIs the Teams web app uses. You sign in
once through an embedded WebKit or WebView2 window. The app uses the login
cookies to obtain a refresh token, mint access tokens, and call the APIs directly. No
browser stays running, and no local proxy server is involved.

## Features

- **Chat and channels** with a channel rail, conversation folders, pinned chats,
  unread markers, presence, threaded replies, forwarding, and Teams links.
- **Rich messages** with formatting, mentions, inline pictures, attachments,
  reactions, emoji, and spelling suggestions. Send, edit, and delete from chat.
- **Drafts** with a composer stash and an optional external draft feed. Review
  suggestions before sending or applying an edit.
- **Activity, search, and notifications** for finding conversations and messages
  and keeping up with new activity.
- **Calendar and calls** with agenda and grid views, meeting reminders,
  audio, video, screen sharing, recordings, and transcripts.
- **Appearance and controls** with light and dark themes, font options, and
  configurable shortcuts.

See the [Rune app guide](ui-rune/docs/app.md) for UI behavior and known limits.

## Architecture

```
ui-rune/             Rune and Rune-kit UI, with its own workspace and lockfile
src/                 GPUI fallback (teams)
crates/core/         Sign-in, token renewal, Teams and Graph APIs, push, and storage
crates/model/        Shared view models for messages, chat, and calendar
crates/call/         Call signaling, media, recordings, and transcripts
crates/desktop/      Notifications and desktop integration
crates/mcp/          Local MCP server, including mail drafts, filing and inbox rules
crates/probes/       Headless API and media tools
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

The app saves each rotated refresh token. When a refresh token expires, the app
tries silent sign-in with the saved login cookies. After a successful exchange,
it saves any renewed cookies. If those cookies expire or Microsoft requires
interaction, sign in again. Resource and endpoint details are in [API_NOTES.md](API_NOTES.md).

## Build & run

Requires the Rust nightly toolchain pinned in `rust-toolchain.toml`.

### Linux with Rune

The build uses WebKitGTK and GTK 3 for sign-in and ALSA and PipeWire for media.
On a configured build host, build and test with:

```sh
scripts/remote-build.sh --rune --release
scripts/remote-build.sh --rune test
```

Run `TEAMS_RUNE_LIVE=1 ui-rune/target/release/teams-rune`, or install a launcher
and register the `msteams:` link handler with `scripts/install-desktop.sh --rune`.
Close the GPUI app first. The clients share a sign-in, cache, and live lock.
On first launch, use the Microsoft sign-in window to complete password and MFA
prompts. To open it again explicitly, add `TEAMS_RUNE_SIGN_IN=1` to the command.
Sign out from the profile menu to remove the saved session and login cookies.

Render a synthetic offline fixture with:

```sh
scripts/rune-snap.sh /tmp/teams-chat.png --scene chat
```

### macOS and Windows with Rune

Build on the target platform with the [native packaging guide](ui-rune/docs/platforms.md).
On macOS, run `scripts/bundle-macos.sh --rune release` for an app and DMG.
On Windows x64, run `python scripts/bundle-windows.py release` from a Visual
Studio developer shell for a portable ZIP. Extract the entire ZIP before use.
These packages start the live client when opened. The Linux instructions
above and ordinary Cargo builds keep the existing opt-in launch behavior.

Offline fixtures ran on Apple silicon and Intel Macs and under Wine with the cross-built
Windows x64 ZIP. Native Windows runtime checks are still outstanding.

### GPUI fallback on Linux

```sh
scripts/vendor-zed.sh
scripts/vendor-gpui-component.sh
scripts/remote-build.sh --release
target/release/teams
```

The GPUI build uses the pinned zed revision and patches in `patches/`. Re-run
its vendor scripts when the pin or patches change.

The icon files are Microsoft's own (`assets/branding`). Linux uses the Teams
web app's PWA icons. The macOS icon is copied from `AppIcon.icns` in the native
Microsoft Teams app (version `26004.403.4267.4118`), including its rounded
background and Dock padding. The Microsoft Teams name and logo are Microsoft
trademarks.

### macOS GPUI package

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
retain the Teams SlimCV segmenter. The shared Rust port runs it on the CPU.
SAM2Matting on WebGPU or TensorRT for RTX remains a fallback where available.
If access was denied, review System Settings > Privacy & Security. Notifications
are handled by GPUI's macOS backend. Launch the bundle for a stable app identity.

The session and login cookies live in
`~/Library/Application Support/gg.augie.teams-client/`. Sign out in the app to
remove both, or delete `session.json` and `cookies.txt` there. The macOS login
window uses a temporary WebKit data store so signing out clears its credentials.

### GPUI screenshots on Linux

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

The desktop app serves MCP over Streamable HTTP on loopback while it runs.
An approved agent can read chats, channels, calendar events, email,
attachments and files. It can also list local recordings, read their
transcripts and retrieve frames from recorded screen shares.

Agents can create and edit email drafts, mark mail read or unread, move
messages between folders (including Deleted Items) and manage inbox rules.
The server has no tool to send email or Teams messages.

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
