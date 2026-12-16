# The build box's image for scripts/remote-build.sh: Arch, as the desktop
# is (CachyOS tracks Arch's packages, so a binary linked here loads there),
# with the toolchain rust-toolchain.toml pins and every library the client
# links or builds against. Rebuilt by the script when this file changes.
# The rune app's headless runs (--snap, its tests) draw here too: on
# lavapipe (vulkan-swrast), with the faces rune's Linux text looks for
# (DejaVu, the Noto symbol and emoji fonts, fc-match's monospace), and
# Noto Sans CJK, which Chinese, Japanese and Korean text draws with on the
# desktop (without it they come out as boxes: spike S4).
FROM archlinux:latest
RUN pacman -Syu --noconfirm --needed \
    base-devel git rustup cmake meson ninja clang nasm pkgconf python \
    alsa-lib libpipewire pipewire opus openssl \
    gtk3 webkit2gtk-4.1 libsoup3 glib2 cairo pango gdk-pixbuf2 \
    libxkbcommon libxkbcommon-x11 wayland libx11 libxcb libxcursor libxrandr libxi libxext libxfixes \
    mesa libglvnd libdrm vulkan-icd-loader vulkan-headers vulkan-swrast spirv-headers shaderc \
    fontconfig freetype2 harfbuzz ttf-dejavu noto-fonts noto-fonts-emoji noto-fonts-cjk \
    libyuv dbus systemd-libs libevdev hidapi ffmpeg dav1d \
    && pacman -Scc --noconfirm \
    && rustup toolchain install nightly-2026-10-15 --profile minimal -c rust-src -c rustfmt
RUN rustup component add clippy --toolchain nightly-2026-10-15
ENV CARGO_TERM_COLOR=never
WORKDIR /work
