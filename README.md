# teams-client

A native Linux, macOS and Windows desktop client for Microsoft Teams (the new `teams.cloud.microsoft`
web stack). The desktop app in `ui-rune/` uses [Rune](https://github.com/anomalyco/rune)
and Rune-kit.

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
and register the `msteams:` link handler with `scripts/install-desktop.sh`.
Only one live copy can hold the lock for the saved session and cache.
On first launch, use the Microsoft sign-in window to complete password and MFA
prompts. To open it again explicitly, add `TEAMS_RUNE_SIGN_IN=1` to the command.
Sign out from the profile menu to remove the saved session and login cookies.

Render a synthetic offline fixture with:

```sh
scripts/rune-snap.sh /tmp/teams-chat.png --scene chat
```

### macOS and Windows with Rune

Build on the target platform with the [native packaging guide](ui-rune/docs/platforms.md).
On macOS, run `scripts/bundle-macos.sh release` for an app and DMG.
On Windows x64, run `python scripts/bundle-windows.py release` from a Visual
Studio developer shell for a portable ZIP. Extract the entire ZIP before use.
These packages start the live client when opened. The Linux instructions
above and ordinary Cargo builds keep the existing opt-in launch behavior.

Offline fixtures ran on Apple silicon and Intel Macs and under Wine with the cross-built
Windows x64 ZIP. Native Windows runtime checks are still outstanding.

### Shared crates and probes

The root workspace builds the shared libraries and command-line tools.
Run `scripts/remote-build.sh check --locked --all-targets` to check them,
or `scripts/remote-build.sh test --locked` to run their tests. A plain
`scripts/remote-build.sh --release` also builds the separate NVIDIA
matting helper. Point `TEAMS_MATTING_NV` at its absolute path in
`target/release/` to use it with Rune.

### Headless auth/API check

`probe` exercises the auth + read paths without the GUI, given a refresh token
and tenant id in files (kept out of the repo):

```sh
scripts/remote-build.sh --locked --release -p teams-probes --bin probe
TEAMS_NO_PERSIST=1 TEAMS_OBSERVER=1 target/release/probe <refresh_token_file> <tenant_file> <user_object_id>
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

The icon files are Microsoft's own (`assets/branding`). Linux uses the Teams
web app's PWA icons. The macOS icon is copied from `AppIcon.icns` in the native
Microsoft Teams app (version `26004.403.4267.4118`), including its rounded
background and Dock padding. The Microsoft Teams name and logo are Microsoft
trademarks.

The visual design (graphite palette, sidebar with New/Search/Calendar action
rows, collapse toggle, settings footer, message bubbles, composer) follows
[Waku](https://github.com/egoist/waku). The color palette in `crates/model/src/theme/` is
vendored and adapted from Waku. Because Waku is **GPL-3.0-only**, this project is
also licensed **GPL-3.0-only** (see `LICENSE`).

## Notes

- `session.json` holds a live refresh token; treat it like a password.
- The HAR used to design this is git-ignored and never committed.
