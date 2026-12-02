# The build box's image for scripts/remote-build.sh: Arch, as the desktop
# is (CachyOS tracks Arch's packages, so a binary linked here loads there),
# with the toolchain rust-toolchain.toml pins and every library the client
# links or builds against. Rebuilt by the script when this file changes.
FROM archlinux:latest
RUN pacman -Syu --noconfirm --needed \
    base-devel git rustup cmake meson ninja clang nasm pkgconf python \
    alsa-lib libpipewire pipewire opus openssl \
    gtk3 webkit2gtk-4.1 libsoup3 glib2 cairo pango gdk-pixbuf2 \
    libxkbcommon libxkbcommon-x11 wayland libx11 libxcb libxcursor libxrandr libxi libxext libxfixes \
    mesa libglvnd libdrm vulkan-icd-loader vulkan-headers spirv-headers shaderc \
    fontconfig freetype2 harfbuzz libyuv dbus systemd-libs libevdev hidapi ffmpeg dav1d \
    && pacman -Scc --noconfirm \
    && rustup toolchain install nightly-2026-08-05 --profile minimal -c rust-src -c rustfmt
ENV CARGO_TERM_COLOR=never
WORKDIR /work
