#!/usr/bin/env bash
# Package a Linux x64 desktop-launch build. The AppImage is also Rune's
# update payload, so its filename stays useful after an in-place upgrade.
set -euo pipefail
cd "$(dirname "$0")/.."
binary=ui-rune/target/release/teams
# ggml registers its CPU backend before selecting Vulkan. A runner with
# AVX-512 can pass every smoke test and still ship a startup SIGILL. Check
# the linked initializer, not unrelated runtime-dispatched SIMD kernels.
init=$(objdump -d --no-show-raw-insn --disassemble=ggml_cpu_init "$binary")
if [[ "$init" != *'<ggml_cpu_init>:'* ]] || grep -Eq '^[[:space:]]*[[:xdigit:]]+:[[:space:]]+v[a-z]' <<<"$init"; then
    echo "Missing or AVX-dependent ggml_cpu_init. Rebuild with the portable speech settings in .cargo/config.toml." >&2
    exit 1
fi
version=$(python3 -c 'import tomllib; print(tomllib.load(open("ui-rune/Cargo.toml", "rb"))["package"]["version"])')
channel=beta
[[ "$version" == *-nightly.* ]] && channel=nightly
expected="teams $version ($channel)"
# A missing version handler must fail the probe without opening a window,
# reaching a running instance or loading an account.
probe_version() {
    timeout 30s env -u DISPLAY -u WAYLAND_DISPLAY -u WAYLAND_SOCKET \
        DBUS_SESSION_BUS_ADDRESS=disabled: TEAMS_OFFLINE=1 TEAMS_NO_PERSIST=1 TEAMS_OBSERVER=1 \
        RUNE_DIRS_ROOT="$profile" "$@" --version
}
profile=$(mktemp -d)
trap 'rm -rf "$profile"' EXIT
[[ $(uname -m) == x86_64 && $(probe_version "$binary") == "$expected" ]] || {
    echo "Expected a Linux x64 desktop-launch build of $expected" >&2
    exit 1
}

out=${1:-dist}
mkdir -p "$out"
work=$(mktemp -d "$out/.linux.XXXXXXXX")
trap 'rm -rf "$work" "$profile"' EXIT
install -Dm755 "$binary" "$work/teams/bin/teams"
install -m644 ui-rune/target/release/libwebgpu_dawn.so "$work/teams/bin/"
# The symbol tables are 50 MB of the 240 MB binary and nothing in it reads
# them. The build ID stays, so gdb takes the symbols of a rebuild of the
# same commit for a core from a release.
strip --strip-all "$work/teams/bin/teams"
strip --strip-unneeded "$work/teams/bin/libwebgpu_dawn.so"
install -m644 LICENSE "$work/teams/"
printf '{"schema":1,"channel":"%s","installed_at":0,"xdg_registered":false}\n' "$channel" > "$work/teams/install.json"
tar --zstd -cf "$out/teams-linux-x64.tar.zst" -C "$work" teams

# Same Type 2 runtime as OpenCode. Verify before concatenating or running it.
runtime=https://github.com/AppImage/type2-runtime/releases/download/20251108/runtime-x86_64
curl -fsSL --retry 3 "$runtime" -o "$work/runtime"
echo "2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d  $work/runtime" | sha256sum -c -

app=$work/AppDir
mkdir -p "$app/usr/share/applications"
cp -a "$work/teams/bin" "$app/usr/"
install -Dm644 LICENSE "$app/usr/share/doc/teams/LICENSE"
install -Dm644 assets/branding/icons/512.png "$app/usr/share/icons/hicolor/512x512/apps/teams.png"
sed -e 's/^Exec=.*/Exec=teams %U/' -e 's/^Icon=.*/Icon=teams/' assets/branding/teams-rune.desktop > "$app/usr/share/applications/teams.desktop"
ln -s usr/bin/teams "$app/AppRun"
ln -s usr/share/applications/teams.desktop "$app/teams.desktop"
ln -s usr/share/icons/hicolor/512x512/apps/teams.png "$app/teams.png"
ln -s teams.png "$app/.DirIcon"
mksquashfs "$app" "$work/image" -all-root -noappend -no-progress -comp zstd -Xcompression-level 15 -all-time 0 -mkfs-time 0
cat "$work/runtime" "$work/image" > "$work/teams.AppImage"
chmod 755 "$work/teams.AppImage"
[[ $(probe_version "$work/teams.AppImage" --appimage-extract-and-run) == "$expected" ]] || {
    echo "Packaged AppImage failed the Rune version check for $expected" >&2
    exit 1
}
mv "$work/teams.AppImage" "$out/"
