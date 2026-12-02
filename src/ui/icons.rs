//! Call-UI icons (Lucide, ISC license), embedded so the binary is self-contained.
//! Served through [`AppAssets`] under `icons/<name>.svg`; render with [`icon`].

use std::borrow::Cow;

use gpui::{svg, AssetSource, Hsla, Result, SharedString, Styled, Svg};

/// `(path, bytes)` for every embedded icon.
const ICONS: &[(&str, &[u8])] = &[
    ("icons/droplet.svg", include_bytes!("../../assets/icons/droplet.svg")),
    ("icons/bookmark.svg", include_bytes!("../../assets/icons/bookmark.svg")),
    ("icons/at-sign.svg", include_bytes!("../../assets/icons/at-sign.svg")),
    ("icons/appearance.svg", include_bytes!("../../assets/icons/appearance.svg")),
    ("icons/arrow-left.svg", include_bytes!("../../assets/icons/arrow-left.svg")),
    ("icons/arrow-right.svg", include_bytes!("../../assets/icons/arrow-right.svg")),
    ("icons/rotate-ccw.svg", include_bytes!("../../assets/icons/rotate-ccw.svg")),
    ("icons/house.svg", include_bytes!("../../assets/icons/house.svg")),
    ("icons/notebook-pen.svg", include_bytes!("../../assets/icons/notebook-pen.svg")),
    ("icons/info.svg", include_bytes!("../../assets/icons/info.svg")),
    ("icons/keyboard.svg", include_bytes!("../../assets/icons/keyboard.svg")),
    ("icons/triangle-alert.svg", include_bytes!("../../assets/icons/triangle-alert.svg")),
    ("icons/chevron-left.svg", include_bytes!("../../assets/icons/chevron-left.svg")),
    ("icons/chevron-up.svg", include_bytes!("../../assets/icons/chevron-up.svg")),
    ("icons/sun.svg", include_bytes!("../../assets/icons/sun.svg")),
    ("icons/moon.svg", include_bytes!("../../assets/icons/moon.svg")),
    ("icons/trash-2.svg", include_bytes!("../../assets/icons/trash-2.svg")),
    ("icons/plus.svg", include_bytes!("../../assets/icons/plus.svg")),
    ("icons/upload.svg", include_bytes!("../../assets/icons/upload.svg")),
    ("icons/copy.svg", include_bytes!("../../assets/icons/copy.svg")),
    ("icons/message-square.svg", include_bytes!("../../assets/icons/message-square.svg")),
    ("icons/gif.svg", include_bytes!("../../assets/icons/gif.svg")),
    ("icons/record.svg", include_bytes!("../../assets/icons/record.svg")),
    ("icons/link.svg", include_bytes!("../../assets/icons/link.svg")),
    ("icons/check-check.svg", include_bytes!("../../assets/icons/check-check.svg")),
    ("icons/calendar-x.svg", include_bytes!("../../assets/icons/calendar-x.svg")),
    ("icons/circle-help.svg", include_bytes!("../../assets/icons/circle-help.svg")),
    ("icons/ban.svg", include_bytes!("../../assets/icons/ban.svg")),
    ("icons/align-left.svg", include_bytes!("../../assets/icons/align-left.svg")),
    ("icons/layout-list.svg", include_bytes!("../../assets/icons/layout-list.svg")),
    ("icons/layout-grid.svg", include_bytes!("../../assets/icons/layout-grid.svg")),
    ("icons/calendar.svg", include_bytes!("../../assets/icons/calendar.svg")),
    ("icons/repeat.svg", include_bytes!("../../assets/icons/repeat.svg")),
    ("icons/tag.svg", include_bytes!("../../assets/icons/tag.svg")),
    ("icons/bell.svg", include_bytes!("../../assets/icons/bell.svg")),
    ("icons/bell-off.svg", include_bytes!("../../assets/icons/bell-off.svg")),
    ("icons/sliders.svg", include_bytes!("../../assets/icons/sliders.svg")),
    ("icons/circle-plus.svg", include_bytes!("../../assets/icons/circle-plus.svg")),
    ("icons/user-cog.svg", include_bytes!("../../assets/icons/user-cog.svg")),
    ("icons/shield.svg", include_bytes!("../../assets/icons/shield.svg")),
    ("icons/globe.svg", include_bytes!("../../assets/icons/globe.svg")),
    ("icons/save.svg", include_bytes!("../../assets/icons/save.svg")),
    ("icons/calendar-check.svg", include_bytes!("../../assets/icons/calendar-check.svg")),
    ("icons/check.svg", include_bytes!("../../assets/icons/check.svg")),
    ("icons/search.svg", include_bytes!("../../assets/icons/search.svg")),
    ("icons/send.svg", include_bytes!("../../assets/icons/send.svg")),
    ("icons/chevron-down.svg", include_bytes!("../../assets/icons/chevron-down.svg")),
    ("icons/chevron-right.svg", include_bytes!("../../assets/icons/chevron-right.svg")),
    ("icons/hand.svg", include_bytes!("../../assets/icons/hand.svg")),
    ("icons/image.svg", include_bytes!("../../assets/icons/image.svg")),
    ("icons/paperclip.svg", include_bytes!("../../assets/icons/paperclip.svg")),
    ("icons/maximize-2.svg", include_bytes!("../../assets/icons/maximize-2.svg")),
    ("icons/mic.svg", include_bytes!("../../assets/icons/mic.svg")),
    ("icons/mic-off.svg", include_bytes!("../../assets/icons/mic-off.svg")),
    ("icons/minimize-2.svg", include_bytes!("../../assets/icons/minimize-2.svg")),
    ("icons/monitor-up.svg", include_bytes!("../../assets/icons/monitor-up.svg")),
    ("icons/phone.svg", include_bytes!("../../assets/icons/phone.svg")),
    ("icons/phone-off.svg", include_bytes!("../../assets/icons/phone-off.svg")),
    ("icons/screen-share.svg", include_bytes!("../../assets/icons/screen-share.svg")),
    ("icons/settings.svg", include_bytes!("../../assets/icons/settings.svg")),
    ("icons/users.svg", include_bytes!("../../assets/icons/users.svg")),
    ("icons/video.svg", include_bytes!("../../assets/icons/video.svg")),
    ("icons/video-off.svg", include_bytes!("../../assets/icons/video-off.svg")),
    ("icons/volume-2.svg", include_bytes!("../../assets/icons/volume-2.svg")),
    ("icons/x.svg", include_bytes!("../../assets/icons/x.svg")),
    ("icons/pencil.svg", include_bytes!("../../assets/icons/pencil.svg")),
    ("icons/square-pen.svg", include_bytes!("../../assets/icons/square-pen.svg")),
    ("icons/venetian-mask.svg", include_bytes!("../../assets/icons/venetian-mask.svg")),
    ("icons/file.svg", include_bytes!("../../assets/icons/file.svg")),
    ("icons/folder.svg", include_bytes!("../../assets/icons/folder.svg")),
    ("icons/download.svg", include_bytes!("../../assets/icons/download.svg")),
    ("icons/play.svg", include_bytes!("../../assets/icons/play.svg")),
    ("icons/pause.svg", include_bytes!("../../assets/icons/pause.svg")),
    ("icons/volume-x.svg", include_bytes!("../../assets/icons/volume-x.svg")),
    ("icons/reply.svg", include_bytes!("../../assets/icons/reply.svg")),
    ("icons/forward.svg", include_bytes!("../../assets/icons/forward.svg")),
    ("icons/more-horizontal.svg", include_bytes!("../../assets/icons/more-horizontal.svg")),
    ("icons/smile-plus.svg", include_bytes!("../../assets/icons/smile-plus.svg")),
    ("icons/clock.svg", include_bytes!("../../assets/icons/clock.svg")),
    ("icons/map-pin.svg", include_bytes!("../../assets/icons/map-pin.svg")),
    ("icons/lock.svg", include_bytes!("../../assets/icons/lock.svg")),
    ("icons/loader-circle.svg", include_bytes!("../../assets/icons/loader-circle.svg")),
    ("icons/meeting.svg", include_bytes!("../../assets/icons/meeting.svg")),
];

/// Asset source that serves our embedded icons and falls back to gpui-component's
/// bundled assets for everything else.
pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some((_, bytes)) = ICONS.iter().find(|(p, _)| *p == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        gpui_component_assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut v: Vec<SharedString> = ICONS
            .iter()
            .filter(|(p, _)| p.starts_with(path))
            .map(|(p, _)| SharedString::from(*p))
            .collect();
        v.extend(gpui_component_assets::Assets.list(path)?);
        Ok(v)
    }
}

/// A monochrome icon tinted with `color` (GPUI renders SVGs as alpha masks).
pub fn icon(name: &'static str, size: f32, color: Hsla) -> Svg {
    svg()
        .path(format!("icons/{name}.svg"))
        .w(gpui::px(size))
        .h(gpui::px(size))
        .flex_none()
        .text_color(color)
}
