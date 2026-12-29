# Rune desktop packages

Use the repository's pinned nightly Rust toolchain and the lockfile in
`ui-rune`. Run the commands below from the repository root on a build host.
The packaging scripts use Bash and Git to prepare the pinned Anomaly UI
sources. On Windows put Git for Windows on PATH. The packager uses
the Bash installation bundled with Git.
The packaging commands write local files in Cargo's target directory.
They do not install the app or change the default Teams link handler.

Release packages enable `desktop-launch` so a normal desktop launch
can sign in. They take the same exclusive live lock as other builds.
An explicit `TEAMS_RUNE_LIVE=0` or `TEAMS_OBSERVER=1` requests an observer.
An observer can read the service. Use the offline scene commands below for
testing. Headless runs and scenes never claim the live instance. A guarded
canary still needs the [explicit live settings](app.md#guarded-live-check).

Cancelling interactive sign-in leaves the saved account intact. Windows
verifies the candidate in memory. WebKit on macOS and Linux writes to a
private temporary directory. Silent renewal requires the same user and
tenant as the active session.

## Linux x64

The static transcription library initializes its CPU backend even when
Vulkan runs the model. Keep the portable x86 defaults in
[`.cargo/config.toml`](../../.cargo/config.toml). Native CPU tuning on a
build runner can crash another computer when a meeting ends or when
startup retries an unfinished transcript. The Linux packager requires
GNU objdump and checks the linked `ggml_cpu_init` for AVX instructions.

## macOS

Both Mac architectures use Rune’s native Metal backend.
Rune skips binary archives on Intel and virtual GPUs, where a missing
GPU architecture previously caused MTLLoader to abort. Check both
architectures with the packaged app before release. The packager uses
[Rune’s upstream Metal staging code](app.md#e3eb117-2026-12-16).

Build on macOS 14 or newer with Xcode selected, Swift, Python 3.11+, CMake,
pkg-config, Meson, Ninja, and dav1d. For the build host's architecture, run

```sh
brew install cmake pkg-config meson ninja dav1d
export MACOSX_DEPLOYMENT_TARGET=14.0
export CMAKE_POLICY_VERSION_MINIMUM=3.5
scripts/bundle-macos.sh release
```

The output under `ui-rune/target/release` includes `Teams.app`, a DMG,
and its SHA-256 checksum. Use `debug --dmg` for a development image. The
packager checks each bundled library's architecture and minimum OS. If a
Homebrew bottle requires a newer OS, build the dependency from source with
the deployment target above. For example, from a verified dav1d 1.5.4 source
tree in a separate build directory, with the source at `dav1d-1.5.4`, run

```sh
meson setup dav-build dav1d-1.5.4 --prefix="$PWD/deps" --buildtype=release -Denable_tests=false -Denable_tools=false
ninja -C dav-build install
export PKG_CONFIG_PATH="$PWD/deps/lib/pkgconfig:${PKG_CONFIG_PATH:-}"
```

Return to the repository and rerun packaging. The build signs the nested
binaries and app ad hoc and verifies the DMG. Distribution outside the build
machine requires an appropriate signing and notarization workflow. Keep
Gatekeeper and quarantine enabled.

Launch the bundle for notification authorization, Dock identity and
`msteams:` URLs. Sign-in uses the WKWebView helper. Calls use AVFoundation,
the system camera and microphone permissions and ScreenCaptureKit's source
picker. Apple silicon uses Metal for transcription. The Intel path uses CPU
transcription and Vision segmentation. Existing installs keep their session and cache.
Sign out in the app to remove the saved session and login cookies.

### Intel DMG on Apple silicon

Use a native Apple silicon toolchain with NASM, the Intel Rust target and
a verified dav1d source tree. The cross-build compiles dav1d and WebRTC
audio processing for Intel without running Intel executables on the host.

```sh
rustup target add x86_64-apple-darwin
scripts/bundle-macos-intel.sh /path/to/dav1d-1.5.4
```

The DMG and checksum are under `ui-rune/target/x86_64-apple-darwin/release`.
The packager reads the architecture from the compiled executable and
verifies the Swift helper and bundled libraries against it. Run the offline
checks below on an Intel Mac with the app from that DMG.

## Windows x64

Use Windows 11 x64, Microsoft Edge WebView2 Evergreen Runtime, the current
Visual C++ x64 redistributable and Media Foundation (Media Feature Pack on
N editions). Build in an x64 Visual Studio developer shell with the C++ tools,
Windows SDK including `rc.exe`, Python 3.11+, CMake, Ninja, NASM, Perl and
pkg-config. Use a short writable checkout path. The full build needs a static
x64 dav1d library from the same toolchain. With a verified dav1d source tree,
Meson and Ninja, for example, run in PowerShell

```powershell
meson setup dav-build dav1d-1.5.4 --prefix="$PWD/deps" --libdir=lib --buildtype=release -Ddefault_library=static -Denable_tests=false -Denable_tools=false
ninja -C dav-build install
$env:PKG_CONFIG_PATH = "$PWD/deps/lib/pkgconfig"
$env:DAV1D_STATIC = "1"
```

Run from the repository root

```powershell
python scripts/bundle-windows.py release
```

Extract the ZIP under `ui-rune/target/x86_64-pc-windows-msvc/release` into
a user-controlled directory. Keep all its DLLs beside `teams.exe`.
The script embeds the icon, version, per-monitor DPI and non-elevated
manifest. It checks PE architecture, the GUI subsystem and ZIP integrity
and writes a SHA-256 file. It does not sign the executable. Keep SmartScreen,
Defender and organizational execution policies enabled.

MSVC takes Dawn, DXC and DXIL from the exact ONNX Runtime bundle Cargo
linked. A trusted x64 SDK pair can be specified with `--dxc-dir`.
`--no-calls` omits the media stack including in-app video playback.
Without DXC Rune can use the system shader compiler. The portable app
uses WebView2 InPrivate for interactive sign-in, keeps state in the local
AppData profile and marks completed downloads as Internet files before
publishing them. Use a Downloads directory that supports NTFS streams.
Live launches register the notification identity for the current user.
Notification clicks work while the app is running. The app accepts Teams
URLs on the command line and forwards them to the live window. The ZIP
leaves protocol registration to the user or their administrator.

For MinGW, pass `--target x86_64-pc-windows-gnu`. Use a matching MinGW-w64
toolchain with GCC, G++, windres and objdump on PATH. When cross-compiling
from Linux, also install the Rust target, cross-build dav1d with a Meson
Windows cross file, and set the target-specific pkg-config path.

```sh
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc
export PKG_CONFIG_ALLOW_CROSS=1
export PKG_CONFIG_LIBDIR_x86_64_pc_windows_gnu=/path/to/windows-dav1d/lib/pkgconfig
python3 scripts/bundle-windows.py release --target x86_64-pc-windows-gnu
```

The GNU package includes the WebView2 loader and imported MinGW runtime
libraries. It uses the usual Teams segmentation by default. The optional
WebGPU matting fallback on GNU requires a compatible ONNX Runtime DLL
with WebGPU and its dependencies beside the executable. The pinned
ort-sys distribution ships Windows prebuilts only for MSVC.

## Responsiveness and lifetime

Rune handles DX12 pipeline and binding order directly. The Windows build
uses Rune's opaque native frame and its default first
frame, adapter selection, presentation, idle timer and occlusion behavior.
It does not request a global timer resolution, force a discrete GPU or
disable security checks. Check these defaults again when updating Rune.
The [Windows performance notes](https://lukeparker.dev/your-app-feels-awful-on-windows/)
describe the startup and frame pacing issues to watch for.

Both windows share the launch font selection. Online font enumeration,
notification audio loading and decoding, download preparation, device lists
in Settings and in-call menus, and transcript prefetch reads run off the UI
thread. The live windows share an ordered
writer for drafts, settings and conversation snapshots. Reopening a chat
uses the pending snapshot until the write completes. Shutdown drains the
writer before releasing the live lock. A cold start and opening an uncached
conversation can still synchronously read local state. Pre-join and camera
preview still look up the current device before opening it. A full write
queue can delay the caller.

Windows calls use WASAPI, Media Foundation and a Rust AEC3 implementation
on the encode thread. The latter has no residual echo probability for the
extra speech veto. Screen sharing uses Windows Graphics Capture with the
system picker and visible border. The capture worker reuses a staging
texture, limits readback to 15 fps, and caps output at 1920 by 1080. Quit
stops video producers and waits for submitted video work before exit.

## Offline verification

On an isolated test host, run the locked Rune suite with and without calls.
The tests that deliberately write to scratch storage require an isolated
test profile. For standalone fixture runs set all three safety flags.
Use the actual packaged binary, with a writable scratch directory for output.

```sh
bash scripts/prepare-anomaly.sh
export TEAMS_OFFLINE=1 TEAMS_NO_PERSIST=1 TEAMS_OBSERVER=1
cargo test --workspace --locked --manifest-path ui-rune/Cargo.toml
cargo test --workspace --locked --manifest-path ui-rune/Cargo.toml --no-default-features
app="ui-rune/target/release/Teams.app/Contents/MacOS/teams"
"$app" --scene chat --snap chat.png --tree chat.json
"$app" --scene call-video --snap call.png
```

```powershell
$env:TEAMS_OFFLINE = "1"
$env:TEAMS_NO_PERSIST = "1"
$env:TEAMS_OBSERVER = "1"
Start-Process -Wait -FilePath ".\Teams\teams.exe" -ArgumentList "--scene chat --snap chat.png --tree chat.json"
Start-Process -Wait -FilePath ".\Teams\teams.exe" -ArgumentList "--scene call-video --snap call.png"
```

From the repository root, the following arguments also exercise typing,
mention completion, pasting a picture and choosing a file. At `mark:draft`
the composer should show Clara Whitmore, a picture and a JSON file. At
`mark:end` the message stays pending because the scene has no network.

```sh
"$app" --scene compose --script ui-rune/tests/fixtures/scripts/composer.json --at mark:draft --size 1100x760 --fps 10 --snap draft.png
```

The Apple silicon app ran these scenes on macOS 27.2.1. The Intel app
ran them directly from the read-only DMG on an Intel Mac with macOS 15.8.1.
The Windows GNU ZIP ran them in an isolated Wine container. The Windows
tests used one test thread per process, with the integration suite split
across processes. A parallel
run in one process aborted in `windows-core` under Wine. The cause is
unconfirmed. The Wine filesystem exercised refusal of unmarked downloads.
Verify successful zone tagging on NTFS on Windows.

GitHub Actions builds the MSVC ZIP and renders an offline chat from the
extracted package on Windows. Live authentication, notification clicks,
hardware calls and capture consent remain unverified there.
Before distribution, test these with dedicated accounts. Check first frame
time, minimize and restore, monitor DPI changes, idle GPU use and resource
cleanup after repeated calls on the intended hardware.

## Beta releases

For Linux x64, make `teams.AppImage` executable and run it from a writable directory you own. Use `./teams.AppImage --appimage-extract-and-run` without FUSE. For the [archive alternative](../../README.md#download), extract the whole archive and run `teams/bin/teams`. Keep `install.json` and the Dawn library in place.

On macOS copy the app from its disk image to a writable Applications folder. On Windows extract the entire `Teams` folder including its inventory file. Updates replace the entire installation directory. Keep unrelated files outside it. Set `TEAMS_NO_UPDATE=1` before launch to turn off [background updates](app.md#desktop-updates).

### Publish a beta

Bump the numeric version in `ui-rune/Cargo.toml`, regenerate the lockfile with
`scripts/remote-build.sh --rune update -p teams-rune`, and run the locked tests.
Add up to six short, user-facing changes for the exact version to
`ui-rune/release-notes.json`, one plain text line per change (160 characters
maximum). These appear on hover. Packaging copies the matching
notes into Rune’s optional `release.notes` field and the GitHub release.
These are display text only. The signed target format stays the same.
Push the reviewed commit to `main`. [Build Teams](../../.github/workflows/build.yml)
skips the compiled dependency cache for the five signed package targets when
the app version advances (test-only jobs keep their cache and split
`--no-default-features` in parallel). Wait for
the push run at that exact commit, including the tests and both Mac checks.
Keep its numeric run ID. The five package artifacts expire after seven days.

For a rehearsal, run `gh workflow run release.yml --ref main -f mode=check -f build_run="$RUN_ID"`
while main still points at the tested commit. This signs with a disposable
key and stops before publication.

To publish a **Production** release (`channel=beta`, GitHub **Latest**), first gate the candidate `Build Teams` run on the L4 benchmark before tagging so the live benchmark chart matches the published version and regressions block promotion:

```sh
python3 -B ~/.local/share/teams-bench/runner/scripts/bench/controller.py \
  --candidate-run "$RUN_ID" --stage-site "$PWD"
```

Once the L4 gate passes and the staged benchmark commit (if any) is on `main`, set `VERSION` to the numeric app version (`X.Y.Z`) and `SHA` to the full tested commit. Check that no release or pending run already owns this version. Only admins can push release tags. A tag alone starts no jobs.

```sh
git tag "v$VERSION" "$SHA"
git push origin "refs/tags/v$VERSION"
gh workflow run release.yml --ref "v$VERSION" -f mode=publish -f channel=beta -f build_run="$RUN_ID"
```

To publish an automated or hotfix **Nightly** prerelease (`channel=nightly`, GitHub prerelease, `site/updates/teams-nightly.json`), use a SemVer prerelease version `NEXT_PATCH-nightly.N` (for example `0.1.69-nightly.1`) and dispatch with `-f channel=nightly`:

```sh
git tag "v$VERSION" "$SHA"
git push origin "refs/tags/v$VERSION"
gh workflow run release.yml --ref "v$VERSION" -f mode=publish -f channel=nightly -f build_run="$RUN_ID"
```

Nightly publication leaves GitHub **Latest**, `README.md`, `site/index.html`, the web demo, `site/updates/teams-beta.json` and the benchmark chart untouched.

[Release Teams beta](../../.github/workflows/release.yml) requires a successful
main push build whose commit matches the protected tag. It checks the version
and sequence, verifies the five Actions artifacts, signs nine targets and
stages the result as `signed-beta` for seven days. Only the publish job can
write to GitHub. It uses the GitHub draft ID to upload missing files, checks
all eleven digests, marks the public GitHub release as **Latest** and downloads
every file to verify it. GitHub Releases serves the public downloads.
The publish job then advances the README, site links, demo and signed feed
together on main. A separate job deploys that exact site tree to Vercel and
waits for the live page, demo and both feeds to match.

On a running Linux desktop, let Teams stage the signed update and use
the circled up arrow in the sidebar or **Restart to update** in Settings > About. Replacing the
installation under a live process invalidates the path its update helper
checks. Quit Teams first if a manual installation is necessary.

The `beta-release` environment accepts `v*.*.*` tags only. It holds
`BETA_SIGNING_KEY` (the Ed25519 PEM matching `beta.pub`) and `VERCEL_TOKEN`
(scoped to the teams-rs project). Keep a private backup of the key.
Ordinary builds have read access and no release secrets.

If dispatch failed after the tag was pushed, verify the tag and build SHA,
then rerun only the dispatch command. For a failed workflow, rerun **failed
jobs** within seven days. A deploy retry skips signing and publication.
A conflicting asset, moved tag, changed feed or superseded site stops the
affected job. Inspect the draft, main and both live feeds before recovery.
Never move a tag, reuse a published sequence or replace the legacy
`site/updates/beta.json`.

### Manual recovery

1. Bump the numeric version in `ui-rune/Cargo.toml`, regenerate its lockfile on the build host and run the locked tests. Use [Build Teams](../../.github/workflows/build.yml) for all platforms at the same commit. Wait for the package checks on both Mac architectures. Check the downloaded artifacts against their GitHub digests and each package against its `SHA256SUMS`.
2. Use `teams.AppImage` and the extracted `teams/bin` from the same Linux job. The version probe must print `teams VERSION (beta)`. Extract each Mac `app.zip` beside its matching DMG, preserving symlinks and executable bits. Use the full Windows release ZIP. Choose a sequence higher than the published [manifest](https://teams.rs/updates/teams-beta.json). Never reuse a published sequence.
3. Use Python 3.11+, `cryptography` 40+ and `zstd` on the signing machine. Keep the Ed25519 PEM private, outside the checkout and release directory. Its public key must match [beta.pub](../src/updates/beta.pub). Back up the private key securely. To rotate it, first distribute a build trusting both keys, signed with the existing key.

```sh
python3 -B -m unittest discover scripts/tests
python3 -B scripts/package-prerelease.py \
  --linux "$LINUX_DIR/teams/bin" --appimage "$LINUX_DIR/teams.AppImage" \
  --arm "$ARM_DMG" --intel "$INTEL_DMG" \
  --windows "$WINDOWS_ZIP" --key "$BETA_KEY" --sequence "$SEQUENCE" \
  --output "$RELEASE_DIR"
(cd "$RELEASE_DIR" && sha256sum -c SHA256SUMS)
```

4. Check the signed feed and a quit-time update against disposable installs. Rune replaces the AppImage with the exact download. The Linux archive wraps the app in `teams/`. Its update starts at `bin/` and Rune carries the installation receipt forward. macOS and Windows take separate Zstandard archives of the signed app and the portable directory.
5. Upload only the eleven generated files to a regular GitHub draft release tagged `vVERSION` at the tested commit. Compare asset digests before publishing as **Latest**. The beta updater channel is independent of GitHub’s prerelease flag. Once the assets are public, update the download links in the README and site and copy the generated `beta.json` unchanged to `site/updates/teams-beta.json`. Keep `site/updates/beta.json` for v0.1.0, which expects the original installation names. Deploy only the site and recheck the public feed and downloads.
