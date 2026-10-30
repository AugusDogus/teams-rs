//! A video's views, as the GPUI app's: the card of a video file in a
//! message (its tile, or the video playing in it), the panel over the
//! window, and the controls both draw.

use rune::{Color, Cursor, Drag, El, Phase as DragPhase, SurfaceFit, TextStyle, col, el, icon, row, text};
use teams_core::util::FileCard;

use super::{CardState, Phase, Shown, VideoPlayer};
use crate::icons;
use crate::layers::Layer;
use crate::look::Look;
use crate::media::{Media, Pic};
use crate::state::{Pane, Teams};

const NAME: TextStyle = TextStyle::new(13.0, 600.0).lh(17.0);
const KIND: TextStyle = TextStyle::new(11.0, 400.0).lh(14.0);
const STATUS: TextStyle = TextStyle::new(13.0, 400.0).lh(18.0);
const TITLE: TextStyle = TextStyle::new(14.0, 600.0).lh(19.0);
const BUTTON: TextStyle = TextStyle::new(12.5, 400.0).lh(16.0);

/// The tile's size in a card, the GPUI app's.
const TILE: (f32, f32) = (376.0, 212.0);
/// The picture's height over the window.
const OVER_H: f32 = 540.0;

/// A video file's card in message `msg` of `pane` (the GPUI app's file
/// card with a video preview): its name and kind with Download, over its
/// tile or the video playing in it. A press plays it here.
pub fn card(s: &Teams, pane: Pane, msg: &str, n: usize, file: &FileCard, t: &Look) -> El {
    let state = s.video_card_state(file);
    let kind = match &state {
        CardState::Fetching => "Fetching the video…".to_owned(),
        _ if file.ext.is_empty() => "File".to_owned(),
        _ => file.ext.to_uppercase(),
    };
    let saved = file.clone();
    let download = col()
        .key(format!("file-dl-{msg}-{n}"))
        .size(26.0, 26.0)
        .radius(6.0)
        .center()
        .hover(t.overlay)
        .cursor(Cursor::Pointer)
        .help("Save to Downloads")
        .child(icon(&icons::DOWNLOAD, 14.0).color(t.secondary))
        .on_press(move |s: &mut Teams| s.download_shared_file(&saved));
    let header = row()
        .w_full()
        .gap(10.0)
        .items_center()
        .child(icon(&icons::FILE, 22.0).color(t.accent))
        .child(col().grow(1.0).shrink().min_w(0.0).child(text(&file.name).font(NAME).color(t.text).truncate()).child(text(kind).font(KIND).color(t.tertiary)))
        .child(download);
    let poster = s.m.read().media.picture(&Pic::VideoPoster(file.url.clone()));
    let preview = match &state {
        CardState::Fetching | CardState::Failed(_) | CardState::Playing(_) => {
            s.ui.layers.video_player.as_ref().map(|v| inline(v, &s.m.read().media, s.m.read().prefs.video_volume, t))
        }
        CardState::Tile | CardState::Over => None,
    };
    let preview = preview.unwrap_or_else(|| tile(poster.as_ref().map(|p| p.pixels())));
    let played = file.clone();
    let msg_id = msg.to_owned();
    col()
        .key(format!("file-{msg}-{n}"))
        .mt(6.0)
        .w(400.0)
        .gap(8.0)
        .px(10.0)
        .py(8.0)
        .radius(8.0)
        .fill(t.raised)
        .border(1.0, t.border)
        .hover(t.overlay)
        .cursor(Cursor::Pointer)
        .child(header)
        .child(preview)
        .on_press(move |s: &mut Teams| {
            if !s.ui.layers.video_player.as_ref().is_some_and(|v| v.plays(&played.url) && !matches!(v.phase, Phase::Failed(_))) {
                s.open_video(pane, &msg_id, &played, true);
            }
        })
}

/// The tile of a video not playing: its poster when there is one, under a
/// round play mark.
fn tile(poster: Option<&rune::Pixels>) -> El {
    let mut t = col().key("video-tile").size(TILE.0, TILE.1).radius(6.0).clip_rounded(6.0).fill(Color::BLACK).center();
    if let Some(p) = poster {
        t = t.child(el().role("image").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).pixels_fit(p, SurfaceFit::Fit));
    }
    let mark = col()
        .size(56.0, 56.0)
        .radius(28.0)
        .fill(Color { r: 0.0, g: 0.0, b: 0.0, a: 0.55 })
        .border(2.0, Color { r: 1.0, g: 1.0, b: 1.0, a: 0.9 })
        .center()
        .child(icon(&icons::PLAY, 22.0).color(Color::WHITE));
    t.child(col().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).center().child(mark))
}

/// The video playing in its card: the picture at the tile's size (the
/// poster, faded, until a picture comes), a press on it playing or
/// pausing, the compact controls along its foot, their slider at the
/// `volume` the player plays at.
fn inline(v: &VideoPlayer, media: &Media, volume: f32, t: &Look) -> El {
    let picture = picture(v, media, t).key("inline-video-picture").on_press(|s: &mut Teams| s.toggle_video());
    let bar = col()
        .pin(Some(0.0), None, Some(0.0), Some(0.0))
        .fill(Color { r: 0.0, g: 0.0, b: 0.0, a: 0.55 })
        // A press on the strip is its own, not the picture's.
        .on_press(|_: &mut Teams| {})
        .children(matches!(v.phase, Phase::Ready(_)).then(|| controls(v.shown, true, volume, t)));
    col().key("inline-video").size(TILE.0, TILE.1).radius(6.0).clip_rounded(6.0).fill(Color::BLACK).child(picture).child(bar)
}

/// The picture filling what holds it: the surface once a picture came,
/// else the poster faded; what is on its way or failed over it.
fn picture(v: &VideoPlayer, media: &Media, t: &Look) -> El {
    let mut p = col().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).center();
    match v.poster.as_ref().and_then(|pic| media.picture(pic)) {
        Some(poster) if !v.shown.pictured => p = p.child(el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).opacity(0.6).pixels_fit(poster.pixels(), SurfaceFit::Fit)),
        _ => {}
    }
    if v.shown.pictured {
        p = p.child(el().key("video-surface").role("image").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).native_surface(&v.surface, SurfaceFit::Fit));
    }
    let status = match &v.phase {
        Phase::Fetching => Some(("Fetching the video…".to_owned(), Color::WHITE)),
        Phase::Failed(why) => Some((why.clone(), t.danger)),
        Phase::Ready(_) => None,
    };
    if let Some((line, color)) = status {
        let note = col().key("video-status").px(14.0).py(8.0).radius(8.0).max_w(340.0).fill(Color { r: 0.0, g: 0.0, b: 0.0, a: 0.7 }).child(text(line).font(STATUS).color(color).wrap());
        p = p.child(note);
    }
    p
}

/// The player's controls (the GPUI app's `render_video_controls`): play
/// or pause, the time, a scrub bar, mute and a loudness slider at
/// `volume`; `compact` (in a card, white on its dark strip) adds the
/// button that moves it over the window.
pub fn controls(shown: Shown, compact: bool, volume: f32, t: &Look) -> El {
    let fg = if compact { Color::WHITE } else { t.text };
    let (hover, press) = (t.overlay, t.overlay_strong);
    // Lit under the pointer, and deeper while pressed (the GPUI app dims
    // them to 0.7).
    let round = move |key: &str, glyph: &'static rune::Icon, size: f32| {
        col().key(key).size(size, size).radius(size / 2.0).center().hover(hover).press(press).cursor(Cursor::Pointer).child(icon(glyph, size * 0.5).color(fg))
    };
    let silent = shown.muted || volume <= 0.0;
    let at = if shown.ended { shown.duration_ms } else { shown.position_ms };
    let time = format!("{} / {}", clock(at), clock(shown.duration_ms));
    let dim = if compact { Color { r: 1.0, g: 1.0, b: 1.0, a: 0.85 } } else { t.secondary };
    let track = if compact { Color { r: 1.0, g: 1.0, b: 1.0, a: 0.25 } } else { t.overlay };
    let fraction = shown.fraction();
    // The bar's two parts share its width as the time does.
    let scrub = col()
        .key("video-scrub")
        .grow(1.0)
        .min_w(0.0)
        .h(18.0)
        .justify_center()
        .cursor(Cursor::Pointer)
        .child(
            row()
                .w_full()
                .h(if compact { 4.0 } else { 5.0 })
                .radius(3.0)
                .fill(track)
                .clip_rounded(3.0)
                .child(el().h_full().grow(fraction).min_w(0.0).radius(3.0).fill(t.accent))
                .child(el().h_full().grow(1.0 - fraction).min_w(0.0)),
        )
        .on_drag(|s: &mut Teams, d: &mut Drag, _| {
            if d.phase == DragPhase::Down && d.w > 0.0 {
                s.seek_video(d.x / d.w);
            }
        });
    let slider_w = if compact { 60.0 } else { 90.0 };
    let level = if shown.muted { 0.0 } else { volume.clamp(0.0, 1.0) };
    let loudness = col()
        .key("video-volume")
        .w(slider_w)
        .h(18.0)
        .justify_center()
        .cursor(Cursor::Pointer)
        .child(row().w_full().h(4.0).radius(2.0).fill(track).child(el().h_full().w(slider_w * level).radius(2.0).fill(if compact { Color::WHITE } else { t.secondary })))
        .on_drag(|s: &mut Teams, d: &mut Drag, _| {
            if matches!(d.phase, DragPhase::Down | DragPhase::Move) && d.w > 0.0 {
                s.set_video_volume(d.x / d.w);
            }
        });
    let playing = round("video-play", if shown.playing { &icons::PAUSE } else { &icons::PLAY }, if compact { 28.0 } else { 34.0 }).on_press(|s: &mut Teams| s.toggle_video());
    let mute = round("video-mute", if silent { &icons::VOLUME_X } else { &icons::VOLUME_2 }, if compact { 26.0 } else { 30.0 }).on_press(|s: &mut Teams| s.toggle_video_mute());
    let mut strip = row()
        .key("video-controls")
        .w_full()
        .px(if compact { 6.0 } else { 12.0 })
        .h(if compact { 34.0 } else { 48.0 })
        .items_center()
        .gap(if compact { 4.0 } else { 10.0 })
        .child(playing)
        .child(text(time).key("video-time").font(TextStyle::new(if compact { 11.0 } else { 12.0 }, 400.0)).color(dim))
        .child(scrub)
        .child(mute)
        .child(loudness);
    if compact {
        strip = strip.child(round("video-expand", &icons::MAXIMIZE_2, 26.0).help("Open over the chat").on_press(|s: &mut Teams| s.expand_video()));
    }
    strip
}

/// A time as the player shows it: "m:ss", or "h:mm:ss" from an hour.
pub fn clock(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, (s % 3600) / 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// The video over the window (the GPUI app's `render_video_player`): its
/// title with Open in browser, Download and Close over the picture, the
/// controls under it, on a dimmed backdrop.
pub fn layer_view(s: &Teams) -> Option<El> {
    let v = s.ui.layers.video_player.as_ref().filter(|v| !v.inline)?;
    let t = Look::current();
    let button = |key: &str, label: &str, glyph: &'static rune::Icon| {
        row()
            .key(key)
            .h(28.0)
            .px(10.0)
            .gap(6.0)
            .items_center()
            .radius(7.0)
            .fill(t.sidebar_item)
            .hover(t.overlay)
            .press(t.overlay_strong)
            .cursor(Cursor::Pointer)
            .child(icon(glyph, 13.0).color(t.secondary))
            .child(text(label).font(BUTTON).color(t.text))
    };
    let url = match &v.source {
        super::Source::Share { url, .. } => Some(url.clone()),
        super::Source::Recording(_) => None,
    };
    let mut actions = row().gap(6.0).items_center();
    if let Some(url) = url {
        let open = url.clone();
        let file = FileCard { name: v.title.clone(), ext: String::new(), url };
        actions = actions
            .child(button("video-open", "Open in browser", &icons::VIDEO).on_press_tx(move |_: &mut Teams, tx| {
                if let Err(e) = tx.open_url(&open) {
                    log::warn!("a video's link didn't open: {e}");
                }
            }))
            .child(button("video-dl", "Download", &icons::DOWNLOAD).on_press(move |s: &mut Teams| s.download_shared_file(&file)));
    }
    let close = col()
        .key("video-close")
        .size(26.0, 26.0)
        .radius(6.0)
        .center()
        .hover(t.overlay)
        .cursor(Cursor::Pointer)
        .child(icon(&icons::X, 14.0).color(t.secondary))
        .on_press(|s: &mut Teams| s.close_layer(Layer::VideoPlayer));
    let head = row()
        .w_full()
        .h(48.0)
        .px(16.0)
        .gap(10.0)
        .items_center()
        .child(icon(&icons::VIDEO, 16.0).color(t.accent))
        .child(text(&v.title).font(TITLE).color(t.text).truncate().grow(1.0).shrink().min_w(0.0))
        .child(actions.child(close));
    let picture = col().key("video-picture").w_full().h(OVER_H).fill(Color::BLACK).child(picture(v, &s.m.read().media, &t)).on_press(|s: &mut Teams| s.toggle_video());
    let panel = col()
        .key("video-panel")
        .w_full()
        .max_w(960.0)
        .radius(12.0)
        .clip_rounded(12.0)
        .fill(t.raised)
        .border(1.0, t.border_strong)
        .child(head)
        .child(el().w_full().h(1.0).fill(t.border))
        .child(picture)
        .children(matches!(v.phase, Phase::Ready(_)).then(|| controls(v.shown, false, s.m.read().prefs.video_volume, &t)))
        .on_press(|_: &mut Teams| {});
    let backdrop = col()
        .key("video-backdrop")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .padding(24.0)
        .center()
        .fill(Color { r: 0.0, g: 0.0, b: 0.0, a: 0.7 })
        .modal(false, Teams::dismiss_top_layer)
        .on_press(|s: &mut Teams| s.dismiss_top_layer())
        .child(panel);
    Some(backdrop)
}

#[cfg(test)]
mod tests {
    use super::clock;

    #[test]
    fn times_read_as_the_player_shows_them() {
        assert_eq!(clock(0), "0:00");
        assert_eq!(clock(65_400), "1:05");
        assert_eq!(clock(3_725_000), "1:02:05");
    }
}
