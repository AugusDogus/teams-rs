#!/bin/sh
# Fetch the exact zed revision this project builds gpui from, and apply our
# local gpui patches on top. `Cargo.toml`'s `[patch]` section points every
# zed crate at the result (vendor/zed), so run this once after cloning and
# again whenever the pinned revision or patches/ change. Already-applied
# patches are left alone, so re-running doesn't touch files (or trigger a
# gpui rebuild).
#
# Patches:
#   zed-accesskit-unix.patch     accesskit_unix 0.22.1 for the pinned 0.21: a
#                                window's accessibility tree is published
#                                while the session's org.a11y.Status says
#                                IsEnabled. 0.21 waited for
#                                ScreenReaderEnabled, which at-spi2-core 2.62
#                                no longer has, so no gpui window was ever on
#                                the accessibility bus. (0.23 and later need
#                                a newer accesskit than gpui is written for.)
#   zed-all-scroll-cursor.patch  CursorStyle::AllScroll (CSS `all-scroll`),
#                                used by middle-click autoscroll.
#   zed-draw-timing.patch        `GPUI_DRAW_TIMING=1` prints per-second
#                                averages of the draw phases to stderr.
#   zed-image-frame-timer.patch  An animated image wakes its view when its
#                                next frame is due, not at every frame the
#                                display draws: an emoji of 25 frames a
#                                second had the whole window rendered 60
#                                times a second (or the display's rate) for
#                                as long as it showed.
#   zed-clipboard-html.patch     A clipboard read takes the source's HTML
#                                (text/html) beside its text when offered,
#                                as the text entry's metadata, so a paste
#                                can keep links and formatting (Wayland and
#                                X11).
#   zed-emoji-font-fallback.patch
#                                The text system dropped any font that maps
#                                no 'm', which is every emoji font, so a
#                                fallback chain naming Noto Color Emoji
#                                loaded nothing and emoji in an input came
#                                out in DejaVu's monochrome outlines. Known
#                                emoji fonts (postscript name NotoColorEmoji
#                                or containing "Emoji") stay loadable.
#   zed-effect-layers.patch      Mateo M.'s effect layers for gpui (zed PRs
#                                #63771, #63792, #63793, #63773, #63777,
#                                #63778, closed unmerged; the stack's diff
#                                from its fork point ba6b83f, rebased onto
#                                our revision): an element can have
#                                backdrop_blur(), backdrop_matrix(), blur(),
#                                color_matrix(), mask() and blend_mode(),
#                                drawn through offscreen passes by the wgpu
#                                renderer (and Metal, DirectX); plus corner
#                                shapes and multi-stop gradients it builds
#                                on. The composer's frosted glass.
#   zed-present-mode-env.patch   `GPUI_PRESENT_MODE=fifo|mailbox|...` overrides
#                                the swapchain present mode (frame pacing).
#   zed-wayland-axis-stop.patch  Wayland `wl_pointer.axis_stop` (fingers off
#                                the trackpad) becomes a zero-delta wheel event
#                                with `TouchPhase::Ended`, for momentum.
#   zed-list-keep-hints.patch    `list` keeps item height hints (and old
#                                measurements, as hints) across its first
#                                layout and width changes instead of zeroing
#                                them, so the scroll range and scrollbar hold.
#   zed-list-max-offset-padding.patch
#                                `list`'s maximum scroll offset (the
#                                scrollbar's range) includes its padding, as
#                                its offsets do: without it, a position the
#                                padding's height short of the end read as
#                                the end.
#   zed-notifications.patch      System notifications, one patch as its parts
#                                build on one another. Linux: dismissing one
#                                really closes it (server ids remembered per
#                                tag, closed via CloseNotification); a click
#                                captures the server's xdg-activation token,
#                                waiting up to 700 ms for its ActivationToken
#                                signal, and the next activate_window() spends
#                                it, so the window raises on Wayland (and
#                                GNOME's startup spinner ends); notifications
#                                carry the desktop-entry hint; showing,
#                                hearing and closing share one bus connection
#                                without notify-rust (GNOME lets only the
#                                connection that showed one close or replace
#                                it); and one can carry a picture (a file or
#                                RGBA pixels, the spec's image-path or
#                                image-data hint). macOS: authorization asks
#                                for badges too, as the notification center
#                                starts, without which macOS hides the Dock
#                                tile's badge label (the unread count).
#   zed-wayland-clipboard-image.patch
#                                write_to_clipboard() on Wayland offers each
#                                image entry's mime type (text ones only when
#                                there is text) and serves the image bytes on
#                                request, so "Copy image" works; before, only
#                                text was ever offered or sent.
#   zed-question-mark-wrap.patch A `?` that ends a word (before a space, a
#                                closing mark or the text's end) wraps with
#                                it instead of starting the next line; one
#                                with a letter or digit after it (a URL's
#                                `foo?b=2`) is still a place to wrap.
set -eu
cd "$(dirname "$0")/.."
REV=$(grep -A2 '^name = "gpui"$' Cargo.lock | sed -n 's/.*zed#\([0-9a-f]*\)".*/\1/p' | head -1)
if [ -z "$REV" ]; then
    # Once the [patch] is in effect the lock records path sources; the
    # pinned revision then lives here.
    REV=$(sed -n 's/^# zed-rev: \([0-9a-f]*\).*/\1/p' Cargo.toml | head -1)
fi
[ -n "$REV" ] || { echo "could not find the pinned zed revision (Cargo.lock or '# zed-rev:' in Cargo.toml)" >&2; exit 1; }
if [ ! -d vendor/zed/.git ]; then
    git init -q vendor/zed
    git -C vendor/zed remote add origin https://github.com/zed-industries/zed.git
fi
if [ "$(git -C vendor/zed rev-parse HEAD 2>/dev/null || true)" != "$REV" ]; then
    git -C vendor/zed fetch -q --depth 1 origin "$REV"
    git -C vendor/zed checkout -q --force FETCH_HEAD
    git -C vendor/zed clean -qfd
fi
for p in patches/zed-*.patch; do
    if git -C vendor/zed apply --check --reverse "../../$p" 2>/dev/null; then
        continue  # already applied
    fi
    git -C vendor/zed apply "../../$p"
done
echo "vendor/zed at $REV, $(ls patches/zed-*.patch | wc -l | tr -d ' ') patch(es) applied"
