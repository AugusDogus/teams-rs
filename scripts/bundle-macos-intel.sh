#!/bin/sh
# Cross-build the Intel release on Apple silicon, including the two Meson dependencies.
set -eu
if [ "$#" -ne 1 ] || [ ! -f "$1/meson.build" ]; then
  echo "Usage: scripts/bundle-macos-intel.sh /path/to/dav1d-source" >&2
  exit 2
fi
dav1d="$(cd "$1" && pwd)"
cd "$(dirname "$0")/.."
export MACOSX_DEPLOYMENT_TARGET=14.0 CMAKE_POLICY_VERSION_MINIMUM=3.5
export CARGO_BUILD_TARGET=x86_64-apple-darwin
deps="${CARGO_TARGET_DIR:-ui-rune/target}/$CARGO_BUILD_TARGET/deps-macos"
mkdir -p "$deps/bin"
deps="$(cd "$deps" && pwd)"
cat > "$deps/cross.ini" <<'EOF'
[binaries]
c = ['clang', '-target', 'x86_64-apple-macos14.0']
cpp = ['clang++', '-target', 'x86_64-apple-macos14.0']
ar = 'ar'
strip = 'strip'
[host_machine]
system = 'darwin'
cpu_family = 'x86_64'
cpu = 'x86_64'
endian = 'little'
[properties]
needs_exe_wrapper = true
EOF
meson setup --reconfigure "$deps/dav-build" "$dav1d" --prefix="$deps" \
  --cross-file "$deps/cross.ini" --buildtype=release -Denable_tests=false -Denable_tools=false
ninja -C "$deps/dav-build" install

# webrtc-audio-processing-sys invokes meson directly, without passing Cargo's target.
export TEAMS_MESON="$(command -v meson)"
cat > "$deps/bin/meson" <<'EOF'
#!/bin/sh
if [ "$1" = setup ] && [ "$TARGET" = x86_64-apple-darwin ]; then
  shift
  exec "$TEAMS_MESON" setup --cross-file "$(dirname "$0")/../cross.ini" "$@"
fi
exec "$TEAMS_MESON" "$@"
EOF
chmod +x "$deps/bin/meson"
export PATH="$deps/bin:$PATH"
export PKG_CONFIG_ALLOW_CROSS=1 PKG_CONFIG_PATH="$deps/lib/pkgconfig"
export CC_x86_64_apple_darwin=clang CXX_x86_64_apple_darwin=clang++
export BINDGEN_EXTRA_CLANG_ARGS_x86_64_apple_darwin='-target x86_64-apple-macos14.0'
export TRANSCRIBE_CMAKE_ARGS='-DCMAKE_OSX_ARCHITECTURES=x86_64 -DGGML_NATIVE=OFF'
exec scripts/bundle-macos.sh --rune release
