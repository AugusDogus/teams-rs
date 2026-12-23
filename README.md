<div align="center">
  <img src="site/glass/chat.webp" alt="" width="112" height="95">
  <h1>teams.rs</h1>
  <p>A native Microsoft Teams client for Linux and macOS, written in Rust. Windows is in preview.</p>
  <p><a href="#download">Download</a> · <a href="https://teams.rs/">Try the demo</a> · <a href="#build--run">Build</a> · <a href="#connect-an-agent">MCP setup</a> · <a href="ui-rune/docs/app.md">App guide</a></p>
  <a href="https://teams.rs/">
    <picture>
      <source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset="docs/media/chat-dark-narrow.webp">
      <source media="(max-width: 600px)" srcset="docs/media/chat-light-narrow.webp">
      <source media="(prefers-color-scheme: dark)" srcset="docs/media/chat-dark.webp">
      <img src="docs/media/chat-light.webp" width="960" alt="Design review in teams.rs. A suggested edit highlights the words that would change, with a draft reply waiting below. Open the interactive demo.">
    </picture>
  </a>
</div>

[Open the demo](https://teams.rs/) and send a message in **Design review**. In **Recordings**, search the **Launch planning** recap or jump between speakers in **Design review**. All six meetings use generated voices. Search **Explore demo** for more examples, including channel threads and the weekly calendar. The demo runs the [Rune](https://github.com/anomalyco/rune) interface in your browser with sample conversations. You don't need a Microsoft account.

On desktop, a browser window opens for Microsoft sign-in. The native app then connects directly to the same services Teams uses on the web.

## Download

[v0.1.54 release](https://github.com/AugusDogus/teams-rs/releases/tag/v0.1.54) · [SHA-256 checksums](https://github.com/AugusDogus/teams-rs/releases/download/v0.1.54/SHA256SUMS)

| Platform | Download | First launch |
| --- | --- | --- |
| Linux x64 | [AppImage](https://github.com/AugusDogus/teams-rs/releases/download/v0.1.54/teams.AppImage) | Run `chmod +x teams.AppImage`, then `./teams.AppImage`. |
| macOS 14+ | [Apple silicon DMG](https://github.com/AugusDogus/teams-rs/releases/download/v0.1.54/Teams-0.1.54-macos-arm64.dmg) · [Intel DMG](https://github.com/AugusDogus/teams-rs/releases/download/v0.1.54/Teams-0.1.54-macos-x64.dmg) | Open the disk image and copy **Teams** to Applications. |
| Windows 11 x64 | [ZIP](https://github.com/AugusDogus/teams-rs/releases/download/v0.1.54/Teams-0.1.54-windows-x64.zip) | Extract the entire ZIP and open `Teams/teams.exe`. |

**Linux.** Without FUSE, run `./teams.AppImage --appimage-extract-and-run`. You can also extract the [tar.zst archive](https://github.com/AugusDogus/teams-rs/releases/download/v0.1.54/Teams-0.1.54-linux-x64.tar.zst) and run `teams/bin/teams`. Both packages require glibc 2.39+, libstdc++ with `GLIBCXX_3.4.32`, GTK 3, WebKitGTK 4.1, D-Bus, PipeWire, ALSA, the Vulkan loader, Opus and `libdav1d.so.7`.

Both Mac apps are signed ad hoc and lack Apple notarization. The [Windows preview](ui-rune/docs/platforms.md#windows-x64) is unsigned. Your operating system may block these builds.

**Upgrading from v0.1.0 through v0.1.7?** Quit Teams and install the latest desktop package manually once. Those versions can download an update but exit before installing it.

Teams downloads signed beta updates in the background. When an update is ready, hover over the circled up arrow beside Activity for release highlights. Click it to restart and install immediately, or choose **Restart to update** in **Settings → About**. You can also quit normally to install without reopening. Keep the AppImage or app folder writable. Updates replace that file or the entire folder, so keep personal files elsewhere. To disable updates, launch with `TEAMS_NO_UPDATE=1`.

## A few things to try

- **Put a reply aside.** Press <kbd>Ctrl</kbd> + <kbd>S</kbd> to stash a message with its files and mentions. Press it again in an empty composer to pick up where you left off.
- **Answer a long message point by point.** Paste a quote, then type between the lines. Use <kbd>Ctrl</kbd> + <kbd>Shift</kbd> + <kbd>V</kbd> for plain text without quote formatting.
- **Find a conversation.** Press <kbd>Ctrl</kbd> + <kbd>K</kbd> to search chats and messages. Follow a channel thread to see new replies in Activity.
- **Go back to a meeting.** Join from the calendar, share a screen or record in Teams or on this computer. Select a line in a local transcript to hear that part of the recording.

Use <kbd>⌘</kbd> in place of <kbd>Ctrl</kbd> on macOS. You can change shortcuts in Settings.

<p align="center">
  <a href="site/shots/calendar-week-ocean-light.webp"><img src="site/shots/calendar-week-ocean-light.webp" width="49%" alt="Weekly calendar in the Ocean theme, with a design review and overlapping meetings."></a>
  <a href="site/shots/call-6-iris-dark.webp"><img src="site/shots/call-6-iris-dark.webp" width="49%" alt="A six-person stand-up in the Iris theme, with microphone, camera and sharing controls."></a>
</p>

## Build & run

Install [rustup](https://rustup.rs/), Git, Bash and the dependencies for your platform. The repository pins the [Rust nightly toolchain](rust-toolchain.toml). Clone it once, then run the commands below from the repository root.

```sh
git clone https://github.com/AugusDogus/teams-rs
cd teams-rs
```

The build scripts [prepare Anomaly UI](scripts/prepare-anomaly.sh) automatically. Before using Cargo directly or opening the Rune workspace in an editor, run `bash scripts/prepare-anomaly.sh`. This fetches the pinned sources and applies the [compatibility patch](build/anomaly-rune-ui.patch) under `ui-rune/target`. Repeat after cleaning that directory or updating the pin.

### Linux

Install Python 3.11 or newer, Git, the development packages for GTK 3, WebKitGTK 4.1, ALSA, PipeWire, libva and the other [Linux build dependencies](scripts/remote-build.Dockerfile). The package list uses Arch Linux names. The Linux build script applies [window patches](build/rune) to a private copy of the pinned dependencies under `ui-rune/target`.

```sh
python3 scripts/rune-linux.py build --release --locked --manifest-path ui-rune/Cargo.toml
TEAMS_RUNE_LIVE=1 ui-rune/target/release/teams
```

Run [`scripts/install-desktop.sh`](scripts/install-desktop.sh) to add the launcher and register the `msteams:` link handler. Keep the binary in place. The launcher points to it.

### macOS

On macOS 14 or later, follow the [Mac setup guide](ui-rune/docs/platforms.md#macos) for Xcode and Homebrew dependencies. Build on Apple silicon or Intel with `scripts/bundle-macos.sh release`. The app and DMG land in `ui-rune/target/release/`. Local builds are signed ad hoc and aren't notarized.

### Windows preview

Install the [Windows x64 dependencies](ui-rune/docs/platforms.md#windows-x64), then run `python scripts/bundle-windows.py release` in an x64 Visual Studio developer shell. Extract the entire ZIP before launching.

### Sign in

Complete Microsoft's sign-in and MFA prompts in the window that opens. Your organization's sign-in policies still apply. Only one live copy can use the saved session at a time.

Treat `session.json` and the saved login cookies like passwords. Choose **Sign out** in the profile menu to remove both. To open the sign-in window again on Linux, add `TEAMS_RUNE_SIGN_IN=1` to the launch command.

### Settings and drafts

On Linux, preferences live in `~/.config/teams-client/prefs.json`. Drafts,
reply targets, suggested draft state and stashed attachments live under
`~/.local/share/teams-client/`. Teams respects the XDG config and data
directories. On macOS both use `~/Library/Application Support/teams-client/`,
and on Windows both use `%APPDATA%\teams-client\`.

The first live launch imports existing files from the old cache. It leaves
the originals in place and keeps any settings already in the new location.
The import preserves the saved recording choice. It cannot recover files
already removed by a cache cleanup.

## Automatic recording

In **Settings > Calls**, choose **Record to** and turn on **Record automatically**.
You can change the choice for one meeting before joining. Existing local
recording preferences stay local.

- **This computer** saves call audio and shared screens locally and transcribes
  on this computer. Tell participants first. This mode sends no meeting notice.
- **Microsoft Teams** asks Teams to record meetings in your organization and
  transcribe in US English when allowed. Teams notifies participants. Look in
  **Recordings** or the meeting chat. Recording can continue after you leave.
- **Teams, then local** records meetings in Teams first and falls back to local
  recording from the point of a technical failure if meeting policy permits
  local recording and transcription. Direct calls record on this computer. Tell
  participants in advance. A permission denial or uncertain outcome never
  triggers fallback.

**Microsoft Teams** leaves direct calls off. The client leaves an existing Teams
recording alone and won't restart one that someone stops.

**Recordings** shows **Local** and **Teams** items together. Open a Teams
item to play it or read its transcript if you have access. The app checks
recent meeting chats and cached conversations. If an older recording is
missing, open its meeting chat and scroll to the recording first.

## Connect an agent

The desktop app runs a local [Model Context Protocol](https://modelcontextprotocol.io/) server while you're signed in. For example, you can ask an agent to prepare a meeting brief from your calendar, email and recent conversations.

**Only approve a client you trust.** It can read chats, channels, calendars, mail, files and attachments, plus transcripts and screen-share frames from local recordings. It can also create and edit email drafts, attach local files, mark mail read or unread, move mail to folders or Deleted Items, and manage inbox rules. The server has no tool to send email or Teams messages.

Use the URL in **Settings → Agents** if it differs from the default below.

**Codex**

```sh
codex mcp add teams --url http://127.0.0.1:7325/mcp
codex mcp login teams
```

**Claude Code**

```sh
claude mcp add --transport http teams http://127.0.0.1:7325/mcp
```

Run `/mcp` in Claude Code and sign in to `teams`.

**OpenCode**

Add `"teams": {"type": "remote", "url": "http://127.0.0.1:7325/mcp"}` under `mcp` in your configuration, then run `opencode mcp auth teams`.

Check the client name on the approval card in teams.rs before choosing **Allow**. Access survives restarts and doesn't expire. Choose **Remove** in **Settings → Agents** to revoke it.

## Development

The [desktop app](ui-rune/) has its own Cargo workspace and lockfile. The [shared crates](crates/) handle sign-in, synchronization, calls, desktop integration and MCP. The [web demo](ui-rune/web/) builds the same UI with WebAssembly and sample data.

- [App guide](ui-rune/docs/app.md) covers shortcuts, offline scenes and scripted UI tests.
- [Platform guide](ui-rune/docs/platforms.md) covers packaging and offline checks on macOS and Windows.
- [API notes](API_NOTES.md), [native calling](docs/native-calling.md) and [meeting notes](docs/meeting-notes.md) describe the protocols.

<details>
<summary>Run tests and render a chat without signing in</summary>

```sh
cargo test --locked
bash scripts/prepare-anomaly.sh
export TEAMS_OFFLINE=1 TEAMS_NO_PERSIST=1 TEAMS_OBSERVER=1
cargo test --workspace --locked --manifest-path ui-rune/Cargo.toml
cargo test --workspace --locked --manifest-path ui-rune/Cargo.toml --no-default-features
cargo clippy --workspace --locked --all-targets --manifest-path ui-rune/Cargo.toml -- -D warnings
```

After a Linux release build, render a sample chat and its element tree with `scripts/rune-snap.sh /tmp/teams-chat.png --scene chat`. For a separate Linux build host, see [`scripts/remote-build.sh`](scripts/remote-build.sh).

Build the optional NVIDIA camera helper separately with `cargo build --release --locked -p teams-matting-nv`. Set `TEAMS_MATTING_NV` to the absolute path of `target/release/teams-matting-nv` to use it.

</details>

## License

[GPL-3.0-only](LICENSE). The layout draws on [Waku](https://github.com/egoist/waku), and the [color palette](crates/model/src/theme/) adapts Waku's GPL-licensed palette.

teams.rs is an independent project, unaffiliated with Microsoft. Microsoft Teams and its logo are Microsoft trademarks. The [desktop icons](assets/branding/) come from Microsoft's Teams web and macOS apps.
