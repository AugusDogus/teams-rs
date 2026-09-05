#!/bin/sh
# Build a local, ad-hoc signed app. Run on the Mac architecture being targeted.
set -eu
cd "$(dirname "$0")/.."
[ "$(uname -s)" = Darwin ] || { echo "Run this script on macOS." >&2; exit 1; }
PROFILE=${1:-debug}
case "$PROFILE" in
    debug) cargo build --bin teams-client ;;
    release) cargo build --release --bin teams-client ;;
    *) echo "Usage: $0 [debug|release]" >&2; exit 1 ;;
esac
TARGET_DIR=${CARGO_TARGET_DIR:-target}
DESTINATION="$TARGET_DIR/$PROFILE/Teams Client.app"
# Build beside the destination, then rename. Never overwrite a running
# executable in place, which can invalidate its signature and terminate it.
STAGE=$(mktemp -d "$TARGET_DIR/$PROFILE/teams-bundle.XXXXXX")
trap 'rm -rf "$STAGE"' EXIT HUP INT TERM
APP="$STAGE/Teams Client.app"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$TARGET_DIR/$PROFILE/teams-client" "$APP/Contents/MacOS/teams-client"
cp macos/Info.plist "$APP/Contents/Info.plist"
xcrun swiftc -O -target "$(uname -m)-apple-macos14.0" \
    macos/main.swift macos/Login.swift macos/ScreenCapture.swift macos/ParentLifetime.swift \
    -o "$APP/Contents/MacOS/teams-macos"
# Microsoft's native macOS icon includes the rounded background and Dock padding.
cp assets/branding/teams-macos.icns "$APP/Contents/Resources/Teams.icns"
python3 scripts/bundle-macos-libs.py "$APP"
codesign --force --sign - "$APP/Contents/MacOS/teams-macos"
codesign --force --sign - "$APP"
codesign --verify --deep --strict "$APP"
if [ -e "$DESTINATION" ]; then
    mv "$DESTINATION" "$STAGE/previous.app"
fi
if ! mv "$APP" "$DESTINATION"; then
    if [ -e "$STAGE/previous.app" ]; then
        mv "$STAGE/previous.app" "$DESTINATION"
    fi
    exit 1
fi
echo "Built $DESTINATION"
